//! The right sidebar (sidebar-right.js + sidebar-right.html): header, quick toggles, sliders, per-app
//! volume, and the notifications / calendar / to-do / timer tabs. Shell calls run on threads and land in
//! `Shared` (data.rs); the view only draws it. Drawing of the tabs is in pages.rs.

pub(crate) mod data;
mod pages;
pub(crate) mod todo;

use crate::{
    app::{Action, Ctx},
    gfx::{alpha, ico, txt, Align, Canvas, Gfx, Pixmap, R},
    glaze, hub, macos, media, proc, ui,
    win::{Btn, Input, Phase, View},
};
use data::*;
use std::{
    collections::HashMap,
    sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc},
    time::Duration,
};
use windows::Win32::System::SystemInformation::GetTickCount64;

const NAME: &str = "sidebar-right";
// hit ids
const ID_SETTINGS: u32 = 1;
const ID_RELOAD: u32 = 2;
const ID_POWER: u32 = 3;
const ID_BG: u32 = 4; // whole panel: gives the wheel a target over empty space
const ID_POWER_ITEM: u32 = 10; // + 0..5
const ID_WIFI_MENU: u32 = 17; // the chevron on the Wi-Fi tile: networks in range
const ID_BT_MENU: u32 = 18; // the chevron on the Bluetooth tile: paired devices
const ID_REC_MENU: u32 = 19; // the chevron on the Screen record tile
const ID_TOGGLE: u32 = 20; // + 0..16
const ID_SLIDER: u32 = 40; // volume, mic, brightness
const ID_MIXER_BTN: u32 = 50;
const ID_MIX_SLIDER: u32 = 100; // + row
const ID_MIX_MUTE: u32 = 900; // + row (200..300 belongs to the notification and timer pages)
const ID_TAB: u32 = 300; // + 0..4
const TABS: [&str; 4] = ["notif", "cal", "todo", "timer"];

/// A scrollable area: offset plus the sizes the last paint measured (the wheel needs them).
#[derive(Default)]
pub(crate) struct Sc { s: ui::Scroll, content: f32, view: f32 }

impl Sc {
    /// `Scroll::region`, then trims the hit spots the body added to the visible part (spots ignore clips).
    fn region(&mut self, c: &mut Canvas, cx: &Ctx, r: R, content_h: f32, body: impl FnOnce(&mut Canvas, f32)) {
        (self.content, self.view) = (content_h, r.h);
        let from = c.hits.len();
        self.s.region(c, cx, r, content_h, body);
        for h in &mut c.hits[from..] {
            let (x0, y0) = (h.0.x.max(r.x), h.0.y.max(r.y));
            let (x1, y1) = ((h.0.x + h.0.w).min(r.x + r.w), (h.0.y + h.0.h).min(r.y + r.h));
            h.0 = R::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0));
        }
    }
    fn wheel(&mut self, d: i32) { self.s.wheel(d, self.content, self.view); }
    fn scrolls(&self) -> bool { self.content > self.view }

    fn show_bottom_card(&mut self) {
        if self.view >= BOTTOM_MIN && self.scrolls() {
            self.s = ui::Scroll::default();
            self.s.y = self.content - self.view;
        }
    }
}

/// Space around the panel in the desktop look.
const EDGE: f32 = 6.0;

/// Least height of the notifications/calendar/to-do/timer card.
const BOTTOM_MIN: f32 = 340.0;

/// Card height: what is left under the `upper` block of a panel `panel_h` tall, but at least `BOTTOM_MIN`.
fn bottom_height(panel_h: f32, upper: f32) -> f32 { (panel_h - crate::tokens::QP_PAD - upper).max(BOTTOM_MIN) }

/// Height of the 16 toggle tiles: eight rows of two with a gap between rows.
fn tiles_h() -> f32 { 8.0 * crate::tokens::TILE_H + 7.0 * crate::tokens::TILE_GAP }

/// Height of `n` stacked sliders (0 when there are none).
fn sliders_h(n: usize) -> f32 { if n == 0 { 0.0 } else { n as f32 * (crate::tokens::QP_SLIDER_H + crate::tokens::QP_SLIDER_GAP) - crate::tokens::QP_SLIDER_GAP } }

/// The scrolled part starts this far inside the glass at the top, bottom and right.
const MAC_SCROLL_INSET: f32 = crate::tokens::SP_S;
/// The macOS slider's track height, and the room its icon and its percentage take at either end of the row.
const MAC_TRACK_H: f32 = 6.0;
const MAC_ICON_W: f32 = 44.0;
const MAC_PCT_W: f32 = 58.0;
/// The app's name before its volume track.
const MAC_NAME_W: f32 = 132.0;

/// The track of a macOS slider row `r` whose icon or name takes `lead` px.
fn mac_track(r: R, lead: f32) -> R { R::new(r.x + lead, r.y + (r.h - MAC_TRACK_H) / 2.0, (r.w - lead - MAC_PCT_W).max(24.0), MAC_TRACK_H) }

/// A macOS slider row: icon or name, thin track, percentage. `v` is 0-100. Returns the track, which `drag` reads the pointer against.
fn mac_slider(c: &mut Canvas, cx: &Ctx, r: R, id: u32, icon: Option<&str>, name: &str, v: f32, muted: bool) -> R {
    let mut look = macos::look(cx);
    if muted { (look.accent, look.ink) = (look.dim, look.dim); }
    c.rect(r, r.h / 2.0, look.tile);
    if let Some(i) = icon { c.icon(i, R::new(r.x + crate::tokens::SP_M, r.y, 20.0, r.h), ico(18.0, true), look.ink); }
    else { c.text(name, R::new(r.x + crate::tokens::SP_L, r.y, MAC_NAME_W - crate::tokens::SP_L - crate::tokens::SP_S, r.h), txt(13.0, 500), look.ink, Align::Left); }
    let t = mac_track(r, if icon.is_some() { MAC_ICON_W } else { MAC_NAME_W });
    macos::slider(c, t, (v / 100.0).clamp(0.0, 1.0), look);
    c.text(&format!("{}%", v.round()), R::new(t.x + t.w + crate::tokens::SP_S, r.y, MAC_PCT_W - crate::tokens::SP_S - crate::tokens::SP_L, r.h), txt(12.0, 400), look.dim, Align::Right);
    c.hit(R::new(t.x - 6.0, r.y, t.w + 12.0, r.h), id);
    t
}

