//! The app: shared data (`Ctx`), every open window, timers, and jobs from background threads.

use crate::{
    assist,
    bar::{self, Bar, Popup},
    conf::{self, Config, State, Theme, Watched},
    claude_usage, desk, pill, privacy, dock, driveframe, frame, glaze, guides, buddy, gfx::Gfx, gfx::Pixmap, gfx::R, hub, macos, media, menu::{self, Menu}, popup::{self, Pop}, proc, sys, tray, util, viz, weather,
    win::{self, Input, Win, Z},
};
use std::{
    cell::RefCell,
    sync::{atomic::{AtomicIsize, Ordering}, mpsc, Mutex, OnceLock},
};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST},
    System::DataExchange::COPYDATASTRUCT,
    UI::{HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI}, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// The island's toast banner; `open` is what a click on it launches (see bridge/notify.rs open_target), "" for our own.
pub struct Notif { pub app: String, pub text: String, pub until: f64, pub open: String }

impl Notif {
    /// What a click should launch while the banner is still showing.
    pub fn target(n: &Option<Notif>, now: f64) -> Option<&str> {
        n.as_ref().filter(|n| n.until > now && !n.open.is_empty()).map(|n| n.open.as_str())
    }
}
pub struct Osd { pub icon: &'static str, pub value: Option<f32>, pub text: String, pub until: f64 }

/// What views can read (and clicks can change).
pub struct Ctx {
    pub cfg: Config,
    pub theme: Theme,
    pub state: State,
    pub weather: Option<weather::Weather>,
    pub claude: Option<claude_usage::Usage>,
    pub host: String,
    pub cpu: f32,
    pub mem: f32,
    pub disk: f32,
    pub wm: glaze::Wm,
    pub media: Option<media::Media>,
    /// Every media session (players), the current one included.
    pub sessions: Vec<media::Media>,
    pub audio: Option<media::Audio>,
    pub net: Option<sys::Net>,
    pub battery: Option<sys::Battery>,
    pub kb: String,
    pub tray: Vec<tray::Icon>,
    pub notif: Option<Notif>,
    pub osd: Option<Osd>,
    pub countdown: crate::countdown::Countdown,
    /// The agents (`zor-ui.agents`), read by the island and bar drawing. Passed in, so tests don't read the real data file.
    pub agents: Vec<serde_json::Value>,
    /// The apps holding the microphone and camera (polled every tick while the island shows it).
    pub privacy: crate::privacy::Privacy,
    /// Bumped on each clipboard change, so an open island panel refetches its history.
    pub clip_seq: u32,
    /// Bumps whenever any of the above changes; windows repaint on a new version.
    pub ver: u64,
    /// Views animate. False when Windows' Animation effects are off or reducedMotion is set: values snap (anim::animate).
    pub motion: bool,
    /// `--all`: run every ported part even if config.json "native" doesn't list it (side-by-side testing).
    pub all: bool,
    /// What views ask the app to do; drained after every input and job.
    pub actions: Vec<Action>,
}

/// A request from a view (or the bar) to the app.
pub enum Action {
    /// Open the popup `name` (a second call closes it). `mon`: a point (physical px) on the monitor to open on,
    /// else GlazeWM's focused monitor. `at`: where the island panel hangs from (physical px). `pill`: the size of
    /// the island pill it grows out of (physical px).
    Open { name: String, mon: Option<(i32, i32)>, at: Option<(i32, i32)>, pill: Option<(i32, i32)> },
    Close(String),
    /// Shows a folder in the Finder: in its last window, or in a new one.
    Finder { place: Option<std::path::PathBuf>, select: Option<std::path::PathBuf>, new: bool },
    /// Gives popup `.0` an empty input, so it picks up a command that waits for it.
    Poke(String),
    Minimize(String),
    /// Fills part `.1` (x, y, w, h, all 0 to 1) of the screen's free space with popup `.0`. Again: puts it back.
    Fill(String, [f32; 4]),
    /// Pinned popups stay open when focus moves elsewhere.
    TogglePin(String),
    /// Keeps popup `.0` above every window (true) or not (the buddy chat's pin).
    OnTop(String, bool),
    /// A right-click menu at a point (physical px).
    Menu(Vec<menu::Item>, (i32, i32)),
    CloseMenu,
    /// A macOS menu hanging from a point (physical px) of the menu bar.
    MacMenu(Vec<macos::menus::Entry>, (i32, i32), macos::menus::Owner),
    /// Runs a command as if `zorui.exe --open` had sent it ("buddy listen").
    Command(String),
    Dictate(Option<crate::dictation::Focus>, std::sync::Arc<std::sync::atomic::AtomicBool>),
    CopyDictation,
    /// Shows the dock's window previews for an app, or closes them (None).
    Peek(Option<crate::peek::Req>),
}

impl Action {
    pub fn open(name: &str) -> Action { Action::Open { name: name.into(), mon: None, at: None, pill: None } }
}

/// Written to the app's message window by `zorui.exe --open <name>` (WM_COPYDATA dwData).
pub const COPYDATA_ID: usize = 0x3434_4F50;

impl Ctx {
    pub fn new(all: bool) -> Ctx {
        Ctx {
            cfg: Config::parse(""), theme: Theme::parse(""), state: State::load(conf::data_dir().join("state.json")),
            weather: None, claude: None, host: util::hostname(), cpu: 0.0, mem: 0.0, disk: 0.0,
            wm: Default::default(), media: None, sessions: vec![], audio: None, net: None, battery: sys::battery(), kb: String::new(), tray: vec![],
            notif: None, osd: None, countdown: Default::default(), agents: vec![], privacy: Default::default(), clip_seq: 0, ver: 0, motion: true, all, actions: vec![],
        }
    }

