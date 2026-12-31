//! The Dynamic Island panel (island-panel.js / .html): now playing with wave seek and lyrics, a recording,
//! the timer or stopwatch, the idle clock + weather, AI agents and the latest notifications.
//! Sizes itself from its sections within the available monitor area; the app keeps it centred under the island.

use crate::{
    app::{self, Action, Ctx},
    conf::Config, countdown, discord_call,
    gfx::{alpha, ico, txt, Align, Canvas, Color, Gfx, Pixmap, R},
    hub, macos, lyrics::{self, Lyr, Lyrics, Track}, media, mixer_app::AppMix, sidebar_right::todo::{self, Todo}, ui, util, weather,
    win::{Btn, Input, Phase, View},
};
use serde_json::{json, Value};
use std::{cell::Cell, collections::HashMap};
use windows::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::{FileTimeToSystemTime, SystemTimeToFileTime}};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex};

const W: f32 = 640.0; // the panel; the window adds 12 px each side for the shadow
const PAD: f32 = crate::tokens::ISLAND_PAD; // 1 px border + 14 px padding
const SEP: f32 = crate::tokens::ISLAND_SEP; // gap 12 + border 1 + padding 12 between sections
const LYR_H: f32 = 70.0;
const ROW: f32 = 13.0 * ui::LH + crate::tokens::SP_XS; // one lyric line
const PREV: u32 = 1;
const PLAY: u32 = 2;
const NEXT: u32 = 3;
const SEEK: u32 = 4;
/// Starts the screen recorder, or stops it while it runs.
const REC: u32 = 5;
/// Applies the next saved preset.
const LOOK: u32 = 47;
/// The buttons under the Discord call: mute, deafen and leave.
const CALL_MUTE: u32 = 485;
const CALL_DEAF: u32 = 486;
const CALL_LEAVE: u32 = 487;
/// One person in the call: the picture with room for its speaking ring, then the name.
const FACE: f32 = 40.0;
const FACE_RING: f32 = 4.0;
const FACE_NAME: f32 = 16.0;
const FACE_ROW: f32 = FACE + 2.0 * FACE_RING + FACE_NAME;
/// The narrowest cell a person gets, and the rows shown before the last cell counts the rest.
const FACE_CELL: f32 = 58.0;
const FACE_ROWS: usize = 2;
const TIMER_A: u32 = 6;
const TIMER_B: u32 = 7;
const STOPWATCH_A: u32 = 45;
const STOPWATCH_B: u32 = 46;
const CLEAR: u32 = 8;
const LYRICS: u32 = 9;
/// The volume slider under the transport controls: the playing app's volume (master when it isn't in the mixer).
const VOL: u32 = 19;
/// The volume slider's height (ui::slider is a pill: its radius is half this). Its gap is `tokens::ISLAND_VOL_GAP`.
const VOL_H: f32 = 34.0;
/// The speaker at each end of the macOS volume slider.
const VOL_ICON: f32 = 20.0;
/// Most lines the buddy's question shows before it scrolls.
const ASK_MAX_LINES: f32 = 8.0;
const ALLOW: u32 = 10;
const DENY: u32 = 11;
const AGENT_CLEAR: u32 = 12;
/// Allow and Deny for a Claude Code permission prompt (permit.rs); the same block as the buddy's question.
const PERMIT_ALLOW: u32 = 17;
const PERMIT_DENY: u32 = 18;
/// A plan or question's option rows (PERMIT_OPT + question * PERMIT_MAX + option, 20..36) and its Send chip.
const PERMIT_OPT: u32 = 20;
const PERMIT_SEND: u32 = 40;
/// The open notification's buttons and its body (the list rows are NOTIF + index).
const NOTIF_BACK: u32 = 130;
const NOTIF_OPEN: u32 = 131;
const NOTIF_DISMISS: u32 = 132;
const NOTIF_BODY: u32 = 133;
/// "+N more" under a cut-short list: opens the right sidebar, which lists them all.
const NOTIF_MORE: u32 = 134;
const ASK_Q: u32 = 13;
const ASK_BOX: u32 = 14;
const ASK_SEND: u32 = 15;
const ASK_MIC: u32 = 16;
const ASK_BOX_H: f32 = 36.0;
const NOTIF: u32 = 100;
/// Clipboard rows are CLIP + position. Matched before the notification catch-all (`i >= NOTIF`).
const CLIP: u32 = 150;
const CLIP_MAX: usize = 30;
/// Seconds the clipboard history may take before the section shows an error instead of "Loading…".
const CLIP_WAIT_S: u64 = 8;
/// Thumbnail box, and the space inside a history row (card rule: at least 12 px).
const CLIP_THUMB: f32 = 36.0;
/// Most characters a history row shows: two lines at panel width.
const CLIP_CHARS: usize = 80;

/// Tab hits are TAB + index. Check them before the notification rows.
const TAB: u32 = 200;
const TABS_H: f32 = 6.0 + TAB_ICON + TAB_LABEL_H + 6.0;
/// A tab is its icon with a small label under it, so all seven fit on one row.
const TAB_ICON: f32 = 20.0;
const TAB_LABEL_H: f32 = 16.0;
/// Room a label keeps in its cell: the highlight's 2 px inset, then SP_XS to the text, on both sides.
const TAB_LABEL_ROOM: f32 = 2.0 * (2.0 + crate::tokens::SP_XS);
const TAB_TIMERS: usize = 4;
const TAB_TODO: usize = 5;
const TAB_FILES: usize = 6;
/// Most height the To-do tab gives its tasks before they scroll.
const TODO_MAX_H: f32 = 320.0;
const TABS: [(&str, &str, &str); 7] = [
    ("Now", "music_note", "Nothing playing"),
    ("Agents", "smart_toy", "No agents running"),
    ("Inbox", "notifications", "No notifications"),
    ("Clips", "content_paste", "Clipboard history is off in Settings"),
    ("Timers", "timer", "Timers are off in Settings"),
    ("To-do", "checklist", "The to-do list is off in Settings"),
    ("Files", "folder", "Drop files on the island to send them to your phone"),
];
/// AI agents spacing: from the usage bars to the first session, between session cards, between agents, and inside a card.
const SESS_LEAD: f32 = crate::tokens::ISLAND_SESS_LEAD;
const SESS_GAP: f32 = crate::tokens::ITEM_GAP;
const AGENT_GAP: f32 = crate::tokens::SECTION_GAP;
const CARD_PAD: f32 = crate::tokens::CARD_INSET;
const USAGE_GAP: f32 = crate::tokens::USAGE_GAP;
const BLOCK_GAP: f32 = crate::tokens::BLOCK_GAP;
/// Padding above and below the filter chips, inside the chips row.
const CHIPS_PAD: f32 = crate::tokens::CHIP_EDGE_PAD;
/// The filter chips row under the AI agents title: the chips with CHIPS_PAD above and below, then their gap.
const CHIPS_ROW: f32 = 24.0 + 2.0 * CHIPS_PAD;
/// The AI agents title, then the gap down to the chip row; and the gap from the chip row down to the first agent.
const AGENTS_HEAD: f32 = 16.0 + crate::tokens::SP_M;
const CHIPS_TO_AGENTS: f32 = crate::tokens::SP_L;
/// Filter chips: Needs you, Working, Idle. Above NOTIF + index, so input() checks them first.
const FILTER: u32 = 210;
/// An agent's header: a tap opens or folds its sessions. AGENT_TOGGLE + index, checked before NOTIF.
const AGENT_TOGGLE: u32 = 240;
/// A session card: a tap brings its window forward, or resumes it when it has ended. SESSION + index into `cards`.
const SESSION: u32 = 280;

/// Agents carries the sessions the filter shows and (needs you, working, idle) counted over all of them.
/// Ask: the buddy's question. Permit: what Claude Code wants to do, and the plan or questions it asks (Null for a plain
/// permission); the answer finds its session itself.
/// Notifs carries the rows shown and how many more the notifCount setting hides.
/// Quick is the Record and New look buttons, above the tabs. Tabs(the count on each tab) is the tab row; Empty is the note for a tab with nothing in it.
enum Sec { Ask(String), Permit(String, String, Value), Tabs([usize; TABS.len()]), Empty(&'static str), Call(Arc<discord_call::Call>), Media, Timer(bool), Countdown, Todo, Idle, Quick, Agents(Vec<Value>, (usize, usize, usize)), Notifs(Vec<Value>, usize), NotifDetail(Value), Clips(Vec<Value>, String), Send(crate::localsend_panel::Panel) }

const PANEL_SCROLL: u32 = 400;
const CHOICE_SCROLL: u32 = 401;
use crate::localsend_panel::{SEND_REFRESH, SEND_PHONE, SEND_PHONE_MAX};

pub struct Island {
    width: Cell<f32>,
    max_width: f32,
    max_h: f32,
    panel_scroll: ui::Scroll,
    panel_full: f32,
    panel_view: f32,
    choice_scroll: ui::Scroll,
    choice_full: f32,
    choice_view: f32,
    notifs: Arc<Mutex<Vec<Value>>>,
    asked: bool,
    art: Option<((std::sync::Arc<Vec<u8>>, u32), Pixmap)>,
    /// Lyrics slide: current offset, and the track it belongs to (a new track jumps instead of sliding).
    ly: f32,
    ly_key: String,
    scroll: ui::Scroll,
    plain_h: f32,
    seek: R,
    scrub: ui::Scrub,
    /// The volume slider's rect from the last paint, its drag value, and the mixer it changes.
    vol_r: R,
    vol: ui::Scrub,
    mix: AppMix,
    countdown: countdown::Controls,
    /// The to-do list, the same one as the right sidebar's.
    todo: Todo,
    /// frame_ms: 50 while the wave moves, 500 while a caret blinks.
    frames: Cell<u32>,
    /// The reply box under the buddy's question, whether it has the keyboard, and the question's scroll and full height.
    reply: ui::TextBox,
    reply_focus: bool,
    ask_scroll: ui::Scroll,
    ask_full: f32,
    /// The notification opened in the panel (its id), and its body's scroll and full height.
    notif_open: Option<Value>,
    body_scroll: ui::Scroll,
    body_full: f32,
    /// The clipboard history (None until loaded), the clip_seq it was loaded at, and decoded thumbnails by path.
    clips: Arc<Mutex<Option<Value>>>,
    clip_seen: Option<u32>,
    thumbs: Vec<(String, Option<Pixmap>)>,
    /// The call's decoded avatars, by `Person::avatar_key`.
    faces: HashMap<String, Option<Pixmap>>,
    /// The open tab in TABS. Asks and permission prompts appear above every tab.
    tab: usize,
    /// The filter chip on: "waiting", "working" or "idle"; None shows every session.
    filter: Option<&'static str>,
    /// Agents whose sessions are folded away, by label.
    collapsed: Vec<String>,
    /// (agent id, session id) of each session card the last paint drew, in hit order.
    cards: Vec<(String, String)>,
    /// The options picked per question of the waiting question, and the session they were picked for (a new one clears them).
    picks: Vec<Vec<usize>>,
    picks_for: String,
    /// The macOS look (the coastal menu bar is on): glass, the system font and the system colors.
    mac: bool,
    /// What was behind the panel when it opened, down to the screen's edge, and the glass made from the part it covers.
    back: Option<Pixmap>,
    glass: macos::Glass,
    glass_px: (i32, i32),
}

impl Island {
    /// `area` bounds the self-sizing panel to the monitor space available.
    pub fn new(area: (f32, f32)) -> Island {
        let max_width = if area.0 > 0.0 { (area.0 - 24.0).min(W).max(1.0) } else { W };
        Island { width: Cell::new(max_width), max_width,
            max_h: if area.1 > 0.0 { area.1 } else { 720.0 },
            panel_scroll: Default::default(), panel_full: 0.0, panel_view: 0.0,
            choice_scroll: Default::default(), choice_full: 0.0, choice_view: 0.0,
            notifs: Default::default(), asked: false, art: None, ly: 0.0, ly_key: String::new(), scroll: Default::default(), plain_h: 0.0,
            seek: R::new(0.0, 0.0, 1.0, 22.0), scrub: Default::default(), vol_r: R::default(), vol: Default::default(), mix: AppMix::default(), frames: Cell::new(0),
            countdown: Default::default(), todo: Todo::new(), reply: ui::TextBox::new(false), reply_focus: false, ask_scroll: Default::default(), ask_full: 0.0,
            notif_open: None, body_scroll: Default::default(), body_full: 0.0, clips: Default::default(), clip_seen: None, thumbs: vec![], faces: HashMap::new(), tab: if crate::localsend::active() { TAB_FILES } else if std::env::var_os("ZORUI_SAMPLE").is_some() || discord_call::active() { 0 } else { 1 }, filter: None, collapsed: Vec::new(), cards: Vec::new(), picks: vec![], picks_for: String::new(), mac: false, back: None, glass: Default::default(), glass_px: (0, 0) } // --render (ZORUI_SAMPLE) and a Discord call open on Now, a phone to pick or a transfer on Files
    }

    pub fn with_timer(mut self, active: bool) -> Self {
        if active && self.tab != TAB_FILES {
            self.tab = TAB_TIMERS;
            crate::log::line("island opened on Timers for an active countdown");
        }
        self
    }

    pub fn with_mac(mut self, on: bool) -> Self {
        self.mac = on;
        if on { self.max_width = (self.max_width + 2.0 * crate::tokens::ISLAND_SHADOW_ROOM - 2.0 * macos::SHADOW).max(1.0); }
        crate::log::line(&format!("island: panel in the {} look", if on { "macOS" } else { "desktop" }));
        self
    }

    /// Room around the panel for its shadow: at the sides and below, and above.
    fn room(&self) -> (f32, f32) { if self.mac { (macos::SHADOW, macos::EDGE_GAP) } else { (crate::tokens::ISLAND_SHADOW_ROOM, crate::tokens::ISLAND_SHADOW_ROOM) } }

    /// Whether a section belongs to the open tab (asks and permission prompts are handled before this).
    fn in_tab(&self, sec: &Sec) -> bool {
        matches!((self.tab, sec), (0, Sec::Call(_) | Sec::Media | Sec::Idle) | (1, Sec::Agents(..)) | (2, Sec::Notifs(..) | Sec::NotifDetail(_)) | (3, Sec::Clips(..)) | (TAB_TIMERS, Sec::Timer(_) | Sec::Countdown) | (TAB_TODO, Sec::Todo) | (TAB_FILES, Sec::Send(_)))
    }
}

/// Top of the lyrics, measured from the controls' top: 70 px, or further down by the volume row when it is shown.
fn lyrics_top(volume: bool) -> f32 { 70.0 + if volume { crate::tokens::ISLAND_VOL_GAP + VOL_H } else { 0.0 } }

/// Width the question wraps to. The text is drawn 8 px narrower than the row, so the height is measured at the same width.
fn question_width(width: f32) -> f32 { width - 2.0 * PAD - crate::tokens::BAR_ROOM }

/// Height the question gets: all of it, from one line up to `ASK_MAX_LINES` (it scrolls past that).
fn ask_h(full: f32) -> f32 { full.clamp(lh(13.0), lh(13.0) * ASK_MAX_LINES) }

/// Height of the whole ask section for a question that wraps to `full` px.
fn ask_section_h(full: f32) -> f32 { crate::tokens::ISLAND_HEAD_H + ask_h(full) + crate::tokens::SP_M + ASK_BOX_H + crate::tokens::ISLAND_GAP + crate::tokens::CHIP_H }

/// A plan or question permit takes up to PERMIT_MAX questions, each with up to PERMIT_MAX options (the ids allow no more).
const PERMIT_MAX: usize = 4;
/// Gap between questions, and between the last question and the reply box (the card rule's 12 px).
const PERMIT_GAP: f32 = crate::tokens::SP_M;

/// The array under `key` of `v`, empty when there is none.
fn items<'a>(v: &'a Value, key: &str) -> &'a [Value] { v[key].as_array().map_or(&[], |a| a.as_slice()) }
/// The questions of a question choice, at most PERMIT_MAX.
fn questions_of(choice: &Value) -> &[Value] { let q = items(choice, "questions"); &q[..q.len().min(PERMIT_MAX)] }
/// The options of one question, at most PERMIT_MAX.
fn options_of(q: &Value) -> &[Value] { let o = items(q, "options"); &o[..o.len().min(PERMIT_MAX)] }
/// Several questions, or one that takes several picks: the Send chip gives the answers, a tap does not.
fn needs_send(qs: &[Value]) -> bool { qs.len() > 1 || qs.iter().any(|q| q["multiSelect"] == true) }
/// Width of one option at the selected column count, including its padding.
fn option_row_w(width: f32, columns: usize) -> f32 { (width - 2.0 * PAD - crate::tokens::BAR_ROOM - SESS_GAP * (columns - 1) as f32) / columns as f32 }
fn option_w(width: f32, columns: usize) -> f32 { option_row_w(width, columns) - 2.0 * CARD_PAD }
/// Height of an option, measured at the same column width used to draw it.
fn option_h(g: &Gfx, o: &Value, width: f32, columns: usize) -> f32 {
    let label = g.measure_wrapped(o["label"].as_str().unwrap_or(""), txt(13.0, 500), option_w(width, columns));
    let desc = o["description"].as_str().unwrap_or("");
    let desc_h = if desc.is_empty() { 0.0 } else { crate::tokens::SP_XS + g.measure_wrapped(desc, txt(12.0, 400), option_w(width, columns)) };
    2.0 * CARD_PAD + label + desc_h
}
/// Height of a question and its option rows; a grid row reserves its tallest option.
fn question_h(g: &Gfx, q: &Value, width: f32, columns: usize) -> f32 {
    let header = if q["header"].as_str().is_some_and(|h| !h.is_empty()) { lh(12.0) + crate::tokens::SP_XS } else { 0.0 };
    let text = g.measure_wrapped(q["question"].as_str().unwrap_or(""), txt(13.0, 400), question_width(width));
    let opts = options_of(q);
    header + text + crate::tokens::SP_S + opts.chunks(columns).map(|row| row.iter().map(|o| option_h(g, o, width, columns)).fold(0.0, f32::max)).sum::<f32>() + SESS_GAP * opts.len().div_ceil(columns).saturating_sub(1) as f32
}
fn choice_body_h(g: &Gfx, choice: &Value, width: f32, columns: usize) -> f32 {
    (questions_of(choice).iter().map(|q| question_h(g, q, width, columns) + PERMIT_GAP).sum::<f32>() - PERMIT_GAP).max(0.0)
}
/// Prefer a column. Use a grid only when the column would scroll and a grid is shorter.
fn choice_layout(g: &Gfx, choice: &Value, width: f32, body_limit: f32) -> (usize, f32) {
    let column = choice_body_h(g, choice, width, 1);
    if column <= body_limit || width < 560.0 { return (1, column); }
    let grid = choice_body_h(g, choice, width, 2);
    if grid < column { (2, grid) } else { (1, column) }
}
/// Keep the normal width until extra horizontal room makes an overflowing question shorter.
fn choice_panel_width(g: &Gfx, choice: &Value, max_width: f32, body_limit: f32) -> f32 {
    let compact = max_width.min(crate::tokens::ISLAND_W);
    if choice["kind"] != "question" { return compact; }
    let column = choice_body_h(g, choice, compact, 1);
    if column <= body_limit { return compact; }
    let (_, height) = choice_layout(g, choice, max_width, body_limit);
    if height < column { max_width } else { compact }
}

/// Height of a plan or question permit as permit_choice draws it: the head, the body, the reply box and the chips row.
fn permit_choice_h(g: &Gfx, choice: &Value, width: f32, body_limit: f32) -> f32 {
    let body = if choice["kind"] == "plan" {
        ask_h(g.measure_wrapped(choice["plan"].as_str().unwrap_or(""), txt(13.0, 400), question_width(width))) + PERMIT_GAP + ASK_BOX_H + crate::tokens::ISLAND_GAP + crate::tokens::CHIP_H
    } else {
        let qs = questions_of(choice);
        let (_, height) = choice_layout(g, choice, width, body_limit);
        height.min(body_limit) + PERMIT_GAP + ASK_BOX_H + if needs_send(qs) { crate::tokens::ISLAND_GAP + crate::tokens::CHIP_H } else { 0.0 }
    };
    crate::tokens::ISLAND_HEAD_H + body
}

/// Match input bounds to the visible scroll viewport, including partially visible rows.
fn clip_hits(c: &mut Canvas, start: usize, viewport: R) {
    for (r, _) in &mut c.hits[start..] {
        let right = (r.x + r.w).min(viewport.x + viewport.w);
        let bottom = (r.y + r.h).min(viewport.y + viewport.h);
        r.x = r.x.max(viewport.x);
        r.y = r.y.max(viewport.y);
        r.w = (right - r.x).max(0.0);
        r.h = (bottom - r.y).max(0.0);
    }
}

/// The first line of a copied text, its spaces collapsed, cut to 48 characters: what the island's peek shows. "" when blank.
pub fn peek_text(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    clip_cut(&line.split_whitespace().collect::<Vec<_>>().join(" "), 48)
}

/// A history row's text: all of it with spaces collapsed, cut to `CLIP_CHARS`.
fn clip_text(s: &str) -> String { clip_cut(&s.split_whitespace().collect::<Vec<_>>().join(" "), CLIP_CHARS) }

/// The Win+V history from a hidden `zorui --script toggles -Action clipboard`. Read inside this process, the WinRT
/// call sometimes never returned and the section stuck on an error; a child that hangs gets killed after `CLIP_WAIT_S`.
fn read_clips() -> Value {
    use std::{io::Read, process::Stdio};
    let failed = || json!({ "error": "Could not read the clipboard history" });
    let Ok(exe) = std::env::current_exe() else { return failed() };
    let mut cmd = crate::bridge::common::hidden(exe);
    cmd.args(["--script", "toggles", "-Action", "clipboard"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else { return failed() };
    let Some(mut out) = child.stdout.take() else { return failed() };
    // stdout is read on its own thread: 30 rows can outgrow the pipe buffer and would block the child
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let mut b = vec![]; let _ = out.read_to_end(&mut b); let _ = tx.send(b); });
    let r = match rx.recv_timeout(std::time::Duration::from_secs(CLIP_WAIT_S)) {
        Ok(b) => serde_json::from_slice::<Value>(&b).ok().filter(|v| !v.is_null()).unwrap_or_else(failed),
        Err(_) => { let _ = child.kill(); json!({ "error": "The clipboard didn't answer in time" }) }
    };
    let _ = child.wait();
    r
}

/// The window that had the focus before the island panel took it: a clipboard row pastes back into it, as Win+V does.
static PASTE_TO: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Called by App::open just before the island panel takes the focus.
pub fn remember_focus() {
    let h = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    PASTE_TO.store(h.0 as isize, std::sync::atomic::Ordering::Relaxed);
}

/// Ctrl+V: Ctrl down, V down, V up, Ctrl up.
fn paste_keys() -> Vec<windows::Win32::UI::Input::KeyboardAndMouse::INPUT> {
    let (down, up) = crate::drive::combo_inputs(&[0x11, 0x56]);
    down.into_iter().chain(up).collect()
}

/// Puts history item `pos` on the clipboard, gives the focus back to the window from before the panel, and sends Ctrl+V.
/// Runs off the UI thread: the copy starts a child process and the focus change waits on Windows.
fn paste_clip(cfg: &Config, pos: usize) {
    use windows::Win32::{Foundation::HWND, UI::{Input::KeyboardAndMouse::{keybd_event, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP}, WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW, IsWindow, SetForegroundWindow}}};
    let log = |m: String| crate::log::line(&format!("clipboard paste: {m}"));
    log(format!("item {pos} picked"));
    let r = crate::proc::run(cfg, "toggles", &["-Action", "clipboard-set", "-Value", &pos.to_string()]);
    if r["ok"] != true { return log(format!("item {pos} was not copied ({r}), nothing pasted")); }
    let h = HWND(PASTE_TO.load(std::sync::atomic::Ordering::Relaxed) as _);
    if h.is_invalid() || !unsafe { IsWindow(h) }.as_bool() { return log(format!("no window to paste into, item {pos} is on the clipboard")); }
    let mut buf = [0u16; 128];
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    let title = String::from_utf16_lossy(&buf[..n]);
    unsafe {
        // F24 first: Windows lets only the process that got the last input change the foreground (as Win::focus does)
        keybd_event(0x87, 0, KEYBD_EVENT_FLAGS(0), 0);
        keybd_event(0x87, 0, KEYEVENTF_KEYUP, 0);
        let _ = SetForegroundWindow(h);
    }
    let start = std::time::Instant::now();
    while unsafe { GetForegroundWindow() } != h {
        if start.elapsed().as_millis() > 500 { return log(format!("\"{title}\" did not take the focus back, item {pos} is on the clipboard, not pasted")); }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    std::thread::sleep(std::time::Duration::from_millis(50)); // the window handles its activation before the keys arrive
    if crate::drive::send(&paste_keys()) { log(format!("item {pos} pasted into \"{title}\"")) } else { log(format!("Ctrl+V could not be sent to \"{title}\", item {pos} is on the clipboard")) }
}

fn clip_cut(s: &str, n: usize) -> String {
    if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>()) } else { s.to_string() }
}