pub struct SidebarRight {
    area: (f32, f32),
    /// The macOS look (the coastal menu bar is on): glass, the system font and the system colors.
    mac: bool,
    glass: macos::Glass,
    icons: macos::center::Icons,
    sh: Sh,
    alive: Arc<AtomicBool>,
    cfg: Option<Arc<crate::conf::Config>>,
    started: bool,
    power_open: bool,
    /// Restart and shut down need a second click.
    armed: [bool; 2],
    mixer_open: bool,
    tab: usize,
    cal: (i32, u32),
    todo: todo::Todo,
    sw_mode: bool,
    pomo_edit: Option<pages::PomoEdit>,
    sc_main: Sc,
    sc_mixer: Sc,
    sc_notif: Sc,
    sc_page: Sc,
    sc_laps: Sc,
    /// Slider rects of the last paint, for Drag.
    rects: Vec<(u32, R)>,
    /// (slider id, 0-100) while the button is held: shown instead of the live value.
    dragv: Option<(u32, f32)>,
    /// (toggle id, windows settings page) of the last paint.
    tg: Vec<(&'static str, &'static str)>,
    gens: HashMap<String, Arc<AtomicU64>>,
    render: bool,
}

impl SidebarRight {
    /// `area`: the CSS-px size the popup placement gives the view (popup::area).
    pub fn new(area: (f32, f32)) -> SidebarRight {
        let today = crate::util::now();
        SidebarRight {
            area, mac: false, glass: Default::default(), icons: Default::default(), sh: Default::default(), alive: Arc::new(AtomicBool::new(true)), cfg: None, started: false, power_open: false, armed: [false; 2], mixer_open: false,
            tab: 0, cal: (today.wYear as i32, today.wMonth as u32), todo: todo::Todo::new(), sw_mode: false, pomo_edit: None,
            sc_main: Default::default(), sc_mixer: Default::default(), sc_notif: Default::default(), sc_page: Default::default(), sc_laps: Default::default(),
            rects: vec![], dragv: None, tg: vec![], gens: HashMap::new(), render: std::env::args().nth(1).as_deref() == Some("--render"),
        }
    }

    /// Draws in the macOS look. The window grows by the room the glass needs for its shadow, so the content keeps its width.
    pub fn with_mac(mut self, on: bool) -> Self {
        self.mac = on;
        if on { self.area.0 += macos::SHADOW + macos::EDGE_GAP - 2.0 * EDGE; }
        crate::log::line(&format!("sidebar right: panel in the {} look", if on { "macOS" } else { "desktop" }));
        self
    }

    /// The panel inside the window.
    fn panel(&self) -> R {
        let (w, h) = self.area;
        if self.mac { R::new(macos::SHADOW, macos::EDGE_GAP, w - macos::SHADOW - macos::EDGE_GAP, h - 2.0 * macos::EDGE_GAP) }
        else { R::new(EDGE, EDGE, w - 2.0 * EDGE, h - 2.0 * EDGE) }
    }

    /// First paint: reads the saved tab / timer mode and starts the fetch threads (needs the config, which `new` doesn't get).
    fn start(&mut self, cx: &Ctx) {
        if self.started { return; }
        self.started = true;
        self.tab = hub::get("zor-ui.rightTab").and_then(|t| TABS.iter().position(|x| *x == t)).unwrap_or(0);
        self.sw_mode = cx.state.v["timerMode"].as_str() == Some("sw");
        if self.render {
            // --render can't click: ZORUI_SR="timer,sw,mixer,power" shows those states
            let o = std::env::var("ZORUI_SR").unwrap_or_default();
            let has = |k: &str| o.split(',').any(|x| x == k);
            if let Some(i) = TABS.iter().position(|t| has(t)) { self.tab = i; }
            (self.sw_mode, self.mixer_open, self.power_open) = (has("sw"), has("mixer"), has("power"));
            *lock(&self.sh) = sample();
            lock(&self.sh).mixer_open = self.mixer_open;
            return;
        }
        let cfg = Arc::new(crate::conf::Config(cx.cfg.0.clone()));
        self.cfg = Some(cfg.clone());
        start(cfg, self.sh.clone(), self.alive.clone());
    }

    /// Runs `f` on a thread with the toggle `id` shown busy; a second click meanwhile does nothing.
    fn exec(&self, id: &str, f: impl FnOnce(&crate::conf::Config, &Sh) + Send + 'static) {
        let Some(cfg) = self.cfg.clone() else { return };
        if !lock(&self.sh).busy.insert(id.to_string()) { return; }
        let (sh, id) = (self.sh.clone(), id.to_string());
        std::thread::spawn(move || {
            f(&cfg, &sh);
            lock(&sh).busy.remove(&id);
            repaint();
        });
    }