    /// True if this app draws `part` ("desktop", "bar", ...).
    pub fn native(&self, part: &str) -> bool {
        (self.all || self.cfg.bool(&format!("native.{part}"))) &&
            (part != "bar" || bar::visible(&self.cfg))
    }
    /// `native` for an open popup's name ("finder-2" follows "finder").
    fn native_pop(&self, name: &str) -> bool { if macos::finder::named(name) { self.native("finder") && macos::finder::on(&self.cfg) } else { self.native(name) } }
    /// The edge the native bar sits on.
    pub fn bar_edge(&self) -> bar::Edge { if self.native("bar") && !macos::on(&self.cfg) { bar::Edge::parse(self.cfg.str("bar.position")) } else { bar::Edge::Top } }
    fn island_shown(&self) -> bool {
        self.native("bar") && bar::island_side(&self.cfg).is_some()
    }
}

const TRAY_FLYOUT: &str = "tray-flyout";

fn contains(r: &RECT, p: POINT) -> bool { p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom }

pub type Job = Box<dyn FnOnce(&mut Ctx) + Send>;
static JOBS: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
static MSG_HWND: AtomicIsize = AtomicIsize::new(0);

/// Runs `job` on the UI thread (from any thread), then repaints what changed.
pub fn post(job: Job) {
    if let Some(tx) = JOBS.get() { let _ = tx.lock().map(|t| t.send(job)); }
    unsafe { let _ = PostMessageW(HWND(MSG_HWND.load(Ordering::Relaxed) as *mut _), WM_APP, WPARAM(0), LPARAM(0)); }
}

fn tick_countdown(cx: &mut Ctx) {
    if cx.countdown.tick(std::time::Instant::now()) {
        cx.ver += 1;
        proc::run_bg(&cx.cfg, "toggles", &["-Action", "timer-done", "-Value", "countdown"]);
    }
}

pub struct App {
    pub g: Gfx,
    pub cx: Ctx,
    pub wins: Vec<Win>,
    bars: Vec<Win>,
    /// The edge `bars` were built for.
    bars_edge: bar::Edge,
    bars_thickness: f32,
    /// Open sidebars / overview / island panel / settings.
    pops: Vec<Pop>,
    /// Closed island panels still shrinking back into the island (see `Win::shrink`).
    closing: Vec<Win>,
    /// The right-click menu (and when it opened).
    menu: Option<(Win, f64)>,
    /// The screen as it was before the open macOS menu, for its glass and for the menus the pointer moves on to.
    mac_back: Option<(RECT, Pixmap)>,
    /// A UTF-16 high surrogate from WM_CHAR waiting for its pair.
    hi: u16,
    /// The focused GlazeWM window id; a change closes unpinned popups (focus moved without a WM_ACTIVATE).
    last_focus: Option<String>,
    /// The bar's hover popup.
    popup: Option<Win>,
    /// Hovered group waiting out the 350 ms delay: (bar index, id, rect).
    pending: Option<(usize, u32, R, String)>,
    shown: Option<(usize, u32)>,
    jobs: mpsc::Receiver<Job>,
    cfg_file: Watched,
    /// Workspaces on the main monitor as last read from config, to rebind GlazeWM when it changes.
    ws_main: Option<u32>,
    theme_file: Watched,
    cpu: util::Cpu,
    netmon: sys::NetMon,
    ticks: u64,
    msg: HWND,
    frame: FrameSchedule,
    /// timeBeginPeriod(1) is active: without it a 16 ms timer fires every 15.6 or 31 ms.
    hires: bool,
    /// Game mode: the windows that were showing when a full-screen app took over (None = shell is live).
    game: Option<Vec<HWND>>,
    /// Consecutive ticks that disagreed with `game`.
    game_votes: u8,
    started: bool,
    countdown_alarm: Option<mpsc::Sender<Option<std::time::Instant>>>,
    _streams: Vec<proc::Stream>,
}

/// Switching needs two ticks in a row (about 2 s) so a flicker of the foreground window doesn't hide the shell.
fn game_vote(suspended: bool, want: bool, votes: u8) -> (bool, u8) {
    if suspended == want { return (false, 0); }
    if votes + 1 >= 2 { (true, 0) } else { (false, votes + 1) }
}

thread_local!(pub static APP: RefCell<Option<App>> = const { RefCell::new(None) });

const TICK: usize = 1;
const FRAME: usize = 2;

/// Frame pacer for views of PACE_MAX ms or faster: while on, one thread posts FRAME on DWM compositions (DwmFlush), so
/// frames land on the screen's refresh instead of on a SetTimer, which fires every 15.6 or 31 ms (a 33 ms timer ran
/// at ~22 fps). Views of 16 ms or faster get every composition; slower ones the composition nearest their interval.
static PACE: (Mutex<u32>, std::sync::Condvar) = (Mutex::new(0), std::sync::Condvar::new());
static PACE_THREAD: OnceLock<()> = OnceLock::new();
const PACE_MAX: u32 = 50;
/// The pacer's last FRAME has not been handled yet. Without this a paint longer than one refresh lets FRAMEs pile up in the
/// queue, and Windows hands those out before any mouse or key message.
static FRAME_SENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FrameSchedule {
    ms: u32,
    paced: bool,
}

impl FrameSchedule {
    fn include(&mut self, animation: u32, poll: u32) {
        for (ms, paced) in [(animation, animation <= PACE_MAX), (poll, false)] {
            if ms != 0 && (self.ms == 0 || ms < self.ms || (ms == self.ms && paced)) {
                *self = Self { ms, paced };
            }
        }
    }
}

/// Paces FRAME at `ms` (0: off).
fn pace_set(ms: u32, msg: HWND) {
    let mut g = lock_pace();
    if *g == ms { return; }
    *g = ms;
    PACE.1.notify_all();
    drop(g);
    if ms > 0 {
        let msg = msg.0 as isize;
        PACE_THREAD.get_or_init(|| {
            std::thread::spawn(move || {
                let mut posted = std::time::Instant::now();
                let mut vsync = std::time::Duration::from_millis(16);
                loop {
                    let ms = {
                        let mut g = lock_pace();
                        while *g == 0 { g = PACE.1.wait(g).unwrap_or_else(|e| e.into_inner()); }
                        *g
                    };
                    let t = std::time::Instant::now();
                    let flushed = unsafe { windows::Win32::Graphics::Dwm::DwmFlush().is_ok() };
                    let elapsed = t.elapsed();
                    let ready = if !flushed || elapsed < std::time::Duration::from_millis(1) {
                        // DWM can return immediately when composition is unavailable.
                        let remaining = std::time::Duration::from_millis(ms as u64).saturating_sub(posted.elapsed());
                        let guard = lock_pace();
                        let (guard, _) = PACE.1.wait_timeout_while(guard, remaining, |current| *current == ms)
                            .unwrap_or_else(|e| e.into_inner());
                        *guard == ms
                    } else {
                        vsync = (vsync * 7 + elapsed) / 8;
                        pace_due(ms, posted.elapsed(), vsync) && *lock_pace() == ms
                    };
                    if ready && !FRAME_SENT.swap(true, Ordering::AcqRel) {
                        posted = std::time::Instant::now();
                        if unsafe { PostMessageW(HWND(msg as *mut _), WM_TIMER, WPARAM(FRAME), LPARAM(0)) }.is_err() { FRAME_SENT.store(false, Ordering::Release); }
                    }
                }
            });
        });
    }
}

/// Whether the composition that just passed is the one nearest `ms` after the last FRAME, `vsync` apart.
fn pace_due(ms: u32, since: std::time::Duration, vsync: std::time::Duration) -> bool {
    ms <= 16 || since + vsync / 2 >= std::time::Duration::from_millis(ms as u64)
}

fn lock_pace() -> std::sync::MutexGuard<'static, u32> { PACE.0.lock().unwrap_or_else(|e| e.into_inner()) }

const HOVER: usize = 3;
/// While the tray flyout is open: watches for a click outside it, the only thing that closes it.
const OUTSIDE: usize = 4;
/// Hides the tray library's stand-in `Shell_TrayWnd` if something shows it (tray.rs).
const GUARD: usize = 5;

impl App {
    pub fn start(all: bool) -> windows::core::Result<()> {
        let pack = conf::pack_dir();
        let g = Gfx::new(&pack.join(r"assets\fonts"), &conf::data_dir())?;
        let (tx, jobs) = mpsc::channel();
        let _ = JOBS.set(Mutex::new(tx));
        win::register(Some(wndproc));
        let msg = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), win::CLASS, windows::core::w!("zor-ui"), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, None, None)?
        };
        unsafe { let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(msg); } // WM_CLIPBOARDUPDATE on every copy
        MSG_HWND.store(msg.0 as isize, Ordering::Relaxed);
        let mut app = App {
            g,
            cx: Ctx { agents: hub::get_json("zor-ui.agents").as_array().cloned().unwrap_or_default(), ..Ctx::new(all) },
            wins: vec![], bars: vec![], bars_edge: bar::Edge::Top, bars_thickness: 0.0, pops: vec![], closing: vec![], menu: None, mac_back: None, hi: 0, last_focus: None, popup: None, pending: None, shown: None, jobs,
            cfg_file: Watched::new(pack.join("config.json")),
            ws_main: None,
            theme_file: Watched::new(pack.join("theme.json")),
            cpu: util::Cpu::new(), netmon: sys::NetMon::default(), ticks: 0, msg, frame: FrameSchedule::default(),
            hires: false, game: None, game_votes: 0, started: false, countdown_alarm: None, _streams: vec![],
        };
        app.reload();
        assist::wake_sync(&app.cx.cfg);
        desk::sync(&mut app);
        buddy::sync(&mut app);
        // an interrupted task with a plan resumes from its next step, or waits for the user (agent::resume_on_start)
        crate::agent::resume_on_start();
        // scheduled requests: one thread that checks every minute (agent::jobs)
        crate::agent::jobs::start();
        // the chat bots (Discord, when built with the feature and enabled in Settings), on their own threads
        crate::messaging::sync();
        crate::discord_call::sync(&app.cx.cfg);
        dock::sync(&mut app);
        frame::sync(&mut app);
        guides::sync(&mut app);
        viz::sync(&mut app);
        app.sync_bars();
        let hide_taskbar = app.cx.cfg.bool("taskbar.hide") || dock::replaces_taskbar(&app.cx);
        crate::log::line(&format!("taskbar: taskbar.hide or the macOS dock is {}", if hide_taskbar { "on, hiding Explorer's taskbar" } else { "off" }));
        tray::sync_taskbar(hide_taskbar, true);
        APP.with_borrow_mut(|a| *a = Some(app));
        unsafe { SetTimer(msg, TICK, 1000, None); SetTimer(msg, GUARD, 300, None); }
        crate::appicon::add(msg);

        std::thread::spawn(|| loop {
            // Weather every 30 min; retry a minute after a failed fetch.
            match weather::fetch() {
                Some(w) => { post(Box::new(move |cx| cx.weather = Some(w))); std::thread::sleep(std::time::Duration::from_secs(1800)); }
                None => std::thread::sleep(std::time::Duration::from_secs(60)),
            }
        });
        // Claude plan usage for Gojo, the bar chip and auto-switch, every 3 min; a failed fetch keeps the last value.
        std::thread::spawn(|| loop {
            let cfg = conf::Config::load();
            if buddy::on() || crate::bridge::claude_acct::wanted(&cfg) {
                if let Some(u) = claude_usage::fetch() { post(Box::new(move |cx| cx.claude = Some(u))); }
                crate::bridge::claude_acct::auto_tick(&cfg);
            }
            std::thread::sleep(std::time::Duration::from_secs(180));
        });
        Ok(())
    }

    /// The bar's data sources, started the first time a native bar shows.
    fn start_bar_sources(&mut self) {
        if self.started { return; }
        self.started = true;
        glaze::start(|wm| post(Box::new(move |cx| cx.wm = wm)));
        crate::rescue::watch();
        media::start_media(|m, all| post(Box::new(move |cx| { cx.media = m; cx.sessions = all; })));
        media::start_audio(|a| post(Box::new(move |cx| osd(cx, a))));
        tray::start(|icons| post(Box::new(move |cx| cx.tray = icons)));
        let cfg = &self.cx.cfg;
        // Each of these is a bridge stream.
        if self.cx.island_shown() || macos::on(cfg) {
            self._streams.extend(proc::stream(cfg, "agents-watch", &[], |line| {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return };
                if let Some(a) = v.get("agents") {
                    hub::set("zor-ui.agents", Some(a.to_string()));
                    let list = a.as_array().cloned().unwrap_or_default();
                    post(Box::new(move |cx| cx.agents = list));
                }
            }));
            self._streams.extend(proc::stream(cfg, "notifications-watch", &[], |line| {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return };
                let n = &v["new"];
                if n.is_null() { return; }
                hub::set("zor-ui.notifLast", Some(n.to_string())); // the full notification: a banner click opens it in the island
                let s = |k: &str| n[k].as_str().unwrap_or("").to_string();
                let (app, text, open) = (s("app"), if s("title").is_empty() { s("body") } else { s("title") }, s("open"));
                post(Box::new(move |cx| {
                    if cx.cfg.get("island.notifications").as_bool() == Some(false) { return; }
                    let secs = cx.cfg.get("island.notifySeconds").as_f64().unwrap_or(5.0);
                    cx.notif = Some(Notif { app, text, until: hub::now_ms() + secs * 1000.0, open });
                }));
            }));
        }
        if cfg.get("wallpaperEngine.follow").as_bool() != Some(false) {
            self._streams.extend(proc::stream(cfg, "we-sync", &[], |_| {})); // re-themes when Wallpaper Engine's wallpaper changes
        }
    }

    pub fn sources_started(&self) -> bool { self.started }

    /// One bar per monitor while config "native" has "bar".
    fn sync_bars(&mut self) { self.place_bars(true) }

    /// `restart_ok`: a bar that moved may restart the app (config changes). A display change rebuilds in place.
    fn place_bars(&mut self, restart_ok: bool) {
        let want = self.cx.native("bar");
        if !want { self.bars.clear(); self.popup = None; return; }
        let (mons, _) = util::monitors();
        // The tray's stand-in Shell_TrayWnd swallows app bar messages once it runs, so a bar built
        // now (moved edge, new monitor) could not reserve its strip: start over in a fresh process.
        let edge = self.cx.bar_edge();
        let thickness = edge.thickness(&self.cx);
        let spot = |m: RECT| { let r = bar::strip(m, edge, (thickness * dpi_scale(m)).round() as i32); (r.left, r.top) };
        let have: Vec<(i32, i32)> = self.bars.iter().map(|b| b.pos()).collect();
        let want: Vec<(i32, i32)> = mons.iter().map(|m| spot(*m)).collect();
        // every config.json change comes here (a hairstyle, a slider): only a bar that must move restarts the app
        if bars_current(&have, &want, self.bars_edge == edge && self.bars_thickness == thickness) { return; }
        // Only bars that existed and moved need a new process. With none at all, building them again is enough;
        // restarting here looped forever (have [] vs want two bars, every pass).
        if restart_ok && self.started && !have.is_empty() { crate::log::line(&format!("bars moved: have {have:?}, want {want:?}, edge {edge:?} was {:?}", self.bars_edge)); return restart(); }
        self.bars_edge = edge;
        self.bars_thickness = thickness;
        let mac = macos::on(&self.cx.cfg);
        if mac { crate::log::line(&format!("macos bar: {thickness}px on {} display(s)", mons.len())); }
        self.bars.clear();
        for (m, (x, y)) in mons.into_iter().zip(want) {
            let mon = (m.left, m.top, m.right - m.left, m.bottom - m.top);
            let view: Box<dyn win::View> = if mac { Box::new(macos::menubar::MenuBar::new(mon)) } else { Box::new(Bar::new(mon, edge, (x, y))) };
            let mut w = match Win::new(view, "Zor UI / bar", x, y, Z::Normal, false) {
                Ok(w) => w,
                Err(e) => { crate::log::line(&format!("bar window failed at {x},{y}: {e}")); continue; }
            };
            w.update(&self.g, &self.cx, true);
            w.move_to(x, y);
            w.show();
            let h = (thickness * w.scale()).round() as i32;
            w.dock(m, edge, h); // after show: the shell ignores app bars that aren't visible yet
            w.move_to(x, y); // in case the shell moved it while docking
            w.pin();
            self.bars.push(w);
        }
        // After docking: the tray's stand-in Shell_TrayWnd (systray-util) catches SHAppBarMessage,
        // and Explorer ignores the app bar messages it forwards.
        self.start_bar_sources();
    }

    /// Re-reads config.json / theme.json if they changed. True if anything did.
    fn reload(&mut self) -> bool {
        let mut changed = false;
        if let Some(t) = self.cfg_file.changed() {
            // A broken config.json keeps the last good settings: parse would give defaults, and the default
            // workspacesMain would rebind GlazeWM and reset keybinds.
            if Config::is_broken(&t) {
                crate::log::line("config.json isn't valid JSON; keeping the last good settings");
            } else {
                let cfg = Config::parse(&t);
                if cfg.get("island") != self.cx.cfg.get("island") || bar::island_side(&cfg) != bar::island_side(&self.cx.cfg) {
                    crate::log::line(&format!("island: settings reloaded (shape {}, placement {}, idle {})",
                        cfg.str("island.shape"), bar::island_side(&cfg).as_deref().unwrap_or("hidden"), cfg.str("island.idle")));
                }
                self.cx.cfg = cfg;
                // a switch in Settings turns a chat bot on or off here, without a restart
                crate::messaging::sync();
                crate::discord_call::sync(&self.cx.cfg);
                self.g.set_font(self.cx.cfg.str("font.family"), self.cx.cfg.get("font.size").as_f64().unwrap_or(1.0) as f32,
                    self.cx.cfg.get("font.weight").as_i64().unwrap_or(0) as i32);
                let m = self.cx.cfg.get("workspacesMain").as_u64().unwrap_or(5) as u32;
                if self.ws_main.is_some_and(|p| p != m) && self.cx.cfg.get("workspacesRebind").as_bool().unwrap_or(true) { glaze::apply_split(m); }
                self.ws_main = Some(m);
                if !cfg!(test) { crate::keymap::apply(&self.cx.cfg); macos::finder::takeover::sync(&self.cx.cfg); macos::finder::explorer::sync(&self.cx.cfg); macos::desktop::sync(&self.cx.cfg); }
                changed = true;
            }
        }
        // Windows' Animation effects switch, read on every reload so a change takes effect without a theme edit
        let mut animate = BOOL(0);
        let system_motion = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&mut animate as *mut BOOL).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() } && animate.as_bool();
        self.cx.motion = crate::anim::animate(!system_motion || self.cx.cfg.bool("wallpaperTheme.reducedMotion"));
        if let Some(t) = self.theme_file.changed() {
            let mut theme = Theme::parse(&t);
            theme.transition_from(&self.cx.theme, self.cx.ver > 0 && self.cx.motion);
            self.cx.theme = theme; changed = true;
        }
        if changed { self.cx.ver += 1; }
        changed
    }

    fn repaint(&mut self) {
        for w in self.wins.iter_mut().chain(self.bars.iter_mut()) { w.update(&self.g, &self.cx, false); }
        if let Some(p) = self.popup.as_mut().filter(|p| p.visible()) { p.update(&self.g, &self.cx, false); }
        self.paint_pops(false);
        self.frames();
    }

    /// Repaints the open popups and re-places any whose size changed (the island panel stays centred under the island).
    fn paint_pops(&mut self, force: bool) {
        for p in self.pops.iter_mut() {
            p.win.update(&self.g, &self.cx, force);
            let px = p.win.size_px();
            if px != p.px {
                p.px = px;
                // a resizable window is placed by the user's drag, not re-centred
                if p.win.view.limits().is_some() { continue; }
                let edge = self.cx.bar_edge();
                let (x, y) = popup::spot_with_bar(&p.name, p.mon, p.win.scale(), px, p.at, edge, edge.thickness(&self.cx));
                p.win.move_to(x, y);
            }
        }
    }

    /// Keeps a fast timer running while any view animates.
    fn frames(&mut self) {
        if self.game.is_some() { return; }
        let mut schedule = FrameSchedule::default();
        for w in self.bars.iter().chain(self.wins.iter()).chain(self.pops.iter().map(|p| &p.win)).chain(self.closing.iter()).chain(self.menu.iter().map(|m| &m.0)) {
            schedule.include(w.animation_ms(), w.view.poll_ms());
        }
        if self.cx.theme.animating() { schedule.include(16, 0); }
        self.set_frame_schedule(schedule);
    }

    fn set_frame_schedule(&mut self, schedule: FrameSchedule) {
        let hires = schedule.paced && schedule.ms <= 16;
        if hires != self.hires {
            unsafe { if hires { windows::Win32::Media::timeBeginPeriod(1); } else { windows::Win32::Media::timeEndPeriod(1); } }
            self.hires = hires;
        }
        if schedule != self.frame {
            pace_set(if schedule.paced { schedule.ms } else { 0 }, self.msg);
            unsafe {
                if schedule.ms > 0 && !schedule.paced { SetTimer(self.msg, FRAME, schedule.ms, None); }
                else { let _ = KillTimer(self.msg, FRAME); }
            }
            self.frame = schedule;
        }
    }

    /// Reads who holds the mic and camera; a new app also gets a few seconds in the island.
    fn privacy_check(&mut self) {
        let cx = &mut self.cx;
        let on = cx.island_shown() && cx.cfg.bool("island.privacy") || cx.native("bar") && macos::on(&cx.cfg);
        let new = if on { privacy::read() } else { Default::default() };
        if new == cx.privacy { return; }
        crate::log::line(&format!("privacy: mic {:?} (from {}), camera {:?}; was mic {:?}, camera {:?}{}", new.mic, if new.mic_from.is_empty() { "-" } else { new.mic_from }, new.cam, cx.privacy.mic, cx.privacy.cam, if on { "" } else { " (island or its privacy dot is off)" }));
        if let Some((icon, text)) = privacy::notice(&cx.privacy, &new) {
            cx.osd = Some(Osd { icon, value: None, text, until: hub::now_ms() + 4000.0 });
        }
        media::MIC_WATCH.store(new.mic.is_some(), std::sync::atomic::Ordering::Relaxed);
        cx.privacy = new;
        cx.ver += 1;
    }

    /// A copy happened: the island peeks at it (unless a password manager marked it private) and an open panel refetches.
    fn clip_changed(&mut self) {
        let cx = &mut self.cx;
        cx.clip_seq = cx.clip_seq.wrapping_add(1);
        cx.ver += 1;
        let on = cx.island_shown() && cx.cfg.get("island.clipboardPeek").as_bool() != Some(false);
        if on && !util::clipboard_private() {
            let text = match util::clipboard_get() {
                Some(t) => crate::island::peek_text(&t),
                None if util::clipboard_has(util::CF_DIB) => "Image copied".to_string(),
                None => String::new(),
            };
            if !text.is_empty() {
                cx.osd = Some(Osd { icon: "content_copy", value: None, text, until: hub::now_ms() + 2500.0 });
            }
        }
    }

    /// Hides the shell while a game (any full-screen app) is in front, and restores it after.
    fn game_check(&mut self) {
        // With a second monitor only the bar on the covered one hides (bars_for_fullscreen); the other keeps working.
        let full = buddy::fullscreen_monitor().is_some();
        if full { crate::lastgame::note(); } // remembered for "open last game", whether or not game mode is on
        let want = self.cx.cfg.bool("autoGameMode") && full && util::monitors().0.len() < 2;
        let (flip, votes) = game_vote(self.game.is_some(), want, self.game_votes);
        self.game_votes = votes;
        if !flip { return; }
        if want { self.suspend() } else { self.resume() }
    }

    fn suspend(&mut self) {
        let names: Vec<String> = self.pops.iter().filter(|p| !macos::finder::named(&p.name)).map(|p| p.name.clone()).collect();
        for n in names { self.close(&n); }
        (self.menu, self.popup, self.pending, self.shown) = (None, None, None, None);
        let hid = self.bars.iter().chain(self.wins.iter()).filter(|w| w.visible()).map(|w| { w.hide(); w.hwnd }).collect();
        self.game = Some(hid);
        self.set_frame_schedule(FrameSchedule::default());
    }

    fn resume(&mut self) {
        let hid = self.game.take().unwrap_or_default();
        for w in self.bars.iter().chain(self.wins.iter()).filter(|w| hid.contains(&w.hwnd)) { w.show(); }
        self.cx.ver += 1;
        self.frames();
    }

    /// Setting "bar.hideFullscreen": a bar hides while an app covers its monitor and comes back after.
    fn bars_for_fullscreen(&mut self) {
        let fs = if self.cx.cfg.bool("bar.hideFullscreen") || self.cx.cfg.bool("autoGameMode") { buddy::fullscreen_monitor() } else { None };
        for b in &self.bars {
            let hide = fs.is_some_and(|m| on_monitor(m, b.rect()));
            if hide == b.visible() { if hide { b.hide() } else { b.show() } }
        }
    }

    fn tick(&mut self) {
        tick_countdown(&mut self.cx);
        self.game_check();
        if self.game.is_some() { return; }
        self.bars_for_fullscreen();
        self.ticks += 1;
        let n = self.ticks;
        if n.is_multiple_of(5) { desk::coastal::recover(self); }
        if n.is_multiple_of(60) {
            crate::perf::name_thread("ui");
            crate::perf::log_heap();
            crate::glass::trim_idle(std::time::Duration::from_secs(30));
            // hand freed pages back to Windows, so Task Manager shows what is really in use
            unsafe { let _ = windows::Win32::System::Threading::SetProcessWorkingSetSize(windows::Win32::System::Threading::GetCurrentProcess(), usize::MAX, usize::MAX); }
        }
        if n.is_multiple_of(60) { crate::social::tick(&self.cx.cfg); } // the daily dev log and release posts
        if n.is_multiple_of(30) { crate::appicon::add(self.msg); } // Explorer forgets it when it restarts
        // hook up coding agents found on the PC: at start (after 2 s), then every 5 minutes for ones installed later
        if (n == 2 || n.is_multiple_of(300)) && self.cx.cfg.get("autoTrackAgents").as_bool() != Some(false) {
            let custom = self.cx.cfg.get("customAgents").clone();
            std::thread::spawn(move || {
                let added = crate::bridge::agent_hook::auto_install(&custom);
                if added.is_empty() { return; }
                let text = format!("Now tracking {}", added.join(", "));
                post(Box::new(move |cx| cx.notif = Some(Notif { app: "Zor UI".into(), text, until: hub::now_ms() + 6000.0, open: String::new() })));
            });
        }
        if n.is_multiple_of(2) && self.reload() {
            assist::wake_sync(&self.cx.cfg);
            desk::sync(self);
            buddy::sync(self);
            pill::sync(self);
            dock::sync(self);
            frame::sync(self);
            guides::sync(self);
            viz::sync(self);
            self.sync_bars();
            let gone: Vec<String> = self.pops.iter().filter(|p| !self.cx.native_pop(&p.name)).map(|p| p.name.clone()).collect();
            for g in gone { self.close(&g); }
        }
        let popups = !self.pops.is_empty();
        let bars = !self.bars.is_empty() || popups;
        let shows = |id: &str| self.wins.iter().any(|w| w.drag_key.as_deref().is_some_and(|k| desk::mac::card_of(k).unwrap_or(k) == id));
        if n.is_multiple_of(3) && (bars || shows("resources")) {
            self.cx.cpu = self.cpu.usage();
            crate::util::set_cpu(self.cx.cpu);
            self.cx.mem = util::memory_usage();
            if shows("resources") || popups { self.cx.disk = util::disk_usage(); }
            self.cx.ver += 1;
        }
        if bars {
            let net_fast = !macos::on(&self.cx.cfg) && bar::layout(&self.cx.cfg).iter().any(|m| m.0 == "netspeed" && m.1 != "hidden");
            if n.is_multiple_of(if net_fast { 2 } else { 5 }) { self.cx.net = self.netmon.sample(); self.cx.ver += 1; }
            if n.is_multiple_of(15) { self.cx.battery = sys::battery(); }
            self.privacy_check();
            if n.is_multiple_of(2) && self.cx.cfg.bool("showKeyboardLayout") { self.cx.kb = sys::keyboard(); }
            // pomodoro phases end here (bar.js renderTimer): whichever bar sees it first announces it
            if let Some(done) = hub::tick(&self.cx.cfg) {
                hub::set("zor-ui.timerDone", Some(done.clone()));
                proc::run_bg(&self.cx.cfg, "toggles", &["-Action", "timer-done", "-Value", &done]);
            }
            // a recording that died mustn't leave its chip behind
            if n.is_multiple_of(15) && hub::get("zor-ui.rec").is_some() {
                let cfg = Config(self.cx.cfg.0.clone());
                std::thread::spawn(move || {
                    if proc::bridge(&cfg, "record", &[])["recording"].as_bool() == Some(false) { hub::set("zor-ui.rec", None); post(Box::new(|_| {})); }
                });
            }
        }
        self.repaint();
    }

    /// Window `i` of the bars, then the other windows (the dock), then the open popups: `popup_check`'s index.
    fn hover_win(&self, i: usize) -> Option<&Win> {
        let j = i.checked_sub(self.bars.len());
        self.bars.get(i).or_else(|| self.wins.get(j?)).or_else(|| self.pops.get(j?.checked_sub(self.wins.len())?).map(|p| &p.win))
    }

    /// Closes the tray flyout on a mouse press anywhere but on it. Focus loss can't do this: the app's
    /// menu or window an icon opens takes focus too.
    fn outside_check(&mut self) {
        let Some(p) = self.pops.iter().find(|p| p.name == TRAY_FLYOUT) else { unsafe { let _ = KillTimer(self.msg, OUTSIDE); } return };
        let down = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } as u16 & 0x8000 != 0);
        let mut pt = POINT::default();
        unsafe { let _ = GetCursorPos(&mut pt); }
        if down && hub::now_ms() - p.armed_at > 300.0 && !contains(&p.win.rect(), pt) { self.close(TRAY_FLYOUT); }
    }

    fn popup_check(&mut self, bi: usize) {
        let hp = self.hover_win(bi).and_then(|b| b.view.hover_popup());
        match hp {
            Some((id, r, tip)) => {
                if self.shown == Some((bi, id)) || self.pending.as_ref().map(|p| (p.0, p.1)) == Some((bi, id)) { return; }
                self.hide_popup();
                self.pending = Some((bi, id, r, tip));
                unsafe { SetTimer(self.msg, HOVER, 350, None); }
            }
            None => self.hide_popup(),
        }
    }

    fn hide_popup(&mut self) {
        self.pending = None;
        self.shown = None;
        if let Some(p) = &self.popup { p.hide(); }
    }

    fn show_popup(&mut self) {
        unsafe { let _ = KillTimer(self.msg, HOVER); }
        let Some((bi, id, r, tip)) = self.pending.take() else { return };
        let Some(bar) = self.hover_win(bi) else { return };
        if bar.view.hover_popup().map(|p| p.0) != Some(id) { return; }
        let s = bar.scale();
        let origin = bar.pos();
        let bar_size = bar.size_px();
        let edge = bar.view.popup_edge().unwrap_or(self.cx.bar_edge());
        if self.popup.is_none() { self.popup = Win::new(Box::new(Popup { id, tip: tip.clone() }), "Zor UI / bar-popup", -32000, -32000, Z::Top, true).ok(); }
        let Some(p) = self.popup.as_mut() else { return };
        p.view = Box::new(Popup { id, tip });
        p.update(&self.g, &self.cx, true);
        let (x, y) = bar::popup_spot(edge, origin, bar_size, r, s, p.size_px());
        p.move_to(x, y);
        p.show();
        p.raise(); // a focused popup (the tray flyout) is topmost too and would hide it
        self.shown = Some((bi, id));
    }

    // ---- popups

    /// Opens the popup `name` natively open again closes it.
    /// `pill` is the island pill's size (physical px) the island panel grows out of.
    pub fn open(&mut self, name: &str, mon: Option<(i32, i32)>, at: Option<(i32, i32)>, pill: Option<(i32, i32)>) {
        // "keybinds" is the Settings window on its Keybinds page
        // the buddy chat is a window like Settings: not on top, and it stays open when focus moves away
        let is_settings = name == "settings" || name == "keybinds" || name == crate::buddy_chat::NAME || macos::finder::named(name);
        let folder = macos::finder::named(name);
        if self.pops.iter().any(|p| p.name == name) {
            if folder { return self.finder(None, None, false); } // a folder window comes to the front, it never toggles
            // a desk card asking Settings for a section while it's open: go there instead of closing it
            if !(is_settings && hub::get(crate::settings::GOTO).is_some()) { self.close(name); }
            return;
        }
        // the click or key that just closed it (focus loss) must not reopen it
        let closed: f64 = hub::get(&format!("zor-ui.closedAt.{name}")).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        if !folder && hub::now_ms() - closed < 600.0 { return; }
        self.start_bar_sources();
        let (mons, _) = util::monitors();
        let pt = mon.or_else(|| self.cx.wm.monitors.iter().find(|m| m.focus).map(|m| (m.x, m.y))).unwrap_or((0, 0));
        let Some(rect) = mons.iter().copied().find(|m| pt.0 >= m.left && pt.0 < m.right && pt.1 >= m.top && pt.1 < m.bottom).or(mons.first().copied()) else { return };
        let s = dpi_scale(rect);
        let area = popup::area(name, (rect.right - rect.left) as f32 / s, (rect.bottom - rect.top) as f32 / s, self.cx.bar_edge());
        let Some(view) = popup::make(name, area, self.cx.countdown.active() && self.cx.cfg.get("island.panel.timer").as_bool() != Some(false)) else { return };
        // Other panels may still be finishing their exits.
        self.closing.retain(|w| w.part_name() != crate::perf::group(&format!("Zor UI / {name}")));
        let Ok(mut w) = Win::new(view, &format!("Zor UI / {name}"), rect.left, rect.top, if is_settings { Z::Normal } else { Z::Top }, false) else { return };
        w.set_focusable(true);
        if macos::finder::named(name) { macos::finder::attach(name, w.hwnd); }
        w.update(&self.g, &self.cx, true);
        let px = w.size_px();
        let edge = self.cx.bar_edge();
        let (mut x, mut y) = popup::spot_with_bar(name, rect, s, px, at, edge, edge.thickness(&self.cx));
        // each new Finder window sits a little lower and to the right, as on macOS
        if macos::finder::named(name) { let step = (24.0 * s) as i32 * (self.pops.iter().filter(|p| macos::finder::named(&p.name)).count() % 6) as i32; (x, y) = (x + step, y + step); }
        w.move_to(x, y);
        if w.view.wants_behind() {
            // the island grows with its tab, so its picture reaches down to the screen's edge
            let size = if name == "island-panel" { (px.0, rect.bottom - y) } else { px };
            w.view.behind(macos::behind(x, y, size));
            w.update(&self.g, &self.cx, true);
        }
        if name == "island-panel" {
            let pill = pill.unwrap_or(((crate::anim::PILL_FALLBACK.0 * s).round() as i32, (crate::anim::PILL_FALLBACK.1 * s).round() as i32));
            w.grow = Some((std::time::Instant::now(), popup::grow_from(self.cx.bar_edge(), at, (x, y), px, pill)));
            w.update(&self.g, &self.cx, true); // the first frame shown is the pill-sized one, not the full panel
        }
        if name != "island-panel" && self.cx.motion {
            w.panel_motion = Some(crate::anim::PanelMotion::open());
            w.update(&self.g, &self.cx, true);
        }
        crate::log::line(&format!("panel open: {name}, motion={}", self.cx.motion));
        w.show();
        w.restart_motion(); // the paints and placing before it took ~60 ms of the 260
        if name == "island-panel" { crate::island::remember_focus(); }
        w.focus();
        w.view.input(Input::Focus(true), &mut self.cx);
        w.update(&self.g, &self.cx, true);
        self.pops.push(Pop { name: name.into(), win: w, mon: rect, at, armed_at: hub::now_ms(), pinned: is_settings || name == TRAY_FLYOUT, px, unzoomed: None });
        if name == TRAY_FLYOUT { unsafe { SetTimer(self.msg, OUTSIDE, 40, None); } }
        self.frames();
    }

    fn finder(&mut self, place: Option<std::path::PathBuf>, select: Option<std::path::PathBuf>, new: bool) {
        if !macos::finder::on(&self.cx.cfg) {
            crate::log::line("finder: it is turned off, opening File Explorer");
            return macos::finder::takeover::explorer(select, place.unwrap_or_else(macos::finder::files::home));
        }
        let (name, open) = macos::finder::route(place, select, new);
        if open.is_none() { return self.open(&name, None, None, None); }
        let Some(p) = self.pops.iter_mut().find(|p| p.name == name) else { return };
        unsafe { if IsIconic(p.win.hwnd).as_bool() { let _ = ShowWindow(p.win.hwnd, SW_RESTORE); } }
        p.win.focus();
        p.win.view.input(Input::Focus(true), &mut self.cx);
        p.win.update(&self.g, &self.cx, true);
    }

    fn fill(&mut self, name: &str, [fx, fy, fw, fh]: [f32; 4]) {
        use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
        let Some(p) = self.pops.iter_mut().find(|p| p.name == name) else { return };
        let (s, i) = (p.win.scale(), p.win.view.inset());
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe { let _ = GetMonitorInfoW(MonitorFromWindow(p.win.hwnd, MONITOR_DEFAULTTONEAREST), &mut m); }
        let mut free = m.rcWork;
        free.bottom = free.bottom.min(m.rcMonitor.bottom - (dock::room(&self.cx) * s) as i32);
        free.top = free.top.max(m.rcMonitor.top + (macos::menubar::height(&self.cx.cfg) * s) as i32);
        let gap = (i * s).round() as i32; // the shadow goes past the screen's free part
        let (w, h) = ((free.right - free.left) as f32, (free.bottom - free.top) as f32);
        let (left, top) = (free.left + (w * fx) as i32, free.top + (h * fy) as i32);
        let full = RECT { left: left - gap, top: top - gap, right: left + (w * fw) as i32 + gap, bottom: top + (h * fh) as i32 + gap };
        let now = p.win.rect();
        let filled = (now.left - full.left).abs() < 3 && (now.top - full.top).abs() < 3 && (now.right - full.right).abs() < 3 && (now.bottom - full.bottom).abs() < 3;
        let to = if filled { p.unzoomed.take().unwrap_or(RECT { left: full.left + 80, top: full.top + 60, right: full.right - 80, bottom: full.bottom - 60 }) } else { p.unzoomed.get_or_insert(now); full };
        crate::log::line(&format!("panel fill: {name}, {}", if filled { "back to its size".into() } else { format!("to {fw} x {fh} of the free space") }));
        p.win.view.resize((to.right - to.left) as f32 / s, (to.bottom - to.top) as f32 / s);
        p.win.move_to(to.left, to.top);
        p.win.update(&self.g, &self.cx, true);
    }

    pub fn close(&mut self, name: &str) {
        if let Some(i) = self.pops.iter().position(|p| p.name == name) {
            let p = self.pops.remove(i);
            macos::finder::detach(name);
            self.hide_popup(); // its tooltip goes with it
            crate::gfx::drop_backdrops();
            hub::set(&format!("zor-ui.closedAt.{name}"), Some(hub::now_ms().to_string()));
            if name == "island-panel" && self.cx.motion {
                // the panel shrinks back into the island, then FRAME drops it
                let mut w = p.win;
                if let Some((t0, from)) = w.grow.take() {
                    // closed mid-grow: shrink from the size it reached, not from the full card
                    let left = crate::anim::GROW_SECS - t0.elapsed().as_secs_f32().min(crate::anim::GROW_SECS);
                    let now = std::time::Instant::now();
                    w.shrink = Some((now.checked_sub(std::time::Duration::from_secs_f32(left)).unwrap_or(now), from));
                    w.set_focusable(false);
                    w.pass_mouse();
                    w.freeze();
                    self.closing.push(w);
                }
            }
            else if self.cx.motion {
                let mut w = p.win;
                if let Some(motion) = w.panel_motion {
                    w.panel_motion = Some(motion.close());
                    w.set_focusable(false);
                    w.pass_mouse();
                    w.freeze();
                    self.closing.push(w);
                }
            }
            crate::log::line(&format!("panel close: {name}, motion={}", self.cx.motion));
            self.frames();
        }
    }

    fn run_actions(&mut self) {
        while !self.cx.actions.is_empty() {
            for a in std::mem::take(&mut self.cx.actions) {
                match a {
                    Action::Open { name, mon, at, pill } => self.open(&name, mon, at, pill),
                    Action::Close(n) => self.close(&n),
                    Action::Finder { place, select, new } => self.finder(place, select, new),
                    Action::Poke(n) => if let Some(p) = self.pops.iter_mut().find(|p| p.name == n) { p.win.view.input(Input::Hover(0), &mut self.cx); p.win.update(&self.g, &self.cx, true); },
                    Action::Minimize(n) => if let Some(p) = self.pops.iter().find(|p| p.name == n) { crate::log::line(&format!("panel minimize: {n}")); unsafe { let _ = ShowWindow(p.win.hwnd, SW_MINIMIZE); } },
                    Action::Fill(n, part) => self.fill(&n, part),
                    Action::TogglePin(n) => if let Some(p) = self.pops.iter_mut().find(|p| p.name == n) { p.pinned = !p.pinned; },
                    Action::OnTop(n, on) => if let Some(p) = self.pops.iter().find(|p| p.name == n) { p.win.set_topmost(on); },
                    Action::Menu(items, at) => self.show_menu(items, at),
                    Action::CloseMenu => self.close_menu(),
                    Action::MacMenu(rows, at, owner) => self.show_mac_menu(rows, at, owner),
                    Action::Command(t) => self.command(&t),
                    Action::Dictate(target, released) => crate::dictation::start(self, target, released),
                    Action::CopyDictation => crate::dictation::copy(self.msg),
                    Action::Peek(r) => crate::peek::apply(self, r),
                }
            }
            self.cx.ver += 1;
            self.paint_pops(true);
        }
    }

    fn show_menu(&mut self, items: Vec<menu::Item>, (px, py): (i32, i32)) {
        let (mons, _) = util::monitors();
        if macos::on(&self.cx.cfg) {
            self.close_menu(); // a fresh picture of the screen for the glass
            return self.show_mac_menu(items.into_iter().map(Into::into).collect(), (px, py), (0, px, py));
        }
        let n = items.len();
        let Some(m) = mons.iter().copied().find(|m| px >= m.left && px < m.right && py >= m.top && py < m.bottom).or(mons.first().copied()) else { return crate::log::line(&format!("menu: not shown, no monitor at {px},{py}")) };
        let mut w = match Win::new(Box::new(Menu::new(items)), "Zor UI / menu", px, py, Z::Top, false) {
            Ok(w) => w,
            Err(e) => return crate::log::line(&format!("menu: window failed: {e}")),
        };
        w.update(&self.g, &self.cx, true);
        // the 12 px shadow margin sits around the card, so the card's corner lands on the pointer
        let (cw, ch) = w.size_px();
        let pad = (12.0 * w.scale()) as i32;
        let (x, y) = ((px - pad).min(m.right - cw).max(m.left), (py - pad).min(m.bottom - ch).max(m.top));
        w.move_to(x, y);
        w.show();
        crate::log::line(&format!("menu: {n} items at {x},{y} ({cw}x{ch} px)"));
        self.menu = Some((w, hub::now_ms()));
        self.frames();
    }

    fn close_menu(&mut self) {
        self.menu = None;
        self.mac_back = None;
        self.cx.ver += 1; // the menu bar unlights its title
        self.frames();
    }

    /// Opens a menu of the macOS bar, or replaces the open one. Its top left corner hangs from (`px`, `py`).
    fn show_mac_menu(&mut self, rows: Vec<macos::menus::Entry>, (px, py): (i32, i32), owner: macos::menus::Owner) {
        let (mons, _) = util::monitors();
        // a right-click menu (0) belongs to a point, a bar's menu to that bar's monitor
        let mine = |m: &&RECT| if owner.0 == 0 { contains(m, POINT { x: px, y: py }) } else { (m.left, m.top) == (owner.1, owner.2) };
        let Some(m) = mons.iter().find(mine).or(mons.first()).copied() else { return crate::log::line("macos menu: not shown, no display") };
        let n = rows.len();
        if self.menu.is_none() || self.mac_back.as_ref().is_none_or(|b| b.0 != m) {
            self.mac_back = macos::behind(m.left, m.top, (m.right - m.left, m.bottom - m.top)).map(|shot| (m, shot));
        }
        let mut view = macos::menus::MacMenu::new(rows, owner);
        let spot = (owner.0 == 0).then(|| {
            // a click on the Dock's or the bar's strip opens the menu beside the strip, as macOS does
            let work = util::work_area(m);
            let room = if contains(&work, POINT { x: px, y: py }) { m } else { work };
            view.context_at(&self.g, (px, py), [room.left, room.top, room.right, room.bottom], dpi_scale(m))
        });
        let mut w = match Win::new(Box::new(view), "Zor UI / menu", px, py, Z::Top, false) {
            Ok(w) => w,
            Err(e) => return crate::log::line(&format!("macos menu: window failed: {e}")),
        };
        w.update(&self.g, &self.cx, true);
        let size = w.size_px();
        let edge = (macos::SHADOW * w.scale()) as i32;
        let (x, y) = spot.unwrap_or(((px - edge).min(m.right - size.0 + edge - 4).max(m.left - edge), py.min(m.bottom - size.1 + edge - 4).max(m.top)));
        w.move_to(x, y);
        if let Some((_, shot)) = &self.mac_back { w.view.behind(macos::crop(shot, x - m.left, y - m.top, size)); }
        w.update(&self.g, &self.cx, true);
        w.show();
        crate::log::line(&format!("macos menu: item {} opened with {n} rows at {x},{y} ({}x{} px)", owner.0, size.0, size.1));
        self.menu = Some((w, hub::now_ms()));
        self.cx.ver += 1;
        self.frames();
    }

    /// The menu never has focus, so a click anywhere outside it, or Esc, is polled for here.
    fn menu_check(&mut self) {
        let Some((w, t)) = &self.menu else { return };
        // bit 0 is "pressed since the last call": a click shorter than the 16 ms poll still counts
        let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) as u16 & 0x8001 != 0 };
        let mut p = POINT::default();
        unsafe { let _ = GetCursorPos(&mut p); }
        let r = w.rect();
        let outside = if macos::menus::open().is_some() {
            // its window is wider than its panels, and the menu bar handles its own clicks
            let s = w.scale();
            !macos::menus::on_panel((p.x - r.left) as f32 / s, (p.y - r.top) as f32 / s) && !self.bars.iter().any(|b| b.visible() && contains(&b.rect(), p))
        } else { !contains(&r, p) };
        let (esc, click) = (down(VK_ESCAPE), down(VK_LBUTTON) | down(VK_RBUTTON) | down(VK_MBUTTON)); // read every poll to reset bit 0
        if esc || (hub::now_ms() - t > 200.0 && outside && click) {
            crate::log::line(&format!("menu: closed by {} after {:.0} ms", if esc { "Esc" } else { "a click outside it" }, hub::now_ms() - t));
            self.close_menu();
        }
    }

    /// A message from `zorui.exe --open <name>`.
    pub fn command(&mut self, text: &str) {
        let voice_shortcut = matches!(text, "buddy listen" | "buddy look") || text.starts_with("buddy listen-in ");
        if voice_shortcut && crate::dictation::active() {
            crate::log::line("dictation: Buddy shortcut ignored while dictation is active");
            return;
        }
        // Live mode in the buddy chat: the hotkey taps its orb (cuts the voice and listens) instead of starting a new request
        if text == "buddy listen" && crate::buddy_chat::live_tap() { return; }
        // Handle screen follow-ups before the general "buddy look" command.
        if text == assist::LOOK_FOLLOW {
            if pill::active() || crate::dictation::active() || assist::busy() || !assist::talking() { crate::log::line("screen talk: follow-up listen skipped, the mic is in use, a request runs, or the conversation ended"); }
            else { pill::open(self); assist::listen_follow(&self.cx.cfg); }
            return;
        }
        if text == "buddy listen" || text.starts_with("buddy look") || text.starts_with("buddy ask ") || text.starts_with("buddy listen-in ") {
            if !assist::enabled(&self.cx.cfg) { assist::say_later("Voice commands are off. Turn them on in Settings, Voice.", 5.0); return; }
            if voice_shortcut && pill::active() { if !assist::press_again(&self.cx.cfg) { assist::cancel(); } return; } // the hotkey toggles
            // the chat window's mic: what is said goes to that chat
            if let Some(conv) = text.strip_prefix("buddy listen-in ") { pill::open(self); assist::listen_into(&self.cx.cfg, false, Some(conv.to_string())); return; }
            if let Some(said) = text.strip_prefix("buddy look ") { assist::ask_look(&self.cx.cfg, said); return; }
            match text.strip_prefix("buddy ask ") { Some(said) => assist::ask(&self.cx.cfg, said), None => { pill::open(self); assist::listen_as(&self.cx.cfg, text == "buddy look") } }
            return;
        }
        if text == "finder new" { self.finder(None, None, true); return; }
        if text == "restart" { glaze::command("wm-reload-config"); restart(); return; }
        if let Some(n) = text.strip_prefix("dock new ").and_then(|n| n.parse().ok()) { return crate::dock::launch_slot(&self.cx, n); }
        if let Some(n) = text.strip_prefix("dock ").and_then(|n| n.parse().ok()) { return crate::dock::activate_slot(&self.cx, n); }
        if let Some(n) = text.strip_prefix("open ").filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')) {
            self.open(n, None, None, None);
            self.run_actions();
        }
    }

    /// Keys, text and focus for a window with keyboard focus; true if `msg` was one of those.
    fn keys(&mut self, i: Option<usize>, pop: Option<usize>, msg: u32, wp: WPARAM) -> bool {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) < 0 };
        let ev = match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => Input::Key { vk: wp.0 as u32, ctrl: down(VK_CONTROL), shift: down(VK_SHIFT), alt: down(VK_MENU) },
            WM_CHAR => {
                let u = wp.0 as u16;
                let ch = match u {
                    0xD800..=0xDBFF => { self.hi = u; return true; }
                    0xDC00..=0xDFFF => char::decode_utf16([self.hi, u]).next().and_then(Result::ok),
                    _ => char::from_u32(u as u32),
                };
                match ch { Some(c) if !c.is_control() => Input::Char(c), _ => return true }
            }
            WM_ACTIVATE => Input::Focus(wp.0 & 0xFFFF != 0),
            _ => return false,
        };
        let w = match (i, pop) { (Some(i), _) => &mut self.wins[i], (_, Some(p)) => &mut self.pops[p].win, _ => return true };
        if !w.selection_key(&ev) { w.view.input(ev, &mut self.cx); }
        w.update(&self.g, &self.cx, true);
        true
    }

    fn pop_msg(&mut self, pi: usize, msg: u32, wp: WPARAM, lp: LPARAM) {
        let name = self.pops[pi].name.clone();
        let countdown = self.cx.countdown;
        let hover = self.pops[pi].win.hovered();
        match msg {
            WM_KEYDOWN if wp.0 == 0x1B && !self.pops[pi].win.view.captures_esc() => { self.close(&name); return; }
            // Space still held from opening it: bit 30 marks a repeat, and only a new press closes it
            WM_KEYDOWN if wp.0 == 0x20 && lp.0 & (1 << 30) != 0 && name == macos::QUICK => return,
            WM_ACTIVATE if wp.0 & 0xFFFF == 0 => {
                let p = &self.pops[pi];
                if !p.pinned && hub::now_ms() - p.armed_at > 500.0 { self.close(&name); return; }
                self.keys(None, Some(pi), msg, wp);
            }
            WM_DPICHANGED => {}
            _ => if !self.keys(None, Some(pi), msg, wp) {
                self.pops[pi].win.mouse(msg, wp, lp, &mut self.cx);
                // popups with tooltips (the tray flyout) ask for them like the bar does
                if !matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) { self.popup_check(self.bars.len() + self.wins.len() + pi); }
            },
        }
        // Pointer moves and the wheel arrive many times per screen refresh, so they share one paint on the next one, and a
        // move that changed nothing costs none. A resize paints now: its window has already moved.
        let win = &mut self.pops[pi].win;
        if matches!(msg, WM_MOUSEMOVE | win::WM_MOUSELEAVE | WM_MOUSEWHEEL) && !win.resizing() && self.cx.countdown == countdown {
            if msg == WM_MOUSEWHEEL || win.holding() || win.hovered() != hover { win.soon(); }
            return self.frames();
        }
        self.cx.ver += 1;
        // Timer controls also update the compact island immediately.
        if self.cx.countdown != countdown {
            let deadline = self.cx.countdown.deadline();
            if deadline != countdown.deadline() {
                if deadline.is_some() && self.countdown_alarm.is_none() {
                    match crate::countdown::alarm(|| post(Box::new(tick_countdown))) {
                        Ok(alarm) => self.countdown_alarm = Some(alarm),
                        Err(e) => crate::log::line(&format!("island timer: could not start the deadline worker, using the periodic tick: {e}")),
                    }
                }
                if self.countdown_alarm.as_ref().is_some_and(|alarm| alarm.send(deadline).is_err()) {
                    crate::log::line("island timer: deadline worker stopped, using the periodic tick");
                    self.countdown_alarm = None;
                }
            }
            for bar in &mut self.bars { bar.update(&self.g, &self.cx, false); }
        }
        self.paint_pops(true);
        self.frames();
    }

    fn on(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
        self.dispatch(hwnd, msg, wp, lp);
        self.run_actions();
    }

    fn dispatch(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
        if hwnd == self.msg {
            match (msg, wp.0) {
                (WM_TIMER, TICK) => self.tick(),
                (WM_TIMER, GUARD) => {
                    if let Some(front) = tray::guard_standin() { crate::log::line(&format!("tray stand-in window was shown; hid it (window in front: {front:?})")); }
                    let hide = self.cx.cfg.bool("taskbar.hide") || dock::replaces_taskbar(&self.cx);
                    tray::sync_taskbar(hide, false);
                    crate::taskband::keep(dock::enabled(&self.cx));
                    if !hide { if let Some(front) = tray::raise_taskbar() { crate::log::line(&format!("taskbar lost topmost; raised it (window in front: {front:?})")); } }
                }
                (WM_TIMER, FRAME) => {
                    if self.frame.ms == 0 { return; }
                    if self.cx.theme.advance() { self.cx.ver += 1; }
                    let now = std::time::Instant::now();
                    for w in self.bars.iter_mut().chain(self.wins.iter_mut()).chain(self.pops.iter_mut().map(|p| &mut p.win)) {
                        w.update_frame(&self.g, &self.cx, now);
                    }
                    // a closing panel repaints every frame (its key doesn't change while it shrinks), then goes
                    for w in self.closing.iter_mut() { w.draw(&self.g, &self.cx, true, true); }
                    self.closing.retain(|w| self.cx.motion && !w.shrunk());
                    self.menu_check();
                    self.frames();
                }
                (WM_TIMER, HOVER) => self.show_popup(),
                (WM_TIMER, OUTSIDE) => self.outside_check(),
                (WM_CLIPBOARDUPDATE, _) => self.clip_changed(),
                (crate::appicon::CALLBACK, _) => match lp.0 as u32 & 0xFFFF {
                    WM_LBUTTONUP => self.open("settings", None, None, None),
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        let mut p = POINT::default();
                        unsafe { let _ = GetCursorPos(&mut p); }
                        self.show_menu(vec![
                            menu::Item::new("settings", "Settings", |cx| cx.actions.push(Action::open("settings"))),
                            menu::Item::new("visibility", "Recover hidden windows", |_| { std::thread::spawn(|| { crate::log::line(&format!("rescue: uncloaked {} windows", crate::rescue::uncloak_all())); }); }),
                            menu::Item::new("restart_alt", "Restart", |_| restart()),
                            menu::Item::new("close", "Quit", |_| quit(false)),
                        ], (p.x, p.y));
                    }
                    _ => {}
                },
                (WM_APP, _) => {
                    while let Ok(job) = self.jobs.try_recv() { job(&mut self.cx); }
                    driveframe::sync(self); // the border while the buddy drives
                    crate::highlight::sync(self); // the box around what screen help points at
                    self.cx.ver += 1;
                    // GlazeWM moved focus to another window: popups opened by a shortcut may never get a WM_ACTIVATE to lose
                    let focus = self.cx.wm.windows.iter().find(|w| w.focus).map(|w| w.id.clone());
                    if focus != self.last_focus {
                        if self.menu.is_some() { crate::log::line(&format!("menu: closed, GlazeWM focus moved from {:?} to {:?}", self.last_focus, focus)); }
                        self.last_focus = focus;
                        if self.menu.is_some() { self.close_menu(); }
                        let stale: Vec<String> = self.pops.iter().filter(|p| !p.pinned && hub::now_ms() - p.armed_at > 500.0).map(|p| p.name.clone()).collect();
                        for n in stale { self.close(&n); }
                    }
                    self.repaint();
                }
                _ => {}
            }
            return;
        }
        if msg == WM_DISPLAYCHANGE {
            crate::log::line(&format!("display changed: {} bars", self.bars.len()));
            // Bars stay up unless their monitor spots moved: a rebuild is what flickered on each fullscreen switch.
            self.pops.retain(|p| macos::finder::named(&p.name)); // a folder window is the user's, a panel is not
            self.place_bars(false);
            desk::sync(self);
            dock::sync(self);
            return;
        }
        if let Some((w, _)) = self.menu.as_mut().filter(|m| m.0.hwnd == hwnd) {
            w.mouse(msg, wp, lp, &mut self.cx);
            w.update(&self.g, &self.cx, false);
            return;
        }
        if let Some(pi) = self.pops.iter().position(|p| p.win.hwnd == hwnd) { self.pop_msg(pi, msg, wp, lp); return; }
        if let Some(i) = self.wins.iter().position(|w| w.hwnd == hwnd) { if self.keys(Some(i), None, msg, wp) { return; } }
        if let Some(bi) = self.bars.iter().position(|w| w.hwnd == hwnd) {
            match msg {
                WM_DPICHANGED => self.bars[bi].update(&self.g, &self.cx, true),
                // shortcut: ABN_POSCHANGED / ABN_FULLSCREENAPP are ignored; re-docking on them can loop through the shell
                win::WM_APPBAR => {}
                _ => {
                    if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) { self.hide_popup(); } // a click opens a sidebar instead
                    let before = self.cx.ver;
                    self.bars[bi].mouse(msg, wp, lp, &mut self.cx);
                    if !matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) { self.popup_check(bi); }
                    if self.cx.ver != before || matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEWHEEL) { self.cx.ver += 1; }
                    // only this bar changed: repainting every window on each pointer move is what made
                    // the whole desktop feel sluggish
                    self.bars[bi].update(&self.g, &self.cx, false);
                    self.paint_pops(false);
                    self.frames();
                }
            }
            return;
        }
        let Some(i) = self.wins.iter().position(|w| w.hwnd == hwnd) else { return };
        match msg {
            WM_DPICHANGED => self.wins[i].update(&self.g, &self.cx, true),
            _ => {
                let click = matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN);
                if click { self.hide_popup(); }
                if self.wins[i].mouse(msg, wp, lp, &mut self.cx) {
                    if let Some(k) = self.wins[i].drag_key.clone() { let p = self.wins[i].pos(); desk::save_pos(&mut self.cx, &k, p); macos::stacks::sync(self); return; }
                }
                if !click { self.popup_check(self.bars.len() + i); }
                if self.wins[i].drag_key.is_some() { guides::refresh(self); }
                // a click repaints at once: the buddy's bubble and hop change no key the frame check reads
                let up = matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_LBUTTONDBLCLK);
                self.wins[i].update(&self.g, &self.cx, up);
                self.frames(); // a wheel may have started a scroll glide
            }
        }
    }
}

