//! The Discord bot. A DM from a paired account becomes a buddy request, and the answer goes back to that DM. Built with the
//! `discord` feature (`cargo build --features discord`). Servers (guilds) are ignored: only direct messages are read.
//!
//! The bot runs on its own thread with its own current-thread Tokio runtime, so the app's runtime keeps its features. The buddy
//! itself runs on the blocking pool (`spawn_blocking`), so a long request does not stop the gateway's heartbeat. `sync` starts,
//! stops and restarts the bot to match Settings, so a switch takes effect without a restart.

use super::{conversation_id, pairing, split, Seen, DISCORD_LIMIT};
use crate::conf::Config;
use serenity::{
    async_trait,
    builder::{CreateActionRow, CreateButton, CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage, EditMessage},
    client::{Client, Context, EventHandler},
    http::Http,
    model::{
        application::{ButtonStyle, Interaction},
        channel::Message,
        gateway::{GatewayIntents, Ready},
        id::{ChannelId, MessageId},
    },
};
use std::{
    collections::{hash_map::RandomState, BTreeMap},
    future::Future,
    hash::{BuildHasher, Hasher},
    sync::{mpsc, Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::watch};

pub const PROVIDER: &str = super::DISCORD;

/// The name the bot token is saved under in the DPAPI secret store (`bridge::web::secret_get`). `ZORUI_DISCORD_BOT_KEY` also works.
pub const TOKEN_SECRET: &str = "discord_bot";

/// What the Settings page shows: "off", "connecting", "connected", or why the bot stopped.
pub static STATUS: Mutex<String> = Mutex::new(String::new());

/// What Settings shows: the bot's state, and while no account is paired, where the pairing code is.
pub fn status() -> String {
    let s = STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if s.is_empty() { return "Not started yet".to_string(); }
    if s == "connected" && pairing::paired(PROVIDER).is_empty() {
        return "Connected. No account paired yet: the pairing code is in remote-pairing.txt in the Zor UI data folder".to_string();
    }
    s
}

pub(crate) fn set_status(s: &str) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = s.to_string();
    crate::log::line(&format!("discord: {s}"));
}

struct Handler {
    seen: Mutex<Seen>,
    /// This bot's stop flag: set when the bot is told to stop, before a new bot may start.
    stop: watch::Receiver<bool>,
}

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, ctx: Context, _ready: Ready) {
        if !takes_link(*self.stop.borrow()) { return; }
        *LINK.lock().unwrap_or_else(|e| e.into_inner()) = Some((ctx.http.clone(), Handle::current()));
        set_status("connected");
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        let Interaction::Component(pressed) = interaction else { return };
        let Some((choice, id)) = pressed.data.custom_id.split_once(':') else { return };
        let outcome = press(&mut WAITING.lock().unwrap_or_else(|e| e.into_inner()), id, pressed.user.id.get(), choice == "yes");
        let response = match outcome {
            Press::Answered(true) => CreateInteractionResponse::UpdateMessage(CreateInteractionResponseMessage::new().content("Allowed.").components(vec![])),
            Press::Answered(false) => CreateInteractionResponse::UpdateMessage(CreateInteractionResponseMessage::new().content("Not allowed.").components(vec![])),
            Press::NotYours => CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().ephemeral(true).content("Only the account that asked can answer this.")),
            Press::Gone => CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().ephemeral(true).content("This request is no longer waiting for an answer.")),
        };
        if let Err(e) = pressed.create_response(&ctx.http, response).await {
            crate::log::line(&format!("discord: could not answer a button press: {e}"));
        }
    }

    async fn message(&self, ctx: Context, msg: Message) {
        // only direct messages from people: no bots (including this one), no servers
        if msg.author.bot || msg.guild_id.is_some() { return; }
        if !self.seen.lock().unwrap_or_else(|e| e.into_inner()).first_time(msg.id.get()) { return; }
        let user = msg.author.id.get();
        let text = msg.content.trim().to_string();

        if !pairing::paired(PROVIDER).contains(&user) {
            // an unpaired sender can only pair, with the code the PC shows; anything else gets no reply
            let reply = match pairing::redeem(&text, Instant::now()) {
                pairing::Redeem::Paired => {
                    if !pairing::pair(PROVIDER, user) { set_status("could not save the pairing"); }
                    let _ = std::fs::remove_file(code_file());
                    "Paired. Send me a message and I'll answer here."
                }
                pairing::Redeem::Wrong => "That code is wrong.",
                pairing::Redeem::Expired => "That code expired. Ask the PC for a new one.",
                pairing::Redeem::Locked => "Too many wrong codes. Ask the PC for a new one.",
                pairing::Redeem::NoCode => return,
            };
            let _ = msg.channel_id.say(&ctx.http, reply).await;
            return;
        }

        if text.is_empty() { return; }
        // "stop" ends what the buddy is doing for this PC: the request, a browser run, a take-over
        if text.eq_ignore_ascii_case("stop") {
            crate::agent::cancel_running();
            crate::browse::request_stop();
            crate::drive::request_stop();
            let _ = msg.channel_id.say(&ctx.http, "Stopped.").await;
            return;
        }
        // "model" lists the models; "model <name>" switches to one. Any other words are a request, even when they start with "model".
        let lower = text.to_lowercase();
        if lower == "model" || lower.starts_with("model ") {
            let arg = if lower == "model" { String::new() } else { text[6..].trim().to_string() };
            if let Ok(Some(reply)) = tokio::task::spawn_blocking(move || model_reply(&arg)).await {
                let _ = msg.channel_id.say(&ctx.http, reply).await;
                return;
            }
        }
        // "typing" shows from now until the answer is sent: dropping the guard stops it
        let typing = msg.channel_id.start_typing(&ctx.http);
        let conv = conversation_id(PROVIDER, user, msg.channel_id.get());
        crate::log::line(&format!("discord request: {} characters", text.chars().count()));
        let streamed = Arc::new(Mutex::new(Streamed::default()));
        let chat = chat_in(ctx.http.clone(), Handle::current(), msg.channel_id, user, streamed.clone());
        // the reply is shown as it is written, and finished on the same thread with the same bounded sends (`finish_answer`)
        let (http, handle, channel) = (ctx.http.clone(), Handle::current(), msg.channel_id);
        let done = tokio::task::spawn_blocking(move || {
            let answer = crate::agent::ask_remote(&Config::load(), &text, &conv, chat).unwrap_or_else(|e| e);
            finish_answer(&handle, &http, channel, &streamed, &answer);
        }).await;
        drop(typing);
        if done.is_err() {
            if let Err(e) = msg.channel_id.say(&ctx.http, "Something went wrong on my side.").await {
                crate::log::line(&format!("discord: could not send an answer: {e}"));
            }
        }
    }
}