/// Height of one history row: a thumbnail, or two lines of text, with the row padding on both sides.
fn clip_row_h(image: bool) -> f32 { 2.0 * CARD_PAD + if image { CLIP_THUMB } else { clip_text_h() } }

/// Two lines of history text, plus 4 px so the box is never tighter than its lines.
fn clip_text_h() -> f32 { lh(13.0) * 2.0 + 4.0 }

/// island-panel.js `ago`: "now", "5m", "3h", "2d".
pub fn ago(now: f64, t: f64) -> String {
    let s = now - t;
    if s < 60.0 { "now".into() } else if s < 3600.0 { format!("{}m", (s / 60.0) as u64) } else if s < 86400.0 { format!("{}h", (s / 3600.0) as u64) } else { format!("{}d", (s / 86400.0) as u64) }
}

fn dp(cx: &Ctx, k: &str) -> bool { cx.cfg.get(&format!("island.panel.{k}")).as_bool() != Some(false) }
fn lh(size: f32) -> f32 { size * ui::LH }
fn s(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }

/// The screen recorder is running.
fn recording() -> bool { rec_since().is_some() }
/// When the running screen recording started, in ms.
fn rec_since() -> Option<f64> { hub::get("zor-ui.rec").and_then(|r| r.parse::<f64>().ok()).filter(|r| *r > 0.0) }

/// A look is being applied: another click waits for it to finish.
static LOOK_BUSY: AtomicBool = AtomicBool::new(false);

/// Applies the next saved preset off the UI thread (it makes a theme from the wallpaper), then says which one it was.
fn new_look(cx: &Ctx) {
    if LOOK_BUSY.swap(true, Ordering::Relaxed) { return crate::log::line("new look: still applying the last one, click ignored"); }
    let cfg = Config(cx.cfg.0.clone());
    std::thread::spawn(move || {
        let r = crate::proc::bridge(&cfg, "preset-next", &[]);
        LOOK_BUSY.store(false, Ordering::Relaxed);
        let text = look_text(&r);
        crate::log::line(&format!("new look: {text}"));
        banner(text);
    });
}

/// What the island says after "New look".
fn look_text(r: &Value) -> String {
    let name = s(r, "name");
    if r["ok"] != true { return r["error"].as_str().unwrap_or("The look could not be changed").to_string(); }
    if r["theme"]["ok"] == false { return format!("{name} applied, but its wallpaper or colors failed: {}", r["theme"]["error"].as_str().unwrap_or("no reason given")); }
    format!("New look: {name}")
}

/// Shows `text` in the island for a few seconds, from any thread.
fn banner(text: String) {
    app::post(Box::new(move |cx| cx.notif = Some(app::Notif { app: "Zor UI".into(), text, until: hub::now_ms() + BANNER_MS, open: String::new() })));
}
const BANNER_MS: f64 = 6000.0;

/// Sessions an agent lists before "+N more".
const AGENT_SESSIONS: usize = 5;

/// Height of the AI agents section: its title, then each agent's block. Matches what agents() draws.
fn agents_h(list: &[Value], collapsed: &[String]) -> f32 {
    let last = if list.is_empty() { 0.0 } else { AGENT_GAP }; // the gap goes between agents, not under the last one
    AGENTS_HEAD + CHIPS_ROW + CHIPS_TO_AGENTS + list.iter().map(|a| agent_h(a, is_open(a, collapsed))).sum::<f32>() - last
}

/// The chevron shows only when a tap reveals a session card: the filtered list has one for this agent.
/// Idle-hidden sessions are not revealed by the chevron (the Idle chip is their control), so those agents have none.
fn has_chevron(a: &Value) -> bool { a["sessions"].as_array().is_some_and(|v| !v.is_empty()) }

/// Whether an agent's block is open. With no chevron there is nothing to fold, so it stays open (its idle hint shows).
fn is_open(a: &Value, collapsed: &[String]) -> bool { !has_chevron(a) || !collapsed.contains(&s(a, "label")) }

/// Sessions the filter chip keeps: "waiting", "working" or "idle"; None keeps all. Agents stay, with their sessions cut down.
fn filter_sessions(mut list: Vec<Value>, want: Option<&str>) -> Vec<Value> {
    // No chip on: idle sessions fold into one count line per agent, so the cards left are the ones that need attention
    let Some(want) = want else {
        for a in list.iter_mut() {
            let all: Vec<Value> = a["sessions"].as_array().into_iter().flatten().cloned().collect();
            let (idle, busy): (Vec<Value>, Vec<Value>) = all.into_iter().partition(|s| state_group(s) == "idle");
            a["idle"] = json!(idle.len());
            a["sessions"] = Value::Array(busy);
        }
        return list;
    };
    for a in list.iter_mut() {
        let kept: Vec<Value> = a["sessions"].as_array().into_iter().flatten().filter(|s| state_group(s) == want).cloned().collect();
        a["sessions"] = Value::Array(kept);
        a["idle"] = json!(0);
    }
    list
}

/// The chip a session falls under: its state, with everything that isn't waiting or working counted as idle.
fn state_group(sess: &Value) -> &'static str {
    match sess["state"].as_str() { Some("waiting") => "waiting", Some("working") => "working", _ => "idle" }
}

/// (needs you, working, idle) over every session of every agent.
fn count_states(list: &[Value]) -> (usize, usize, usize) {
    let mut n = (0, 0, 0);
    for s in list.iter().flat_map(|a| a["sessions"].as_array().into_iter().flatten()) {
        match state_group(s) { "waiting" => n.0 += 1, "working" => n.1 += 1, _ => n.2 += 1 }
    }
    n
}