/// watchAudio() in bar.js: a volume or mic change shows its level for a moment.
fn osd(cx: &mut Ctx, a: media::Audio) {
    if let Some(prev) = cx.audio {
        let mic = prev.mic_muted != a.mic_muted;
        let island = cx.island_shown();
        let on = |k: &str| cx.cfg.get(&format!("island.{k}")).as_bool() != Some(false);
        let changed = mic || prev.muted != a.muted || prev.volume.round() != a.volume.round();
        if changed && (!island || on(if mic { "mic" } else { "volume" })) {
            let secs = if island { cx.cfg.get("island.osdSeconds").as_f64().unwrap_or(2.0) } else { 1.8 };
            let until = hub::now_ms() + secs * 1000.0;
            let m = a.mic_muted == Some(true);
            cx.osd = Some(if mic {
                Osd { icon: if m { "mic_off" } else { "mic" }, value: None, text: if m { "Microphone muted" } else { "Microphone on" }.into(), until }
            } else {
                Osd { icon: bar::volume_icon(Some(&a)), value: Some(if a.muted { 0.0 } else { a.volume }), text: if a.muted { "Muted".into() } else { format!("{}%", a.volume.round()) }, until }
            });
        }
    }
    cx.audio = Some(a);
}

/// DPI scale of the monitor `r` is (GetDpiForMonitor, so it's right before any window exists there).
/// PowerShell command that starts `exe` again after the old process has gone.
fn restart_script(exe: &str) -> String { format!("Start-Sleep 1; Start-Process -FilePath '{}' -WindowStyle Hidden", exe.replace('\'', "''")) }