    /// Runs `f` on a thread after `ms` unless a newer call with the same key came first.
    fn debounce(&mut self, key: &str, ms: u64, f: impl FnOnce() + Send + 'static) {
        let gen = self.gens.entry(key.to_string()).or_default().clone();
        let n = gen.fetch_add(1, Ordering::SeqCst) + 1;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(ms));
            if gen.load(Ordering::SeqCst) == n { f(); }
        });
    }

    fn close(cx: &mut Ctx) { cx.actions.push(Action::Close(NAME.into())); }

    /// The `record.audio` menu at the pointer.
    fn record_menu(cx: &mut Ctx) {
        let mut p = windows::Win32::Foundation::POINT::default();
        unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p); }
        cx.actions.push(Action::Menu(record_items(&cx.cfg), (p.x, p.y)));
    }

    /// The Wi-Fi or Bluetooth menu at the pointer, once the list is read (the tile shows busy meanwhile).
    fn radio_menu(&self, wifi: bool) {
        let mut p = windows::Win32::Foundation::POINT::default();
        unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p); }
        self.exec(if wifi { "wifi" } else { "bluetooth" }, move |cfg, sh| {
            let rows = radio_rows(wifi, &proc::run(cfg, "toggles", &["-Action", if wifi { "wifi-list" } else { "bt-list" }]));
            let sh = sh.clone();
            crate::app::post(Box::new(move |cx| cx.actions.push(Action::Menu(radio_items(wifi, rows, &sh), (p.x, p.y)))));
        });
    }

    fn toggle(&mut self, id: &'static str, cx: &mut Ctx) {
        match id {
            "wifi" => self.exec(id, |cfg, sh| if let Some(b) = proc::run(cfg, "toggles", &["-Action", "wifi"])["wifi"].as_bool() { lock(sh).wifi = Some(b); }),
            "bluetooth" => self.exec(id, |cfg, sh| if let Some(b) = proc::run(cfg, "toggles", &["-Action", "bluetooth"])["bluetooth"].as_bool() { lock(sh).bluetooth = Some(b); }),
            "caffeine" => self.exec(id, |cfg, sh| if let Some(b) = proc::run(cfg, "toggles", &["-Action", "caffeine"])["caffeine"].as_bool() { lock(sh).caffeine = b; }),
            "dark" => self.exec(id, |cfg, _| { proc::run(cfg, "switchwall", &["-ToggleMode"]); }),
            "sound" => if let Some(a) = cx.audio.as_mut() { a.muted = !a.muted; media::set_mute(a.muted); },
            "output" => {
                // a menu of the output devices at the pointer; picking one makes it the default
                let mut p = windows::Win32::Foundation::POINT::default();
                unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p); }
                let items = output_items(&media::output_devices(), &self.sh);
                if !items.is_empty() { cx.actions.push(Action::Menu(items, (p.x, p.y))); }
            }
            "mic" => if let Some(a) = cx.audio.as_mut() { if let Some(m) = a.mic_muted { a.mic_muted = Some(!m); media::set_mic_mute(!m); } },
            "tiling" => if !cx.wm.monitors.is_empty() { glaze::command("wm-toggle-pause"); },
            "nightlight" => self.exec(id, |cfg, sh| {
                let r = proc::bridge(cfg, "nightlight", &["toggle"]);
                let ok = r["ok"].as_bool() != Some(false);
                { let mut s = lock(sh); s.night = r["on"].as_bool() == Some(true); s.night_err = if ok { String::new() } else { "Not supported here".into() }; }
                if !ok { proc::run(cfg, "toggles", &["-Action", "settings", "-Value", "nightlight"]); } // Windows' own
            }),
            "snip" => { Self::close(cx); proc::run_bg(&cx.cfg, "toggles", &["-Action", "snip"]); }
            "osk" => proc::run_bg(&cx.cfg, "toggles", &["-Action", "osk"]),
            "gamemode" => proc::run_bg(&cx.cfg, "toggles", &["-Action", "gamemode"]), // manual game-mode toggle
            "power" => self.exec(id, |cfg, sh| { let p = parse_plan(&proc::run(cfg, "toggles", &["-Action", "powerplan", "-Value", "next"])); if p.is_some() { lock(sh).plan = p; } }),
            "record" => self.exec(id, |cfg, _| if proc::toggle_recording(cfg) == Ok(true) { crate::app::post(Box::new(Self::close)); }),
            "colorpick" | "screentranslate" => { Self::close(cx); proc::run_bg(&cx.cfg, "toggles", &["-Action", id]); }
            _ => {}
        }
    }

    fn click(&mut self, id: u32, btn: Btn, cx: &mut Ctx) {
        let right = btn == Btn::Right;
        match id {
            ID_SETTINGS if right => proc::run_bg(&cx.cfg, "toggles", &["-Action", "settings", "-Value", ""]),
            ID_SETTINGS => { cx.actions.push(Action::open("settings")); Self::close(cx); }
            // right-click on Screen record: pick what it records (microphone, system sound, both, none)
            ID_REC_MENU => Self::record_menu(cx),
            ID_WIFI_MENU | ID_BT_MENU => self.radio_menu(id == ID_WIFI_MENU),
            _ if right && (ID_TOGGLE..ID_TOGGLE + 16).contains(&id) && self.tg.get((id - ID_TOGGLE) as usize).is_some_and(|t| t.0 == "record") => Self::record_menu(cx),
            _ if right && (ID_TOGGLE..ID_TOGGLE + 16).contains(&id) => {
                if let Some(&(_, page)) = self.tg.get((id - ID_TOGGLE) as usize).filter(|t| !t.1.is_empty()) { proc::run_bg(&cx.cfg, "toggles", &["-Action", "settings", "-Value", page]); }
            }
            _ if right => {}
            ID_RELOAD => glaze::command("wm-reload-config"),
            ID_POWER => { self.power_open = !self.power_open; self.armed = [false; 2]; }
            i if (ID_POWER_ITEM..ID_POWER_ITEM + 5).contains(&i) => {
                let k = (i - ID_POWER_ITEM) as usize;
                if k >= 3 && !self.armed[k - 3] { self.armed[k - 3] = true; return; }
                proc::run_bg(&cx.cfg, "toggles", &["-Action", ["lock", "sleep", "logout", "restart", "shutdown"][k]]);
            }
            i if (ID_TOGGLE..ID_TOGGLE + 16).contains(&i) => if let Some(&(t, _)) = self.tg.get((i - ID_TOGGLE) as usize) { self.toggle(t, cx); },
            ID_MIXER_BTN => {
                self.mixer_open = !self.mixer_open;
                lock(&self.sh).mixer_open = self.mixer_open;
                if let (true, Some(cfg)) = (self.mixer_open, self.cfg.clone()) {
                    let sh = self.sh.clone();
                    std::thread::spawn(move || { load_mixer(&cfg, &sh); repaint(); });
                }
            }
            i if (ID_MIX_MUTE..ID_MIX_MUTE + 100).contains(&i) => {
                let Some(cfg) = self.cfg.clone() else { return };
                let (app, muted) = {
                    let mut s = lock(&self.sh);
                    let Some(m) = s.mixer.get_mut((i - ID_MIX_MUTE) as usize) else { return };
                    m.muted = !m.muted;
                    (m.app.clone(), m.muted)
                };
                let sh = self.sh.clone();
                std::thread::spawn(move || {
                    let r = proc::bridge(&cfg, "mixer", &["mute", &app, if muted { "1" } else { "0" }]);
                    if r["apps"].is_array() { lock(&sh).mixer = parse_mixer(&r); }
                    repaint();
                });
            }
            i if (ID_TAB..ID_TAB + 4).contains(&i) => {
                if i != ID_TAB + 3 { self.cancel_pomo_edit(); }
                self.tab = (i - ID_TAB) as usize;
                hub::set("zor-ui.rightTab", Some(TABS[self.tab].into()));
            }
            _ => self.page_click(id, cx),
        }
    }

    fn drag(&mut self, id: u32, x: f32, ph: Phase, cx: &mut Ctx) {
        let Some(&(_, r)) = self.rects.iter().find(|(i, _)| *i == id) else { return };
        if ph == Phase::End { self.dragv = None; return; }
        let v = (ui::slider_value(r, x) * 100.0).round();
        self.dragv = Some((id, v));
        match id {
            ID_SLIDER => { if let Some(a) = cx.audio.as_mut() { a.volume = v; } media::set_volume(v); }
            41 => { if let Some(a) = cx.audio.as_mut() { a.mic_volume = Some(v); } media::set_mic_volume(v); }
            42 => if let Some(cfg) = self.cfg.clone() {
                lock(&self.sh).brightness = Some(v);
                self.debounce("brightness", 120, move || { proc::run(&cfg, "toggles", &["-Action", "brightness", "-Value", &v.to_string(), "-Monitor", "active"]); });
            },
            i if (ID_MIX_SLIDER..ID_MIX_SLIDER + 100).contains(&i) => {
                let Some(cfg) = self.cfg.clone() else { return };
                let app = {
                    let mut s = lock(&self.sh);
                    let Some(m) = s.mixer.get_mut((i - ID_MIX_SLIDER) as usize) else { return };
                    m.volume = v;
                    m.app.clone()
                };
                self.debounce(&format!("mix:{app}"), 150, move || { proc::bridge(&cfg, "mixer", &["volume", &app, &v.to_string()]); });
            }
            _ => {}
        }
    }

    // -------------------------------------------------------------- drawing

    fn paint_header(&mut self, c: &mut Canvas, cx: &Ctx, s: &Shared, x0: f32, y: f32, cw: f32) {
        let t = &cx.theme;
        let name = [cx.cfg.str("userName"), cx.host.as_str()].into_iter().find(|s| !s.is_empty()).unwrap_or("Windows").to_string();
        let letter = name.chars().next().map(|ch| ch.to_uppercase().to_string()).unwrap_or_default();
        if self.mac { c.gradient_rect(R::new(x0 + 6.0, y + 2.0, 40.0, 40.0), 20.0, 0xFFA1A1A9, 0xFF6C6C74, false); } // the grey picture macOS gives a contact without a photo
        else { c.circle(x0 + 26.0, y + 22.0, 20.0, t.c("primaryContainer")); }
        c.text(&letter, R::new(x0 + 6.0, y + 2.0, 40.0, 40.0), txt(18.0, 600), t.c("onPrimaryContainer"), Align::Center);
        let bx = x0 + cw - 2.0 - 36.0 * 3.0 - 20.0;
        let wx = x0 + 56.0;
        let ww = bx - 10.0 - wx;
        c.text(&name, R::new(wx, y + 2.0 + (40.0 - 33.75) / 2.0, ww, 18.75), txt(15.0, if self.mac { 600 } else { 500 }), t.c("onSurface"), Align::Left);
        let up = uptime_text(unsafe { GetTickCount64() }, &s.os);
        c.text(&up, R::new(wx, y + 2.0 + (40.0 - 33.75) / 2.0 + 18.75, ww, 15.0), txt(12.0, 400), t.c("onSurfaceVariant"), Align::Left);
        for (i, (id, icon)) in [(ID_SETTINGS, "settings"), (ID_RELOAD, "restart_alt"), (ID_POWER, "power_settings_new")].into_iter().enumerate() {
            ui::icon_btn(c, cx, R::new(bx + i as f32 * 46.0, y + 4.0, 36.0, 36.0), id, icon, ui::IconKind::Plain, 20.0, false);
        }
    }

    fn paint_power(&self, c: &mut Canvas, cx: &Ctx, x0: f32, y: f32, cw: f32) {
        let t = &cx.theme;
        let bw = (cw - 24.0) / 5.0;
        for (i, (icon, label)) in [("lock", "Lock"), ("bedtime", "Sleep"), ("logout", "Sign out"), ("restart_alt", "Restart"), ("power_settings_new", "Shut down")].into_iter().enumerate() {
            let r = R::new(x0 + i as f32 * (bw + 6.0), y, bw, 58.0);
            let danger = i == 4;
            let over = c.hit(r, ID_POWER_ITEM + i as u32);
            c.rect(r, 17.0, if danger { t.c("error") } else if over { t.c("surfaceContainerHigh") } else { t.c("surfaceContainer") });
            let fg = if danger { t.c("onError") } else { t.c("onSurface") };
            c.icon(icon, R::new(r.x, r.y + 10.0, r.w, 20.0), ico(20.0, false), fg);
            let label = if i >= 3 && self.armed[i - 3] { "Confirm" } else { label };
            c.text(label, R::new(r.x, r.y + 34.0, r.w, 14.4), txt(11.5, 400), fg, Align::Center);
        }
    }

    fn paint_toggles(&mut self, c: &mut Canvas, cx: &Ctx, s: &Shared, x0: f32, y: f32, cw: f32) {
        let t = &cx.theme;
        let i = DefIn {
            s, audio: cx.audio, ssid: cx.net.as_ref().filter(|n| n.kind == "wifi").map_or("", |n| n.ssid.as_str()), dark: cx.theme.dark,
            paused: if cx.wm.monitors.is_empty() { None } else { Some(cx.wm.paused) }, kelvin: cx.cfg.get("nightLight.kelvin").as_i64().unwrap_or(4500),
            target: cx.cfg.str("translator.target"), sound: cx.cfg.str("record.audio"), rec: rec_started(), now: hub::now_ms(),
        };
        let defs = defs(&i);
        self.tg = defs.iter().map(|d| (d.id, d.settings)).collect();
        let tw = (cw - crate::tokens::TILE_GAP) / 2.0;
        for (k, d) in defs.iter().enumerate() {
            let r = R::new(x0 + (k % 2) as f32 * (tw + crate::tokens::TILE_GAP), y + (k / 2) as f32 * (crate::tokens::TILE_H + crate::tokens::TILE_GAP), tw, crate::tokens::TILE_H);
            let busy = s.busy.contains(d.id);
            let a = |col| if busy { alpha(col, 0.6) } else { col };
            let over = c.hit(r, ID_TOGGLE + k as u32);
            let (bg, fg, sub, bub) = if self.mac {
                // as in Control Center, only the icon's circle lights up
                (if over { t.c("surfaceContainerHighest") } else { t.c("surfaceContainer") }, t.c("onSurface"), t.c("onSurfaceVariant"), t.c(if d.on { "primary" } else { "surfaceContainerHighest" }))
            } else if d.on {
                (ui::accent(cx), t.c("onPrimary"), alpha(t.c("onPrimary"), 0.75), alpha(t.c("onPrimary"), 0.16))
            } else {
                (if over { t.c("surfaceContainerHigh") } else { t.c("surfaceContainer") }, t.c("onSurface"), t.c("onSurfaceVariant"), t.c("surfaceContainerHighest"))
            };
            c.rect(r, if d.on && !self.mac { 23.0 } else { 29.0 }, a(bg));
            c.circle(r.x + 29.0, r.y + 29.0, 19.0, a(bub));
            c.icon(d.icon, R::new(r.x + 10.0, r.y + 9.0, 38.0, 40.0), ico(20.0, d.on || self.mac), a(if self.mac && d.on { t.c("onPrimary") } else { fg }));
            let tx = r.x + 58.0;
            // tiles with a chevron that opens a menu: Screen record's sound, Wi-Fi's networks, Bluetooth's devices
            let menu_id = match d.id { "record" => Some(ID_REC_MENU), "wifi" => Some(ID_WIFI_MENU), "bluetooth" => Some(ID_BT_MENU), _ => None };
            let menu = menu_id.is_some();
            let tw = r.w - 58.0 - if menu { 34.0 } else { 12.0 };
            c.text(d.label, R::new(tx, r.y + 14.0, tw, 16.2), txt(13.5, 500), a(fg), Align::Left);
            c.text(&d.sub, R::new(tx, r.y + 30.2, tw, 13.8), txt(11.5, 400), a(sub), Align::Left);
            if menu {
                let cr = R::new(r.x + r.w - 32.0, r.y + 13.0, 28.0, 32.0);
                if c.hit(cr, menu_id.unwrap_or(ID_REC_MENU)) { c.rect(cr, 14.0, a(if self.mac { t.c("surfaceContainerHighest") } else { bub })); }
                c.icon("expand_more", cr, ico(20.0, false), a(fg));
            }
        }
    }

    /// Slider of `value` 0-100 at `r`; remembers the rect for Drag, shows the drag value while held.
    #[allow(clippy::too_many_arguments)] // the args mirror the callers; a signature refactor is out of scope
    fn slider(&mut self, c: &mut Canvas, cx: &Ctx, r: R, id: u32, icon: Option<&str>, value: f32, name: Option<&str>) {
        let v = match self.dragv { Some((i, d)) if i == id => d, _ => value };
        if self.mac { let t = mac_slider(c, cx, r, id, icon, name.unwrap_or(""), v, false); return self.rects.push((id, t)); }
        self.rects.push((id, r));
        ui::slider(c, cx, r, id, None, (v / 100.0).max(44.0 / r.w), &format!("{}%", v.round()));
        let on = cx.theme.c("onPrimary");
        if let Some(i) = icon { c.icon(i, R::new(r.x + 12.0, r.y, 20.0, r.h), ico(20.0, true), on); }
        if let Some(n) = name { c.text(n, R::new(r.x + 16.0, r.y, r.w - 16.0 - 60.0, r.h), txt(13.0, 400), on, Align::Left); }
    }

    fn paint_sliders(&mut self, c: &mut Canvas, cx: &Ctx, s: &Shared, x0: f32, y: f32, cw: f32) -> f32 {
        let list = [(ID_SLIDER, "volume_up", cx.audio.map(|a| a.volume)), (41, "mic", cx.audio.and_then(|a| a.mic_volume)), (42, "light_mode", s.brightness)];
        let mut h = 0.0;
        for (id, icon, v) in list {
            let Some(v) = v else { continue };
            if h > 0.0 { h += crate::tokens::QP_SLIDER_GAP; }
            self.slider(c, cx, R::new(x0, y + h, cw, crate::tokens::QP_SLIDER_H), id, Some(icon), v, None);
            h += crate::tokens::QP_SLIDER_H;
        }
        h
    }

    fn paint_mixer(&mut self, c: &mut Canvas, cx: &Ctx, s: &Shared, x0: f32, y: f32, cw: f32) -> f32 {
        let n = s.mixer.len();
        let content = if n == 0 { 17.0 } else { n as f32 * 50.0 - 6.0 };
        let r = R::new(x0, y, cw, content.min(240.0));
        let mut sc = std::mem::take(&mut self.sc_mixer);
        let mut rects = vec![];
        let cw = cw - ui::bar_room(content, r.h); // room for the scrollbar once the list overflows
        sc.region(c, cx, r, content, |c, top| {
            if n == 0 { c.text("No app is playing audio", R::new(r.x, top, r.w, 17.0), txt(13.0, 400), cx.theme.c("onSurfaceVariant"), Align::Left); }
            for (i, m) in s.mixer.iter().enumerate() {
                let ry = top + i as f32 * 50.0;
                if ry + 44.0 < r.y || ry > r.y + r.h { continue; }
                let sr = R::new(r.x, ry, cw - 42.0, 44.0);
                let v = match self.dragv { Some((id, d)) if id == ID_MIX_SLIDER + i as u32 => d, _ => m.volume };
                if self.mac { rects.push((ID_MIX_SLIDER + i as u32, mac_slider(c, cx, sr, ID_MIX_SLIDER + i as u32, None, &crate::bar::pretty_app(&m.app), v, m.muted))); } else {
                    rects.push((ID_MIX_SLIDER + i as u32, sr));
                    ui::slider(c, cx, sr, ID_MIX_SLIDER + i as u32, None, (v / 100.0).max(44.0 / sr.w), &format!("{}%", v.round()));
                    c.text(&crate::bar::pretty_app(&m.app), R::new(sr.x + 16.0, ry, sr.w - 76.0, 44.0), txt(13.0, 400), cx.theme.c("onPrimary"), Align::Left);
                    if m.muted { c.rect(sr, 17.0, alpha(ui::layer0(cx), 0.45)); }
                }
                ui::icon_btn(c, cx, R::new(r.x + cw - 36.0, ry + 4.0, 36.0, 36.0), ID_MIX_MUTE + i as u32, if m.muted { "volume_off" } else { "volume_up" }, ui::IconKind::Plain, 20.0, false);
            }
        });
        self.sc_mixer = sc;
        self.rects.extend(rects);
        r.h
    }
}