/// Height of one agent's block: header, usage bars, sessions, and the "+N more" line.
fn agent_h(a: &Value, open: bool) -> f32 {
    let usage = a["usage"].as_object().map_or(0.0, |u| u.len() as f32 * (USAGE_GAP + lh(12.0)));
    let sessions = a["sessions"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let idle = a["idle"].as_u64().unwrap_or(0) as usize;
    if sessions.is_empty() && idle == 0 { return 18.0 + usage + AGENT_GAP; }
    if !open { return 18.0 + usage + BLOCK_GAP + lh(12.0) + AGENT_GAP; } // folded: a count line stands in for the sessions
    let lead = if sessions.is_empty() { 0.0 } else { SESS_LEAD };
    let shown: f32 = sessions.iter().take(AGENT_SESSIONS).map(session_h).sum();
    let more = if sessions.len() > AGENT_SESSIONS { BLOCK_GAP + lh(12.0) } else { 0.0 };
    let idle_line = if idle > 0 { BLOCK_GAP + lh(12.0) } else { 0.0 };
    18.0 + usage + lead + shown + more + idle_line + AGENT_GAP
}

/// Height of one session: the first line, the busy line while it waits or works, its subagent lines, and the gap below.
fn session_h(sess: &Value) -> f32 {
    let busy = if has_second_line(sess) { crate::tokens::SP_XS + lh(12.0) } else { 0.0 };
    let subs = sess["subs"].as_array().map_or(0.0, |v| v.len() as f32 * (crate::tokens::ISLAND_SUB_GAP + lh(11.5)));
    2.0 * CARD_PAD + 18.0 + busy + subs + SESS_GAP
}

/// Whether a card has a second line: what a busy session is doing or waiting on, or an idle one's last prompt.
fn has_second_line(sess: &Value) -> bool {
    matches!(sess["state"].as_str(), Some("waiting" | "working")) || sess["prompt"].as_str().is_some_and(|p| !p.is_empty())
}

/// A working session's busy line: the tool it is running, else the prompt it is working on (between tool calls).
fn working_text(sess: &Value) -> String {
    let (tool, prompt) = (s(sess, "tool"), s(sess, "prompt"));
    if !tool.is_empty() { tool } else if !prompt.is_empty() { format!("Thinking: {prompt}") } else { "Working".into() }
}

/// A subagent row: its type, the task its parent gave it, and the tool it is running, e.g.
/// "Explore · Find the hook code · Grep: src". Parts the hook didn't get are left out.
fn sub_text(sb: &Value) -> String {
    [s(sb, "type"), s(sb, "task"), s(sb, "tool")].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// Elapsed time as the card shows it: "41m", "8h 43m", or "<1m" under a minute.
fn elapsed(sec: f64) -> String {
    let m = (sec.max(0.0) / 60.0) as u64;
    match m { 0 => "<1m".into(), m if m < 60 => format!("{m}m"), m => format!("{}h {}m", m / 60, m % 60) }
}

/// A session's spend, e.g. "62% ctx · 184k · $1.20": whichever parts the agent sent.
fn spend_text(sp: &Value) -> String {
    let mut parts = vec![];
    if let Some(c) = sp["ctx"].as_f64() { parts.push(format!("{}% ctx", c.round())); }
    if let Some(t) = sp["tok"].as_f64() { parts.push(if t >= 1e6 { format!("{:.1}M", t / 1e6) } else if t >= 1e3 { format!("{}k", (t / 1e3).round()) } else { format!("{t}") }); }
    if let Some(c) = sp["cost"].as_f64() { parts.push(format!("${c:.2}")); }
    parts.join(" · ")
}

/// "resets 14:05", or with the weekday when more than a day away.
fn resets(cx: &Ctx, at: f64) -> String {
    if at <= 0.0 { return String::new(); }
    let now = util::now();
    let diff = at - hub::now_ms() / 1000.0;
    let st = add_secs(&now, diff as i64);
    let hm = util::clock(st.wHour, st.wMinute, cx.cfg.bool("use24h"));
    if diff < 86400.0 { format!("resets {hm}") } else { format!("resets {} {hm}", util::date_fmt(&st, "ddd")) }
}

fn usage_name(k: &str) -> &str { match k { "five_hour" => "5-hour", "seven_day" => "Weekly", "spend_limit" => "Spend", o => o } }

/// Reserve measured text columns before assigning the usage bar its remaining space.
/// The reset text stays inside the content clip and clear of the panel scrollbar.
pub(crate) fn usage_rects(g: &Gfx, x: f32, y: f32, width: f32, label: &str, percent: &str, reset: &str) -> (R, R, R, R) {
    let h = lh(12.0);
    let gap = crate::tokens::SP_S;
    let text_room = crate::tokens::SP_XS;
    let right = x + width - CARD_PAD;
    let rw = g.measure(reset, txt(11.0, 400)).0.ceil() + text_room;
    let pw = g.measure(percent, txt(12.0, 500)).0.ceil() + text_room;
    let reset = R::new(right - rw, y, rw, h);
    let percent = R::new(reset.x - gap - pw, y, pw, h);
    let lw = (g.measure(label, txt(12.0, 400)).0.ceil() + text_room).max(56.0).min((percent.x - x - gap).max(0.0));
    let label = R::new(x, y, lw, h);
    let bar_x = label.x + label.w + gap;
    let bar = R::new(bar_x, y + (h - 6.0) / 2.0, (percent.x - gap - bar_x).max(0.0), 6.0);
    (label, bar, percent, reset)
}

fn phase_name(p: &str) -> &'static str { match p { "short" => "Short break", "long" => "Long break", _ => "Focus" } }

/// "Focus 2 of 4": which focus session this is before the long break. A break only has its name.
fn focus_title(phase: &str, cycle: i64, cycles: i64) -> String {
    if phase != "focus" { return phase_name(phase).into(); }
    let cycles = cycles.max(1);
    format!("Focus {} of {cycles}", cycle.rem_euclid(cycles) + 1)
}

/// timer.pomo.toggle: pause with the time left, or run until now + left.
fn pomo_toggle(t: &mut Value, left: f64, now: f64) {
    if t["running"].as_bool() == Some(true) { t["left"] = json!(left); t["running"] = json!(false); }
    else { t["endsAt"] = json!(now + left * 1000.0); t["left"] = Value::Null; t["running"] = json!(true); }
}

fn sw_toggle(t: &mut Value, now: f64) {
    let sw = &mut t["sw"];
    if sw["running"].as_bool() == Some(true) { sw["acc"] = json!(sw["acc"].as_f64().unwrap_or(0.0) + now - sw["start"].as_f64().unwrap_or(0.0)); sw["running"] = json!(false); }
    else { sw["start"] = json!(now); sw["running"] = json!(true); }
}

fn timer_act(cx: &Ctx, act: &str, sw: bool) {
    let (mut t, now) = (hub::timer(), hub::now_ms());
    match (act, sw) {
        ("toggle", false) => { let l = hub::left(&t, &cx.cfg); pomo_toggle(&mut t, l, now) }
        ("reset", false) => t = json!({ "phase": "focus", "cycle": 0, "running": false, "endsAt": 0, "left": null, "sw": t["sw"].clone() }),
        ("toggle", true) => sw_toggle(&mut t, now),
        ("reset", true) => t["sw"] = json!({ "running": false, "start": 0, "acc": 0, "laps": [] }),
        ("next", _) => { hub::set("zor-ui.timerDone", None); let l = hub::left(&t, &cx.cfg); pomo_toggle(&mut t, l, now) }
        _ => return,
    }
    hub::set("zor-ui.timer", Some(t.to_string()));
    crate::log::line(&format!("island {}: {act}, running={}", if sw { "stopwatch" } else { "focus timer" }, if sw { &t["sw"]["running"] } else { &t["running"] }));
}

fn timer_done() -> Option<String> { hub::get("zor-ui.timerDone").filter(|d| !d.is_empty()) }

/// Keep a paused timer available so it can be resumed or reset from the panel.
fn timer_sections(t: &Value, done: bool) -> impl Iterator<Item = Sec> {
    let focus = done || t["running"] == true || t["left"].is_number();
    let stopwatch = t["sw"]["running"] == true || t["sw"]["start"].as_f64().is_some_and(|start| start > 0.0)
        || t["sw"]["acc"].as_f64().is_some_and(|acc| acc > 0.0);
    focus.then_some(Sec::Timer(false)).into_iter().chain(stopwatch.then_some(Sec::Timer(true)))
}

/// `st` plus `secs` (calendar arithmetic through FILETIME, like util::add_days).
pub fn add_secs(st: &SYSTEMTIME, secs: i64) -> SYSTEMTIME {
    unsafe {
        let mut ft = FILETIME::default();
        let _ = SystemTimeToFileTime(st, &mut ft);
        let t = ((ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64) as i64 + secs * 10_000_000;
        let mut out = SYSTEMTIME::default();
        let _ = FileTimeToSystemTime(&FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 }, &mut out);
        out
    }
}

/// Height of the notifications list: its title, the rows, and the "+N more" chip when the list is cut short.
fn notifs_h(list: &[Value], more: usize) -> f32 {
    if list.is_empty() { return crate::tokens::ISLAND_HEAD_H + lh(12.5); }
    let rows: f32 = list.iter().map(|x| crate::tokens::ISLAND_GAP + 2.0 * CARD_PAD + lh(13.0) * if s(x, "body").is_empty() { 1.0 } else { 2.0 }).sum();
    22.0 + rows + if more > 0 { crate::tokens::ISLAND_GAP + crate::tokens::CHIP_H } else { 0.0 }
}

/// A section's title: small and grey after its icon, or bold on its own in the macOS look.
pub fn heading(c: &mut Canvas, cx: &Ctx, r: R, icon: &str, title: &str) {
    if macos::on(&cx.cfg) { return c.text(title, r, txt(13.0, 600), cx.theme.c("onSurface"), Align::Left); }
    let ink = cx.theme.c("onSurfaceVariant");
    c.icon(icon, R::new(r.x, r.y + (r.h - 16.0) / 2.0, 16.0, 16.0), ico(16.0, false), ink);
    c.text(title, R::new(r.x + crate::tokens::ISLAND_TITLE_X, r.y, r.w - crate::tokens::ISLAND_TITLE_X, r.h), txt(12.0, 500), ink, Align::Left);
}

/// The label, fill and text colour of an agent's state.
fn state_pill(cx: &Ctx, state: &str) -> (&'static str, Color, Color) {
    let t = &cx.theme;
    match state {
        "waiting" => ("Needs you", t.c("tertiaryContainer"), t.c("onTertiaryContainer")),
        "working" => ("Working", t.c("secondaryContainer"), t.c("onSecondaryContainer")),
        _ => ("Idle", t.c("surfaceContainerHigh"), t.c("onSurface")),
    }
}

fn chip_w(c: &Canvas, label: &str, icon: bool) -> f32 { crate::tokens::CHIP_PAD + if icon { crate::tokens::CHIP_ICON + crate::tokens::CHIP_ICON_GAP } else { 0.0 } + c.g.measure(label, txt(13.0, 400)).0.ceil() + crate::tokens::CHIP_PAD }

/// The call's title row, and Discord's green for whoever speaks.
const CALL_HEAD: f32 = 20.0;
pub(crate) const SPEAKING: Color = 0xFF23A55A;

/// How a call of `n` people fits: people per row, how many are drawn, and how many the last cell counts instead.
fn call_grid(n: usize, w: f32) -> (usize, usize, usize) {
    let cols = ((w / FACE_CELL) as usize).max(1);
    let room = cols * FACE_ROWS;
    if n <= room { (cols, n, 0) } else { (cols, room - 1, n - (room - 1)) }
}

fn call_h(n: usize, w: f32) -> f32 {
    let (cols, shown, more) = call_grid(n, w);
    let rows = (shown + usize::from(more > 0)).div_ceil(cols).max(1) as f32;
    CALL_HEAD + crate::tokens::SP_S + rows * (FACE_ROW + crate::tokens::SP_S) - crate::tokens::SP_S + crate::tokens::SP_M + crate::tokens::CHIP_H
}

/// Tab `k`'s cell: the six share the row evenly.
fn tab_rect(width: f32, k: usize) -> R {
    let w = width / TABS.len() as f32;
    R::new(k as f32 * w, 0.0, w, TABS_H)
}

/// The count on a tab. Past 99 it stops growing, so it stays inside its cell.
fn badge_text(n: usize) -> String { if n > 99 { "99+".into() } else { n.to_string() } }

/// Space under a section: the buttons and the tab row sit close to what they control, the rest get a divider.
fn gap_after(sec: &Sec) -> f32 { if matches!(sec, Sec::Quick | Sec::Tabs(_)) { crate::tokens::SP_M } else { SEP } }

impl Island {
    fn adapt_width(&self, g: &Gfx) {
        let choice = crate::bridge::permit::pending().map(|p| p.3).unwrap_or(Value::Null);
        self.width.set(choice_panel_width(g, &choice, self.max_width, self.max_h * 0.45));
    }

    fn plan(&self, g: &Gfx, cx: &Ctx) -> Vec<(Sec, f32)> {
        let mut v = vec![];
        // the buddy wants an answer before he drives (drive.rs): first, always
        if let Some(q) = crate::drive::pending() { let h = ask_section_h(g.measure_wrapped(&q, txt(13.0, 400), question_width(self.width.get()))); v.push((Sec::Ask(q), h)); }
        if let Some((label, _, q, choice)) = crate::bridge::permit::pending() {
            let h = if choice.is_null() { ask_section_h(g.measure_wrapped(&q, txt(13.0, 400), question_width(self.width.get()))) } else { permit_choice_h(g, &choice, self.width.get(), self.max_h * 0.45) };
            v.push((Sec::Permit(format!("{label} is asking"), q, choice), h));
        }
        if let Some(call) = discord_call::shown() {
            let h = call_h(call.people.len(), self.width.get() - 2.0 * PAD);
            v.push((Sec::Call(call), h));
        }
        let m = cx.media.as_ref().filter(|m| !m.title.is_empty());
        let ly = Self::lyrics_h(cx);
        let vol = if self.vol_level(cx).is_some() { crate::tokens::ISLAND_VOL_GAP + VOL_H } else { 0.0 };
        if dp(cx, "media") && m.is_some() { v.push((Sec::Media, 92.0 + 22.0 + 60.0 + vol + 20.0 + if ly > 0.0 { crate::tokens::ISLAND_GAP + ly } else { 0.0 })); }
        if dp(cx, "clock") && v.is_empty() { v.push((Sec::Idle, 72.0)); }
        let width = self.width.get() - 2.0 * PAD;
        if self.tab == TAB_TIMERS && dp(cx, "timer") {
            v.push((Sec::Countdown, countdown::height(cx.countdown.active())));
            v.extend(timer_sections(&hub::timer(), timer_done().is_some()).map(|sec| (sec, countdown::FACE_H)));
        }
        if self.tab == TAB_TODO && dp(cx, "todo") { v.push((Sec::Todo, self.todo.height(g, width, TODO_MAX_H))); }
        if dp(cx, "agents") {
            let list = cx.agents.clone();
            if !list.is_empty() {
                let counts = count_states(&list);
                let shown = filter_sessions(list, self.filter);
                let h = agents_h(&shown, &self.collapsed);
                v.push((Sec::Agents(shown, counts), h));
            }
        }
        if dp(cx, "notifications") {
            // a clicked notification opens in place of the list
            if let Some(n) = self.notif_open.clone() {
                let (title_h, body_full) = self.notif_text_h(g, &n);
                let body = if s(&n, "body").is_empty() { 0.0 } else { ask_h(body_full) + crate::tokens::SP_M };
                v.push((Sec::NotifDetail(n), crate::tokens::ISLAND_HEAD_H + title_h + crate::tokens::SP_S + body + crate::tokens::CHIP_H));
            } else {
                let n = self.notifs.lock().map(|n| n.clone()).unwrap_or_default();
                let count = cx.cfg.get("island.panel.notifCount").as_u64().unwrap_or(3) as usize;
                let more = n.len().saturating_sub(count);
                let n: Vec<Value> = n.into_iter().take(count).collect();
                let h = notifs_h(&n, more);
                v.push((Sec::Notifs(n, more), h));
            }
        }
        if dp(cx, "clipboard") {
            let count = cx.cfg.get("island.panel.clipCount").as_u64().unwrap_or(3) as usize;
            let (items, note) = match self.clips.lock().ok().and_then(|c| c.clone()) {
                None => (vec![], "Loading…".to_string()),
                Some(v) => match v["error"].as_str() {
                    Some(e) => (vec![], e.to_string()),
                    None => {
                        let items: Vec<Value> = v["items"].as_array().map(|a| a.iter().take(count).cloned().collect()).unwrap_or_default();
                        let note = if items.is_empty() { "Clipboard history is empty".to_string() } else { String::new() };
                        (items, note)
                    }
                },
            };
            let h = if items.is_empty() { crate::tokens::ISLAND_HEAD_H + g.measure_wrapped(&note, txt(12.5, 400), self.width.get() - 2.0 * PAD) } else {
                22.0 + items.iter().map(|x| crate::tokens::ISLAND_GAP + clip_row_h(x["image"].as_bool() == Some(true))).sum::<f32>()
            };
            v.push((Sec::Clips(items, note), h));
        }
        let send = crate::localsend_panel::Panel::new(cx);
        let height = send.height(g, width);
        v.push((Sec::Send(send), height));
        // the asks stay on top; under them the buttons every tab shows, the tab row and only the open tab's sections
        let (mut out, rest): (Vec<_>, Vec<_>) = v.into_iter().partition(|p| matches!(p.0, Sec::Ask(_) | Sec::Permit(..)));
        let running: usize = hub::get_json("zor-ui.agents").as_array().map_or(0, |l| l.iter()
            .map(|a| (a["waiting"].as_u64().unwrap_or(0) + a["working"].as_u64().unwrap_or(0)) as usize).sum());
        let inbox = self.notifs.lock().map(|n| n.len()).unwrap_or(0);
        out.push((Sec::Quick, crate::tokens::CHIP_H));
        out.push((Sec::Tabs([0, running, inbox, 0, 0, 0, 0]), TABS_H));
        // files held over the panel show where they go, under any tab
        let dragging = crate::localsend::drag_hover();
        let shown: Vec<(Sec, f32)> = rest.into_iter().filter(|p| self.in_tab(&p.0) || dragging && matches!(p.0, Sec::Send(_))).collect();
        if shown.is_empty() {
            out.push((Sec::Empty(TABS[self.tab].2), 16.0));
        } else {
            out.extend(shown);
        }
        out
    }

    /// Height of the lyrics area under the controls: 0 when off or hidden, one line for the "No lyrics found" note, else the full area.
    fn lyrics_h(cx: &Ctx) -> f32 {
        let Some(m) = cx.media.as_ref().filter(|m| !m.title.is_empty()) else { return 0.0 };
        if !(cx.cfg.bool("lyrics") && dp(cx, "lyrics")) { return 0.0; }
        Self::lyrics_h_for(&lyrics::get(&Track { title: &m.title, artist: &m.artist, album: &m.album, dur: m.duration }), m)
    }

    fn lyrics_h_for(l: &Lyr, m: &media::Media) -> f32 {
        match l { Lyr::Missing if l.hidden_for(m) => 0.0, Lyr::Missing => ROW, _ => LYR_H }
    }

    fn content_h(plan: &[(Sec, f32)]) -> f32 {
        if plan.is_empty() { return 16.0; }
        plan.iter().map(|p| p.1).sum::<f32>() + plan[..plan.len() - 1].iter().map(|p| gap_after(&p.0)).sum::<f32>()
    }

    fn art(&mut self, g: &Gfx, m: &media::Media, px: u32) -> Option<Pixmap> {
        let b = m.art.as_ref()?;
        // holding the Arc keeps its address from being reused by the next cover
        if !self.art.as_ref().is_some_and(|a| std::sync::Arc::ptr_eq(&a.0 .0, b) && a.0 .1 == px) {
            self.art = Some(((b.clone(), px), g.load_image_bytes(b, px, px)?));
        }
        self.art.as_ref().map(|a| a.1.clone())
    }

    fn now_playing(&mut self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, lyr: f32) {
        let (t, Some(m)) = (&cx.theme, cx.media.as_ref()) else { return };
        let (w, pos) = (self.width.get() - 2.0 * PAD, self.scrub.get().filter(|_| m.duration > 0.0).map_or(m.now(), |v| v as f64 * m.duration));
        let art = R::new(x, y, 92.0, 92.0);
        c.rect(art, crate::tokens::ISLAND_ART_R, t.c(if self.mac { "surfaceContainer" } else { "secondaryContainer" }));
        match self.art(c.g, m, (92.0 * c.scale).round() as u32) {
            Some(p) => c.clip_round(art, crate::tokens::ISLAND_ART_R, |c| c.image(&p, art, 1.0)),
            None => c.icon("music_note", art, ico(36.0, true), t.c(if self.mac { "onSurfaceVariant" } else { "onSecondaryContainer" })),
        }
        let look = self.mac.then(|| macos::look(cx));
        let ty = y + (92.0 - lh(17.0) - lh(13.0)) / 2.0;
        c.text(&m.title, R::new(x + 106.0, ty, w - 106.0, lh(17.0)), txt(17.0, 500), t.c("onSurface"), Align::Left);
        c.text(&m.artist, R::new(x + 106.0, ty + lh(17.0), w - 106.0, lh(13.0)), txt(13.0, 400), t.c("onSurfaceVariant"), Align::Left);
        // seek row
        let sy = y + 102.0;
        let (ps, ds) = (hub::clock(pos), if m.duration > 0.0 { hub::clock(m.duration) } else { String::new() });
        let (pw, dw) = (c.g.measure(&ps, txt(11.5, 400)).0.ceil(), c.g.measure(&ds, txt(11.5, 400)).0.ceil());
        let small = txt(11.5, 400);
        c.text(&ps, R::new(x, sy, pw + 2.0, 22.0), small, t.c("onSurfaceVariant"), Align::Left);
        c.text(&ds, R::new(x + w - dw - 2.0, sy, dw + 2.0, 22.0), small, t.c("onSurfaceVariant"), Align::Right);
        self.seek = R::new(x + pw + crate::tokens::ISLAND_GAP, sy, (w - pw - dw - 2.0 * crate::tokens::ISLAND_GAP).max(10.0), 22.0);
        let played = if m.duration > 0.0 { (pos / m.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
        if let Some(look) = look {
            let bar = R::new(self.seek.x, sy + 8.0, self.seek.w, 6.0);
            c.rect(bar, 3.0, look.line);
            if played > 0.0 { c.rect(R::new(bar.x, bar.y, (bar.w * played).max(6.0), 6.0), 3.0, look.ink); }
            c.hit(self.seek, SEEK);
        } else { ui::wave(c, self.seek, SEEK, played, m.playing, t.c("primary")); }
        // controls
        let cy = y + 134.0;
        let cx0 = x + (w - 168.0) / 2.0;
        ui::icon_btn(c, cx, R::new(cx0, cy + 8.0, crate::tokens::TRANSPORT_BTN, crate::tokens::TRANSPORT_BTN), PREV, if self.mac { "fast_rewind" } else { "skip_previous" }, ui::IconKind::Plain, 26.0, true);
        let big = R::new(cx0 + 54.0, cy, 60.0, 60.0);
        let sign = if m.playing { "pause" } else { "play_arrow" };
        if self.mac { ui::icon_btn(c, cx, big, PLAY, sign, ui::IconKind::Plain, 42.0, true); } else {
            c.rect(big, crate::tokens::ISLAND_ART_R, ui::accent(cx));
            if c.hit(big, PLAY) { c.rect(big, crate::tokens::ISLAND_ART_R, alpha(t.c("onPrimary"), crate::tokens::HOVER_A)); }
            c.icon(sign, big, ico(30.0, true), t.c("onPrimary"));
        }
        ui::icon_btn(c, cx, R::new(cx0 + 124.0, cy + 8.0, crate::tokens::TRANSPORT_BTN, crate::tokens::TRANSPORT_BTN), NEXT, if self.mac { "fast_forward" } else { "skip_next" }, ui::IconKind::Plain, 26.0, true);
        // volume of the playing app (master when it isn't in the mixer), under the controls
        self.mix.poll(cx);
        if let Some((level, muted)) = self.vol_level(cx) {
            self.vol_r = R::new(x, cy + 60.0 + crate::tokens::ISLAND_VOL_GAP, w, VOL_H);
            let frac = self.vol.get().unwrap_or(if muted { 0.0 } else { level / 100.0 }).clamp(0.0, 1.0);
            if let Some(look) = look {
                let row = self.vol_r;
                c.icon(if muted { "volume_off" } else { "volume_mute" }, R::new(x, row.y, VOL_ICON, row.h), ico(17.0, true), look.dim);
                c.icon("volume_up", R::new(x + w - VOL_ICON, row.y, VOL_ICON, row.h), ico(17.0, true), look.dim);
                let side = VOL_ICON + crate::tokens::SP_S;
                self.vol_r = R::new(x + side, row.y + (row.h - 6.0) / 2.0, w - 2.0 * side, 6.0);
                macos::slider(c, self.vol_r, frac, look);
                c.hit(R::new(self.vol_r.x, row.y, self.vol_r.w, row.h), VOL);
            } else {
                let label = format!("{}%", (frac * 100.0).round());
                ui::slider(c, cx, self.vol_r, VOL, Some(if muted { "volume_off" } else { "volume_up" }), frac, &label);
            }
        }
        if lyr > 0.0 { self.lyrics(c, cx, R::new(x, cy + lyrics_top(self.vol_level(cx).is_some()), w, lyr), m, pos); }
    }

    /// The volume the slider shows: (level 0-100, muted). None when there's nothing to control.
    fn vol_level(&self, cx: &Ctx) -> Option<(f32, bool)> { self.mix.level(cx).map(|(v, m, _)| (v, m)) }

    /// renderLyrics(): the current synced line stays centred (sliding), the edges fade; plain lyrics scroll.
    fn lyrics(&mut self, c: &mut Canvas, cx: &Ctx, r: R, m: &media::Media, pos: f64) {
        let t = &cx.theme;
        let msg = |c: &mut Canvas, s: &str| c.text(s, r, txt(12.5, 400), t.c("onSurfaceVariant"), Align::Center);
        let found = match lyrics::get(&Track { title: &m.title, artist: &m.artist, album: &m.album, dur: m.duration }) {
            Lyr::Searching => return msg(c, "Searching lyrics…"),
            l @ Lyr::Missing if l.hidden_for(m) => return,
            Lyr::Missing => return msg(c, "No lyrics found"),
            Lyr::Found(l) => l,
        };
        match &*found {
            Lyrics::Plain(lines) => {
                self.plain_h = lines.len() as f32 * ROW;
                c.hit(r, LYRICS);
                self.scroll.region(c, cx, r, self.plain_h, |c, top| {
                    for (i, l) in lines.iter().enumerate() {
                        let y = top + i as f32 * ROW;
                        if y + ROW >= r.y && y <= r.y + r.h { c.text(l, R::new(r.x + crate::tokens::ISLAND_TEXT_INSET, y, r.w - crate::tokens::ISLAND_TEXT_INSET - crate::tokens::BAR_ROOM, ROW), txt(13.0, 400), t.c("onSurfaceVariant"), Align::Center); }
                    }
                });
            }
            Lyrics::Synced(v) => {
                let idx = lyrics::current_index(v, pos);
                let target = r.h / 2.0 - (idx.unwrap_or(0) as f32 * ROW + ROW / 2.0);
                let key = format!("{}|{}", m.title, m.artist);
                if self.ly_key != key { self.ly_key = key; self.ly = target; } else { self.ly += (target - self.ly) * 0.3; }
                c.clip_round(r, 0.0, |c| for (i, (_, l)) in v.iter().enumerate() {
                    let y = r.y + self.ly + i as f32 * ROW;
                    if y + ROW < r.y || y > r.y + r.h { continue; }
                    let u = (y + ROW / 2.0 - r.y) / r.h; // the CSS mask: transparent -> opaque over 30% at each end
                    let fade = (u / 0.3).clamp(0.0, 1.0) * ((1.0 - u) / 0.3).clamp(0.0, 1.0);
                    let l = if l.is_empty() { "♪" } else { l };
                    let cur = idx == Some(i);
                    let (f, col) = if cur { (txt(13.0 * 1.12, 500), t.c("onSurface")) } else { (txt(13.0, 400), alpha(t.c("onSurfaceVariant"), 0.5)) };
                    c.text(l, R::new(r.x + crate::tokens::ISLAND_TEXT_INSET, y, r.w - 2.0 * crate::tokens::ISLAND_TEXT_INSET, ROW), f, alpha(col, fade), Align::Center);
                });
            }
        }
    }

    /// The buddy's question, or a Claude Code permission (`permit`), with Allow, Deny and a box to answer in words.
    /// Answering is the only way a take-over starts or a risky click goes through.
    fn ask(&mut self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, q: &str, permit: Option<&str>) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        let (icon, head) = match permit { Some(h) => ("terminal", h), None => ("smart_toy", "The buddy is asking") };
        c.icon(icon, R::new(x, y, 16.0, 16.0), ico(16.0, false), t.c("tertiary"));
        c.text(head, R::new(x + crate::tokens::ISLAND_TITLE_X, y, w - crate::tokens::ISLAND_TITLE_X, 16.0), txt(12.0, 500), t.c("tertiary"), Align::Left);
        let y = y + crate::tokens::ISLAND_HEAD_H;
        let f = txt(13.0, 400);
        self.ask_full = c.g.measure_wrapped(q, f, question_width(self.width.get()));
        let qr = R::new(x, y, w, ask_h(self.ask_full));
        c.hit(qr, ASK_Q);
        let full = self.ask_full;
        self.ask_scroll.region(c, cx, qr, full, |c, top| c.selectable(|c| c.para(q, R::new(qr.x, top, qr.w - crate::tokens::BAR_ROOM, full), f, t.c("onSurface"), Align::Left)));
        let y = y + qr.h + crate::tokens::SP_M;
        let br = R::new(x, y, w, ASK_BOX_H);
        c.rect(br, ASK_BOX_H / 2.0, t.c("surfaceContainer"));
        c.hit(br, ASK_BOX);
        self.reply.draw(c, cx, R::new(br.x + crate::tokens::ISLAND_BOX_PAD, br.y, br.w - crate::tokens::ISLAND_BOX_PAD - 72.0, br.h), f, "Type an answer, or tap the mic", self.reply_focus);
        let kind = if crate::pill::active() { ui::IconKind::Filled } else { ui::IconKind::Plain }; // filled while it listens
        ui::icon_btn(c, cx, R::new(br.x + br.w - 70.0, br.y + 2.0, 32.0, 32.0), ASK_MIC, "mic", kind, 18.0, false);
        ui::icon_btn(c, cx, R::new(br.x + br.w - 34.0, br.y + 2.0, 32.0, 32.0), ASK_SEND, "send", ui::IconKind::Plain, 18.0, false);
        let y = y + ASK_BOX_H + crate::tokens::ISLAND_GAP;
        let (la, ld) = ("Allow", "Deny");
        let (wa, wd) = (chip_w(c, la, true), chip_w(c, ld, true));
        let (allow, deny) = if permit.is_some() { (PERMIT_ALLOW, PERMIT_DENY) } else { (ALLOW, DENY) };
        ui::chip(c, cx, x + w - wa - crate::tokens::CHIP_EDGE_PAD - wd, y, allow, Some("check"), la, true);
        ui::chip(c, cx, x + w - wd, y, deny, Some("close"), ld, false);
    }

    /// A plan (its text, then Approve or Keep planning) or questions (each option a row to tap, then the reply box, and
    /// Send when several answers are due). Plans answer through permit::decide, questions through permit::answer.
    fn permit_choice(&mut self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, head: &str, choice: &Value) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        let plan = choice["kind"] == "plan";
        let qs = questions_of(choice);
        c.icon("terminal", R::new(x, y, 16.0, 16.0), ico(16.0, false), t.c("tertiary"));
        c.text(head, R::new(x + crate::tokens::ISLAND_TITLE_X, y, w - crate::tokens::ISLAND_TITLE_X, 16.0), txt(12.0, 500), t.c("tertiary"), Align::Left);
        let mut y = y + crate::tokens::ISLAND_HEAD_H;
        let f = txt(13.0, 400);
        if plan {
            let text = choice["plan"].as_str().unwrap_or("");
            self.ask_full = c.g.measure_wrapped(text, f, question_width(self.width.get()));
            let qr = R::new(x, y, w, ask_h(self.ask_full));
            c.hit(qr, ASK_Q);
            let full = self.ask_full;
            self.ask_scroll.region(c, cx, qr, full, |c, top| c.selectable(|c| c.para(text, R::new(qr.x, top, qr.w - crate::tokens::BAR_ROOM, full), f, t.c("onSurface"), Align::Left)));
            y += qr.h + PERMIT_GAP;
        }
        if !plan {
            let (cols, full) = choice_layout(c.g, choice, self.width.get(), self.max_h * 0.45);
            self.choice_full = full;
            self.choice_view = self.choice_full.min(self.max_h * 0.45);
            let qr = R::new(x, y, w, self.choice_view);
            c.hit(qr, CHOICE_SCROLL);
            let mut scroll = std::mem::take(&mut self.choice_scroll);
            let hit_start = c.hits.len();
            scroll.region(c, cx, qr, self.choice_full, |c, top| {
                let mut y = top;
                for (qi, q) in qs.iter().enumerate() {
                    if let Some(hd) = q["header"].as_str().filter(|h| !h.is_empty()) {
                        c.text(hd, R::new(x, y, w - crate::tokens::BAR_ROOM, lh(12.0)), txt(12.0, 500), t.c("tertiary"), Align::Left);
                        y += lh(12.0) + crate::tokens::SP_XS;
                    }
                    let text = q["question"].as_str().unwrap_or("");
                    let th = c.g.measure_wrapped(text, f, question_width(self.width.get()));
                    c.para(text, R::new(x, y, question_width(self.width.get()), th), f, t.c("onSurface"), Align::Left);
                    y += th + crate::tokens::SP_S;
                    for (ri, row) in options_of(q).chunks(cols).enumerate() {
                        if ri > 0 { y += SESS_GAP; }
                        let row_h = row.iter().map(|o| option_h(c.g, o, self.width.get(), cols)).fold(0.0, f32::max);
                        for (ci, o) in row.iter().enumerate() {
                            let oi = ri * cols + ci;
                            let r = R::new(x + ci as f32 * (option_row_w(self.width.get(), cols) + SESS_GAP), y, option_row_w(self.width.get(), cols), row_h);
                            let over = c.hit(r, PERMIT_OPT + (qi * PERMIT_MAX + oi) as u32);
                            let picked = self.picks.get(qi).is_some_and(|p| p.contains(&oi));
                            c.rect(r, crate::tokens::ISLAND_ROW_R, cx.theme.c(if picked { "secondaryContainer" } else { "surfaceContainer" }));
                            if over { c.rect(r, crate::tokens::ISLAND_ROW_R, alpha(t.c("onSurface"), crate::tokens::HOVER_A)); }
                            let (fg, fgv) = if picked { (t.c("onSecondaryContainer"), t.c("onSecondaryContainer")) } else { (t.c("onSurface"), t.c("onSurfaceVariant")) };
                            let lab = o["label"].as_str().unwrap_or("");
                            let label_h = c.g.measure_wrapped(lab, txt(13.0, 500), option_w(self.width.get(), cols));
                            c.para(lab, R::new(r.x + CARD_PAD, r.y + CARD_PAD, option_w(self.width.get(), cols), label_h), txt(13.0, 500), fg, Align::Left);
                            if let Some(d) = o["description"].as_str().filter(|d| !d.is_empty()) {
                                let dh = c.g.measure_wrapped(d, txt(12.0, 400), option_w(self.width.get(), cols));
                                c.para(d, R::new(r.x + CARD_PAD, r.y + CARD_PAD + label_h + crate::tokens::SP_XS, option_w(self.width.get(), cols), dh), txt(12.0, 400), fgv, Align::Left);
                            }
                        }
                        y += row_h;
                    }
                    y += PERMIT_GAP;
                }
            });
            clip_hits(c, hit_start, qr);
            self.choice_scroll = scroll;
            y += qr.h + PERMIT_GAP;
        }
        let br = R::new(x, y, w, ASK_BOX_H);
        c.rect(br, ASK_BOX_H / 2.0, t.c("surfaceContainer"));
        c.hit(br, ASK_BOX);
        let ph = if plan { "Type feedback to keep planning, or tap the mic" } else { "Type another answer, or tap the mic" };
        self.reply.draw(c, cx, R::new(br.x + crate::tokens::ISLAND_BOX_PAD, br.y, br.w - crate::tokens::ISLAND_BOX_PAD - 72.0, br.h), f, ph, self.reply_focus);
        let kind = if crate::pill::active() { ui::IconKind::Filled } else { ui::IconKind::Plain }; // filled while it listens
        ui::icon_btn(c, cx, R::new(br.x + br.w - 70.0, br.y + 2.0, 32.0, 32.0), ASK_MIC, "mic", kind, 18.0, false);
        ui::icon_btn(c, cx, R::new(br.x + br.w - 34.0, br.y + 2.0, 32.0, 32.0), ASK_SEND, "send", ui::IconKind::Plain, 18.0, false);
        let y = y + ASK_BOX_H + crate::tokens::ISLAND_GAP;
        if plan {
            let (la, ld) = ("Approve", "Keep planning");
            let (wa, wd) = (chip_w(c, la, true), chip_w(c, ld, true));
            ui::chip(c, cx, x + w - wa - crate::tokens::CHIP_EDGE_PAD - wd, y, PERMIT_ALLOW, Some("check"), la, true);
            ui::chip(c, cx, x + w - wd, y, PERMIT_DENY, Some("edit"), ld, false);
        } else if needs_send(qs) {
            let cw = chip_w(c, "Send", true);
            ui::chip(c, cx, x + w - cw, y, PERMIT_SEND, Some("send"), "Send", self.all_picked(qs.len()));
        }
    }

    /// Whether every one of the first `n` questions has a pick.
    fn all_picked(&self, n: usize) -> bool { (0..n).all(|qi| self.picks.get(qi).is_some_and(|p| !p.is_empty())) }

    /// The answer to each question: its picked labels (multi-select joined with ", "), or `typed` where nothing is picked.
    fn answers(&self, choice: &Value, typed: Option<&str>) -> Vec<String> {
        questions_of(choice).iter().enumerate().map(|(qi, q)| {
            let picked: Vec<&str> = options_of(q).iter().enumerate()
                .filter(|(oi, _)| self.picks.get(qi).is_some_and(|p| p.contains(oi)))
                .filter_map(|(_, o)| o["label"].as_str()).collect();
            if picked.is_empty() { typed.unwrap_or("").to_string() } else { picked.join(", ") }
        }).collect()
    }

    /// Taps option `idx` (question * PERMIT_MAX + option) of the waiting question: a single choice replaces its pick, a
    /// multi-select toggles it. A lone single-choice question is answered at once.
    fn pick(&mut self, cx: &mut Ctx, idx: usize) {
        let Some((_, session, _, choice)) = crate::bridge::permit::pending() else { return };
        if choice["kind"] != "question" { return; }
        let qs = questions_of(&choice);
        let (qi, oi) = (idx / PERMIT_MAX, idx % PERMIT_MAX);
        let Some(q) = qs.get(qi) else { return };
        if oi >= options_of(q).len() { return; }
        let multi = q["multiSelect"] == true;
        if self.picks.len() < qs.len() { self.picks.resize(qs.len(), vec![]); }
        let p = &mut self.picks[qi];
        match (multi, p.iter().position(|&x| x == oi)) {
            (true, Some(i)) => { p.remove(i); }
            (true, None) => p.push(oi),
            (false, _) => *p = vec![oi],
        }
        if qs.len() == 1 && !multi { self.answer_picks(cx, &session, &choice); }
    }

    /// Sends the picks as the answers, and closes the panel.
    fn answer_picks(&mut self, cx: &mut Ctx, session: &str, choice: &Value) {
        let answers = self.answers(choice, None);
        crate::bridge::permit::answer(session, &choice["questions"], &answers);
        self.picks.clear();
        cx.actions.push(Action::Close("island-panel".into()));
    }

    /// Record and New look, above the tabs so every tab shows them. While recording, the first one stops it and counts.
    fn quick(&self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32) {
        let t = &cx.theme;
        let plain = (t.c(crate::tokens::CONTROL_SURFACE), t.c("onSurface"));
        let busy = LOOK_BUSY.load(Ordering::Relaxed);
        let mut items = vec![(LOOK, "style", if busy { "Changing look…".to_string() } else { "New look".into() }, plain)];
        if dp(cx, "recording") {
            items.insert(0, match rec_since() {
                Some(at) => (REC, "stop_circle", format!("Stop  {}", hub::clock((hub::now_ms() - at) / 1000.0)), (alpha(t.c("error"), 0.2), t.c("error"))),
                None => (REC, "screen_record", "Record screen".into(), plain),
            });
        }
        self.buttons(c, cx, x, y, items);
    }

    /// A row of equal buttons across the panel: hit id, icon, label, (fill, ink).
    fn buttons(&self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, items: Vec<(u32, &str, String, (Color, Color))>) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        let gap = crate::tokens::SP_S;
        let bw = (w - gap * (items.len() - 1) as f32) / items.len() as f32;
        let (icon_w, lead) = (crate::tokens::CHIP_ICON, crate::tokens::CHIP_ICON + crate::tokens::CHIP_ICON_GAP);
        for (k, (id, icon, label, (fill, ink))) in items.into_iter().enumerate() {
            let r = R::new(x + k as f32 * (bw + gap), y, bw, crate::tokens::CHIP_H);
            c.rect(r, crate::tokens::CHIP_R, fill);
            if c.hit(r, id) { c.rect(r, crate::tokens::CHIP_R, alpha(t.c("onSurface"), crate::tokens::HOVER_A)); }
            let lw = (c.g.measure(&label, txt(13.0, 500)).0.ceil() + 2.0).min(bw - lead - 2.0 * crate::tokens::SP_S);
            let sx = r.x + (bw - lead - lw) / 2.0;
            c.icon(icon, R::new(sx, r.y, icon_w, r.h), ico(icon_w, id == REC && recording()), ink);
            c.text(&label, R::new(sx + lead, r.y, lw, r.h), txt(13.0, 500), ink, Align::Left);
        }
    }

    /// The Discord call: its channel, the people with a ring round whoever speaks, and mute, deafen and leave.
    fn call(&mut self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, call: &discord_call::Call) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        let refused = !call.note.is_empty();
        let count = if refused { call.note.clone() } else { format!("{} in call", call.people.len()) };
        let cw = (c.g.measure(&count, txt(12.0, 400)).0.ceil() + 2.0).min(w * 0.6);
        heading(c, cx, R::new(x, y, w - cw - crate::tokens::SP_S, CALL_HEAD), "headset_mic", &call.name);
        c.text(&count, R::new(x + w - cw, y, cw, CALL_HEAD), txt(12.0, 400), t.c(if refused { "error" } else { "onSurfaceVariant" }), Align::Right);
        let top = y + CALL_HEAD + crate::tokens::SP_S;
        let (cols, shown, more) = call_grid(call.people.len(), w);
        let cell = w / cols as f32;
        let at = |i: usize| (x + (i % cols) as f32 * cell, top + (i / cols) as f32 * (FACE_ROW + crate::tokens::SP_S));
        self.faces.retain(|k, _| call.art.contains_key(k));
        for (i, p) in call.people.iter().take(shown).enumerate() {
            let (cx0, cy0) = at(i);
            let face = R::new(cx0 + (cell - FACE) / 2.0, cy0 + FACE_RING, FACE, FACE);
            let pic = call.art.get(&p.avatar_key()).and_then(|b| {
                let px = (FACE * c.scale).round() as u32;
                self.faces.entry(p.avatar_key()).or_insert_with(|| c.g.load_image_bytes(b, px, px)).clone()
            });
            match pic {
                Some(pic) => c.clip_round(face, FACE / 2.0, |c| c.image(&pic, face, 1.0)),
                None => {
                    c.rect(face, FACE / 2.0, t.c("secondaryContainer"));
                    c.text(&p.name.chars().next().map(|ch| ch.to_uppercase().to_string()).unwrap_or_default(), face, txt(16.0, 600), t.c("onSecondaryContainer"), Align::Center);
                }
            }
            if p.speaking { c.outline(R::new(face.x - 3.0, face.y - 3.0, FACE + 6.0, FACE + 6.0), FACE / 2.0 + 3.0, 2.0, SPEAKING); }
            if p.mute || p.deaf {
                let b = R::new(face.x + FACE - 14.0, face.y + FACE - 14.0, 18.0, 18.0);
                c.rect(b, 9.0, t.c("error"));
                c.icon(if p.deaf { "headset_off" } else { "mic_off" }, b, ico(12.0, true), t.c("onError"));
            }
            c.text(&p.name, R::new(cx0 + 2.0, cy0 + FACE + 2.0 * FACE_RING, cell - 4.0, FACE_NAME), txt(10.5, 500), t.c(if p.speaking { "onSurface" } else { "onSurfaceVariant" }), Align::Center);
        }
        if more > 0 {
            let (cx0, cy0) = at(shown);
            let face = R::new(cx0 + (cell - FACE) / 2.0, cy0 + FACE_RING, FACE, FACE);
            c.rect(face, FACE / 2.0, t.c(crate::tokens::CONTROL_SURFACE));
            c.text(&format!("+{more}"), face, txt(12.0, 500), t.c("onSurface"), Align::Center);
        }
        let plain = (t.c(crate::tokens::CONTROL_SURFACE), t.c("onSurface"));
        let off = (alpha(t.c("error"), 0.2), t.c("error"));
        // deafened also silences your mic, so Unmute then brings both back
        let muted = call.mute || call.deaf;
        self.buttons(c, cx, x, y + call_h(call.people.len(), w) - crate::tokens::CHIP_H, vec![
            (CALL_MUTE, if muted { "mic_off" } else { "mic" }, if muted { "Unmute" } else { "Mute" }.into(), if muted { off } else { plain }),
            (CALL_DEAF, if call.deaf { "headset_off" } else { "headset_mic" }, if call.deaf { "Undeafen" } else { "Deafen" }.into(), if call.deaf { off } else { plain }),
            (CALL_LEAVE, "call_end", "Leave".into(), (t.c("error"), t.c("onError"))),
        ]);
    }

    fn timer(&self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, sw: bool) {
        let r = R::new(x, y, self.width.get() - 2.0 * PAD, countdown::FACE_H);
        let tm = hub::timer();
        let running = if sw { tm["sw"]["running"] == true } else { tm["running"] == true };
        let play = if running { "pause" } else { "play_arrow" };
        if sw {
            let secs = hub::sw_elapsed(&tm);
            // the ring goes round once a minute, like a second hand
            let f = countdown::Face { icon: "timer_play", title: if running { "Stopwatch" } else { "Stopwatch paused" }, time: &hub::clock(secs), note: "", left: (secs.floor() % 60.0 / 60.0) as f32, live: running };
            countdown::face(c, cx, r, &f, &[(STOPWATCH_B, "replay"), (STOPWATCH_A, play)], None);
            return;
        }
        let phase = tm["phase"].as_str().unwrap_or("focus");
        let icon = if phase == "focus" { "center_focus_strong" } else { "coffee" };
        let (left, whole) = (hub::left(&tm, &cx.cfg), hub::minutes(&cx.cfg, phase) * 60.0);
        let time = hub::clock(left);
        if let Some(done) = timer_done() {
            let title = if done == "focus" { "Focus done" } else { "Break over" };
            let note = format!("Next: {}", phase_name(phase).to_lowercase());
            let f = countdown::Face { icon, title, time: &time, note: &note, left: 1.0, live: true };
            countdown::face(c, cx, r, &f, &[(TIMER_A, "play_arrow")], None);
            return;
        }
        let title = focus_title(phase, tm["cycle"].as_i64().unwrap_or(0), cx.cfg.get("timer.cycles").as_i64().unwrap_or(4));
        let note = if running { countdown::ends_at(cx, left) } else { "Paused".into() };
        let f = countdown::Face { icon, title: &title, time: &time, note: &note, left: (left / whole.max(1.0)) as f32, live: running };
        countdown::face(c, cx, r, &f, &[(TIMER_B, "replay"), (TIMER_A, play)], None);
    }

    fn idle(&mut self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        let now = util::now();
        c.text(&util::clock(now.wHour, now.wMinute, cx.cfg.bool("use24h")), R::new(x, y + 6.0, 220.0, 44.0), txt(44.0, 500), t.c("onSurface"), Align::Left);
        c.text(&util::date_fmt(&now, "dddd, d MMMM"), R::new(x, y + 50.0, 220.0, lh(13.0)), txt(13.0, 400), t.c("onSurfaceVariant"), Align::Left);
        if let Some(wx) = &cx.weather {
            let rx = R::new(x + 190.0, y, w - 190.0, 34.0);
            c.icon(weather::icon(wx.status), R::new(rx.x, rx.y, rx.w, 34.0), ico(34.0, true), t.c("primary"));
            // the icon is block-level and right-aligned: place it at the right edge
            c.text(&weather::temp(wx, cx.cfg.str("tempUnit")), R::new(rx.x, y + 34.0, rx.w, 22.0), txt(18.0, 500), t.c("onSurface"), Align::Right);
            let line = format!("{}{}", weather::text(wx.status), if wx.city.is_empty() { String::new() } else { format!(" · {}", wx.city) });
            c.text(&line, R::new(rx.x, y + 56.0, rx.w, lh(13.0)), txt(13.0, 400), t.c("onSurfaceVariant"), Align::Right);
        }
    }

    fn agents(&mut self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, list: &[Value], counts: (usize, usize, usize)) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        heading(c, cx, R::new(x, y, w, 16.0), "smart_toy", "AI agents");
        if list.iter().any(|a| a["state"] == "waiting") {
            let tw = c.g.measure("Dismiss", txt(12.0, 500)).0.ceil();
            let b = R::new(x + w - (crate::tokens::ISLAND_BTN_PAD + 16.0 + crate::tokens::SP_XS + tw + crate::tokens::ISLAND_BTN_PAD), y - 3.0, crate::tokens::ISLAND_BTN_PAD + 16.0 + crate::tokens::SP_XS + tw + crate::tokens::ISLAND_BTN_PAD, 22.0);
            if c.hit(b, AGENT_CLEAR) { c.rect(b, crate::tokens::ISLAND_BTN_R, t.c("surfaceContainer")); }
            c.icon("clear_all", R::new(b.x + crate::tokens::ISLAND_BTN_PAD, b.y + 3.0, 16.0, 16.0), ico(16.0, false), t.c("primary"));
            c.text("Dismiss", R::new(b.x + crate::tokens::ISLAND_BTN_PAD + 16.0 + crate::tokens::SP_XS, b.y, tw + 4.0, 22.0), txt(12.0, 500), t.c("primary"), Align::Left);
        }
        let now = hub::now_ms() / 1000.0;
        self.cards.clear();
        self.chips(c, cx, x, y + AGENTS_HEAD, counts);
        let mut y = y + AGENTS_HEAD + CHIPS_ROW + CHIPS_TO_AGENTS;
        for a in list {
            let state = s(a, "state");
            let (label, model) = (s(a, "label"), s(a, "model"));
            // the header row folds this agent's usage and sessions away; the chevron says which (only when it has one)
            let open = is_open(a, &self.collapsed);
            let k = list.iter().position(|x| s(x, "label") == label).unwrap_or(0) as u32;
            let head = R::new(x - crate::tokens::SP_XS, y - crate::tokens::SP_XS, w + 2.0 * crate::tokens::SP_XS, 18.0 + 2.0 * crate::tokens::SP_XS);
            if has_chevron(a) {
                if c.hit(head, AGENT_TOGGLE + k) { c.rect(head, crate::tokens::ISLAND_PILL_R, alpha(t.c("onSurface"), 0.06)); }
            }
            let (pill, bg, fg) = state_pill(cx, &state);
            let pw = c.g.measure(pill, txt(11.0, 400)).0.ceil() + 2.0 * crate::tokens::SP_S;
            let lw = c.g.measure(&label, txt(13.0, 500)).0.ceil() + 2.0;
            // the name starts at the left edge, then the model; the chevron follows the model
            c.text(&label, R::new(x, y, lw.min(w - pw - crate::tokens::SP_S), 18.0), txt(13.0, 500), t.c("onSurface"), Align::Left);
            let model_w = if model.is_empty() { 0.0 } else { crate::tokens::SP_S + c.g.measure(&model, txt(11.5, 400)).0.ceil() };
            if !model.is_empty() { c.text(&model, R::new(x + lw + crate::tokens::SP_S, y, (w - lw - pw - 2.0 * crate::tokens::SP_S).max(0.0), 18.0), txt(11.5, 400), t.c("onSurfaceVariant"), Align::Left); }
            if has_chevron(a) { c.icon(if open { "expand_more" } else { "chevron_right" }, R::new(x + lw + model_w + crate::tokens::SP_XS, y + 1.0, 16.0, 16.0), ico(16.0, false), t.c("onSurfaceVariant")); }
            c.rect(R::new(x + w - pw, y, pw, 18.0), crate::tokens::ISLAND_PILL_R, bg);
            c.text(pill, R::new(x + w - pw, y, pw, 18.0), txt(11.0, 400), fg, Align::Center);
            y += 18.0;
            // usage older than 90 s is greyed out, not shown as current
            let fade = |col| if now - a["usageAt"].as_f64().unwrap_or(0.0) > 90.0 { alpha(col, 0.45) } else { col };
            for (k, u) in a["usage"].as_object().into_iter().flatten() {
                y += USAGE_GAP;
                let used = u["used_percentage"].as_f64().unwrap_or(0.0);
                let rs = resets(cx, u["resets_at"].as_f64().unwrap_or(0.0));
                let percent = format!("{}%", used.round());
                let h = lh(12.0);
                let (name_r, bar, percent_r, reset_r) = usage_rects(c.g, x, y, w, usage_name(k), &percent, &rs);
                c.text(usage_name(k), name_r, txt(12.0, 400), fade(t.c("onSurface")), Align::Left);
                c.rect(bar, crate::tokens::ISLAND_BAR_R, fade(alpha(t.c("primary"), 0.18)));
                c.rect(R::new(bar.x, bar.y, bar.w * (used.min(100.0) / 100.0) as f32, 6.0), crate::tokens::ISLAND_BAR_R, fade(t.c("primary")));
                c.text(&percent, percent_r, txt(12.0, 500), fade(t.c("onSurface")), Align::Right);
                c.text(&rs, reset_r, txt(11.0, 400), fade(t.c("onSurfaceVariant")), Align::Right);
                y += h;
            }
            let all = a["sessions"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let idle = a["idle"].as_u64().unwrap_or(0) as usize;
            if !open && (!all.is_empty() || idle > 0) {
                c.text(&format!("{} sessions", all.len() + idle), R::new(x, y + BLOCK_GAP, w, lh(12.0)), txt(12.0, 500), t.c("onSurfaceVariant"), Align::Left);
                y += BLOCK_GAP + lh(12.0);
            }
            let sessions = if open { all } else { &[] };
            if !sessions.is_empty() { y += SESS_LEAD; }
            for sess in sessions.iter().take(AGENT_SESSIONS) {
                // the whole card is the target: a tap opens that session (see the SESSION arm of input)
                let idx = self.cards.len() as u32;
                self.cards.push((s(a, "id"), s(sess, "id")));
                c.hit(R::new(x, y, w, session_h(sess) - SESS_GAP), SESSION + idx);
                y = self.session(c, cx, x, y, w, sess, now);
            }
            if sessions.len() > AGENT_SESSIONS {
                c.text(&format!("+{} more", sessions.len() - AGENT_SESSIONS), R::new(x, y + BLOCK_GAP, w, lh(12.0)), txt(12.0, 500), t.c("primary"), Align::Left);
                y += BLOCK_GAP + lh(12.0);
            }
            if open && idle > 0 {
                c.text(&format!("{idle} idle hidden, tap Idle to show"), R::new(x, y + BLOCK_GAP, w, lh(12.0)), txt(12.0, 400), t.c("onSurfaceVariant"), Align::Left);
                y += BLOCK_GAP + lh(12.0);
            }
            y += AGENT_GAP;
        }
    }

    fn tabs(&self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, counts: &[usize; TABS.len()]) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        let radius = crate::tokens::CARD_R;
        if self.mac { c.rect(R::new(x, y, w, TABS_H), radius, t.c("surfaceContainer")); } // one segmented control; the chosen segment stands out of its track
        // a panel too narrow for every label shows the icons alone
        let font = txt(10.5, 500);
        let labeled = TABS.iter().all(|tab| c.g.measure(tab.0, font).0 <= tab_rect(w, 0).w - TAB_LABEL_ROOM);
        for (k, &count) in counts.iter().enumerate() {
            let (label, icon, _) = TABS[k];
            let cell = tab_rect(w, k);
            let r = R::new(x + cell.x, y, cell.w, cell.h);
            let hover = c.hit(r, TAB + k as u32);
            let on = self.tab == k;
            let seg = R::new(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 4.0);
            if on { c.rect(seg, radius - 2.0, if !self.mac { t.c("secondaryContainer") } else if macos::look(cx).dark { 0x47FFFFFF } else { 0xFFFFFFFF }); }
            else if hover { c.rect(seg, radius - 2.0, alpha(t.c("onSurface"), crate::tokens::HOVER_A)); }
            let fg = t.c(if !on { "onSurfaceVariant" } else if self.mac { "onSurface" } else { "onSecondaryContainer" });
            let top = r.y + if labeled { 6.0 } else { (TABS_H - TAB_ICON) / 2.0 };
            c.icon(icon, R::new(r.x, top, r.w, TAB_ICON), ico(TAB_ICON, on), fg);
            if labeled { c.text(label, R::new(seg.x, top + TAB_ICON, seg.w, TAB_LABEL_H), font, fg, Align::Center); }
            if count > 0 {
                let n = badge_text(count);
                let bw = (c.g.measure(&n, txt(10.0, 600)).0.ceil() + 8.0).max(16.0);
                let b = R::new((r.x + r.w / 2.0 + 5.0).min(seg.x + seg.w - bw), r.y + 4.0, bw, 16.0);
                c.rect(b, crate::tokens::ISLAND_BADGE_R, t.c("primary"));
                c.text(&n, b, txt(10.0, 600), t.c("onPrimary"), Align::Center);
            }
        }
    }

    /// One session: folder and spend on the first line, what it is doing (or its waiting message) and how long on the
    /// second, and its subagents indented under it. Returns the y below it.
    /// The filter chips: Needs you, Working and Idle, each with its count. The one on filters the sessions; a second tap clears it.
    fn chips(&self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, counts: (usize, usize, usize)) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        let gap = crate::tokens::CHIP_EDGE_PAD;
        let cw = (w - 2.0 * gap) / 3.0;
        let items = [("Needs you", "waiting", counts.0), ("Working", "working", counts.1), ("Idle", "idle", counts.2)];
        for (k, (label, key, n)) in items.into_iter().enumerate() {
            let r = R::new(x + k as f32 * (cw + gap), y + CHIPS_PAD, cw, 24.0);
            let hover = c.hit(r, FILTER + k as u32);
            let on = self.filter == Some(key);
            let (fill, fg) = if on { (t.c("primary"), t.c("onPrimary")) } else { (t.c("surfaceContainer"), t.c("onSurfaceVariant")) };
            c.rect(r, crate::tokens::ISLAND_ROW_R, if hover && !on { alpha(t.c("onSurface"), 0.08) } else { fill });
            // each state has its own colour: a dot and the count take it, so the three chips tell apart at a glance
            let accent = if on { t.c("onPrimary") } else { match key { "waiting" => t.c("tertiary"), "working" => t.c("primary"), _ => t.c("onSurfaceVariant") } };
            let dot_col = if on { t.c("onPrimary") } else { match key { "waiting" => t.c("tertiary"), "working" => t.c("primary"), _ => t.c("outlineVariant") } };
            let font = txt(12.0, 500);
            let count = n.to_string();
            let (lw, nw) = (c.g.measure(label, font).0.ceil(), c.g.measure(&count, font).0.ceil());
            let dot = 8.0;
            let total = dot + crate::tokens::SP_XS + lw + crate::tokens::SP_S + nw;
            let mut sx = r.x + (r.w - total) / 2.0;
            c.rect(R::new(sx, r.y + (r.h - dot) / 2.0, dot, dot), dot / 2.0, dot_col);
            sx += dot + crate::tokens::SP_XS;
            c.text(label, R::new(sx, r.y, lw + 2.0, r.h), font, fg, Align::Left);
            sx += lw + crate::tokens::SP_S;
            c.text(&count, R::new(sx, r.y, nw + 2.0, r.h), font, accent, Align::Left);
        }
    }

    /// One session as a card: a rounded background behind its content, and the gap below it.
    fn session(&self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, w: f32, sess: &Value, now: f64) -> f32 {
        let (t, h) = (&cx.theme, session_h(sess) - SESS_GAP);
        let bg = if s(sess, "state") == "waiting" { alpha(t.c("tertiaryContainer"), 0.5) } else { t.c("surfaceContainer") };
        c.rect(R::new(x, y, w, h), crate::tokens::CARD_R, bg);
        self.session_body(c, cx, x + CARD_PAD, y + CARD_PAD, w - 2.0 * CARD_PAD, sess, now);
        y + h + SESS_GAP
    }

    /// The content of one session: folder and spend, the busy line, and subagents. Drawn inside its card.
    fn session_body(&self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, w: f32, sess: &Value, now: f64) -> f32 {
        let t = &cx.theme;
        let state = s(sess, "state");
        let (pill, bg, fg) = state_pill(cx, &state);
        // the folder's name, or the session id when the agent sent no folder
        let folder = Some(s(sess, "cwd")).filter(|p| !p.is_empty()).map_or(s(sess, "id"), |p| {
            p.rsplit(['/', '\\']).find(|x| !x.is_empty()).unwrap_or("").to_string()
        });
        let spend = spend_text(&sess["spend"]);
        let pw = c.g.measure(pill, txt(11.0, 400)).0.ceil() + 2.0 * crate::tokens::SP_S;
        let sw = if spend.is_empty() { 0.0 } else { c.g.measure(&spend, txt(11.0, 400)).0.ceil() + crate::tokens::SP_S };
        let fw = c.g.measure(&folder, txt(13.0, 500)).0.ceil().min((w - pw - sw - 16.0).max(40.0));
        c.text(&folder, R::new(x, y, fw, 18.0), txt(13.0, 500), t.c("onSurface"), Align::Left);
        // the spend ends 8 px before the state pill
        if sw > 0.0 { c.text(&spend, R::new(x + w - pw - crate::tokens::SP_S - sw, y, sw, 18.0), txt(11.0, 400), t.c("onSurfaceVariant"), Align::Right); }
        c.rect(R::new(x + w - pw, y, pw, 18.0), crate::tokens::ISLAND_PILL_R, bg);
        c.text(pill, R::new(x + w - pw, y, pw, 18.0), txt(11.0, 400), fg, Align::Center);
        let mut y = y + 18.0;
        let since = sess["since"].as_f64().unwrap_or(0.0);
        let busy = matches!(state.as_str(), "waiting" | "working");
        if busy {
            let (what, col) = if state == "waiting" {
                (s(sess, "message"), t.c("tertiary"))
            } else {
                (working_text(sess), t.c("onSurfaceVariant"))
            };
            let tm = if since > 0.0 { elapsed(now - since) } else { String::new() };
            let tw = c.g.measure(&tm, txt(11.0, 400)).0.ceil() + crate::tokens::SP_S;
            c.text(&what, R::new(x, y + crate::tokens::SP_XS, w - tw, lh(12.0)), txt(12.0, 400), col, Align::Left);
            if !tm.is_empty() { c.text(&tm, R::new(x + w - tw, y + crate::tokens::SP_XS, tw, lh(12.0)), txt(11.0, 400), t.c("onSurfaceVariant"), Align::Right); }
            y += crate::tokens::SP_XS + lh(12.0);
        } else if let Some(p) = sess["prompt"].as_str().filter(|p| !p.is_empty()) {
            c.text(&format!("Last: {p}"), R::new(x, y + crate::tokens::SP_XS, w, lh(12.0)), txt(12.0, 400), t.c("onSurfaceVariant"), Align::Left);
            y += crate::tokens::SP_XS + lh(12.0);
        }
        for sb in sess["subs"].as_array().into_iter().flatten() {
            let (at, tm) = (x + crate::tokens::ISLAND_SUB_INDENT, elapsed(now - sb["since"].as_f64().unwrap_or(now)));
            let tw = c.g.measure(&tm, txt(11.0, 400)).0.ceil() + crate::tokens::SP_S;
            c.icon("subdirectory_arrow_right", R::new(x + 2.0, y + crate::tokens::ISLAND_SUB_GAP, 12.0, 12.0), ico(12.0, false), t.c("primary"));
            c.text(&sub_text(sb), R::new(at, y + crate::tokens::ISLAND_SUB_GAP, w - crate::tokens::ISLAND_SUB_INDENT - tw, lh(11.5)), txt(11.5, 400), t.c("onSurfaceVariant"), Align::Left);
            c.text(&tm, R::new(x + w - tw, y + crate::tokens::ISLAND_SUB_GAP, tw, lh(11.5)), txt(11.0, 400), t.c("onSurfaceVariant"), Align::Right);
            y += crate::tokens::ISLAND_SUB_GAP + lh(11.5);
        }
        y + SESS_GAP
    }

    fn notifs(&mut self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, list: &[Value], more: usize) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        let hh = if list.is_empty() { 16.0 } else { 22.0 };
        heading(c, cx, R::new(x, y, w, hh), "notifications", "Notifications");
        if !list.is_empty() {
            let tw = c.g.measure("Clear all", txt(12.0, 500)).0.ceil();
            let b = R::new(x + w - (crate::tokens::ISLAND_BTN_PAD + 16.0 + crate::tokens::SP_XS + tw + crate::tokens::ISLAND_BTN_PAD), y, crate::tokens::ISLAND_BTN_PAD + 16.0 + crate::tokens::SP_XS + tw + crate::tokens::ISLAND_BTN_PAD, 22.0);
            if c.hit(b, CLEAR) { c.rect(b, crate::tokens::ISLAND_BTN_R, t.c("surfaceContainer")); }
            c.icon("clear_all", R::new(b.x + crate::tokens::ISLAND_BTN_PAD, b.y + 3.0, 16.0, 16.0), ico(16.0, false), t.c("primary"));
            c.text("Clear all", R::new(b.x + crate::tokens::ISLAND_BTN_PAD + 16.0 + crate::tokens::SP_XS, b.y, tw + 4.0, 22.0), txt(12.0, 500), t.c("primary"), Align::Left);
        }
        let mut y = y + hh + crate::tokens::ISLAND_GAP;
        if list.is_empty() { return c.text("Nothing new", R::new(x, y, w, lh(12.5)), txt(12.5, 400), t.c("onSurfaceVariant"), Align::Left); }
        let now = hub::now_ms() / 1000.0;
        for (i, n) in list.iter().enumerate() {
            let body = s(n, "body");
            let h = 2.0 * CARD_PAD + lh(13.0) * if body.is_empty() { 1.0 } else { 2.0 };
            let r = R::new(x, y, w, h);
            let over = c.hit(r, NOTIF + i as u32);
            c.rect(r, crate::tokens::CARD_R, t.c(if over { "surfaceContainer" } else { "surfaceContainerLow" }));
            let ago = ago(now, n["time"].as_f64().unwrap_or(now));
            let aw = c.g.measure(&ago, txt(11.0, 400)).0.ceil();
            c.text(&ago, R::new(r.x + w - CARD_PAD - aw - 2.0, r.y + CARD_PAD, aw + 4.0, lh(11.0)), txt(11.0, 400), t.c("onSurfaceVariant"), Align::Right);
            let tw = w - 2.0 * CARD_PAD - aw - crate::tokens::ISLAND_GAP;
            c.text(&format!("{} · {}", s(n, "app"), s(n, "title")), R::new(r.x + CARD_PAD, r.y + CARD_PAD, tw, lh(13.0)), txt(13.0, 500), t.c("onSurface"), Align::Left);
            if !body.is_empty() { c.text(&body, R::new(r.x + CARD_PAD, r.y + CARD_PAD + lh(13.0), tw, lh(13.0)), txt(13.0, 400), t.c("onSurfaceVariant"), Align::Left); }
            y += h + crate::tokens::ISLAND_GAP;
        }
        // the rest live in the right sidebar's Notifications tab
        if more > 0 { ui::chip(c, cx, x, y, NOTIF_MORE, Some("open_in_new"), &format!("+{more} more"), false); }
    }

    /// An opened notification: its app and age, the title, the body (scrolls past a few lines), then Back, Open and Dismiss.
    fn notif_detail(&mut self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, n: &Value) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        let (title, body) = (s(n, "title"), s(n, "body"));
        let (title_h, body_full) = self.notif_text_h(c.g, n);
        self.body_full = body_full;
        let now = hub::now_ms() / 1000.0;
        let app = s(n, "app");
        let ago = ago(now, n["time"].as_f64().unwrap_or(now));
        let aw = c.g.measure(&ago, txt(11.0, 400)).0.ceil();
        c.icon("notifications", R::new(x, y, 16.0, 16.0), ico(16.0, false), t.c("tertiary"));
        c.text(&app, R::new(x + crate::tokens::ISLAND_TITLE_X, y, w - crate::tokens::ISLAND_TITLE_X - aw - crate::tokens::SP_S, 16.0), txt(12.0, 500), t.c("tertiary"), Align::Left);
        c.text(&ago, R::new(x + w - aw, y, aw, 16.0), txt(11.0, 400), t.c("onSurfaceVariant"), Align::Right);
        let y = y + crate::tokens::ISLAND_HEAD_H;
        c.para(&title, R::new(x, y, w, title_h), txt(13.0, 500), t.c("onSurface"), Align::Left);
        let mut y = y + title_h + crate::tokens::SP_S;
        if !body.is_empty() {
            let br = R::new(x, y, w, ask_h(body_full));
            c.hit(br, NOTIF_BODY);
            let f = txt(13.0, 400);
            self.body_scroll.region(c, cx, br, body_full, |c, top| c.selectable(|c| c.para(&body, R::new(br.x, top, br.w - crate::tokens::BAR_ROOM, body_full), f, t.c("onSurface"), Align::Left)));
            y += br.h + crate::tokens::SP_M;
        }
        // Back on the left; Open (the app that sent it, if it names one) and Dismiss on the right
        let (ld, lo) = ("Dismiss", "Open");
        let wd = chip_w(c, ld, false);
        ui::chip(c, cx, x, y, NOTIF_BACK, Some("arrow_back"), "Back", false);
        ui::chip(c, cx, x + w - wd, y, NOTIF_DISMISS, None, ld, false);
        if !s(n, "open").is_empty() {
            let wo = chip_w(c, lo, true);
            ui::chip(c, cx, x + w - wd - crate::tokens::CHIP_EDGE_PAD - wo, y, NOTIF_OPEN, Some("open_in_new"), lo, true);
        }
    }

    /// Height of a notification's title and body when they wrap to the panel width.
    fn notif_text_h(&self, g: &Gfx, n: &Value) -> (f32, f32) {
        let w = self.width.get() - 2.0 * PAD;
        (g.measure_wrapped(&s(n, "title"), txt(13.0, 500), w), g.measure_wrapped(&s(n, "body"), txt(13.0, 400), w - crate::tokens::BAR_ROOM))
    }

    /// The app target of the open notification (what Open launches), "" if none.
    fn open_target(&self) -> String { self.notif_open.as_ref().map(|n| s(n, "open")).unwrap_or_default() }

    /// A banner click leaves the newest notification in "zor-ui.notifOpen" (see bar.rs); it opens here, so you see what it said.
    fn take_banner_notif(&mut self) {
        let Some(t) = hub::get("zor-ui.notifOpen") else { return };
        hub::set("zor-ui.notifOpen", None);
        if let Ok(n) = serde_json::from_str::<Value>(&t) { self.notif_open = Some(n); self.body_scroll = Default::default(); }
    }

    /// The clipboard history: Win+V items as rows (text, or a thumbnail for an image), a click pastes one (`paste_clip`).
    fn clips_sec(&mut self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, list: &[Value], note: &str) {
        let (t, w) = (&cx.theme, self.width.get() - 2.0 * PAD);
        let hh = if list.is_empty() { 16.0 } else { 22.0 };
        heading(c, cx, R::new(x, y, w, hh), "content_paste", "Clipboard");
        let mut y = y + hh + crate::tokens::ISLAND_GAP;
        if list.is_empty() {
            let nh = c.g.measure_wrapped(note, txt(12.5, 400), w);
            return c.para(note, R::new(x, y, w, nh), txt(12.5, 400), t.c("onSurfaceVariant"), Align::Left);
        }
        let now = hub::now_ms() / 1000.0;
        for (i, it) in list.iter().enumerate() {
            let image = it["image"].as_bool() == Some(true);
            let h = clip_row_h(image);
            let r = R::new(x, y, w, h);
            let over = c.hit(r, CLIP + i as u32);
            c.rect(r, crate::tokens::CARD_R, t.c(if over { "surfaceContainer" } else { "surfaceContainerLow" }));
            let ago = ago(now, it["time"].as_f64().unwrap_or(now));
            let aw = c.g.measure(&ago, txt(11.0, 400)).0.ceil();
            c.text(&ago, R::new(r.x + w - CARD_PAD - aw - 2.0, r.y + CARD_PAD, aw + 4.0, lh(11.0)), txt(11.0, 400), t.c("onSurfaceVariant"), Align::Right);
            let bx = R::new(r.x + CARD_PAD, r.y + CARD_PAD, CLIP_THUMB, CLIP_THUMB);
            let tx = bx.x + CLIP_THUMB + crate::tokens::ISLAND_GAP;
            let tw = (r.x + w - CARD_PAD - aw - crate::tokens::ISLAND_GAP - tx).max(10.0);
            if image {
                let thumb = it["thumb"].as_str().and_then(|p| self.thumb(c.g, p, (CLIP_THUMB * c.scale).round() as u32));
                match thumb {
                    Some(p) => c.clip_round(bx, crate::tokens::ISLAND_THUMB_R, |c| c.image(&p, bx, 1.0)),
                    None => c.icon("image", bx, ico(24.0, false), t.c("onSurfaceVariant")),
                }
                c.text("Image", R::new(tx, r.y + CARD_PAD, tw, lh(13.0)), txt(13.0, 500), t.c("onSurface"), Align::Left);
            } else {
                c.icon("notes", bx, ico(24.0, false), t.c("onSurfaceVariant"));
                let text = clip_text(&s(it, "text"));
                let th = c.g.measure_wrapped(&text, txt(13.0, 400), tw).min(clip_text_h()); // one line sits level with its icon
                let tr = R::new(tx, r.y + (h - th) / 2.0, tw, th);
                c.clip_round(tr, 0.0, |c| c.para(&text, tr, txt(13.0, 400), t.c("onSurface"), Align::Left)); // a narrow panel wraps it past two lines
            }
            y += h + crate::tokens::ISLAND_GAP;
        }
    }

    /// A thumbnail file's decoded image, cached by path (cleared once the cache is full).
    fn thumb(&mut self, g: &Gfx, path: &str, px: u32) -> Option<Pixmap> {
        if let Some((_, p)) = self.thumbs.iter().find(|(k, _)| k == path) { return p.clone(); }
        if self.thumbs.len() >= CLIP_MAX { self.thumbs.clear(); }
        let p = g.load_image(std::path::Path::new(path), px, px);
        self.thumbs.push((path.to_string(), p.clone()));
        p
    }

    /// Loads the history again after each copy; only while the section is on.
    fn fetch_clips(&mut self, cx: &Ctx) {
        if self.clip_seen == Some(cx.clip_seq) || !dp(cx, "clipboard") { return; }
        self.clip_seen = Some(cx.clip_seq);
        if let Some((_, clips)) = sample_rows() { self.clips = Arc::new(Mutex::new(Some(clips))); return; }
        let slot = self.clips.clone();
        std::thread::spawn(move || {
            let r = read_clips();
            if let Ok(mut c) = slot.lock() { *c = Some(r); }
            app::post(Box::new(|_| {})); // repaint
        });
    }

    fn fetch_notifs(&mut self, cx: &Ctx) {
        if self.asked || !dp(cx, "notifications") { return; }
        self.asked = true;
        if let Some((notifs, _)) = sample_rows() { self.notifs = Arc::new(Mutex::new(notifs)); return; }
        let (cfg, slot) = (Config(cx.cfg.0.clone()), self.notifs.clone());
        std::thread::spawn(move || {
            let r = crate::proc::bridge(&cfg, "notifications", &[]);
            if let (Some(items), Ok(mut n)) = (r["items"].as_array(), slot.lock()) { *n = items.clone(); }
            app::post(Box::new(|_| {})); // repaint
        });
    }
}