/// True when the bars on screen (`have`: their positions) are the ones wanted (`want`) on the same edge.
fn bars_current(have: &[(i32, i32)], want: &[(i32, i32)], same_edge: bool) -> bool {
    same_edge && have.len() == want.len() && want.iter().all(|w| have.contains(w))
}

/// Exits zorui; with `glaze`, asks GlazeWM to exit first and waits up to 2 s for it to go.
pub fn quit(glaze: bool) {
    crate::log::line(&format!("quit: requested (glazewm too: {glaze}, linked: {})", crate::glaze::connected()));
    if glaze {
        if crate::glaze::connected() {
            crate::glaze::command("wm-exit");
            let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while crate::glaze::connected() && std::time::Instant::now() < until { std::thread::sleep(std::time::Duration::from_millis(50)); }
            crate::log::line(if crate::glaze::connected() { "quit: glazewm still linked after 2 s, exiting zorui anyway" } else { "quit: glazewm exited" });
        } else {
            crate::log::line("quit: glazewm not linked, nothing to exit");
        }
    }
    crate::tray::show_taskbar("quit");
    crate::taskband::release("quit");
    crate::appicon::remove(HWND(MSG_HWND.load(Ordering::Relaxed) as *mut _));
    crate::voice::shutdown();
    crate::log::line("quit: zorui exiting");
    std::process::exit(0);
}