/// How long an approval waits for a button press before it counts as Deny.
const APPROVAL_SECS: u64 = 120;

/// An approval waiting for a press: the account that may press, and where its answer goes. Its id is in the buttons' custom ids.
struct Waiting {
    user: u64,
    answer: mpsc::Sender<bool>,
}

static WAITING: Mutex<BTreeMap<String, Waiting>> = Mutex::new(BTreeMap::new());

/// What a press on an approval's button does.
#[derive(Debug, PartialEq, Eq)]
enum Press {
    /// The request is answered now, with this answer, and is gone.
    Answered(bool),
    /// Someone else pressed it. The request still waits.
    NotYours,
    /// Nothing waits under that id: it was answered, or it ran out of time.
    Gone,
}

/// Applies a press. Only the account that was asked may answer, and only once: an answer removes its request.
fn press(waiting: &mut BTreeMap<String, Waiting>, id: &str, by: u64, yes: bool) -> Press {
    match waiting.get(id).map(|w| w.user) {
        None => Press::Gone,
        Some(asked) if asked != by => Press::NotYours,
        Some(_) => {
            if let Some(w) = waiting.remove(id) { let _ = w.answer.send(yes); }
            Press::Answered(yes)
        }
    }
}

/// Asks the account in `channel` whether the buddy may do `question`, with an Allow and a Deny button. Runs on the request's
/// worker thread and waits for the press up to `APPROVAL_SECS`; no press, or a failed send, counts as Deny.
fn approve_in_chat(handle: &Handle, http: &Arc<Http>, channel: ChannelId, user: u64, question: &str) -> bool {
    let id = format!("{:016x}", RandomState::new().build_hasher().finish());
    let (answer, heard) = mpsc::channel();
    WAITING.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), Waiting { user, answer });
    let buttons = CreateActionRow::Buttons(vec![
        CreateButton::new(format!("yes:{id}")).label("Allow").style(ButtonStyle::Success),
        CreateButton::new(format!("no:{id}")).label("Deny").style(ButtonStyle::Danger),
    ]);
    let message = CreateMessage::new().content(question).components(vec![buttons]);
    let http_for_send = http.clone();
    let sent = run_on(handle, async move { channel.send_message(&http_for_send, message).await.map(|_| ()).map_err(|e| e.to_string()) });
    let yes = sent.is_ok() && heard.recv_timeout(Duration::from_secs(APPROVAL_SECS)).unwrap_or(false);
    WAITING.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    crate::log::line(&format!("discord approval: {}", if yes { "allowed" } else { "not allowed" }));
    yes
}

/// The model a chat's words name: the id exactly, else the first model whose name has every one of the words, case not mattering.
fn pick_model<'a>(models: &'a [(String, String)], arg: &str) -> Option<&'a str> {
    let want = arg.trim().to_lowercase();
    if want.is_empty() { return None; }
    let words: Vec<&str> = want.split_whitespace().collect();
    models.iter()
        .find(|(id, _)| id.to_lowercase() == want)
        .or_else(|| models.iter().find(|(_, name)| { let name = name.to_lowercase(); words.iter().all(|w| name.contains(w)) }))
        .map(|(id, _)| id.as_str())
}