/// `--render` (ZORUI_SAMPLE) draws made-up notifications and clips, so a picture never holds the user's own.
fn sample_rows() -> Option<(Vec<Value>, Value)> {
    std::env::var_os("ZORUI_SAMPLE")?;
    let at = |mins: f64| hub::now_ms() / 1000.0 - mins * 60.0;
    Some((vec![
        json!({ "app": "Discord", "title": "Design team", "body": "The new build is ready to try whenever you are.", "time": at(2.0) }),
        json!({ "app": "Calendar", "title": "Standup", "body": "", "time": at(11.0) }),
        json!({ "app": "Mail", "title": "A subject line long enough to be cut before the time", "body": "Hello", "time": at(95.0) }),
        json!({ "app": "Mail", "title": "Hidden by the count", "body": "", "time": at(96.0) }),
    ], json!({ "items": [
        { "text": "cargo test --bin zorui", "time": at(1.0) },
        { "text": "A longer clip that wraps onto its second line and then gets cut off there by the row", "time": at(47.0) },
    ] })))
}

pub fn paint_panel(c: &mut Canvas, cx: &Ctx, r: R) {
    ui::panel(c, cx, r, panel_radius(&cx.cfg));
}

pub fn panel_radius(cfg: &crate::conf::Config) -> f32 {
    cfg.get("island.panelRadius").as_f64().unwrap_or(crate::tokens::ISLAND_PANEL_R as f64).clamp(2.0, 32.0) as f32
}