fn rec_started() -> f64 { hub::get("zor-ui.rec").and_then(|t| t.parse().ok()).unwrap_or(0.0) }

/// One menu row per output device, the default one ticked; a row sets that device as the default.
fn output_items(devs: &[media::OutDev], sh: &Sh) -> Vec<crate::menu::Item> {
    devs.iter().map(|d| {
        let (id, name, sh) = (d.id.clone(), d.name.clone(), sh.clone());
        crate::menu::Item::new(if d.default { "check" } else { "speaker" }, &d.name, move |_| {
            std::thread::spawn(move || if media::set_output(&id) { lock(&sh).out_name = name; repaint(); });
        })
    }).collect()
}

/// Menu items for `radio_rows`: a network or device row connects (or disconnects) it with the tile shown busy,
/// and a failure shows as the tile's subtitle; the last row opens Windows' settings page.
fn radio_items(wifi: bool, rows: Vec<RadioRow>, sh: &Sh) -> Vec<crate::menu::Item> {
    rows.into_iter().map(|(icon, label, arg)| {
        let sh = sh.clone();
        crate::menu::Item::new(icon, &label, move |cx: &mut Ctx| {
            if arg.is_empty() { proc::run_bg(&cx.cfg, "toggles", &["-Action", "settings", "-Value", if wifi { "network-wifi" } else { "bluetooth" }]); return; }
            let tile = if wifi { "wifi" } else { "bluetooth" };
            if !lock(&sh).busy.insert(tile.into()) { return; }
            let cfg = cx.cfg.clone();
            std::thread::spawn(move || {
                let r = proc::run(&cfg, "toggles", &["-Action", if wifi { "wifi-connect" } else { "bt-connect" }, "-Value", &arg]);
                let err = r["error"].as_str().unwrap_or("").to_string();
                { let mut s = lock(&sh); if wifi { s.wifi_err = err; } else { s.bt_err = err; } s.busy.remove(tile); }
                repaint();
            });
        })
    }).collect()
}