/// The reply to "model" (the list and the current one) or to "model <name>" (switches, if the name matches). None when the words
/// are not a model command, so the message goes to the buddy as a request.
fn model_reply(arg: &str) -> Option<String> {
    let models: Vec<(String, String)> = crate::bridge::web::all_models().iter()
        .filter_map(|m| Some((m["id"].as_str()?.to_string(), m["name"].as_str().unwrap_or("").to_string())))
        .collect();
    let cfg = Config::load();
    let current = cfg.str("ai.model").to_string();
    if arg.trim().is_empty() {
        let ids: Vec<&str> = models.iter().take(30).map(|(id, _)| id.as_str()).collect();
        return Some(format!("Current model: {current}. Switch with \"model <name>\". Choices: {}", ids.join(", ")));
    }
    let id = pick_model(&models, arg)?.to_string();
    crate::proc::bridge(&cfg, "config-set", &["ai.model", &serde_json::Value::from(id.clone()).to_string()]);
    Some(format!("Model set to {id}."))
}

/// The DM as a `Chat`: its questions are Allow and Deny buttons that `user` presses, and what it is told goes to the same channel.
/// Both can be used from the request's thread or a take-over's thread, which is outside the runtime.
fn chat_in(http: Arc<Http>, handle: Handle, channel: ChannelId, user: u64, streamed: Arc<Mutex<Streamed>>) -> crate::agent::Chat {
    let (ask_handle, ask_http) = (handle.clone(), http.clone());
    let (live_handle, live_http, live_state) = (handle.clone(), http.clone(), streamed.clone());
    let (ask_state, tell_state) = (streamed.clone(), streamed);
    crate::agent::Chat {
        live: Some(Arc::new(move |text: &str| show_live(&live_handle, &live_http, channel, &live_state, text, Instant::now()))),
        ask: Arc::new(move |question: &str| { detach_live(&ask_handle, &ask_http, channel, &ask_state); approve_in_chat(&ask_handle, &ask_http, channel, user, question) }),
        tell: Arc::new(move |text: &str| {
            detach_live(&handle, &http, channel, &tell_state);
            for piece in split(text, DISCORD_LIMIT) {
                if let Err(e) = say_on(&handle, &http, channel, piece.to_string()) {
                    crate::log::line(&format!("discord: could not send a result: {e}"));
                    break;
                }
            }
        }),
    }
}

/// The file the pairing code is written to, for the PC owner to read.
fn code_file() -> std::path::PathBuf { crate::conf::data_dir().join("remote-pairing.txt") }

/// The connected bot's HTTP client and its runtime, kept while it is connected, so a scheduled reply can be sent outside a request
/// (`send_to`). Cleared when the bot's runtime ends.
static LINK: Mutex<Option<(Arc<Http>, Handle)>> = Mutex::new(None);

/// Sends `text` to a Discord chat, given as "<user>:<channel>" (the part of a conversation id after "discord:"). Used for a scheduled
/// reply. Fails when the bot is not connected.
pub fn send_to(rest: &str, text: &str) -> Result<(), String> {
    // ChannelId::new panics on 0, so a zero id is refused here
    let channel = rest.rsplit(':').next().and_then(|c| c.parse::<u64>().ok()).filter(|&c| c != 0).ok_or("that is not a Discord chat")?;
    let (http, handle) = LINK.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or("the Discord bot is not connected")?;
    for piece in split(text, DISCORD_LIMIT) {
        say_on(&handle, &http, ChannelId::new(channel), piece.to_string()).map_err(|e| format!("could not send to Discord: {e}"))?;
    }
    Ok(())
}

/// The least time between two edits of one streamed reply. Discord rate-limits message edits (about five per five seconds in a
/// channel, and an approval or a result may be sent in the same channel), so one edit per 1.5 s stays well under it and still reads
/// as live typing.
const EDIT_EVERY: Duration = Duration::from_millis(1500);

/// The message a reply streams into: its id once the first text sent it, when it was last sent or edited, and the text it shows.
#[derive(Default)]
struct Streamed {
    msg: Option<MessageId>,
    last: Option<Instant>,
    shown: String,
    /// A live send or edit failed or was slow: the rest of the request streams nothing, so a slow Discord never holds the model again.
    failed: bool,
    /// The newest text the model wrote (cut to one message), shown or not: a detach shows it before the message is left behind.
    latest: String,
    /// The placeholder's send timed out, so it may still post later and its id is unknown: the answer goes out as new messages.
    lost: bool,
}

/// How long a live send or edit may take. Short, because the model's stream waits on it; the final answer keeps `SEND_WAIT_SECS`.
const LIVE_WAIT_SECS: u64 = 4;

/// Another message is about to be posted in the chat (an approval, a result): the streamed message is no longer the newest, so the
/// rest of the reply goes out as new messages below it.
fn detach(s: &mut Streamed) {
    s.msg = None;
    s.shown.clear();
    s.latest.clear();
    s.last = None;
}

/// The one edit a detach does first, so the message does not stay on cut-off text: the newest text, when it differs from what is
/// shown, a message exists and nothing has failed.
fn pending_edit(s: &Streamed) -> Option<(MessageId, String)> {
    let id = s.msg?;
    (!s.failed && !s.latest.is_empty() && s.latest != s.shown).then(|| (id, s.latest.clone()))
}

/// `detach`, after one bounded edit with the newest text (`pending_edit`).
fn detach_live(handle: &Handle, http: &Arc<Http>, channel: ChannelId, streamed: &Mutex<Streamed>) {
    let mut s = streamed.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, text)) = pending_edit(&s) {
        let started = Instant::now();
        let result = edit_on(handle, http, channel, id, text.clone(), Duration::from_secs(LIVE_WAIT_SECS));
        live_done(&mut s, text, started, Instant::now(), result);
    }
    detach(&mut s);
}