impl View for Island {
    fn accepts_files(&self) -> bool { true }
    /// The scroll areas only take the wheel: the whole-panel one would otherwise show the hand everywhere.
    fn hand(&self, id: u32) -> bool { !matches!(id, 0 | PANEL_SCROLL | CHOICE_SCROLL | LYRICS | ASK_Q | NOTIF_BODY | todo::LIST | countdown::FIELD) }
    fn size(&self, g: &Gfx, cx: &Ctx, _: f32) -> (f32, f32) {
        let mut size = (0.0, 0.0);
        let (side, above) = self.room();
        let mut fit = || {
            self.adapt_width(g);
            size = (self.width.get() + 2.0 * side, (Self::content_h(&self.plan(g, cx)) + 2.0 * PAD + above + side).min(self.max_h));
        };
        if self.mac { macos::measure(g, fit) } else { fit() }
        size
    }
    fn wants_behind(&self) -> bool { self.mac }
    fn behind(&mut self, screen: Option<Pixmap>) { self.back = screen; self.glass_px = (0, 0); }
    fn key(&self, _: &Ctx) -> String { format!("{} {}", (hub::now_ms() / 1000.0) as u64, discord_call::rev()) }
    fn frame_ms(&self) -> u32 {
        self.frames.get()
    }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        if !self.mac { return self.paint_sections(c, cx); }
        let was = crate::conf::set_preview(Some(macos::palette(macos::look(cx))));
        macos::with_font(c, |c| self.paint_sections(c, cx));
        crate::conf::set_preview(was);
    }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        if let Input::Key { vk: 9, ctrl: true, shift, alt: false } = ev {
            self.select_tab((self.tab + if shift { TABS.len() - 1 } else { 1 }) % TABS.len());
            return;
        }
        let timers = self.tab == TAB_TIMERS && dp(cx, "timer");
        if timers {
            if self.countdown.input(&ev, cx, !self.reply_focus) {
                self.reply_focus = false;
                return;
            }
        } else {
            self.countdown.blur();
        }
        if self.tab == TAB_TODO && dp(cx, "todo") && self.todo.input(&ev) {
            self.reply_focus = false;
            return;
        }
        let id = cx.media.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        match ev {
            Input::Files(_, paths) => { self.select_tab(TAB_FILES); crate::localsend::drop_files(paths, cx) }
            Input::Click(i, Btn::Left) => match i {
                SEND_REFRESH => crate::localsend::refresh(),
                i if (SEND_PHONE..SEND_PHONE + SEND_PHONE_MAX as u32).contains(&i) => crate::localsend::choose((i - SEND_PHONE) as usize, cx),
                ALLOW | DENY => {
                    crate::drive::answer(i == ALLOW);
                    cx.actions.push(Action::Close("island-panel".into()));
                }
                PERMIT_ALLOW | PERMIT_DENY => {
                    if let Some((_, session, _, choice)) = crate::bridge::permit::pending() {
                        let why = if choice["kind"] == "plan" && i == PERMIT_DENY { "The user wants to keep planning. Ask what to change, or refine the plan." } else { "" };
                        crate::bridge::permit::decide(&session, i == PERMIT_ALLOW, why);
                    }
                    cx.actions.push(Action::Close("island-panel".into()));
                }
                PERMIT_SEND => {
                    if let Some((_, session, _, choice)) = crate::bridge::permit::pending() {
                        if self.all_picked(questions_of(&choice).len()) { self.answer_picks(cx, &session, &choice); }
                    }
                }
                i if (PERMIT_OPT..PERMIT_OPT + 16).contains(&i) => self.pick(cx, (i - PERMIT_OPT) as usize),
                ASK_SEND => self.send_reply(cx),
                // the same recording as the hotkey; while a question waits, what you say answers it (assist::listen)
                ASK_MIC => cx.actions.push(Action::Command("buddy listen".into())),
                PREV => media::control_of(&id, "previous"),
                PLAY => media::control_of(&id, "togglePlayPause"),
                NEXT => media::control_of(&id, "next"),
                REC => {
                    let cfg = Config(cx.cfg.0.clone());
                    std::thread::spawn(move || if let Err(e) = crate::proc::toggle_recording(&cfg) { banner(format!("Screen recording didn't start: {e}")); });
                    cx.actions.push(Action::Close("island-panel".into()));
                }
                LOOK => new_look(cx),
                CALL_MUTE => discord_call::act(discord_call::Act::Mute),
                CALL_DEAF => discord_call::act(discord_call::Act::Deafen),
                CALL_LEAVE => discord_call::act(discord_call::Act::Leave),
                TIMER_A if timers => timer_act(cx, if timer_done().is_some() { "next" } else { "toggle" }, false),
                TIMER_B if timers => timer_act(cx, "reset", false),
                STOPWATCH_A if timers => timer_act(cx, "toggle", true),
                STOPWATCH_B if timers => timer_act(cx, "reset", true),
                AGENT_CLEAR => {
                    let cfg = Config(cx.cfg.0.clone());
                    std::thread::spawn(move || { crate::proc::bridge(&cfg, "agents-dismiss", &[]); });
                }
                CLEAR => {
                    let ids: Vec<String> = self.notifs.lock().map(|mut n| n.drain(..).filter_map(|i| i["id"].as_str().map(String::from)).collect()).unwrap_or_default();
                    let cfg = Config(cx.cfg.0.clone());
                    std::thread::spawn(move || { let a: Vec<&str> = ids.iter().map(String::as_str).collect(); crate::proc::bridge(&cfg, "notifications-dismiss", &a); });
                }
                NOTIF_BACK => self.notif_open = None,
                NOTIF_MORE => {
                    cx.actions.push(Action::Close("island-panel".into()));
                    cx.actions.push(Action::open("sidebar-right"));
                }
                NOTIF_OPEN => {
                    let open = self.open_target();
                    if !open.is_empty() { crate::bridge::sys::open_and_point(&open); }
                    cx.actions.push(Action::Close("island-panel".into()));
                }
                NOTIF_DISMISS => {
                    if let Some(n) = self.notif_open.take() {
                        let id = s(&n, "id");
                        if let Ok(mut l) = self.notifs.lock() { l.retain(|x| x["id"].as_str() != Some(id.as_str())); }
                        let cfg = Config(cx.cfg.0.clone());
                        std::thread::spawn(move || { crate::proc::bridge(&cfg, "notifications-dismiss", &[id.as_str()]); });
                    }
                }
                i if (CLIP..CLIP + CLIP_MAX as u32).contains(&i) => {
                    let pos = (i - CLIP) as usize;
                    let cfg = Config(cx.cfg.0.clone());
                    std::thread::spawn(move || paste_clip(&cfg, pos));
                    cx.actions.push(Action::Close("island-panel".into()));
                }
                i if (TAB..TAB + TABS.len() as u32).contains(&i) => self.select_tab((i - TAB) as usize),
                i if (FILTER..FILTER + 3).contains(&i) => {
                    let want = ["waiting", "working", "idle"][(i - FILTER) as usize];
                    self.filter = if self.filter == Some(want) { None } else { Some(want) };
                }
                i if (SESSION..SESSION + 64).contains(&i) => {
                    if let Some((agent, id)) = self.cards.get((i - SESSION) as usize).cloned() {
                        // off the UI thread: resuming starts a process and focusing waits on Windows
                        std::thread::spawn(move || {
                            if let Err(e) = crate::bridge::agent_restart::open_session(&agent, &id) { crate::log::line(&format!("open session {id}: {e}")); }
                        });
                    }
                }
                i if (AGENT_TOGGLE..AGENT_TOGGLE + 32).contains(&i) => {
                    // same filtered list as the painted one (agents_h and agents draw from it), so has_chevron agrees
                    let list = filter_sessions(hub::get_json("zor-ui.agents").as_array().cloned().unwrap_or_default(), self.filter);
                    if let Some(label) = list.get((i - AGENT_TOGGLE) as usize).filter(|a| has_chevron(a)).map(|a| s(a, "label")) {
                        match self.collapsed.iter().position(|l| *l == label) {
                            Some(p) => { self.collapsed.remove(p); }
                            None => self.collapsed.push(label),
                        }
                    }
                }
                i if i >= NOTIF => {
                    self.notif_open = self.notifs.lock().ok().and_then(|n| n.get((i - NOTIF) as usize).cloned());
                    self.body_scroll = Default::default();
                }
                _ => {}
            },
            Input::Drag(VOL, x, _, ph) => {
                let v = ui::slider_value(self.vol_r, x);
                self.vol.set(v, ph == Phase::End);
                self.mix.set_volume(cx, (v * 100.0).round());
            }
            Input::Drag(SEEK, x, _, ph) => {
                if let Some(m) = cx.media.as_ref().filter(|m| m.duration > 0.0) {
                    let v = ui::slider_value(self.seek, x);
                    self.scrub.set(v, ph == Phase::End);
                    if ph == Phase::End { media::seek(&m.id, v as f64 * m.duration); }
                }
            }
            Input::Wheel(CHOICE_SCROLL, d) => self.choice_scroll.wheel(d, self.choice_full, self.choice_view),
            Input::Wheel(i, d) if (PERMIT_OPT..PERMIT_OPT + 16).contains(&i) => self.choice_scroll.wheel(d, self.choice_full, self.choice_view),
            Input::Wheel(LYRICS, d) => self.scroll.wheel(d, self.plain_h, LYR_H),
            Input::Wheel(ASK_Q, d) => self.ask_scroll.wheel(d, self.ask_full, lh(13.0) * ASK_MAX_LINES),
            Input::Wheel(NOTIF_BODY, d) => self.body_scroll.wheel(d, self.body_full, lh(13.0) * ASK_MAX_LINES),
            Input::Wheel(i, d) if self.tab == TAB_TODO && (todo::CHECK..=todo::LIST).contains(&i) && self.todo.wheel(d) => {}
            Input::Wheel(_, d) => self.panel_scroll.wheel(d, self.panel_full, self.panel_view),
            Input::Drag(ASK_BOX, x, y, Phase::Start) => { self.reply.press(x, y); self.reply_focus = true; self.todo.focus = false; }
            Input::Focus(f) => self.reply_focus = f && self.reply_focus,
            Input::Key { vk, ctrl, shift, alt } if self.reply_focus => {
                if self.reply.key(vk, ctrl, shift, alt) == ui::Edit::Submit { self.send_reply(cx); }
            }
            Input::Char(ch) if self.reply_focus => { self.reply.ch(ch); }
            _ => {}
        }
    }
}