/// One menu row per `record.audio` choice, the current one ticked; a row saves that choice for the next recording.
fn record_items(cfg: &crate::conf::Config) -> Vec<crate::menu::Item> {
    let cur = cfg.str("record.audio").to_string();
    crate::bridge::rec_audio::MODES.iter().map(|&(key, label, icon)| {
        let cfg = cfg.clone();
        crate::menu::Item::new(if key == cur { "check" } else { icon }, label, move |_| {
            std::thread::spawn(move || { proc::bridge(&cfg, "config-set", &["record.audio", &serde_json::json!(key).to_string()]); });
        })
    }).collect()
}

/// What `--render` shows: a plausible session without running the helpers.
fn sample() -> Shared {
    let n = |id: &str, app: &str, title: &str, body: &str, ago: f64| Notif { id: id.into(), app: app.into(), title: title.into(), body: body.into(), time: hub::now_ms() / 1000.0 - ago, open: String::new() };
    Shared {
        loaded: true, wifi: Some(true), bluetooth: Some(false), caffeine: false, brightness: Some(70.0), night: false, plan_loaded: true, plan: Some("Balanced".into()),
        notifs: vec![
            n("1", "Discord", "Alex", "are we still on for tonight? I booked the table for eight", 120.0),
            n("2", "Discord", "Sam", "sent a photo", 900.0),
            n("3", "Mail", "Build finished", "", 7200.0),
        ],
        mixer: vec![Mix { app: "Spotify.exe".into(), volume: 62.0, muted: false }, Mix { app: "chrome.exe".into(), volume: 30.0, muted: true }],
        os: "Windows 11 Pro 25H2".into(), out_name: "Speakers (Realtek Audio)".into(),
        ..Default::default()
    }
}