/// The message the final edit goes to: none when the placeholder's send timed out, because that message may still post and is not
/// known, so editing is off and the answer is sent new.
fn final_target(s: &Streamed) -> Option<MessageId> {
    if s.lost { None } else { s.msg }
}

/// Whether a live update shows now: not after a failure, nothing that is already shown, nothing before the
/// interval has passed.
fn live_update(s: &Streamed, shown: &str, now: Instant) -> bool {
    !s.failed && shown != s.shown && edit_due(s.last, now, EDIT_EVERY)
}

/// Records the result of a live send or edit that ran from `started` to `finished`. The next one is due `EDIT_EVERY` after it
/// finished, not after it started, so deltas that queued while it ran are skipped. A failure, or a send slower than `EDIT_EVERY`,
/// stops live updates for the request.
fn live_done(s: &mut Streamed, shown: String, started: Instant, finished: Instant, result: Result<(), String>) {
    s.last = Some(finished);
    match result {
        Ok(()) => s.shown = shown,
        Err(e) => { s.failed = true; crate::log::line(&format!("discord: could not show the reply so far, streaming stops: {e}")); }
    }
    if finished.saturating_duration_since(started) > EDIT_EVERY && !s.failed {
        s.failed = true;
        crate::log::line("discord: a live update was slow, streaming stops");
    }
}

/// The pieces to send as new messages after the final edit: the rest, and the first piece too when its edit failed.
fn after_edit(first: String, edit: Result<(), String>, more: Vec<String>) -> Vec<String> {
    if edit.is_ok() { return more; }
    std::iter::once(first).chain(more).collect()
}

/// What an answer with nothing to say is sent as: Discord refuses an empty message.
const EMPTY_ANSWER: &str = "(no answer)";

/// Whether a send or an edit is due: the first one always is, the next ones when `every` has passed since the last.
fn edit_due(last: Option<Instant>, now: Instant, every: Duration) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= every)
}

/// What the end of a reply does.
#[derive(Debug, PartialEq, Eq)]
enum Finish {
    /// No text streamed, so there is no message: send these pieces as new messages.
    Say(Vec<String>),
    /// Put the first piece in the streamed message, then send the rest as new messages, in order.
    Edit { first: String, more: Vec<String> },
}

/// How `answer` ends: `streamed` says whether a message already shows its first text.
fn finish_plan(answer: &str, streamed: bool) -> Finish {
    let mut pieces = split(answer, DISCORD_LIMIT);
    if pieces[0].trim().is_empty() { pieces[0] = EMPTY_ANSWER.to_string(); }
    if !streamed { return Finish::Say(pieces); }
    let first = pieces.remove(0); // `split` always gives one piece
    Finish::Edit { first, more: pieces }
}

/// Shows `text` (the reply so far): the first text sends the message, later text edits it, at most once per `EDIT_EVERY`. Only the
/// first `DISCORD_LIMIT` characters are shown while streaming; the end sends the rest (`finish_answer`). A failure is logged and the
/// next text tries again.
fn show_live(handle: &Handle, http: &Arc<Http>, channel: ChannelId, streamed: &Mutex<Streamed>, text: &str, now: Instant) {
    let mut s = streamed.lock().unwrap_or_else(|e| e.into_inner());
    let shown = split(text, DISCORD_LIMIT).swap_remove(0);
    s.latest = shown.clone();
    if !live_update(&s, &shown, now) { return; }
    let wait = Duration::from_secs(LIVE_WAIT_SECS);
    let started = Instant::now();
    let result = match s.msg {
        None => send_on(handle, http, channel, shown.clone(), wait).map(|id| s.msg = Some(id)),
        Some(id) => edit_on(handle, http, channel, id, shown.clone(), wait),
    };
    // a send that timed out may still post (its task is aborted, which may be too late): that message is never edited
    if s.msg.is_none() && result.as_ref().is_err_and(|e| timed_out(e)) { s.lost = true; }
    live_done(&mut s, shown, started, Instant::now(), result);
}

/// Ends a reply: the streamed message gets the complete first piece and the rest follows as new messages; with no streamed message
/// the pieces are sent as before. A failed edit is logged and the next piece still goes out.
fn finish_answer(handle: &Handle, http: &Arc<Http>, channel: ChannelId, streamed: &Mutex<Streamed>, answer: &str) {
    let msg = final_target(&streamed.lock().unwrap_or_else(|e| e.into_inner()));
    let pieces = match (finish_plan(answer, msg.is_some()), msg) {
        (Finish::Edit { first, more }, Some(id)) => {
            let edit = edit_on(handle, http, channel, id, first.clone(), Duration::from_secs(SEND_WAIT_SECS));
            if let Err(e) = &edit { crate::log::line(&format!("discord: could not finish the reply, sending it as a new message: {e}")); }
            after_edit(first, edit, more)
        }
        (Finish::Edit { first, more }, None) => std::iter::once(first).chain(more).collect(),
        (Finish::Say(all), _) => all,
    };
    for piece in pieces {
        if let Err(e) = say_on(handle, http, channel, piece) {
            crate::log::line(&format!("discord: could not send an answer: {e}"));
            break;
        }
    }
}

