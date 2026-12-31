//! The Discord call you are in, for the Dynamic Island: who is there, who speaks, and mute, deafen and leave.
//!
//! It talks to the Discord app on this PC over its local RPC pipe (`\\.\pipe\discord-ipc-0`), as an application the user
//! owns: `discordCall.appId`. Discord lets an unapproved application do this only for the accounts on its tester list. The
//! chat bot (`messaging::discord`) is separate and can't see or control your own client.
//!
//! Signing in: Discord asks in its own window, and the code it gives is exchanged for a token with PKCE, so no client
//! secret is needed. The token is kept in the DPAPI secret store. Nothing asks for a sign-in until you press Connect.
//!
//! One thread with its own small runtime waits on the pipe, so it costs nothing between events.

use crate::{bridge::{common, web}, conf::Config, util};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, sync::{atomic::{AtomicU64, Ordering::Relaxed}, Arc, Mutex}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf}, net::windows::named_pipe::{ClientOptions, NamedPipeClient}, sync::mpsc::{self, UnboundedReceiver, UnboundedSender}};

/// The redirect the user adds to the application, as Discord's own guides write a placeholder (its site refused `http://`).
/// Nothing listens there: Discord only compares it with the saved one.
pub const REDIRECT: &str = "https://127.0.0.1";
const SECRET: &str = "discord_call";
const SCOPES: [&str; 3] = ["rpc", "rpc.voice.read", "rpc.voice.write"];
const TOKEN_URL: &str = "https://discord.com/api/v10/oauth2/token";
/// Seconds between looks for a Discord that isn't running or that closed the pipe.
const RETRY_S: u64 = 15;
/// The longest message taken from the pipe. A big server's voice channel is some 100 kB.
const MAX_FRAME: u32 = 8 << 20;
/// Avatars fetched at most: more people than the island shows.
const MAX_AVATARS: usize = 24;
/// The events that follow one voice channel; they are asked for again in each channel.
const CHANNEL_EVENTS: [&str; 5] = ["VOICE_STATE_CREATE", "VOICE_STATE_UPDATE", "VOICE_STATE_DELETE", "SPEAKING_START", "SPEAKING_STOP"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// The avatar's hash on Discord's CDN; "" for an account without a picture.
    pub avatar: String,
    pub mute: bool,
    pub deaf: bool,
    pub speaking: bool,
}

/// The voice channel or call you are in.
#[derive(Clone, Debug, Default)]
pub struct Call {
    id: String,
    pub name: String,
    pub people: Vec<Person>,
    pub mute: bool,
    pub deaf: bool,
    /// Why Discord refused the last button, or "".
    pub note: String,
    /// Picture files by `Person::avatar_key`.
    pub art: HashMap<String, Arc<Vec<u8>>>,
}