impl Drop for SidebarRight { fn drop(&mut self) { self.alive.store(false, Ordering::Relaxed); } }

impl View for SidebarRight {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { self.area }

    fn hand(&self, id: u32) -> bool { !matches!(id, 0 | ID_BG | todo::LIST) }

    fn captures_esc(&self) -> bool { self.pomo_edit.is_some() }

    fn key(&self, _: &Ctx) -> String {
        let now = hub::now_ms();
        format!("{}|{}|{}", unsafe { GetTickCount64() } / 60_000, if rec_started() > 0.0 { (now / 1000.0) as u64 } else { 0 }, if self.timer_ticking() { (now / 100.0) as u64 } else { 0 })
    }

    fn frame_ms(&self) -> u32 {
        if self.timer_ticking() { 100 } else if self.todo.focus || self.pomo_edit.is_some() { 500 } else if rec_started() > 0.0 { 1000 } else { 0 }
    }

    fn wants_behind(&self) -> bool { self.mac }
    fn behind(&mut self, screen: Option<Pixmap>) { if let Some(p) = screen { self.glass.set(p); } }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        if !self.mac { return self.paint_panel(c, cx); }
        let was = crate::conf::set_preview(Some(macos::palette(macos::look(cx))));
        macos::with_font(c, |c| self.paint_panel(c, cx));
        crate::conf::set_preview(was);
    }

    fn context(&mut self, id: u32, _cx: &Ctx) -> Vec<crate::menu::Item> { self.notif_menu(id) }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        if self.pomo_edit_input(&ev, cx) || (self.tab == 2 && self.todo.input(&ev)) { return; }
        match ev {
            Input::Click(id, btn) => self.click(id, btn, cx),
            Input::Drag(id, x, _, ph) => self.drag(id, x, ph, cx),
            Input::Wheel(id, d) => {
                let mixer = (ID_MIX_SLIDER..ID_MIX_SLIDER + 100).contains(&id) || (ID_MIX_MUTE..ID_MIX_MUTE + 100).contains(&id);
                if mixer && self.mixer_open { self.sc_mixer.wheel(d); } else if !self.wheel_tab(d) { self.sc_main.wheel(d); }
            }
            _ => {}
        }
    }
}