/// How long a send to Discord may take before it is given up. Past it the send is an error, so no caller waits on a runtime that is
/// shutting down.
const SEND_WAIT_SECS: u64 = 20;

/// Runs `send` on the bot's runtime and waits up to `SEND_WAIT_SECS` for its result. `block_on` is not used: it can panic when the
/// runtime is shutting down, and a panic aborts a release build (panic = "abort").
fn run_on<T: Send + 'static>(handle: &Handle, send: impl Future<Output = Result<T, String>> + Send + 'static) -> Result<T, String> {
    run_on_for(handle, send, Duration::from_secs(SEND_WAIT_SECS))
}

/// `run_on` with its own wait.
fn run_on_for<T: Send + 'static>(handle: &Handle, send: impl Future<Output = Result<T, String>> + Send + 'static, wait: Duration) -> Result<T, String> {
    let (done, result) = mpsc::channel();
    let task = handle.spawn(async move { let _ = done.send(send.await); });
    let r = wait_for_send(&result, wait);
    // a send that ran out of time is stopped where it still can be, so it does not post after the answer has started
    if r.as_ref().is_err_and(|e| timed_out(e)) { task.abort(); }
    r
}

/// Whether a send's error is `wait_for_send`'s timeout.
fn timed_out(e: &str) -> bool { e.starts_with(TIMEOUT_PREFIX) }

/// How `wait_for_send`'s timeout error starts.
const TIMEOUT_PREFIX: &str = "Discord did not answer";

/// Says `text` in `channel`, on the bot's runtime (`run_on`).
fn say_on(handle: &Handle, http: &Arc<Http>, channel: ChannelId, text: String) -> Result<(), String> {
    let http = http.clone();
    run_on(handle, async move { channel.say(&http, text).await.map(|_| ()).map_err(|e| e.to_string()) })
}

/// Sends `text` in `channel` and gives the new message's id, on the bot's runtime (`run_on`).
fn send_on(handle: &Handle, http: &Arc<Http>, channel: ChannelId, text: String, wait: Duration) -> Result<MessageId, String> {
    let http = http.clone();
    run_on_for(handle, async move { channel.send_message(&http, CreateMessage::new().content(text)).await.map(|m| m.id).map_err(|e| e.to_string()) }, wait)
}

/// Replaces the text of message `id` in `channel`, on the bot's runtime (`run_on`).
fn edit_on(handle: &Handle, http: &Arc<Http>, channel: ChannelId, id: MessageId, text: String, wait: Duration) -> Result<(), String> {
    let http = http.clone();
    run_on_for(handle, async move { channel.edit_message(&http, id, EditMessage::new().content(text)).await.map(|_| ()).map_err(|e| e.to_string()) }, wait)
}

/// The result of a send that ran on the bot's runtime: its own result, or an Err when it did not finish within `wait`, or when its task
/// was dropped (the runtime ended before it ran).
fn wait_for_send<T>(result: &mpsc::Receiver<Result<T, String>>, wait: Duration) -> Result<T, String> {
    match result.recv_timeout(wait) {
        Ok(r) => r,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(format!("{TIMEOUT_PREFIX} within {} s", wait.as_secs())),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("the Discord send was dropped".into()),
    }
}

/// Whether a bot's `ready` event takes the link and the status. A bot told to stop must not: the bot that replaces it may hold them.
fn takes_link(told_to_stop: bool) -> bool { !told_to_stop }

/// Whether the bot is connected now: its link is kept.
pub fn connected() -> bool { LINK.lock().unwrap_or_else(|e| e.into_inner()).is_some() }

/// Clears the link, but only while it still holds `http`: a bot that ends after a restart with a new token must not clear the new
/// bot's link.
fn unlink(http: &Arc<Http>) {
    let mut link = LINK.lock().unwrap_or_else(|e| e.into_inner());
    if link.as_ref().is_some_and(|(h, _)| Arc::ptr_eq(h, http)) { *link = None; }
}

/// The running bot: the sender that stops it, and the token it runs with. A different token restarts it.
struct Running {
    stop: watch::Sender<bool>,
    token: String,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

static SYNC: OnceLock<mpsc::Sender<()>> = OnceLock::new();

/// Asks the sync worker to look again at the switch and the token. Returns at once: nothing here reads a file or a secret, so the
/// UI thread never waits on the disk.
pub fn request_sync() {
    let tx = SYNC.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new().name("discord-sync".into()).spawn(move || sync_worker(rx)).is_err() {
            set_status("could not start the sync thread");
        }
        tx
    });
    let _ = tx.send(());
}

/// Runs one pass per request. Requests that pile up while a pass runs become one more pass, which reads the newest state anyway.
fn sync_worker(rx: mpsc::Receiver<()>) {
    while rx.recv().is_ok() {
        while rx.try_recv().is_ok() {}
        if let Some(enabled) = switch_on_disk() { sync_now(enabled); }
    }
}