impl Island {
    fn paint_sections(&mut self, c: &mut Canvas, cx: &Ctx) {
        self.adapt_width(c.g);
        self.take_banner_notif();
        self.fetch_notifs(cx);
        self.fetch_clips(cx);
        // A new prompt resets selection and scroll, including within the same session.
        let sess = crate::bridge::permit::pending().map(|p| format!("{}:{}:{}", p.1, p.2, p.3)).unwrap_or_default();
        if sess != self.picks_for { self.picks.clear(); self.picks_for = sess; self.choice_scroll = Default::default(); self.panel_scroll = Default::default(); }
        let plan = self.plan(c.g, cx);
        let (side, above) = self.room();
        let (h, x) = ((Self::content_h(&plan) + 2.0 * PAD).min(self.max_h - above - side), side + PAD);
        let panel = R::new(side, above, self.width.get(), h);
        if self.mac { self.paint_glass(c, cx, panel) } else { paint_panel(c, cx, panel) }
        let lyr = Self::lyrics_h(cx);
        let mut y = above + PAD;
        let asking = |p: &(Sec, f32)| matches!(p.0, Sec::Ask(_) | Sec::Permit(..));
        if !plan.iter().any(asking) && !self.reply.text.is_empty() { self.reply.set(""); self.reply_focus = false; } // answered by voice: the box starts empty next time
        self.frames.set(if plan.iter().any(|p| matches!(p.0, Sec::Media)) && cx.media.as_ref().is_some_and(|m| m.playing) { 50 }
            else if self.countdown.editing() || self.todo.focus || ((self.reply_focus || crate::pill::active()) && plan.iter().any(asking)) { 500 } else { 0 }); // the carets blink, the mic fills while listening
        if plan.is_empty() {
            c.text("Nothing to show. Pick sections in Settings > Dynamic Island", R::new(x, y, self.width.get() - 2.0 * PAD, 16.0), txt(12.5, 400), cx.theme.c("onSurfaceVariant"), Align::Left);
        }
        self.panel_full = Self::content_h(&plan);
        self.panel_view = (h - 2.0 * PAD).max(1.0);
        // the viewport reaches into the right padding (up to the 1 px border) so the scrollbar sits there, clear of the sections
        let viewport = R::new(x, y, self.width.get() - PAD - 1.0, self.panel_view);
        c.hit(viewport, PANEL_SCROLL);
        let mut scroll = std::mem::take(&mut self.panel_scroll);
        let hit_start = c.hits.len();
        scroll.region(c, cx, viewport, self.panel_full, |c, top| {
            y = top;
            for (i, (sec, sh)) in plan.iter().enumerate() {
                if i > 0 && gap_after(&plan[i - 1].0) == SEP {
                    c.rect(R::new(x, y - SEP / 2.0, self.width.get() - 2.0 * PAD, 1.0), 0.0, alpha(cx.theme.c("outlineVariant"), 0.4));
                }
                match sec {
                    Sec::Ask(q) => self.ask(c, cx, x, y, q, None),
                    Sec::Permit(head, q, choice) if choice.is_null() => self.ask(c, cx, x, y, q, Some(head.as_str())),
                    Sec::Permit(head, _, choice) => self.permit_choice(c, cx, x, y, head, choice),
                    Sec::Call(call) => self.call(c, cx, x, y, call),
                    Sec::Media => self.now_playing(c, cx, x, y, lyr),
                    Sec::Timer(sw) => self.timer(c, cx, x, y, *sw),
                    Sec::Countdown => self.countdown.paint(c, cx, x, y, self.width.get() - 2.0 * PAD),
                    Sec::Todo => self.todo.paint(c, cx, R::new(x, y, self.width.get() - 2.0 * PAD, *sh)),
                    Sec::Idle => self.idle(c, cx, x, y),
                    Sec::Quick => self.quick(c, cx, x, y),
                    Sec::Tabs(counts) => self.tabs(c, cx, x, y, counts),
                    Sec::Empty(msg) => c.text(*msg, R::new(x, y, self.width.get() - 2.0 * PAD, 16.0), txt(12.5, 400), cx.theme.c("onSurfaceVariant"), Align::Left),
                    Sec::Agents(l, counts) => self.agents(c, cx, x, y, l, *counts),
                    Sec::Notifs(l, more) => self.notifs(c, cx, x, y, l, *more),
                    Sec::NotifDetail(n) => self.notif_detail(c, cx, x, y, n),
                    Sec::Clips(l, note) => self.clips_sec(c, cx, x, y, l, note),
                    Sec::Send(send) => send.paint(c, cx, x, y, self.width.get() - 2.0 * PAD),
                }
                y += sh + gap_after(sec);
            }
        });
        clip_hits(c, hit_start, viewport);
        self.panel_scroll = scroll;
    }