impl SidebarRight {
    fn paint_panel(&mut self, c: &mut Canvas, cx: &Ctx) {
        self.start(cx);
        self.rects.clear();
        let s: Shared = lock(&self.sh).clone();
        let p = self.panel();
        if self.mac { self.glass.paint(c, macos::look(cx), &[(p, macos::SIDEBAR_RADIUS)]); } else { ui::panel(c, cx, p, 30.0); }
        c.hit(p, ID_BG);
        let (x0, cw) = (p.x + crate::tokens::QP_PAD, p.w - 2.0 * crate::tokens::QP_PAD);
        let sliders = [cx.audio.map(|a| a.volume), cx.audio.and_then(|a| a.mic_volume), s.brightness].iter().flatten().count();
        let slider_h = sliders_h(sliders);
        let mixer_h = if !self.mixer_open { 0.0 } else if s.mixer.is_empty() { 27.0 } else { (s.mixer.len() as f32 * 50.0 - 6.0).min(240.0) + 10.0 };
        let upper = crate::tokens::QP_PAD + 52.0 + if self.power_open { 68.0 } else { 0.0 } + tiles_h() + 10.0 + slider_h + 10.0 + 42.0 + mixer_h;
        // the card keeps a usable height; the panel scrolls when the screen is too short for both
        let bottom_h = bottom_height(p.h, upper);
        let mut sc = std::mem::take(&mut self.sc_main);
        // inside the glass's round corners, so neither the rows nor the scrollbar cross its edge
        let i = if self.mac { MAC_SCROLL_INSET } else { 0.0 };
        let view = R::new(p.x, p.y + i, p.w - i, p.h - 2.0 * i);
        sc.region(c, cx, view, upper + bottom_h + crate::tokens::QP_PAD - 2.0 * i, |c, top| {
            let mut y = top + crate::tokens::QP_PAD - i;
            self.paint_header(c, cx, &s, x0, y, cw);
            y += 42.0 + 10.0;
            if self.power_open {
                self.paint_power(c, cx, x0, y, cw);
                y += 58.0 + 10.0;
            }
            self.paint_toggles(c, cx, &s, x0, y, cw);
            y += tiles_h() + 10.0; // 16 toggles, two per row
            y += self.paint_sliders(c, cx, &s, x0, y, cw) + 10.0;
            ui::chip(c, cx, x0, y, ID_MIXER_BTN, Some("tune"), "App volume", self.mixer_open);
            y += 32.0 + 10.0;
            if self.mixer_open { y += self.paint_mixer(c, cx, &s, x0, y, cw) + 10.0; }
            self.paint_bottom(c, cx, &s, R::new(x0, y, cw, bottom_h));
        });
        self.sc_main = sc;
    }
}