/// The switch as config.json says it now. None when the file can't be read or is broken: the bot then stays as it is.
fn switch_on_disk() -> Option<bool> {
    let text = std::fs::read_to_string(crate::conf::pack_dir().join("config.json")).ok()?;
    if Config::is_broken(&text) {
        crate::log::line("discord: config.json is broken, keeping the bot as it is");
        return None;
    }
    Some(Config::parse(&text).bool("remote.discord.enabled"))
}

/// Brings the bot in line with the switch and the saved token: runs it when the switch is on and a token is saved, stops it when
/// the switch is off or the token is cleared, and restarts it when the token changed. Runs on the sync worker only.
fn sync_now(enabled: bool) {
    let token = if enabled { crate::bridge::web::secret_get(TOKEN_SECRET) } else { String::new() };
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let action = step(enabled, &token, running.as_ref().map(|r| r.token.as_str()));
    if action == Step::Keep { return; }
    if let Some(old) = running.take() { let _ = old.stop.send(true); }
    match action {
        Step::Keep | Step::Stop => {}
        Step::Off => set_status("off"),
        Step::NoToken => set_status("no bot token saved"),
        Step::Start => start(&token, &mut *running),
    }
}

/// What `sync` does: the switch, the saved token, and the token of the bot that runs (None when none runs).
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// The bot already runs with this token.
    Keep,
    /// The switch is off or the token was cleared while the bot ran: it stops.
    Stop,
    /// Off, and nothing runs.
    Off,
    /// On, but there is no token to connect with.
    NoToken,
    /// On with a token that no bot runs with yet (a changed token stops the old bot first).
    Start,
}

fn step(enabled: bool, token: &str, running: Option<&str>) -> Step {
    match (enabled, token.is_empty(), running) {
        (false, _, Some(_)) => Step::Stop,
        (false, _, None) => Step::Off,
        (true, true, Some(_)) => Step::Stop,
        (true, true, None) => Step::NoToken,
        (true, false, Some(r)) if r == token => Step::Keep,
        (true, false, _) => Step::Start,
    }
}