/// Starts a new zorui and exits this one (once, however many messages ask).
#[track_caller]
pub(crate) fn restart() {
    use std::{os::windows::process::CommandExt, sync::atomic::AtomicBool};
    static GOING: AtomicBool = AtomicBool::new(false);
    if GOING.swap(true, Ordering::SeqCst) { return; }
    crate::log::line(&format!("restarting, requested at {}", std::panic::Location::caller()));
    let Ok(exe) = std::env::current_exe() else { GOING.store(false, Ordering::SeqCst); return };
    let spawned = std::process::Command::new("powershell").args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &restart_script(&exe.to_string_lossy())])
        .creation_flags(0x0800_0000).spawn();
    if spawned.is_ok() {
        crate::appicon::remove(HWND(MSG_HWND.load(Ordering::Relaxed) as *mut _));
        crate::voice::shutdown(); crate::mcp_user::shutdown();
        crate::taskband::release("restart");
        // not process::exit: its cleanup drops the windows, whose handlers panic on the already destroyed thread-locals (a crash report each restart)
        unsafe { let _ = windows::Win32::System::Threading::TerminateProcess(windows::Win32::System::Threading::GetCurrentProcess(), 0); }
        std::process::exit(0);
    }
    GOING.store(false, Ordering::SeqCst);
}