#[cfg(test)]
mod output_tests {
    use super::*;

    #[test]
    fn mixer_ids_leave_the_page_ids_alone() {
        // Page controls must not hit the mixer's arms.
        for id in [210u32, 211, 220, 221].into_iter().chain(240..252).chain(todo::CHECK..=todo::LIST) {
            assert!(!(ID_MIX_SLIDER..ID_MIX_SLIDER + 100).contains(&id) && !(ID_MIX_MUTE..ID_MIX_MUTE + 100).contains(&id), "{id}");
        }
    }

    #[test]
    fn output_menu_ticks_the_default() {
        let d = |n: &str, default| media::OutDev { id: n.into(), name: n.into(), default };
        let items = output_items(&[d("Speakers", false), d("Headset", true)], &Sh::default());
        assert_eq!(items.iter().map(|i| (i.icon, i.label.as_str())).collect::<Vec<_>>(), [("speaker", "Speakers"), ("check", "Headset")]);
        assert!(output_items(&[], &Sh::default()).is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_keeps_its_minimum_height_on_a_short_panel() {
        assert_eq!(bottom_height(600.0, 700.0), BOTTOM_MIN);
        assert_eq!(bottom_height(1400.0, 700.0), 1400.0 - crate::tokens::QP_PAD - 700.0);
        assert_eq!(sliders_h(0), 0.0);
        assert_eq!(sliders_h(3), 3.0 * 44.0 + 2.0 * crate::tokens::QP_SLIDER_GAP, "gaps go between sliders, not after the last");
        assert_eq!(tiles_h(), 8.0 * 58.0 + 7.0 * crate::tokens::TILE_GAP);
    }

    #[test]
    fn the_macos_look_keeps_its_hits_in_the_glass_and_drags_from_the_track() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut cx = Ctx::new(false);
        cx.cfg = crate::conf::Config::parse(r#"{"desktop":{"coastal":true}}"#);
        assert!(!SidebarRight::new((480.0, 900.0)).wants_behind());
        let mut s = SidebarRight::new((480.0, 900.0)).with_mac(true);
        s.render = true; // sample data, no helper threads
        let (w, h) = s.size(&g, &cx, 1.0);
        assert_eq!(s.panel().w, 468.0, "as wide as the desktop look");
        let mut screen = Pixmap::new(w as u32, h as u32).unwrap();
        screen.fill(tiny_skia::Color::from_rgba8(200, 60, 20, 255));
        s.behind(Some(screen));
        let mut px = vec![0u8; (w as u32 * h as u32 * 4) as usize];
        let p = s.panel();
        for tab in 0..TABS.len() {
            s.tab = tab;
            let mut c = Canvas::new(&g, &mut px, w as u32, h as u32, 1.0, 0).unwrap();
            s.paint(&mut c, &cx);
            s.sc_main.show_bottom_card(); // the short panel's lower part next
            for (r, id) in c.hits.iter().filter(|h| h.0.h > 0.0) { assert!(r.x >= p.x && r.x + r.w <= p.x + p.w + 0.01, "tab {tab}: hit {id} leaves the glass: {r:?}"); }
        }
        let i = ((h as u32 / 2 * w as u32 + p.x as u32 + 6) * 4) as usize;
        assert!(px[i] != px[i + 2], "the glass shows the colour behind it: {:?}", &px[i..i + 4]);
        assert_eq!(cx.theme.c("primary"), crate::conf::Theme::parse("").c("primary"), "the system palette ends with the paint");

        let t = s.rects.iter().find(|r| r.0 == 42).unwrap().1;
        assert_eq!(t.h, MAC_TRACK_H);
        s.drag(42, t.x + t.w / 2.0, Phase::Move, &mut cx);
        assert_eq!(s.dragv, Some((42, 50.0)), "the middle of the track is half");
    }

    #[test]
    fn background_id_is_unique_and_main_scroll_moves_on_wheel() {
        assert!(![ID_SETTINGS, ID_RELOAD, ID_POWER].contains(&ID_BG));
        for id in [ID_WIFI_MENU, ID_BT_MENU, ID_REC_MENU] { assert!(!(ID_POWER_ITEM..ID_POWER_ITEM + 5).contains(&id) && !(ID_TOGGLE..ID_TOGGLE + 16).contains(&id), "{id}"); }
        assert!(!(ID_TOGGLE..ID_TOGGLE + 16).contains(&ID_BG));
        let mut sc = Sc { content: 2000.0, view: 500.0, ..Default::default() };
        sc.wheel(-120);
        assert!(sc.s.moving());
    }

    #[test]
    fn wheel_falls_through_when_the_page_cannot_scroll() {
        let mut s = SidebarRight::new((400.0, 800.0));
        s.tab = 1;
        s.sc_page = Sc { content: 100.0, view: 300.0, ..Default::default() };
        assert!(!s.wheel_tab(-120));
        s.sc_page.content = 500.0;
        assert!(s.wheel_tab(-120));
    }
}