/// Makes the pairing code if no account is paired, and starts the bot thread with `token`.
fn start(token: &str, running: &mut Option<Running>) {
    if pairing::paired(PROVIDER).is_empty() {
        let code = pairing::new_code(Instant::now());
        let note = format!("Pairing code for Discord: {code}\r\nSend it to the bot in a direct message within {} minutes.\r\n", pairing::CODE_SECS / 60);
        let _ = std::fs::write(code_file(), note);
    }
    let (stop, stop_rx) = watch::channel(false);
    let worker_token = token.to_string();
    match std::thread::Builder::new().name("discord".into()).spawn(move || run(worker_token, stop_rx)) {
        Ok(_) => *running = Some(Running { stop, token: token.to_string() }),
        Err(_) => set_status("could not start the thread"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting_for(user: u64) -> (BTreeMap<String, Waiting>, mpsc::Receiver<bool>) {
        let (answer, heard) = mpsc::channel();
        let mut map = BTreeMap::new();
        map.insert("a1".to_string(), Waiting { user, answer });
        (map, heard)
    }

    #[test]
    fn only_the_asked_account_answers_an_approval_and_only_once() {
        let (mut map, heard) = waiting_for(42);
        assert_eq!(press(&mut map, "a1", 7, true), Press::NotYours, "someone else's press changes nothing");
        assert!(map.contains_key("a1"), "the request still waits");
        assert_eq!(press(&mut map, "a1", 42, true), Press::Answered(true));
        assert_eq!(heard.recv().ok(), Some(true), "the answer reaches the request");
        assert_eq!(press(&mut map, "a1", 42, true), Press::Gone, "a second press finds nothing");
        assert_eq!(press(&mut map, "unknown", 42, true), Press::Gone);
    }

    #[test]
    fn a_deny_press_answers_no() {
        let (mut map, heard) = waiting_for(42);
        assert_eq!(press(&mut map, "a1", 42, false), Press::Answered(false));
        assert_eq!(heard.recv().ok(), Some(false));
    }

    #[test]
    fn a_model_is_picked_by_id_or_by_a_name_that_contains_the_words() {
        let models = vec![
            ("claude-cli:opus".to_string(), "Claude subscription: Opus".to_string()),
            ("gemini-2.5-flash".to_string(), "Gemini 2.5 Flash".to_string()),
        ];
        assert_eq!(pick_model(&models, "gemini-2.5-flash"), Some("gemini-2.5-flash"));
        assert_eq!(pick_model(&models, "OPUS"), Some("claude-cli:opus"), "a name is matched without case");
        assert_eq!(pick_model(&models, "gemini flash"), Some("gemini-2.5-flash"));
        assert_eq!(pick_model(&models, "of the car"), None, "words that name no model are a request, not a switch");
        assert_eq!(pick_model(&models, "  "), None);
    }

    #[test]
    fn the_switch_and_the_token_decide_what_runs() {
        assert_eq!(step(false, "", None), Step::Off);
        assert_eq!(step(false, "t", None), Step::Off, "a saved token does not start a switched-off bot");
        assert_eq!(step(false, "t", Some("t")), Step::Stop, "switching off stops it");
        assert_eq!(step(true, "", None), Step::NoToken);
        assert_eq!(step(true, "", Some("t")), Step::Stop, "clearing the token stops it");
        assert_eq!(step(true, "t", None), Step::Start);
        assert_eq!(step(true, "t", Some("t")), Step::Keep, "a reload with nothing changed does not restart it");
        assert_eq!(step(true, "new", Some("old")), Step::Start, "a new token starts the bot again with it");
    }

    #[test]
    fn a_bot_told_to_stop_does_not_take_the_link_when_it_is_ready() {
        assert!(takes_link(false), "a bot that is not stopping links itself when it is ready");
        assert!(!takes_link(true), "a bot told to stop leaves the link and the status to the bot that replaces it");
    }

    #[test]
    fn a_send_that_does_not_finish_in_time_or_is_dropped_is_an_error() {
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(())).unwrap();
        assert_eq!(wait_for_send(&rx, Duration::from_secs(1)), Ok(()));
        let (tx, rx) = mpsc::channel::<Result<(), String>>();
        tx.send(Err("refused".to_string())).unwrap();
        assert_eq!(wait_for_send(&rx, Duration::from_secs(1)), Err("refused".to_string()), "the send's own error is kept");
        let (tx, rx) = mpsc::channel::<Result<(), String>>();
        assert!(wait_for_send(&rx, Duration::from_millis(10)).unwrap_err().contains("did not answer"), "no result in time is an error");
        drop(tx);
        assert!(wait_for_send(&rx, Duration::from_millis(10)).unwrap_err().contains("dropped"), "a dropped task is an error");
    }

    #[test]
    fn an_edit_is_due_at_the_first_text_and_then_once_per_interval() {
        let t0 = Instant::now();
        assert!(edit_due(None, t0, EDIT_EVERY), "the first text goes out at once");
        assert!(!edit_due(Some(t0), t0 + Duration::from_millis(1499), EDIT_EVERY), "too soon after the last edit");
        assert!(edit_due(Some(t0), t0 + EDIT_EVERY, EDIT_EVERY), "the interval has passed");
        assert!(!edit_due(Some(t0 + Duration::from_secs(1)), t0, EDIT_EVERY), "a clock that went back does not edit");
    }

    #[test]
    fn a_streamed_answer_edits_its_message_and_sends_the_rest_as_new_ones() {
        assert_eq!(finish_plan("short", true), Finish::Edit { first: "short".into(), more: vec![] });
        let long = format!("{} {}", "a".repeat(DISCORD_LIMIT - 10), "b".repeat(DISCORD_LIMIT));
        let Finish::Edit { first, more } = finish_plan(&long, true) else { panic!("a streamed answer is an edit") };
        assert!(first.chars().count() <= DISCORD_LIMIT && first.starts_with('a'), "the edit holds the first chunk");
        assert_eq!(more.len(), 1, "the rest follows as a new message");
        assert!(more[0].starts_with('b'), "in order");
    }

    #[test]
    fn an_answer_with_no_streamed_text_is_sent_as_before() {
        assert_eq!(finish_plan("hello", false), Finish::Say(vec!["hello".into()]));
        let long = "x".repeat(DISCORD_LIMIT + 5);
        assert_eq!(finish_plan(&long, false), Finish::Say(split(&long, DISCORD_LIMIT)), "the same chunks as `say` always sent");
    }

    #[test]
    fn a_failed_live_update_stops_live_updates_for_the_request() {
        let t0 = Instant::now();
        let mut s = Streamed::default();
        assert!(live_update(&s, "Hi", t0), "the first text shows");
        live_done(&mut s, "Hi".into(), t0, t0, Err("slow".into()));
        assert!(s.failed);
        assert!(!live_update(&s, "Hi there", t0 + Duration::from_secs(60)), "no update after a failure, however late");
        let mut ok = Streamed::default();
        live_done(&mut ok, "Hi".into(), t0, t0, Ok(()));
        assert!(!ok.failed && ok.shown == "Hi");
        assert!(!live_update(&ok, "Hi", t0 + Duration::from_secs(60)), "text already shown is not sent again");
    }

    #[test]
    fn the_next_edit_is_due_after_the_last_one_finished_and_a_slow_one_stops_streaming() {
        let t0 = Instant::now();
        // a quick edit: the next is due EDIT_EVERY after it finished
        let mut fast = Streamed::default();
        live_done(&mut fast, "a".into(), t0, t0 + Duration::from_millis(300), Ok(()));
        assert!(!fast.failed);
        assert!(!live_update(&fast, "ab", t0 + Duration::from_millis(1700)), "1.4 s after it finished: too soon, though 1.7 s after it started");
        assert!(live_update(&fast, "ab", t0 + Duration::from_millis(1800)), "1.5 s after it finished");
        // a slow edit that did not fail: it stops streaming, so queued deltas do not each edit
        let mut slow = Streamed::default();
        live_done(&mut slow, "a".into(), t0, t0 + Duration::from_secs(3), Ok(()));
        assert!(slow.failed && slow.shown == "a", "slower than EDIT_EVERY stops live updates, the text did show");
        assert!(!live_update(&slow, "ab", t0 + Duration::from_secs(30)));
    }

    #[test]
    fn a_detach_first_edits_the_message_to_the_newest_text_unless_streaming_failed() {
        let mut s = Streamed { msg: Some(MessageId::new(5)), shown: "I'll open your cal".into(), latest: "I'll open your calendar".into(), ..Default::default() };
        assert_eq!(pending_edit(&s), Some((MessageId::new(5), "I'll open your calendar".to_string())));
        s.shown = s.latest.clone();
        assert_eq!(pending_edit(&s), None, "already showing the newest text");
        let failed = Streamed { msg: Some(MessageId::new(5)), latest: "x".into(), failed: true, ..Default::default() };
        assert_eq!(pending_edit(&failed), None, "no edit after a failure");
        assert_eq!(pending_edit(&Streamed { latest: "x".into(), ..Default::default() }), None, "no message, nothing to edit");
        detach(&mut s);
        assert!(s.latest.is_empty() && s.msg.is_none());
    }

    #[test]
    fn a_placeholder_whose_send_timed_out_is_not_edited_and_the_answer_goes_out_new() {
        let s = Streamed { msg: Some(MessageId::new(5)), ..Default::default() };
        assert_eq!(final_target(&s), Some(MessageId::new(5)));
        let lost = Streamed { lost: true, ..Default::default() };
        assert_eq!(final_target(&lost), None);
        assert_eq!(finish_plan("answer", final_target(&lost).is_some()), Finish::Say(vec!["answer".into()]));
        let (_keep, quiet) = mpsc::channel::<Result<(), String>>();
        assert!(timed_out(&wait_for_send(&quiet, Duration::from_millis(5)).unwrap_err()), "the wait's timeout is recognised");
        assert!(!timed_out("refused"));
    }

    #[test]
    fn a_failed_final_edit_sends_the_first_chunk_as_a_new_message() {
        let more = vec!["two".to_string()];
        assert_eq!(after_edit("one".into(), Ok(()), more.clone()), vec!["two".to_string()]);
        assert_eq!(after_edit("one".into(), Err("x".into()), more), vec!["one".to_string(), "two".to_string()], "nothing is lost, in order");
    }

    #[test]
    fn a_message_posted_after_the_placeholder_detaches_it() {
        let mut s = Streamed { msg: Some(MessageId::new(5)), last: Some(Instant::now()), shown: "partial".into(), failed: false, ..Default::default() };
        detach(&mut s);
        assert!(s.msg.is_none() && s.shown.is_empty() && s.last.is_none(), "the rest of the answer goes out as a new message");
        assert_eq!(finish_plan("done", s.msg.is_some()), Finish::Say(vec!["done".into()]));
    }

    #[test]
    fn an_empty_answer_is_sent_as_a_note_not_as_empty_content() {
        assert_eq!(finish_plan("", true), Finish::Edit { first: EMPTY_ANSWER.into(), more: vec![] });
        assert_eq!(finish_plan("  ", false), Finish::Say(vec![EMPTY_ANSWER.into()]));
    }

    #[test]
    fn a_chat_with_channel_zero_is_refused_before_the_bot_is_used() {
        assert_eq!(send_to("42:0", "hi"), Err("that is not a Discord chat".into()));
    }

    #[test]
    fn a_bot_that_ends_clears_only_its_own_link() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let (old, new) = (Arc::new(Http::new("old")), Arc::new(Http::new("new")));
        *LINK.lock().unwrap() = Some((new.clone(), rt.handle().clone()));
        unlink(&old);
        assert!(connected(), "the old bot ending leaves the new bot's link");
        unlink(&new);
        assert!(!connected(), "a bot that ends clears its own link");
    }
}