    /// The panel as Liquid Glass, over the part of the screen behind it that it covers at its present height.
    fn paint_glass(&mut self, c: &mut Canvas, cx: &Ctx, r: R) {
        let px = ((c.w * c.scale).round() as i32, (c.h * c.scale).round() as i32);
        if self.glass_px != px {
            self.glass_px = px;
            if let Some(part) = self.back.as_ref().and_then(|b| macos::crop(b, 0, 0, px)) { self.glass.set(part); }
        }
        self.glass.paint(c, macos::look(cx), &[(r, panel_radius(&cx.cfg))]);
    }

    fn select_tab(&mut self, tab: usize) {
        if self.tab != tab {
            self.panel_scroll = Default::default();
            crate::log::line(&format!("island tab: {}", TABS[tab].0));
        }
        self.tab = tab;
        self.notif_open = None;
        self.countdown.blur();
        self.todo.focus = false;
    }

    /// Sends what you typed to the buddy as your answer, and closes the panel. An empty box sends nothing.
    fn send_reply(&mut self, cx: &mut Ctx) {
        if self.reply.text.trim().is_empty() { return; }
        match crate::bridge::permit::pending() {
            // a question: the words answer each question with no pick (the buddy's question shows first)
            Some((_, session, _, choice)) if choice["kind"] == "question" && !crate::drive::waiting() => {
                let typed = self.reply.text.trim().to_string();
                crate::bridge::permit::answer(&session, &choice["questions"], &self.answers(&choice, Some(&typed)));
                self.picks.clear();
            }
            // the buddy's question first (it shows first); otherwise the words answer the Claude Code permission
            _ => { if crate::drive::waiting() || !crate::bridge::permit::answer_with(&self.reply.text) { crate::drive::reply(&self.reply.text); } }
        }
        self.reply.set("");
        self.reply_focus = false;
        cx.actions.push(Action::Close("island-panel".into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peek_is_the_first_line_collapsed_and_cut() {
        assert_eq!(peek_text("\n  hello   world \nsecond line"), "hello world");
        assert_eq!(peek_text(&"a".repeat(60)), format!("{}…", "a".repeat(48)));
        assert_eq!(peek_text("  \n\t "), "");
    }

    #[test]
    fn history_text_collapses_spaces_and_cuts_at_two_lines() {
        assert_eq!(clip_text("a\n\n  b\tc"), "a b c");
        assert_eq!(clip_text(&"x ".repeat(100)).chars().count(), CLIP_CHARS + 1);
    }

    #[test]
    fn history_rows_keep_their_padding_and_fit_two_lines() {
        assert!(clip_row_h(true) >= CLIP_THUMB + 2.0 * CARD_PAD);
        assert!(clip_row_h(false) >= 2.0 * CARD_PAD + 2.0 * lh(13.0) + 4.0);
    }

    #[test]
    fn agent_reset_times_stay_inside_the_panel_at_compact_and_wide_sizes() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        for width in [330.0, 390.0, crate::tokens::ISLAND_W - 2.0 * PAD, 610.0] {
            for reset_text in ["resets 04:59", "resets Wed 17:39"] {
                let x = 27.0;
                let (label, bar, percent, reset) = usage_rects(&g, x, 40.0, width, "5-hour", "100%", reset_text);
                assert!(reset.x + reset.w <= x + width - CARD_PAD, "reset column must clear the clipped edge at width {width}");
                assert!(percent.x + percent.w + crate::tokens::SP_S <= reset.x, "percentage and reset columns must not overlap");
                assert!(bar.x + bar.w + crate::tokens::SP_S <= percent.x, "bar and percentage columns must not overlap");
                assert!(bar.x >= label.x + label.w + crate::tokens::SP_S, "label and bar must not overlap");
                assert!(bar.w > 0.0, "the usage bar should remain visible at width {width}");
                assert!(reset.w >= g.measure(reset_text, txt(11.0, 400)).0.ceil());
            }
        }
    }

    #[test]
    fn the_volume_row_pushes_the_lyrics_down_by_its_height() {
        assert_eq!(lyrics_top(false), 70.0);
        assert_eq!(lyrics_top(true), 70.0 + crate::tokens::ISLAND_VOL_GAP + VOL_H);
        assert!(crate::tokens::ISLAND_VOL_GAP >= 8.0, "a gap of at least 8 px above the slider");
    }

    #[test]
    fn elapsed_reads_minutes_then_hours() {
        assert_eq!(elapsed(41.0 * 60.0), "41m");
        assert_eq!(elapsed(8.0 * 3600.0 + 43.0 * 60.0), "8h 43m");
        assert_eq!(elapsed(20.0), "<1m");
    }

    #[test]
    fn working_line_falls_back_to_the_prompt_between_tools() {
        assert_eq!(working_text(&json!({ "tool": "Bash: cargo test", "prompt": "run tests" })), "Bash: cargo test");
        assert_eq!(working_text(&json!({ "tool": "", "prompt": "run tests" })), "Thinking: run tests");
        assert_eq!(working_text(&json!({})), "Working");
    }

    #[test]
    fn subagent_row_drops_the_dot_between_tools() {
        assert_eq!(sub_text(&json!({ "type": "Explore", "tool": "Grep: src" })), "Explore · Grep: src");
        assert_eq!(sub_text(&json!({ "type": "Explore", "tool": "" })), "Explore");
        assert_eq!(sub_text(&json!({ "type": "Explore", "task": "Find the hook code", "tool": "Grep: src" })), "Explore · Find the hook code · Grep: src");
        assert_eq!(sub_text(&json!({ "type": "", "task": "", "tool": "Read: x.rs" })), "Read: x.rs");
    }

    #[test]
    fn idle_card_shows_its_last_prompt_on_a_second_line() {
        let bare = json!({ "state": "idle" });
        let last = json!({ "state": "idle", "prompt": "Summarise yesterday's meeting notes" });
        assert!(!has_second_line(&bare));
        assert!(has_second_line(&last));
        assert_eq!(session_h(&last), session_h(&json!({ "state": "working" })), "the Last line takes the same room as the busy line");
    }

    #[test]
    fn session_spend_shows_only_what_the_agent_sent() {
        assert_eq!(spend_text(&json!({ "ctx": 62.0, "tok": 184000.0, "cost": 1.2 })), "62% ctx · 184k · $1.20");
        assert_eq!(spend_text(&json!({ "tok": 5000.0 })), "5k", "a Codex session has tokens only");
        assert_eq!(spend_text(&Value::Null), "");
    }

    #[test]
    fn agent_block_height_counts_sessions_and_the_more_line() {
        let sess = json!({ "state": "working", "subs": [{ "type": "Plan" }] });
        let idle = json!({ "state": "idle" });
        let three = json!({ "label": "Claude", "usage": {}, "sessions": [sess, idle.clone(), idle.clone()] });
        // header, the lead before the sessions, then a working card (padding, line, busy line, one subagent line, gap),
        // two idle cards (padding, line, gap), then the agent gap
        let idle_card = 2.0 * CARD_PAD + 18.0 + SESS_GAP;
        let work_card = 2.0 * CARD_PAD + 18.0 + (4.0 + lh(12.0)) + (3.0 + lh(11.5)) + SESS_GAP;
        assert_eq!(agent_h(&three, true), 18.0 + SESS_LEAD + work_card + 2.0 * idle_card + AGENT_GAP);
        assert_eq!(agent_h(&three, false), 18.0 + BLOCK_GAP + lh(12.0) + AGENT_GAP, "folded, the sessions give way to one count line");
        let many = json!({ "label": "Claude", "usage": {}, "sessions": vec![idle.clone(); 7] });
        assert_eq!(agent_h(&many, true), 18.0 + SESS_LEAD + 5.0 * idle_card + BLOCK_GAP + lh(12.0) + AGENT_GAP, "only 5 sessions are drawn, then +N more");
        assert_eq!(agents_h(&[], &[]), AGENTS_HEAD + CHIPS_ROW + CHIPS_TO_AGENTS);
        assert_eq!(agents_h(&[json!({ "label": "Claude", "sessions": [] })], &["Claude".to_string()]), AGENTS_HEAD + CHIPS_ROW + CHIPS_TO_AGENTS + 18.0, "no gap under the last agent");
    }

    #[test]
    fn chevron_shows_only_when_a_tap_reveals_a_card() {
        let agents = json!([
            { "label": "Antigravity", "usage": {}, "sessions": [] },
            { "label": "Claude", "sessions": [{ "state": "idle" }, { "state": "done" }] },
            { "label": "Codex", "sessions": [{ "state": "working" }, { "state": "idle" }] }
        ]);
        let list = agents.as_array().unwrap().clone();
        // no chip: idle sessions fold into a count, so Claude has no card to reveal; Codex has its working card
        let quiet = filter_sessions(list.clone(), None);
        let shown: Vec<bool> = quiet.iter().map(has_chevron).collect();
        assert_eq!(shown, vec![false, false, true]);
        assert_eq!(quiet[1]["idle"], 2, "Claude's hidden idle sessions are counted, not drawn");
        // the Idle chip brings Claude's sessions back as cards
        let idle = filter_sessions(list.clone(), Some("idle"));
        assert_eq!([has_chevron(&idle[0]), has_chevron(&idle[1]), has_chevron(&idle[2])], [false, true, true]);
        // a folded agent with only hidden idle sessions stays open, so its hint still draws
        assert!(is_open(&quiet[1], &["Claude".to_string()]));
        assert!(!is_open(&quiet[2], &["Codex".to_string()]));
    }

    #[test]
    fn filter_chips_count_and_cut_the_sessions() {
        let list = json!([
            { "label": "Claude", "sessions": [{ "state": "waiting" }, { "state": "working" }, { "state": "done" }] },
            { "label": "Codex", "sessions": [{ "state": "idle" }] }
        ]);
        let list = list.as_array().unwrap().clone();
        assert_eq!(count_states(&list), (1, 1, 2), "done counts as idle");
        let waiting = filter_sessions(list.clone(), Some("waiting"));
        assert_eq!(waiting[0]["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(waiting[1]["sessions"].as_array().unwrap().len(), 0, "an agent with nothing matching stays, empty");
        let quiet = filter_sessions(list.clone(), None);
        assert_eq!(quiet[0]["sessions"].as_array().unwrap().len(), 2, "no chip: waiting and working stay as cards");
        assert_eq!(quiet[0]["idle"], 1, "the done session folds into a count");
        assert_eq!(quiet[1]["idle"], 1);
        let idle = filter_sessions(list, Some("idle"));
        assert_eq!(idle[0]["sessions"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn the_hand_shows_on_controls_not_on_scroll_areas() {
        let island = Island::new((664.0, 900.0));
        for id in [0, PANEL_SCROLL, CHOICE_SCROLL, LYRICS, ASK_Q, NOTIF_BODY] { assert!(!island.hand(id), "{id} only scrolls"); }
        for id in [PLAY, SEEK, ASK_SEND, TAB, SESSION, NOTIF_OPEN] { assert!(island.hand(id), "{id} is a control"); }
    }

    #[test]
    fn each_tab_shows_its_own_sections_and_asks_stay_out_of_the_tabs() {
        let mut island = Island::new((0.0, 0.0));
        island.tab = 0;
        assert!(island.in_tab(&Sec::Media) && island.in_tab(&Sec::Idle));
        assert!(!island.in_tab(&Sec::Timer(false)) && !island.in_tab(&Sec::Timer(true)) && !island.in_tab(&Sec::Countdown));
        assert!(!island.in_tab(&Sec::Agents(vec![], (0, 0, 0))));
        island.tab = 1;
        assert!(island.in_tab(&Sec::Agents(vec![], (0, 0, 0))) && !island.in_tab(&Sec::Notifs(vec![], 0)));
        assert!(!island.in_tab(&Sec::Countdown));
        island.tab = 2;
        assert!(island.in_tab(&Sec::Notifs(vec![], 0)) && island.in_tab(&Sec::NotifDetail(json!({}))) && !island.in_tab(&Sec::Media));
        island.tab = 3;
        assert!(island.in_tab(&Sec::Clips(vec![], String::new())) && !island.in_tab(&Sec::Media) && !island.in_tab(&Sec::Notifs(vec![], 0)));
        island.tab = TAB_TIMERS;
        assert!(island.in_tab(&Sec::Timer(false)) && island.in_tab(&Sec::Timer(true)) && island.in_tab(&Sec::Countdown));
        assert!(!island.in_tab(&Sec::Media) && !island.in_tab(&Sec::Idle));
        island.tab = TAB_TODO;
        assert!(island.in_tab(&Sec::Todo) && !island.in_tab(&Sec::Countdown) && !island.in_tab(&Sec::Media));
        let send = || Sec::Send(crate::localsend_panel::Panel::new(&Ctx::new(false)));
        assert!(!island.in_tab(&send()));
        island.tab = TAB_FILES;
        assert!(island.in_tab(&send()) && !island.in_tab(&Sec::Todo));
        assert!(!island.in_tab(&Sec::Ask("Question".into())));
    }

    #[test]
    fn a_big_call_counts_the_people_it_cannot_show() {
        let w = crate::tokens::ISLAND_W - 2.0 * PAD;
        assert_eq!(call_grid(3, w), (6, 3, 0));
        assert_eq!(call_grid(12, w), (6, 12, 0));
        assert_eq!(call_grid(30, w), (6, 11, 19));
        assert_eq!(call_h(0, w), call_h(6, w), "an empty call keeps one row, so the buttons don't jump");
        assert_eq!(call_h(7, w), call_h(6, w) + FACE_ROW + crate::tokens::SP_S);
        assert_eq!(call_h(30, w), call_h(12, w));
    }

    #[test]
    fn new_look_says_what_was_applied_and_what_failed() {
        assert_eq!(look_text(&json!({ "ok": true, "name": "Alita", "theme": { "ok": true } })), "New look: Alita");
        assert!(look_text(&json!({ "ok": true, "name": "Alita", "theme": { "ok": false, "error": "no image" } })).contains("no image"));
        assert_eq!(look_text(&json!({ "error": "There are no saved presets." })), "There are no saved presets.");
    }

    #[test]
    fn active_countdown_opens_timers_and_keyboard_wraps_through_the_new_tab() {
        let mut island = Island::new((664.0, 600.0)).with_timer(true);
        let mut cx = Ctx::new(false);
        assert_eq!(island.tab, TAB_TIMERS);
        island.input(Input::Key { vk: 9, ctrl: true, shift: false, alt: false }, &mut cx);
        assert_eq!(island.tab, TAB_TODO);
        island.input(Input::Key { vk: 9, ctrl: true, shift: false, alt: false }, &mut cx);
        assert_eq!(island.tab, TAB_FILES);
        island.input(Input::Key { vk: 9, ctrl: true, shift: false, alt: false }, &mut cx);
        assert_eq!(island.tab, 0);
        island.input(Input::Key { vk: 9, ctrl: true, shift: true, alt: false }, &mut cx);
        assert_eq!(island.tab, TAB_FILES);
        island.input(Input::Key { vk: 9, ctrl: true, shift: true, alt: false }, &mut cx);
        assert_eq!(island.tab, TAB_TODO);
        island.input(Input::Key { vk: 9, ctrl: true, shift: true, alt: false }, &mut cx);
        assert_eq!(island.tab, TAB_TIMERS);
        island.input(Input::Key { vk: 9, ctrl: false, shift: false, alt: false }, &mut cx);
        assert!(island.countdown.editing());
        island.input(Input::Click(TAB, Btn::Left), &mut cx);
        assert!(!island.countdown.editing());
        island.input(Input::Key { vk: 9, ctrl: false, shift: false, alt: false }, &mut cx);
        assert!(!island.countdown.editing());
        island.input(Input::Click(TAB + TAB_TIMERS as u32, Btn::Left), &mut cx);
        assert_eq!(island.tab, TAB_TIMERS);
    }

    #[test]
    fn the_tabs_share_one_row_and_their_labels_fit() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let width = crate::tokens::ISLAND_W - 2.0 * PAD;
        for (k, (label, ..)) in TABS.iter().enumerate() {
            let r = tab_rect(width, k);
            assert!(r.y == 0.0 && r.x + r.w <= width + 0.5);
            assert!((r.x - k as f32 * r.w).abs() < 0.01, "cells neither overlap nor leave a gap");
            assert!(g.measure(label, txt(10.5, 500)).0 <= r.w - TAB_LABEL_ROOM, "{label} fits its cell");
        }
        assert_eq!((badge_text(7), badge_text(99), badge_text(123)), ("7".into(), "99".into(), "99+".into()));
    }

    #[test]
    fn every_tab_shows_record_and_new_look_above_the_tabs() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut cx = Ctx::new(false);
        for (recording, ids) in [(true, vec![REC, LOOK]), (false, vec![LOOK])] {
            cx.cfg = Config::parse(&format!(r#"{{"island":{{"panel":{{"notifications":false,"clipboard":false,"recording":{recording}}}}}}}"#));
            let mut view = Island::new((664.0, 800.0));
            for tab in 0..TABS.len() {
                view.tab = tab;
                let (w, h) = view.size(&g, &cx, 1.0);
                let (pw, ph) = (w.ceil() as u32, h.ceil() as u32);
                let mut px = vec![0u8; (pw * ph * 4) as usize];
                let mut c = Canvas::new(&g, &mut px, pw, ph, 1.0, 0).unwrap();
                view.paint(&mut c, &cx);
                let at = |id: u32| c.hits.iter().find(|h| h.1 == id).map(|h| h.0);
                let tabs = at(TAB).unwrap();
                let shown: Vec<u32> = [REC, LOOK].into_iter().filter(|id| at(*id).is_some_and(|r| r.y + r.h + crate::tokens::SP_S <= tabs.y)).collect();
                assert_eq!(shown, ids, "tab {tab}");
                assert_eq!(at(SEND_REFRESH).is_some(), tab == TAB_FILES, "Find phone is only on Files, tab {tab}");
            }
        }
    }

    #[test]
    fn the_macos_panel_keeps_its_glass_font_and_hits_inside() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut cx = Ctx::new(false);
        cx.cfg = Config::parse(r#"{"desktop":{"coastal":true},"island":{"panel":{"notifications":false,"clipboard":false}}}"#);
        assert!(!Island::new((664.0, 800.0)).with_mac(false).wants_behind());
        let mut view = Island::new((664.0, 800.0)).with_mac(true);
        assert!(view.wants_behind());
        for tab in [0, TAB_TIMERS, TAB_TODO] {
            view.tab = tab;
            let (w, h) = view.size(&g, &cx, 1.0);
            assert_eq!(w, crate::tokens::ISLAND_W + 2.0 * macos::SHADOW);
            let (pw, ph) = (w.ceil() as u32, h.ceil() as u32);
            let mut screen = Pixmap::new(pw, 800).unwrap(); // down to the screen's edge, taller than the panel
            screen.fill(tiny_skia::Color::from_rgba8(200, 60, 20, 255));
            view.behind(Some(screen));
            let mut px = vec![0u8; (pw * ph * 4) as usize];
            let mut c = Canvas::new(&g, &mut px, pw, ph, 1.0, 0).unwrap();
            view.paint(&mut c, &cx);
            for (r, id) in &c.hits { assert!(r.x >= macos::SHADOW && r.x + r.w <= w - macos::SHADOW, "hit {id} leaves the panel: {r:?}"); }
            drop(c);
            let i = ((ph / 2 * pw + macos::SHADOW as u32 + 6) * 4) as usize;
            assert!(px[i] > px[i + 2], "the glass shows the colour behind it, not a solid panel: {:?}", &px[i..i + 4]);
        }
        assert_eq!(cx.theme.c("primary"), crate::conf::Theme::parse("").c("primary"), "the system palette ends with the paint");
    }

    #[test]
    fn a_focus_session_is_counted_up_to_the_long_break() {
        assert_eq!(focus_title("focus", 0, 4), "Focus 1 of 4");
        assert_eq!(focus_title("focus", 5, 4), "Focus 2 of 4");
        assert_eq!(focus_title("focus", 1, 0), "Focus 1 of 1");
        assert_eq!(focus_title("short", 1, 4), "Short break");
    }

    #[test]
    fn focus_and_stopwatch_stay_on_timers_after_pause() {
        assert_eq!(timer_sections(&json!({}), false).count(), 0);
        assert!(matches!(timer_sections(&json!({}), true).next(), Some(Sec::Timer(false))));
        for state in [
            json!({"running": true, "sw": {"running": true}}),
            json!({"left": 52.0, "sw": {"start": 1000.0, "acc": 5000.0}}),
        ] {
            let sections: Vec<_> = timer_sections(&state, false).collect();
            assert!(matches!(sections.as_slice(), [Sec::Timer(false), Sec::Timer(true)]));
        }
    }

    #[test]
    fn a_cut_short_notification_list_reserves_room_for_the_more_chip() {
        let list = vec![json!({"title": "a"}), json!({"title": "b", "body": "x"})];
        assert_eq!(notifs_h(&list, 7) - notifs_h(&list, 0), crate::tokens::ISLAND_GAP + crate::tokens::CHIP_H);
        assert_eq!(notifs_h(&[], 7), notifs_h(&[], 0), "an empty list shows no chip");
    }

    #[test]
    fn lyrics_area_shrinks_to_the_note_when_there_are_no_lyrics() {
        let player = media::Media { id: "Spotify".into(), ..Default::default() };
        let tab = media::Media { id: "chrome".into(), ..Default::default() };
        assert_eq!(Island::lyrics_h_for(&Lyr::Missing, &player), ROW); // the note only
        assert_eq!(Island::lyrics_h_for(&Lyr::Missing, &tab), 0.0); // browser tab: nothing at all
        assert_eq!(Island::lyrics_h_for(&Lyr::Searching, &player), LYR_H);
        assert_eq!(Island::lyrics_h_for(&Lyr::Found(std::sync::Arc::new(Lyrics::Plain(vec![]))), &player), LYR_H);
    }

    #[test]
    fn the_question_gets_all_its_lines_up_to_the_cap() {
        let one = lh(13.0);
        assert_eq!(ask_h(0.0), one, "an empty question still keeps one line");
        assert_eq!(ask_h(one * 3.0), one * 3.0, "a long question is not cut at four lines any more");
        assert_eq!(ask_h(one * 30.0), one * ASK_MAX_LINES, "past the cap it scrolls");
        assert_eq!(ask_section_h(one * 30.0) - ask_section_h(one * ASK_MAX_LINES), 0.0);
        assert!(ask_section_h(one * 3.0) > ask_section_h(one), "the panel grows with the question");
    }

    #[test]
    fn a_clipboard_row_pastes_with_ctrl_v() {
        use windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_KEYUP;
        let k: Vec<(u16, bool)> = paste_keys().iter().map(|i| unsafe { (i.Anonymous.ki.wVk.0, i.Anonymous.ki.dwFlags == KEYEVENTF_KEYUP) }).collect();
        assert_eq!(k, [(0x11, false), (0x56, false), (0x56, true), (0x11, true)]);
    }

    #[test]
    fn the_mic_button_starts_the_same_listening_as_the_hotkey() {
        let mut cx = Ctx::new(false);
        Island::new((0.0, 0.0)).input(Input::Click(ASK_MIC, Btn::Left), &mut cx);
        assert!(matches!(cx.actions.as_slice(), [Action::Command(c)] if c == "buddy listen"), "{}", cx.actions.len());
    }

    #[test]
    fn a_choice_permit_grows_with_its_options_and_adds_its_send_row() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let one = json!({ "kind": "question", "questions": [{ "question": "Which one?", "options": [{ "label": "A" }, { "label": "B" }] }] });
        let described = json!({ "kind": "question", "questions": [{ "question": "Which one?", "options": [{ "label": "A", "description": "the first, with a longer note" }, { "label": "B" }] }] });
        let two = json!({ "kind": "question", "questions": [{ "question": "Which one?", "options": [{ "label": "A" }, { "label": "B" }] }, { "question": "Which two?", "options": [{ "label": "C" }, { "label": "D" }] }] });
        assert!(permit_choice_h(&g, &described, W, 10000.0) > permit_choice_h(&g, &one, W, 10000.0), "a description adds height");
        // head, the question block, the reply box: one single-select question has no Send row
        let q0 = &one["questions"][0];
        assert_eq!(permit_choice_h(&g, &one, W, 10000.0), 26.0 + question_h(&g, q0, W, 1) + PERMIT_GAP + ASK_BOX_H);
        // two questions: each block with its gap, the box, then the Send row (10 px gap and the chip)
        let (q1, q2) = (&two["questions"][0], &two["questions"][1]);
        assert_eq!(permit_choice_h(&g, &two, W, 10000.0), 26.0 + question_h(&g, q1, W, 1) + PERMIT_GAP + question_h(&g, q2, W, 1) + PERMIT_GAP + ASK_BOX_H + 10.0 + 32.0);
        let plan = json!({ "kind": "plan", "plan": "Step one." });
        assert_eq!(permit_choice_h(&g, &plan, W, 10000.0), 26.0 + ask_h(g.measure_wrapped("Step one.", txt(13.0, 400), question_width(W))) + PERMIT_GAP + ASK_BOX_H + 10.0 + 32.0);
        assert_eq!(questions_of(&json!({ "questions": vec![json!({}); 6] })).len(), PERMIT_MAX, "at most PERMIT_MAX questions are drawn");
    }

    #[test]
    fn questions_use_a_grid_only_when_the_column_overflows_and_a_grid_is_shorter() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let short = json!({ "kind": "question", "questions": [{
            "question": "Which layout do you prefer?", "options": [{ "label": "Column" }, { "label": "Grid" }]
        }] });
        let compact = crate::tokens::ISLAND_W;
        assert_eq!(choice_panel_width(&g, &Value::Null, W, 270.0), compact);
        assert_eq!(choice_panel_width(&g, &short, W, 270.0), compact);
        assert_eq!(choice_layout(&g, &short, W, 270.0).0, 1, "extra width alone does not enable a grid");
        let q = json!({ "question": "Which implementation should the agent use?", "options": [
            { "label": "Implement", "description": "Update the layout and check the result at different screen sizes before proceeding." },
            { "label": "Review", "description": "Inspect the current behavior and compare the available options before proceeding." },
            { "label": "Verify", "description": "Check long prompts, wrapped descriptions, scrolling and option selection carefully." },
            { "label": "Keep", "description": "Continue with the existing implementation and retain the current settings for now." }
        ] });
        let long = json!({ "kind": "question", "questions": vec![q.clone(); 4] });
        assert_eq!(choice_panel_width(&g, &long, W, 270.0), W);
        let (cols, grid) = choice_layout(&g, &long, W, 270.0);
        assert_eq!(cols, 2);
        assert!(grid < choice_body_h(&g, &long, W, 1));
        assert_eq!(choice_layout(&g, &long, 360.0, 270.0).0, 1, "narrow screens retain readable option widths");
        assert_eq!(choice_panel_width(&g, &long, W, 10000.0), compact, "roomy screens do not need expansion");
        let medium = json!({ "kind": "question", "questions": [q] });
        let a = choice_body_h(&g, &medium, compact, 1);
        let b = choice_body_h(&g, &medium, W, 1);
        assert!(b < a);
        let limit = (a + b) / 2.0;
        assert_eq!(choice_panel_width(&g, &medium, W, limit), W);
        assert_eq!(choice_layout(&g, &medium, W, limit).0, 1, "widening can be enough without enabling a grid");
        let single = json!({ "kind": "question", "questions": [{ "question": "Explain?", "options": [{ "label": "Continue", "description": "Long description. ".repeat(80) }] }] });
        assert_eq!(choice_layout(&g, &single, W, 20.0).0, 1, "a grid must actually save height");
    }

    #[test]
    fn short_choices_render_as_a_compact_column() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let cx = Ctx::new(false);
        let choice = json!({ "kind": "question", "questions": [{ "question": "Which layout do you prefer?", "options": [
            { "label": "Keep the column", "description": "Use the compact layout for short prompts." },
            { "label": "Expand when needed", "description": "Use a grid when it helps a long prompt fit." }
        ] }] });
        let width = choice_panel_width(&g, &choice, W, 270.0);
        let mut island = Island::new((width + 24.0, 600.0));
        let h = permit_choice_h(&g, &choice, width, 270.0);
        let mut px = vec![0u8; ((width + 24.0) as usize) * 600 * 4];
        let mut c = Canvas::new(&g, &mut px, (width + 24.0) as u32, 600, 1.0, 0).unwrap();
        ui::panel(&mut c, &cx, R::new(12.0, 12.0, width, h + 30.0), crate::tokens::ISLAND_PANEL_R);
        island.permit_choice(&mut c, &cx, 27.0, 27.0, "Claude is asking", &choice);
        let first = c.hits.iter().find(|(_, id)| *id == PERMIT_OPT).unwrap().0;
        let second = c.hits.iter().find(|(_, id)| *id == PERMIT_OPT + 1).unwrap().0;
        assert_eq!(first.x, second.x);
        assert!(second.y >= first.y + first.h + SESS_GAP);
        drop(c);
        for pixel in px.chunks_exact_mut(4) { pixel.swap(0, 2); }
        let path = std::env::temp_dir().join("zor-island-adaptive-column.png");
        let mut encoder = png::Encoder::new(std::fs::File::create(path).unwrap(), (width + 24.0) as u32, 600);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&px).unwrap();
    }

    #[test]
    fn long_choices_keep_the_footer_visible_and_clip_option_hits() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let cx = Ctx::new(false);
        let choice = json!({ "kind": "question", "questions": (0..4).map(|i| json!({
            "header": format!("Question {} of 4", i + 1),
            "question": "How should Claude handle the next implementation step?",
            "options": [
                { "label": "Implement the change", "description": "Update the layout and check the result at different screen sizes." },
                { "label": "Review the approach", "description": "Inspect the current behavior and compare the available options before proceeding." },
                { "label": "Run the checks", "description": "Verify long prompts, wrapped descriptions, scrolling and selection." },
                { "label": "Keep the current behavior", "description": "Continue with the existing implementation for this step." }
            ]
        })).collect::<Vec<_>>() });
        for width in [640.0, 360.0] {
            let mut island = Island::new((width + 24.0, 600.0));
            let h = permit_choice_h(&g, &choice, width, island.max_h * 0.45);
            assert!(h + 54.0 < island.max_h, "reply and Send fit below the scrolling questions");
            let mut px = vec![0u8; ((width + 24.0) as usize) * 600 * 4];
            let mut c = Canvas::new(&g, &mut px, (width + 24.0) as u32, 600, 1.0, 0).unwrap();
            ui::panel(&mut c, &cx, R::new(12.0, 12.0, width, h + 30.0), crate::tokens::ISLAND_PANEL_R);
            island.permit_choice(&mut c, &cx, 27.0, 27.0, "Claude is asking", &choice);
            assert!(island.choice_full > island.choice_view);
            let option = |id| c.hits.iter().find(|(_, i)| *i == id).unwrap().0;
            if choice_layout(&g, &choice, width, island.max_h * 0.45).0 == 2 {
                assert_eq!(option(PERMIT_OPT).y, option(PERMIT_OPT + 1).y);
                assert!(option(PERMIT_OPT + 1).x > option(PERMIT_OPT).x);
            } else {
                assert!(option(PERMIT_OPT + 1).y > option(PERMIT_OPT).y);
            }
            for (r, id) in &c.hits {
                if (PERMIT_OPT..PERMIT_OPT + 16).contains(id) && r.h > 0.0 {
                    assert!(r.y >= 53.0 && r.y + r.h <= 53.0 + island.choice_view);
                }
            }
            let footer = c.hits.iter().find(|(_, id)| *id == ASK_BOX).unwrap().0;
            assert!(footer.y >= 53.0 + island.choice_view);
            drop(c);
            // Keep a render for a batched visual check of both responsive layouts.
            for pixel in px.chunks_exact_mut(4) { pixel.swap(0, 2); }
            let path = std::env::temp_dir().join(format!("zor-island-grid-{}.png", width as u32));
            let mut encoder = png::Encoder::new(std::fs::File::create(path).unwrap(), (width + 24.0) as u32, 600);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().unwrap().write_image_data(&px).unwrap();
            island.choice_scroll.to(island.choice_full, island.choice_full, island.choice_view);
            for _ in 0..1000 { island.choice_scroll.ease(); }
            assert!((island.choice_scroll.y - (island.choice_full - island.choice_view)).abs() < 1.0);
        }
    }

    #[test]
    fn ago_units() {
        assert_eq!(ago(1000.0, 980.0), "now");
        assert_eq!(ago(1000.0, 1000.0 - 125.0), "2m");
        assert_eq!(ago(100000.0, 100000.0 - 7300.0), "2h");
        assert_eq!(ago(1_000_000.0, 1_000_000.0 - 200_000.0), "2d");
    }

    #[test]
    fn pomodoro_toggle() {
        let mut t = json!({ "running": false, "left": null });
        pomo_toggle(&mut t, 90.0, 1000.0);
        assert_eq!((t["running"].clone(), t["endsAt"].as_f64()), (json!(true), Some(91000.0)));
        pomo_toggle(&mut t, 60.0, 31000.0);
        assert_eq!((t["running"].clone(), t["left"].as_f64()), (json!(false), Some(60.0)));
    }

    #[test]
    fn stopwatch_accumulates() {
        let mut t = json!({ "sw": { "running": false, "start": 0, "acc": 500.0 } });
        sw_toggle(&mut t, 1000.0);
        sw_toggle(&mut t, 3000.0);
        assert_eq!(t["sw"]["acc"].as_f64(), Some(2500.0));
    }
}