impl Person {
    pub fn avatar_key(&self) -> String { format!("{}/{}", self.id, self.avatar) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act { Connect, SignOut, Mute, Deafen, Leave }

static SHOWN: Mutex<Option<Arc<Call>>> = Mutex::new(None);
static STATUS: Mutex<String> = Mutex::new(String::new());
/// The running worker: the application id it was started for, and where its buttons go. Dropping the sender ends it.
static WORKER: Mutex<Option<(String, UnboundedSender<Act>)>> = Mutex::new(None);
/// Counts the workers, so one that is ending can't write over its successor.
static RUN: AtomicU64 = AtomicU64::new(0);
/// Goes up with every change, so an open panel repaints; and when a panel last looked, so a closed one costs nothing.
static REV: AtomicU64 = AtomicU64::new(0);
static LOOKED: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
fn now_ms() -> u64 { crate::hub::now_ms() as u64 }

/// The call to draw, None outside one.
pub fn shown() -> Option<Arc<Call>> { LOOKED.store(now_ms(), Relaxed); lock(&SHOWN).clone() }
pub fn active() -> bool { lock(&SHOWN).is_some() }
pub fn rev() -> u64 { REV.load(Relaxed) }
pub fn status() -> String { let s = lock(&STATUS).clone(); if s.is_empty() { "Off".into() } else { s } }
pub fn signed_in() -> bool { lock(&STATUS).starts_with(CONNECTED) }
const CONNECTED: &str = "Connected";
const PRESS: &str = "Not signed in. Press Connect, then Authorize in Discord";

/// A button in the island or Settings.
pub fn act(a: Act) {
    crate::log::line(&format!("discord call: {a:?} pressed"));
    let sent = lock(&WORKER).as_ref().is_some_and(|w| w.1.send(a).is_ok());
    if !sent { crate::log::line("discord call: nothing is connected to press it on"); }
}

pub fn valid_id(id: &str) -> bool { (17..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) }

/// Starts, restarts or stops the connection to match config.json. Cheap when nothing changed.
pub fn sync(cfg: &Config) {
    let on = cfg.bool("discordCall.enabled");
    let id = cfg.str("discordCall.appId").trim().to_string();
    let mut worker = lock(&WORKER);
    if !on || !valid_id(&id) {
        if worker.take().is_some() { crate::log::line("discord call: stopped"); }
        RUN.fetch_add(1, Relaxed);
        *lock(&SHOWN) = None;
        *lock(&STATUS) = if !on { "" } else if id.is_empty() { "Paste your Application ID above" } else { "That is not an Application ID: it is 17 to 20 digits" }.into();
        return;
    }
    if worker.as_ref().is_some_and(|w| w.0 == id && !w.1.is_closed()) { return; }
    let (tx, rx) = mpsc::unbounded_channel();
    *worker = Some((id.clone(), tx)); // the old worker's channel closes here, which ends it
    let run = RUN.fetch_add(1, Relaxed) + 1;
    crate::log::line("discord call: starting");
    std::thread::spawn(move || work(id, rx, run));
}

/// What the rest of the app sees of one worker.
struct Out { run: u64 }

impl Out {
    fn mine(&self) -> bool { RUN.load(Relaxed) == self.run }
    fn status(&self, s: &str) {
        if !self.mine() { return; }
        let mut now = lock(&STATUS);
        if *now == s { return; }
        *now = s.to_string();
        drop(now);
        crate::log::line(&format!("discord call: {s}"));
        crate::app::post(Box::new(|_| {})); // the Settings row
    }
    fn show(&self, call: Option<&Call>) {
        if !self.mine() { return; }
        *lock(&SHOWN) = call.map(|c| Arc::new(c.clone()));
        REV.fetch_add(1, Relaxed);
        // an open panel asks at least once a second
        if now_ms().saturating_sub(LOOKED.load(Relaxed)) < 1500 { crate::app::post(Box::new(|_| {})); }
    }
}

/// How a connection ended.
#[derive(Debug, PartialEq)]
enum End {
    /// Switched off, or replaced.
    Stop,
    /// Try again in a while.
    Retry(String),
    /// Trying again would give the same answer: wait for Connect.
    Hold(String),
    /// Signed out: start over at once, without a token.
    Again,
}

fn work(id: String, mut acts: UnboundedReceiver<Act>, run: u64) {
    let out = Out { run };
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().max_blocking_threads(4).build() {
        Ok(rt) => rt,
        Err(e) => return out.status(&format!("Could not start: {e}")),
    };
    rt.block_on(async {
        let mut connect = false;
        loop {
            let end = session(&id, &pipes(), Tokens::load(), connect, &mut acts, &out).await;
            out.show(None);
            connect = false;
            let wait = match end {
                End::Stop => return,
                End::Again => continue,
                End::Retry(why) => { out.status(&why); Duration::from_secs(RETRY_S) }
                End::Hold(why) => { out.status(&why); Duration::from_secs(u64::MAX / 4) }
            };
            tokio::select! {
                a = acts.recv() => match a { None => return, Some(a) => { if a == Act::SignOut { Tokens::forget(); } connect = a == Act::Connect; } },
                _ = tokio::time::sleep(wait) => {}
            }
        }
    });
    rt.shutdown_background(); // a picture still downloading doesn't hold the thread
}

fn pipes() -> Vec<String> {
    #[cfg(debug_assertions)] // a stand-in for Discord, to test without a call
    if let Ok(p) = std::env::var("ZORUI_DISCORD_PIPE") { return vec![p]; }
    (0..10).map(|n| format!(r"\\.\pipe\discord-ipc-{n}")).collect()
}

/// What reaches a session: from the pipe, and from the threads that wait on the network.
enum Msg { Frame(u32, Value), Closed(String), Token(Result<Tokens, Refusal>), Picture(String, Option<Vec<u8>>) }

fn frame(op: u32, body: &Value) -> Vec<u8> {
    let body = body.to_string();
    [&op.to_le_bytes()[..], &(body.len() as u32).to_le_bytes(), body.as_bytes()].concat()
}

/// Reads one message: its opcode and JSON.
async fn read_frame(pipe: &mut ReadHalf<NamedPipeClient>) -> std::io::Result<(u32, Value)> {
    let (op, len) = (pipe.read_u32_le().await?, pipe.read_u32_le().await?);
    if len > MAX_FRAME { return Err(std::io::Error::other(format!("a {len} byte message"))); }
    let mut body = vec![0; len as usize];
    pipe.read_exact(&mut body).await?;
    Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

struct Pipe { out: WriteHalf<NamedPipeClient>, sent: u64 }

impl Pipe {
    async fn raw(&mut self, op: u32, body: &Value) -> std::io::Result<()> { self.out.write_all(&frame(op, body)).await }
    async fn send(&mut self, r: Req) -> std::io::Result<()> {
        self.sent += 1;
        let mut body = json!({ "cmd": r.cmd, "nonce": self.sent.to_string(), "args": r.args });
        if !r.evt.is_empty() { body["evt"] = json!(r.evt); }
        self.raw(1, &body).await
    }
}

#[derive(Debug, PartialEq)]
struct Req { cmd: &'static str, evt: &'static str, args: Value }
fn req(cmd: &'static str, args: Value) -> Req { Req { cmd, evt: "", args } }

async fn session(id: &str, pipes: &[String], mut tokens: Option<Tokens>, mut connect: bool, acts: &mut UnboundedReceiver<Act>, out: &Out) -> End {
    let Some(pipe) = pipes.iter().find_map(|p| ClientOptions::new().open(p).ok()) else { return End::Retry("Discord isn't running".into()) };
    let (mut from, to) = tokio::io::split(pipe);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let frames = tx.clone();
    tokio::spawn(async move {
        loop {
            match read_frame(&mut from).await {
                Ok((op, body)) => if frames.send(Msg::Frame(op, body)).is_err() { return; },
                Err(e) => { let _ = frames.send(Msg::Closed(e.to_string())); return; }
            }
        }
    });
    let mut pipe = Pipe { out: to, sent: 0 };
    let mut call = State::default();
    let (mut ready, mut authed, mut refreshed, mut verifier) = (false, false, false, String::new());
    let mut asked = HashSet::new();
    macro_rules! send { ($what:expr) => { if let Err(e) = $what.await { return End::Retry(format!("Lost Discord: {e}")); } } }
    send!(pipe.raw(0, &json!({ "v": 1, "client_id": id })));
    loop {
        tokio::select! {
            a = acts.recv() => match a {
                None => return End::Stop,
                Some(Act::Connect) if authed => {}
                Some(Act::Connect) if !ready => connect = true,
                Some(Act::Connect) => { verifier = random_text(); send!(pipe.send(authorize(id, &verifier))); out.status("Waiting for you to press Authorize in Discord"); }
                Some(Act::SignOut) => { Tokens::forget(); return End::Again; }
                Some(a) => if authed { if let Some(r) = call.press(a) { send!(pipe.send(r)); } },
            },
            m = rx.recv() => match m {
                None => return End::Retry("Lost Discord".into()),
                Some(Msg::Closed(e)) => return End::Retry(format!("Discord closed the connection ({e})")),
                Some(Msg::Frame(2, v)) => {
                    let why = format!("Discord refused: {} ({})", v["message"].as_str().unwrap_or("no reason given"), v["code"]);
                    return if v["code"] == 4000 { End::Hold(why) } else { End::Retry(why) };
                }
                Some(Msg::Frame(3, v)) => send!(pipe.raw(4, &v)),
                Some(Msg::Frame(1, v)) => {
                    let failed = (v["evt"] == "ERROR").then(|| format!("{} ({})", v["data"]["message"].as_str().unwrap_or("no reason given"), v["data"]["code"]));
                    match v["cmd"].as_str().unwrap_or("") {
                        "DISPATCH" if v["evt"] == "READY" => {
                            ready = true;
                            match &tokens {
                                _ if connect => { connect = false; verifier = random_text(); send!(pipe.send(authorize(id, &verifier))); out.status("Waiting for you to press Authorize in Discord"); }
                                Some(t) => send!(pipe.send(req("AUTHENTICATE", json!({ "access_token": t.access })))),
                                None => out.status(PRESS),
                            }
                        }
                        "AUTHORIZE" => match failed {
                            Some(why) => out.status(&format!("Discord didn't allow it: {why}")),
                            None => {
                                out.status("Signing in");
                                let form = [("grant_type", "authorization_code".to_string()), ("client_id", id.to_string()), ("code", v["data"]["code"].as_str().unwrap_or("").to_string()),
                                    ("redirect_uri", REDIRECT.to_string()), ("code_verifier", std::mem::take(&mut verifier))];
                                let tx = tx.clone();
                                tokio::task::spawn_blocking(move || { let _ = tx.send(Msg::Token(exchange(&form))); });
                            }
                        },
                        "AUTHENTICATE" => match (failed, &tokens) {
                            (None, _) => {
                                authed = true;
                                out.status(&format!("{CONNECTED} as {}", v["data"]["user"]["username"].as_str().unwrap_or("you")));
                                for r in first_requests() { send!(pipe.send(r)); }
                            }
                            // tokens last a week: the refresh token gets the next one
                            (Some(why), Some(t)) if !refreshed && !t.refresh.is_empty() => {
                                refreshed = true;
                                crate::log::line(&format!("discord call: the saved sign-in was refused ({why}), renewing it"));
                                let form = [("grant_type", "refresh_token".to_string()), ("client_id", id.to_string()), ("refresh_token", t.refresh.clone())];
                                let tx = tx.clone();
                                tokio::task::spawn_blocking(move || { let _ = tx.send(Msg::Token(exchange(&form))); });
                            }
                            (Some(why), _) => out.status(&format!("The sign-in was refused: {why}. Press Connect")),
                        },
                        cmd => {
                            if let Some(why) = &failed { crate::log::line(&format!("discord call: {cmd} was refused: {why}")); }
                            let was = call.joined();
                            let more = call.apply(&v, failed.as_deref());
                            for r in more { send!(pipe.send(r)); }
                            if was != call.joined() || call.joined() && cmd == "GET_SELECTED_VOICE_CHANNEL" {
                                crate::log::line(&if call.joined() { format!("discord call: in a call, {} people", call.call.people.len()) } else { "discord call: the call ended".into() });
                            }
                            for p in call.call.people.iter().filter(|p| safe_avatar(p)).take(MAX_AVATARS) {
                                let key = p.avatar_key();
                                if !asked.insert(key.clone()) { continue; }
                                let tx = tx.clone();
                                tokio::task::spawn_blocking(move || {
                                    let got = common::get_bytes(&format!("https://cdn.discordapp.com/avatars/{key}.png?size=128"), &[], 15);
                                    let _ = tx.send(Msg::Picture(key, got));
                                });
                            }
                            out.show(call.joined().then_some(&call.call));
                        }
                    }
                }
                Some(Msg::Frame(..)) => {}
                Some(Msg::Token(Ok(t))) => {
                    t.save();
                    send!(pipe.send(req("AUTHENTICATE", json!({ "access_token": t.access }))));
                    tokens = Some(t);
                }
                Some(Msg::Token(Err(e))) => {
                    // only Discord's own no ends the sign-in: without a network the saved one may still be good
                    if e.by_discord && refreshed { Tokens::forget(); }
                    out.status(&format!("Could not sign in: {}. Press Connect", e.why));
                }
                Some(Msg::Picture(key, Some(b))) => { call.call.art.insert(key, Arc::new(b)); out.show(call.joined().then_some(&call.call)); }
                Some(Msg::Picture(_, None)) => crate::log::line("discord call: an avatar didn't download, showing the initial"),
            },
        }
    }
}

fn authorize(id: &str, verifier: &str) -> Req {
    req("AUTHORIZE", json!({ "client_id": id, "scopes": SCOPES, "code_challenge": challenge(verifier), "code_challenge_method": "S256" }))
}

fn first_requests() -> [Req; 4] {
    [Req { cmd: "SUBSCRIBE", evt: "VOICE_CHANNEL_SELECT", args: json!({}) }, Req { cmd: "SUBSCRIBE", evt: "VOICE_SETTINGS_UPDATE", args: json!({}) },
        req("GET_VOICE_SETTINGS", json!({})), req("GET_SELECTED_VOICE_CHANNEL", json!({}))]
}

/// The id and hash go into a web address, so only their real form gets there.
fn safe_avatar(p: &Person) -> bool {
    !p.avatar.is_empty() && p.id.bytes().all(|b| b.is_ascii_digit()) && p.avatar.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The call as Discord's messages describe it. `apply` and `press` only compute, so tests can drive them.
#[derive(Default)]
struct State { call: Call }

impl State {
    fn joined(&self) -> bool { !self.call.id.is_empty() }

    fn follow(&self, cmd: &'static str) -> Vec<Req> {
        CHANNEL_EVENTS.iter().map(|evt| Req { cmd, evt, args: json!({ "channel_id": self.call.id }) }).collect()
    }

    /// Takes one message in; the answer is what to send next.
    fn apply(&mut self, v: &Value, failed: Option<&str>) -> Vec<Req> {
        let d = &v["data"];
        let cmd = v["cmd"].as_str().unwrap_or("");
        if let Some(why) = failed {
            if matches!(cmd, "SET_VOICE_SETTINGS" | "SELECT_VOICE_CHANNEL") { self.call.note = format!("Discord refused: {why}"); }
            return vec![];
        }
        match (cmd, v["evt"].as_str().unwrap_or("")) {
            ("GET_SELECTED_VOICE_CHANNEL", _) => return self.enter(d),
            ("SELECT_VOICE_CHANNEL", _) if d.is_null() => return self.enter(d),
            ("GET_VOICE_SETTINGS" | "SET_VOICE_SETTINGS", _) | (_, "VOICE_SETTINGS_UPDATE") => {
                self.call.mute = d["mute"] == true;
                self.call.deaf = d["deaf"] == true;
                self.call.note.clear();
            }
            ("DISPATCH", "VOICE_CHANNEL_SELECT") => return match d["channel_id"].as_str() {
                None => self.enter(&Value::Null),
                Some(id) if id == self.call.id => vec![],
                Some(_) => vec![req("GET_SELECTED_VOICE_CHANNEL", json!({}))],
            },
            ("DISPATCH", "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE") => if let Some(mut p) = person(d) {
                match self.call.people.iter_mut().find(|x| x.id == p.id) {
                    Some(old) => { p.speaking = old.speaking; *old = p; }
                    None => self.call.people.push(p),
                }
            },
            ("DISPATCH", "VOICE_STATE_DELETE") => self.call.people.retain(|p| d["user"]["id"] != p.id.as_str()),
            ("DISPATCH", e @ ("SPEAKING_START" | "SPEAKING_STOP")) => {
                if let Some(p) = self.call.people.iter_mut().find(|p| d["user_id"] == p.id.as_str()) { p.speaking = e == "SPEAKING_START"; }
            }
            _ => {}
        }
        vec![]
    }

    /// Moves to the channel in `d`, or out of the call when it is null.
    fn enter(&mut self, d: &Value) -> Vec<Req> {
        let id = d["id"].as_str().unwrap_or("").to_string();
        let moved = id != self.call.id;
        let mut out = if moved && self.joined() { self.follow("UNSUBSCRIBE") } else { vec![] };
        self.call.id = id;
        self.call.note.clear();
        self.call.name = d["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Discord call").to_string();
        let heard: Vec<String> = self.call.people.iter().filter(|p| !moved && p.speaking).map(|p| p.id.clone()).collect();
        self.call.people = d["voice_states"].as_array().into_iter().flatten().filter_map(person).collect();
        for p in &mut self.call.people { p.speaking = heard.contains(&p.id); }
        if moved && self.joined() {
            out.extend(self.follow("SUBSCRIBE"));
            // right after a join the list lacks you, and whoever came in before the subscription sent no event
            out.push(req("GET_SELECTED_VOICE_CHANNEL", json!({})));
        }
        out
    }

    /// What a button asks Discord for. Unmuting while deafened also undeafens, as Discord's own button does.
    fn press(&self, a: Act) -> Option<Req> {
        let off = self.call.mute || self.call.deaf;
        match a {
            Act::Mute if off => Some(req("SET_VOICE_SETTINGS", json!({ "mute": false, "deaf": false }))),
            Act::Mute => Some(req("SET_VOICE_SETTINGS", json!({ "mute": true }))),
            Act::Deafen => Some(req("SET_VOICE_SETTINGS", json!({ "deaf": !self.call.deaf }))),
            Act::Leave => Some(req("SELECT_VOICE_CHANNEL", json!({ "channel_id": null }))),
            Act::Connect | Act::SignOut => None,
        }
    }
}

fn person(d: &Value) -> Option<Person> {
    let (u, vs) = (&d["user"], &d["voice_state"]);
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let name = [&d["nick"], &u["global_name"], &u["username"]].into_iter().map(text).find(|n| !n.is_empty()).unwrap_or_default();
    Some(Person { id: u["id"].as_str()?.to_string(), name, avatar: text(&u["avatar"]), speaking: false,
        mute: vs["mute"] == true || vs["self_mute"] == true || vs["suppress"] == true, deaf: vs["deaf"] == true || vs["self_deaf"] == true })
}

#[derive(Clone)]
struct Tokens { access: String, refresh: String }

impl Tokens {
    fn parse(v: &Value) -> Option<Tokens> {
        let access = v["access_token"].as_str().filter(|t| !t.is_empty())?.to_string();
        Some(Tokens { access, refresh: v["refresh_token"].as_str().unwrap_or("").to_string() })
    }
    fn load() -> Option<Tokens> { Tokens::parse(&serde_json::from_str(&web::secret_get(SECRET)).ok()?) }
    fn save(&self) {
        let r = web::secret_set(SECRET, &json!({ "access_token": self.access, "refresh_token": self.refresh }).to_string());
        if r["ok"] != true { crate::log::line("discord call: the sign-in could not be saved, so the next start asks again"); }
    }
    fn forget() { web::secret_set(SECRET, ""); crate::log::line("discord call: the saved sign-in was removed"); }
}

struct Refusal { why: String, by_discord: bool }

/// Asks Discord for a token. The form goes in through stdin, so no code or token shows in the process list.
fn exchange(form: &[(&str, String)]) -> Result<Tokens, Refusal> {
    use std::{io::Write, process::Stdio};
    let net = |why: String| Refusal { why, by_discord: false };
    let body = form.iter().map(|(k, v)| format!("{k}={}", util::url_encode(v))).collect::<Vec<_>>().join("&");
    let mut child = common::hidden("curl.exe").args(["-sS", "--max-time", "20", "-A", "zor-ui", "-H", "Content-Type: application/x-www-form-urlencoded", "--data-binary", "@-", TOKEN_URL])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| net(format!("curl: {e}")))?;
    if let Some(mut i) = child.stdin.take() { i.write_all(body.as_bytes()).map_err(|e| net(format!("curl: {e}")))?; }
    let o = child.wait_with_output().map_err(|e| net(format!("curl: {e}")))?;
    if !o.status.success() { return Err(net(String::from_utf8_lossy(&o.stderr).trim().chars().take(160).collect())); }
    let v: Value = serde_json::from_slice(&o.stdout).map_err(|_| net("Discord's answer was not readable".into()))?;
    Tokens::parse(&v).ok_or_else(|| refusal(&v))
}

fn refusal(v: &Value) -> Refusal {
    let code = v["error"].as_str().unwrap_or("");
    let said = v["error_description"].as_str().or(v["message"].as_str()).unwrap_or(code);
    let hint = match code {
        "invalid_client" => ". Check the Application ID, and turn on Public Client on its OAuth2 page".to_string(),
        "invalid_grant" | "invalid_request" => format!(". Check that {REDIRECT} is under Redirects on the application's OAuth2 page"),
        _ => String::new(),
    };
    Refusal { why: format!("{}{hint}", if said.is_empty() { "Discord gave no reason" } else { said }), by_discord: !code.is_empty() }
}

/// 43 random characters for PKCE, from Windows' generator.
fn random_text() -> String {
    use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut b = [0u8; 32];
    // SAFETY: the buffer outlives the call, which fills it whole.
    let r = unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(r.is_ok(), "Windows has no random numbers");
    base64url(&b)
}

/// PKCE's S256: the base64url SHA-256 of the verifier.
fn challenge(verifier: &str) -> String {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut h = [0u8; 32];
    // SAFETY: both buffers outlive the call, and SHA-256 writes exactly 32 bytes.
    let r = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, verifier.as_bytes(), &mut h) };
    assert!(r.is_ok(), "Windows could not hash");
    base64url(&h)
}

fn base64url(b: &[u8]) -> String { crate::bridge::base64(b).trim_end_matches('=').replace('+', "-").replace('/', "_") }

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(id: &str, nick: &str, mute: bool) -> Value {
        json!({ "nick": nick, "mute": false, "volume": 100, "voice_state": { "mute": false, "deaf": false, "self_mute": mute, "self_deaf": false, "suppress": false },
            "user": { "id": id, "username": "user", "avatar": "a1b2", "bot": false } })
    }
    fn channel(id: &str) -> Value { json!({ "cmd": "GET_SELECTED_VOICE_CHANNEL", "data": { "id": id, "name": "General", "voice_states": [voice("1", "Ana", false), voice("2", "", true)] } }) }
    fn event(evt: &str, data: Value) -> Value { json!({ "cmd": "DISPATCH", "evt": evt, "data": data }) }

    #[test]
    fn pkce_matches_the_example_in_its_standard() {
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"); // RFC 7636, appendix B
        let (a, b) = (random_text(), random_text());
        assert!(a != b && a.len() == 43 && a.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)));
    }

    #[test]
    fn a_call_is_followed_from_join_to_leave() {
        let mut s = State::default();
        let sent = s.apply(&channel("9"), None);
        assert_eq!(sent.len(), 6);
        assert!(sent[..5].iter().all(|r| r.cmd == "SUBSCRIBE" && r.args["channel_id"] == "9"));
        assert_eq!(sent[5].cmd, "GET_SELECTED_VOICE_CHANNEL", "the list is read again once the events follow it");
        assert!(s.joined() && s.call.name == "General");
        assert_eq!(s.call.people.iter().map(|p| (p.name.as_str(), p.mute)).collect::<Vec<_>>(), [("Ana", false), ("user", true)]);
        s.apply(&event("SPEAKING_START", json!({ "user_id": "1" })), None);
        s.apply(&event("VOICE_STATE_UPDATE", voice("1", "Ana B", true)), None);
        assert!(s.call.people[0].speaking && s.call.people[0].mute && s.call.people[0].name == "Ana B", "an update keeps the ring");
        assert!(s.apply(&channel("9"), None).is_empty(), "the second list asks for nothing more");
        assert!(s.call.people[0].speaking, "and keeps the ring");
        s.apply(&event("SPEAKING_STOP", json!({ "user_id": "1" })), None);
        assert!(!s.call.people[0].speaking);
        s.apply(&event("VOICE_STATE_CREATE", voice("3", "Cy", false)), None);
        s.apply(&event("VOICE_STATE_DELETE", voice("2", "", true)), None);
        assert_eq!(s.call.people.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["1", "3"]);
        assert!(s.apply(&event("VOICE_CHANNEL_SELECT", json!({ "channel_id": "9" })), None).is_empty(), "already there");
        assert_eq!(s.apply(&event("VOICE_CHANNEL_SELECT", json!({ "channel_id": "10" })), None)[0].cmd, "GET_SELECTED_VOICE_CHANNEL");
        let moved = s.apply(&channel("10"), None);
        assert_eq!((moved.len(), moved[0].cmd, &moved[0].args["channel_id"], moved[9].cmd), (11, "UNSUBSCRIBE", &json!("9"), "SUBSCRIBE"));
        assert_eq!(s.apply(&event("VOICE_CHANNEL_SELECT", json!({ "channel_id": null })), None).len(), 5);
        assert!(!s.joined() && s.call.people.is_empty());
    }

    #[test]
    fn the_buttons_ask_for_what_discords_own_do() {
        let mut s = State::default();
        assert_eq!(s.press(Act::Mute).unwrap().args, json!({ "mute": true }));
        assert_eq!(s.press(Act::Deafen).unwrap().args, json!({ "deaf": true }));
        s.apply(&event("VOICE_SETTINGS_UPDATE", json!({ "mute": false, "deaf": true })), None);
        assert_eq!(s.press(Act::Mute).unwrap().args, json!({ "mute": false, "deaf": false }));
        assert_eq!(s.press(Act::Deafen).unwrap().args, json!({ "deaf": false }));
        assert_eq!(s.press(Act::Leave).unwrap(), req("SELECT_VOICE_CHANNEL", json!({ "channel_id": null })));
        s.apply(&json!({ "cmd": "SET_VOICE_SETTINGS" }), Some("locked (5000)"));
        assert_eq!(s.call.note, "Discord refused: locked (5000)");
    }

    #[test]
    fn only_a_real_id_and_avatar_are_used() {
        assert!(valid_id("123456789012345678") && !valid_id("12345") && !valid_id("12345678901234567x") && !valid_id(""));
        let p = |id: &str, avatar: &str| Person { id: id.into(), avatar: avatar.into(), ..Default::default() };
        assert!(safe_avatar(&p("1", "a_0f")) && !safe_avatar(&p("1", "")) && !safe_avatar(&p("1", "../x")) && !safe_avatar(&p("1/2", "a")));
    }

    #[test]
    fn a_refused_sign_in_says_what_to_fix() {
        let r = refusal(&json!({ "error": "invalid_client" }));
        assert!(r.by_discord && r.why.contains("Public Client"));
        assert!(refusal(&json!({ "error": "invalid_grant", "error_description": "Invalid \"code\"" })).why.contains("https://127.0.0.1 is under Redirects"));
        assert!(!refusal(&json!({ "message": "rate limited" })).by_discord, "a busy server keeps the saved sign-in");
    }

    /// A stand-in Discord on a real named pipe: handshake, sign-in with a saved token, a call, and a button.
    #[test]
    fn a_session_signs_in_shows_the_call_and_sends_a_button() {
        use tokio::{io::AsyncReadExt, net::windows::named_pipe::ServerOptions};
        let name = format!(r"\\.\pipe\zorui-test-{}", std::process::id());
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let mut server = ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
            let (tx, mut acts) = mpsc::unbounded_channel();
            let out = Out { run: u64::MAX }; // never the current worker: a test writes nothing the app shows
            let tokens = Tokens { access: "good".into(), refresh: String::new() };
            let pipes = [name.clone()];
            let client = session("123456789012345678", &pipes, Some(tokens), false, &mut acts, &out);
            let discord = async {
                server.connect().await.unwrap();
                let mut seen = vec![];
                loop {
                    let (op, len) = (server.read_u32_le().await.unwrap(), server.read_u32_le().await.unwrap());
                    let mut b = vec![0; len as usize];
                    server.read_exact(&mut b).await.unwrap();
                    let v: Value = serde_json::from_slice(&b).unwrap();
                    let cmd = v["cmd"].as_str().unwrap_or("").to_string();
                    let reply = match (op, cmd.as_str()) {
                        (0, _) => { assert_eq!((&v["v"], &v["client_id"]), (&json!(1), &json!("123456789012345678"))); event("READY", json!({ "v": 1 })) }
                        (_, "AUTHENTICATE") => { assert_eq!(v["args"]["access_token"], "good"); json!({ "cmd": cmd, "data": { "user": { "username": "me" } } }) }
                        (_, "GET_SELECTED_VOICE_CHANNEL") => json!({ "cmd": cmd, "data": { "id": "9", "name": "General", "voice_states": [] } }),
                        (_, "SET_VOICE_SETTINGS") => { assert_eq!(v["args"], json!({ "mute": true })); drop(tx); return seen; }
                        _ => json!({ "cmd": cmd, "data": {} }),
                    };
                    seen.push(format!("{cmd} {}", v["evt"].as_str().unwrap_or("")));
                    server.write_all(&frame(1, &reply)).await.unwrap();
                    if v["evt"] == "SPEAKING_STOP" { tx.send(Act::Mute).unwrap(); }
                }
            };
            let (end, seen) = tokio::time::timeout(Duration::from_secs(10), async { tokio::join!(client, discord) }).await.expect("the session finished");
            assert_eq!(end, End::Stop);
            assert_eq!(seen.iter().filter(|s| s.starts_with("SUBSCRIBE")).count(), 7, "{seen:?}");
        });
    }
}