fn run(token: String, mut stop: watch::Receiver<bool>) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => { set_status(&format!("could not start the runtime: {e}")); return; }
    };
    // the HTTP client of the last connection this bot made, which the bot's ready event links (LINK)
    let ours = rt.block_on(async move {
        // a dropped connection is made again after a wait that doubles up to five minutes
        let mut wait = 5u64;
        let mut ours: Option<Arc<Http>> = None;
        loop {
            set_status("connecting");
            let intents = GatewayIntents::DIRECT_MESSAGES | GatewayIntents::MESSAGE_CONTENT;
            let handler = Handler { seen: Mutex::new(Seen::new(512)), stop: stop.clone() };
            match Client::builder(&token, intents).event_handler(handler).await {
                Ok(mut client) => {
                    let http = client.http.clone();
                    ours = Some(http.clone());
                    let shards = client.shard_manager.clone();
                    tokio::select! {
                        r = client.start() => {
                            // the client has stopped: its link goes now, so a scheduled reply is not sent through a dead client
                            unlink(&http);
                            if let Err(e) = r { set_status(&format!("stopped: {e}")); }
                        }
                        _ = stop.changed() => { shards.shutdown_all().await; set_status("off"); break; }
                    }
                }
                Err(e) => set_status(&format!("could not connect: {e}")),
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                _ = stop.changed() => { set_status("off"); break; }
            }
            wait = (wait * 2).min(300);
        }
        ours
    });
    // the runtime is gone now, so a scheduled reply must not use its handle
    if let Some(http) = ours { unlink(&http); }
}