/// True if the middle of `w` is on monitor `m`.
fn on_monitor(m: RECT, w: RECT) -> bool {
    let (x, y) = ((w.left + w.right) / 2, (w.top + w.bottom) / 2);
    x >= m.left && x < m.right && y >= m.top && y < m.bottom
}

pub fn dpi_scale(r: RECT) -> f32 {
    let (mut x, mut y) = (96u32, 96u32);
    unsafe {
        let m = MonitorFromPoint(POINT { x: r.left + 1, y: r.top + 1 }, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    x as f32 / 96.0
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if (windows::Win32::UI::WindowsAndMessaging::WM_USER..0x8000).contains(&msg) && crate::taskband::is_band(hwnd) { return crate::taskband::on_msg(msg, wp, lp); }
    if msg == WM_NCHITTEST && buddy::owns_window(hwnd) {
        // Both windows belong to this thread. Let the bar receive input through the Buddy's sprite.
        let point = POINT { x: lp.0 as i16 as i32, y: (lp.0 >> 16) as i16 as i32 };
        let over_island = APP.with(|a| a.try_borrow().ok().is_some_and(|a| {
            a.as_ref().is_some_and(|app| app.bars.iter().any(|bar| bar.contains_screen_hit(point, bar::ISLAND)))
        }));
        if over_island { return LRESULT(HTTRANSPARENT as isize); }
    }
    if let Some(r) = win::early(hwnd, msg, wp, lp) { return r; }
    if crate::dock::is_shell_msg(msg) { crate::dock::shell_event(wp.0, lp.0); return LRESULT(0); }
    if msg == WM_COPYDATA {
        let cds = &*(lp.0 as *const COPYDATASTRUCT);
        if cds.dwData == COPYDATA_ID && !cds.lpData.is_null() {
            let text = String::from_utf8_lossy(std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize)).into_owned();
            APP.with(|a| if let Ok(mut a) = a.try_borrow_mut() { if let Some(app) = a.as_mut() { app.command(&text); } });
            return LRESULT(1);
        }
    }
    const MOUSE: [u32; 11] = [WM_DROPFILES, WM_MOUSEMOVE, win::WM_MOUSELEAVE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_LBUTTONDBLCLK, WM_MOUSEWHEEL];
    let ours = |m: u32| MOUSE.contains(&m) || matches!(m, WM_TIMER | WM_APP | WM_CLIPBOARDUPDATE | win::WM_APPBAR | crate::appicon::CALLBACK | WM_KEYDOWN | WM_CHAR);
    if ours(msg) || matches!(msg, WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SYSKEYDOWN | WM_ACTIVATE) {
        // try_borrow: a call made while handling a message (SetWindowPos, DestroyWindow) can re-enter here
        APP.with(|a| if let Ok(mut a) = a.try_borrow_mut() { if let Some(app) = a.as_mut() { app.on(hwnd, msg, wp, lp); } });
        // also when the app was busy and skipped it, else no frame would ever come again
        if msg == WM_TIMER && wp.0 == FRAME { FRAME_SENT.store(false, Ordering::Release); }
        // a drag out of the Finder runs its own message loop, so it starts with the app free; the button's release went to it
        if msg == WM_MOUSEMOVE && macos::finder::carry(hwnd) { APP.with(|a| if let Ok(mut a) = a.try_borrow_mut() { if let Some(app) = a.as_mut() { app.on(hwnd, WM_LBUTTONUP, WPARAM(0), LPARAM(-1)); } }); }
        if ours(msg) { return LRESULT(0); }
    }
    // the Dock and Alt+Tab close a Finder window this way
    if msg == WM_CLOSE && macos::finder::is_window(hwnd.0 as isize) {
        let h = hwnd.0 as isize;
        post(Box::new(move |cx| if let Some(n) = macos::finder::name_of(h) { cx.actions.push(Action::Close(n)); }));
        return LRESULT(0);
    }
    // Alt+F4 on any other panel: Windows would destroy it while the app still counts it as open
    if msg == WM_CLOSE {
        let closed = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| {
            let app = a.as_mut()?;
            let name = app.pops.iter().find(|p| p.win.hwnd == hwnd)?.name.clone();
            app.close(&name);
            Some(())
        }));
        if closed.is_some() { return LRESULT(0); }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

#[cfg(test)]
mod tests {
    #[test]
    fn frame_updates_skip_static_windows_and_keep_polling_and_animation_live() {
        use super::*;
        use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

        #[derive(Default)]
        struct State {
            key: Cell<u32>,
            checks: Cell<u32>,
            paints: Cell<u32>,
            animation: Cell<u32>,
            poll: Cell<u32>,
        }
        struct Probe(Rc<State>);
        impl win::View for Probe {
            fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { (16.0, 16.0) }
            fn key(&self, _: &Ctx) -> String {
                self.0.checks.set(self.0.checks.get() + 1);
                self.0.key.get().to_string()
            }
            fn paint(&mut self, _: &mut crate::gfx::Canvas, _: &Ctx) {
                self.0.paints.set(self.0.paints.get() + 1);
            }
            fn frame_ms(&self) -> u32 { self.0.animation.get() }
            fn poll_ms(&self) -> u32 { self.0.poll.get() }
        }

        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        win::register(Some(wndproc));
        let g = Gfx::new(&conf::pack_dir().join("assets/fonts"), &std::env::temp_dir()).unwrap();
        let mut cx = Ctx::new(false);
        let state = Rc::new(State::default());
        let mut w = Win::new(Box::new(Probe(state.clone())), "Zor UI / frame test", 0, 0, win::Z::Normal, true).unwrap();
        w.update(&g, &cx, true);
        assert!(!w.visible());
        w.update_frame(&g, &cx, Instant::now());
        assert_eq!((state.checks.get(), state.paints.get()), (1, 1));

        cx.ver += 1;
        w.update_frame(&g, &cx, Instant::now());
        assert_eq!(state.paints.get(), 2);

        state.poll.set(50);
        w.update_frame(&g, &cx, Instant::now());
        assert_eq!((state.checks.get(), state.paints.get()), (3, 2));
        state.key.set(1);
        w.update_frame(&g, &cx, Instant::now());
        assert_eq!(state.paints.get(), 3);

        state.poll.set(0);
        state.animation.set(16);
        w.update_frame(&g, &cx, Instant::now() + Duration::from_millis(16));
        assert_eq!(state.paints.get(), 4);

        // `soon` paints once on the next refresh, however many messages asked
        state.animation.set(0);
        for _ in 0..5 { w.soon(); }
        assert_eq!(w.animation_ms(), win::SMOOTH);
        w.update_frame(&g, &cx, Instant::now());
        w.update_frame(&g, &cx, Instant::now());
        assert_eq!((state.paints.get(), w.animation_ms()), (5, 0));

        // opening: one paint, then its frames move that picture; new data still paints
        cx.motion = true;
        w.panel_motion = Some(crate::anim::PanelMotion::open());
        w.update(&g, &cx, true);
        for _ in 0..3 { w.update_frame(&g, &cx, Instant::now()); }
        assert_eq!((state.paints.get(), w.animation_ms()), (6, win::SMOOTH));
        state.key.set(2);
        w.update_frame(&g, &cx, Instant::now());
        assert_eq!(state.paints.get(), 7);
        std::thread::sleep(Duration::from_millis(260));
        w.update_frame(&g, &cx, Instant::now());
        assert_eq!((state.paints.get(), w.animation_ms()), (8, 0), "painted for real once it has arrived, then still");

        // closing: never painted again, even when its data changes
        w.panel_motion = w.panel_motion.map(|m| m.close());
        w.freeze();
        cx.ver += 1;
        for _ in 0..3 { w.draw(&g, &cx, true, true); }
        assert_eq!(state.paints.get(), 8);
    }

    #[test]
    fn polling_alone_does_not_start_the_compositor_pacer() {
        use super::FrameSchedule;
        let mut schedule = FrameSchedule::default();
        schedule.include(0, 50);
        schedule.include(100, 0);
        assert_eq!(schedule, FrameSchedule { ms: 50, paced: false });
        schedule.include(50, 0);
        assert_eq!(schedule, FrameSchedule { ms: 50, paced: true });
        schedule.include(16, 50);
        assert_eq!(schedule, FrameSchedule { ms: 16, paced: true });
    }

    #[test]
    fn the_pacer_runs_33_ms_views_at_30_fps() {
        let fps = |ms: u32, hz: f64| {
            let v = std::time::Duration::from_secs_f64(1.0 / hz);
            let (mut since, mut n) = (std::time::Duration::ZERO, 0);
            for _ in 0..hz as usize { since += v; if super::pace_due(ms, since, v) { n += 1; since = std::time::Duration::ZERO; } }
            n
        };
        assert_eq!(fps(16, 144.0), 144);
        assert!((28..=30).contains(&fps(33, 144.0)), "{}", fps(33, 144.0));
        assert_eq!(fps(33, 60.0), 30);
        assert_eq!(fps(50, 60.0), 20);
    }

    #[test]
    fn click_inside_or_outside_a_window() {
        use windows::Win32::Foundation::{POINT, RECT};
        let r = RECT { left: -100, top: 10, right: 50, bottom: 60 };
        let at = |x, y| super::contains(&r, POINT { x, y });
        assert!(at(-100, 10) && at(49, 59)); // edges inside
        assert!(!at(50, 30) && !at(0, 60) && !at(-101, 30) && !at(0, 9)); // right and bottom edges are outside
    }

    #[test]
    fn banner_click_target() {
        let n = |until: f64, open: &str| Some(super::Notif { app: "a".into(), text: "t".into(), until, open: open.into() });
        assert_eq!(super::Notif::target(&n(5000.0, "ms-phone:x"), 1000.0), Some("ms-phone:x"));
        assert_eq!(super::Notif::target(&n(500.0, "ms-phone:x"), 1000.0), None); // expired
        assert_eq!(super::Notif::target(&n(5000.0, ""), 1000.0), None); // our own banner
        assert_eq!(super::Notif::target(&None, 1000.0), None);
    }

    #[test]
    fn game_mode_needs_two_agreeing_ticks() {
        assert_eq!(super::game_vote(false, true, 0), (false, 1));
        assert_eq!(super::game_vote(false, true, 1), (true, 0));
        assert!(super::game_vote(false, true, 1).0 && super::game_vote(false, false, 1) == (false, 0), "a flicker resets the count");
        assert_eq!(super::game_vote(true, false, 1), (true, 0));
        assert_eq!(super::game_vote(true, true, 1), (false, 0));
    }

    #[test]
    fn a_bar_belongs_to_the_monitor_it_sits_on() {
        let r = |l, t, rt, b| windows::Win32::Foundation::RECT { left: l, top: t, right: rt, bottom: b };
        let (left, right) = (r(-1920, 0, 0, 1080), r(0, 0, 1080, 1920));
        assert!(super::on_monitor(left, r(-1920, 1024, 0, 1080)));
        assert!(!super::on_monitor(right, r(-1920, 1024, 0, 1080)));
        assert!(super::on_monitor(right, r(1012, 0, 1080, 1920)));
    }

    #[test]
    fn unchanged_bars_do_not_restart_the_app() {
        let at = [(0, 0), (1920, 0)];
        assert!(super::bars_current(&at, &[(1920, 0), (0, 0)], true), "same bars, any order");
        assert!(!super::bars_current(&at, &at, false), "a moved edge needs new bars");
        assert!(!super::bars_current(&at, &[(0, 0)], true), "a monitor left");
        assert!(!super::bars_current(&[(0, 0)], &at, true), "a monitor arrived");
        assert!(!super::bars_current(&at, &[(0, 0), (3840, 0)], true), "a monitor moved");
    }

    #[test]
    fn restart_command_quotes_the_path() {
        assert_eq!(super::restart_script(r"C:\Users\O'Neil\zorui.exe"), r"Start-Sleep 1; Start-Process -FilePath 'C:\Users\O''Neil\zorui.exe' -WindowStyle Hidden");
    }
}
