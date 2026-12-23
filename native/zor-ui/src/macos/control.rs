//! Control Center: floating glass modules under the menu bar's right end.

use super::{font, look, menubar::{self, Lit}, menus, width, with_font, Glass, Look, EDGE_GAP, SHADOW};
use crate::{
    app::{Action, Ctx},
    conf::Config,
    gfx::{ico, Align, Canvas, Gfx, Pixmap, R},
    hub, log, media, proc,
    sidebar_right::data::{self, lock, Sh},
    win::{Btn, Input, Phase, View},
};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex};

/// A module's cell and the space between cells; the panel is four cells wide.
const CELL: f32 = 64.0;
const GAP: f32 = 12.0;
const COLS: f32 = 4.0;
/// "Edit Controls" below the modules.
const EDIT_H: f32 = 28.0;
/// Text and icons keep this distance from a module's edge.
const PAD: f32 = 12.0;
/// The round icon in a wide module.
const DOT: f32 = 40.0;
const TEXT_GAP: f32 = 10.0;

const WIFI: u32 = 1;
const BLUETOOTH: u32 = 2;
const DROP: u32 = 3;
const FOCUS: u32 = 4;
const STAGE: u32 = 5;
const MIRROR: u32 = 6;
const DISPLAY: u32 = 7;
const SOUND: u32 = 8;
const DARK: u32 = 9;
const TIMER: u32 = 10;
const CALC: u32 = 11;
const SHOT: u32 = 12;
const PREV: u32 = 13;
const PLAY: u32 = 14;
const NEXT: u32 = 15;
const EDIT: u32 = 16;
const MUTE: u32 = 17;
const EMPTY: u32 = 99;

/// A module's rect from its grid place, as (column, row, columns, rows).
fn cell(col: f32, row: f32, w: f32, h: f32) -> R {
    R::new(SHADOW + col * (CELL + GAP), EDGE_GAP + row * (CELL + GAP), w * CELL + (w - 1.0) * GAP, h * CELL + (h - 1.0) * GAP)
}

/// Every module in reading order with its place. `NEXT` stands for the media module.
fn modules() -> Vec<(u32, R)> {
    vec![
        (WIFI, cell(0.0, 0.0, 2.0, 1.0)), (EMPTY, cell(2.0, 0.0, 2.0, 2.0)),
        (BLUETOOTH, cell(0.0, 1.0, 1.0, 1.0)), (DROP, cell(1.0, 1.0, 1.0, 1.0)),
        (FOCUS, cell(0.0, 2.0, 2.0, 1.0)), (STAGE, cell(2.0, 2.0, 1.0, 1.0)), (MIRROR, cell(3.0, 2.0, 1.0, 1.0)),
        (DISPLAY, cell(0.0, 3.0, 4.0, 1.0)), (SOUND, cell(0.0, 4.0, 4.0, 1.0)),
        (DARK, cell(0.0, 5.0, 1.0, 1.0)), (TIMER, cell(1.0, 5.0, 1.0, 1.0)), (CALC, cell(2.0, 5.0, 1.0, 1.0)), (SHOT, cell(3.0, 5.0, 1.0, 1.0)),
    ]
}
fn radius(r: R) -> f32 { if r.h > CELL + 1.0 { 26.0 } else { r.h / 2.0 } }

/// Sends the newest brightness only: the monitor takes longer per step than the pointer does.
#[derive(Default)]
struct Latest { want: Option<f32>, busy: bool }

pub struct ControlCenter {
    sh: Sh,
    alive: Option<Arc<AtomicBool>>,
    bright: Arc<Mutex<Latest>>,
    drag: Option<(u32, f32)>,
    art: Option<(usize, u32, Option<Pixmap>)>,
    glass: Glass,
    _lit: Lit,
}

impl ControlCenter {
    pub fn new() -> ControlCenter {
        ControlCenter { sh: Default::default(), alive: None, bright: Default::default(), drag: None, art: None, glass: Glass::default(), _lit: Lit::new(menubar::CONTROL) }
    }

    fn track(r: R) -> R { R::new(r.x + PAD + 26.0, r.y + 40.0, r.w - 2.0 * (PAD + 26.0), 6.0) }

    fn slider(&mut self, c: &mut Canvas, r: R, id: u32, title: &str, icons: [&str; 2], value: Option<f32>, look: Look) {
        let f = font(c.g, 12.0, 600);
        c.text(title, R::new(r.x + PAD + 6.0, r.y + 10.0, r.w - 2.0 * PAD, 18.0), f, look.ink, Align::Left);
        let t = Self::track(r);
        let v = self.drag.filter(|d| d.0 == id).map(|d| d.1).or(value.map(|v| v / 100.0)).unwrap_or(0.0).clamp(0.0, 1.0);
        c.icon(icons[0], R::new(r.x + PAD, t.y - 7.0, 20.0, 20.0), ico(15.0, true), look.dim);
        c.icon(icons[1], R::new(r.x + r.w - PAD - 20.0, t.y - 7.0, 20.0, 20.0), ico(17.0, true), look.dim);
        c.rect(t, 3.0, look.line);
        if value.is_none() && self.drag.is_none() { return; }
        c.rect(R::new(t.x, t.y, (t.w * v).max(6.0), t.h), 3.0, look.accent);
        let knob = R::new(t.x + v * (t.w - 22.0), t.y - 5.0, 22.0, 16.0);
        c.rect(R::new(knob.x, knob.y + 1.0, knob.w, knob.h), 8.0, 0x33000000);
        c.rect(knob, 8.0, 0xFFFFFFFF);
        c.hit(R::new(t.x - 6.0, t.y - 12.0, t.w + 12.0, 30.0), id);
    }

    fn wide(c: &mut Canvas, r: R, icon: &str, title: &str, sub: &str, on: bool, look: Look) {
        let dot = R::new(r.x + PAD, r.y + (r.h - DOT) / 2.0, DOT, DOT);
        c.rect(dot, DOT / 2.0, if on { look.accent } else { look.tile });
        c.icon(icon, dot, ico(22.0, true), if on { 0xFFFFFFFF } else { look.ink });
        let x = dot.x + DOT + TEXT_GAP;
        let w = r.x + r.w - PAD - x;
        let (a, b) = (font(c.g, 12.0, 600), font(c.g, 11.0, 400));
        if sub.is_empty() { return c.text(title, R::new(x, r.y, w, r.h), a, look.ink, Align::Left); }
        c.text(title, R::new(x, r.y + r.h / 2.0 - 17.0, w, 17.0), a, look.ink, Align::Left);
        c.text(sub, R::new(x, r.y + r.h / 2.0, w, 16.0), b, look.dim, Align::Left);
    }

    fn round(c: &mut Canvas, r: R, icon: &str, on: bool, look: Look) {
        if on { c.rect(R::new(r.x + 4.0, r.y + 4.0, r.w - 8.0, r.h - 8.0), r.h / 2.0 - 4.0, look.accent); }
        c.icon(icon, r, ico(25.0, true), if on { 0xFFFFFFFF } else { look.ink });
    }

    fn now_playing(&mut self, c: &mut Canvas, r: R, m: Option<&media::Media>, look: Look) {
        let side = 44.0;
        let art = R::new(r.x + PAD + 2.0, r.y + PAD + 2.0, side, side);
        let px = (side * c.scale).round() as u32;
        let bytes = m.and_then(|m| m.art.as_ref());
        let key = bytes.map_or(0, |b| Arc::as_ptr(b) as usize);
        if self.art.as_ref().is_none_or(|a| a.0 != key || a.1 != px) { self.art = Some((key, px, bytes.and_then(|b| c.g.load_image_bytes(b, px, px)))); }
        match self.art.as_ref().and_then(|a| a.2.as_ref()) {
            Some(img) => c.clip_round(art, 9.0, |c| c.image(img, art, 1.0)),
            None => { c.rect(art, 9.0, look.tile); c.icon("music_note", art, ico(24.0, true), look.dim); }
        }
        let (a, b) = (font(c.g, 12.0, 600), font(c.g, 11.0, 400));
        let (x, w) = (r.x + PAD + 2.0, r.w - 2.0 * PAD - 4.0);
        c.text(m.map_or("Not Playing", |m| m.title.as_str()), R::new(x, r.y + 60.0, w, 17.0), a, if m.is_some() { look.ink } else { look.dim }, Align::Left);
        c.text(m.map_or("", |m| m.artist.as_str()), R::new(x, r.y + 77.0, w, 16.0), b, look.dim, Align::Left);
        let step = w / 3.0;
        for (i, (id, icon, size)) in [(PREV, "fast_rewind", 22.0), (PLAY, if m.is_some_and(|m| m.playing) { "pause" } else { "play_arrow" }, 28.0), (NEXT, "fast_forward", 22.0)].into_iter().enumerate() {
            let b = R::new(x + i as f32 * step, r.y + 98.0, step, 32.0);
            c.hit(b, id);
            c.icon(icon, b, ico(size, true), if m.is_some() { look.ink } else { look.dim });
        }
    }

    /// Runs a radio toggle and shows its new state at once; the script's answer corrects it.
    fn radio(&self, cx: &Ctx, wifi: bool) {
        let (cfg, sh, name) = (Config(cx.cfg.0.clone()), self.sh.clone(), if wifi { "wifi" } else { "bluetooth" });
        { let mut s = lock(&sh); let v = if wifi { &mut s.wifi } else { &mut s.bluetooth }; *v = v.map(|on| !on); }
        std::thread::spawn(move || {
            let r = proc::run(&cfg, "toggles", &["-Action", name]);
            match r[name].as_bool() {
                Some(on) => { log::line(&format!("macos control center: {name} is {}", if on { "on" } else { "off" })); let mut s = lock(&sh); if wifi { s.wifi = Some(on) } else { s.bluetooth = Some(on) } }
                None => { log::line(&format!("macos control center: {name} did not change: {}", r["error"].as_str().unwrap_or("no answer"))); let mut s = lock(&sh); let v = if wifi { &mut s.wifi } else { &mut s.bluetooth }; *v = v.map(|on| !on); }
            }
            data::repaint();
        });
    }

    fn set_brightness(&self, cx: &Ctx, v: f32) {
        lock(&self.sh).brightness = Some(v);
        let Ok(mut l) = self.bright.lock() else { return };
        l.want = Some(v);
        if std::mem::replace(&mut l.busy, true) { return; }
        let (cfg, latest) = (Config(cx.cfg.0.clone()), self.bright.clone());
        std::thread::spawn(move || loop {
            let v = { let Ok(mut l) = latest.lock() else { return }; match l.want.take() { Some(v) => v, None => { l.busy = false; return; } } };
            let r = proc::run(&cfg, "toggles", &["-Action", "brightness", "-Value", &v.round().to_string(), "-Monitor", "active"]);
            if let Some(e) = r["error"].as_str() { log::line(&format!("macos control center: brightness not set: {e}")); }
        });
    }
}

impl Drop for ControlCenter {
    fn drop(&mut self) { if let Some(a) = &self.alive { a.store(false, Ordering::Relaxed); } }
}

impl View for ControlCenter {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) {
        let r = cell(0.0, 0.0, COLS, 6.0);
        (SHADOW + r.w + EDGE_GAP, EDGE_GAP + r.h + GAP + EDIT_H + SHADOW)
    }
    fn wants_behind(&self) -> bool { true }
    fn behind(&mut self, screen: Option<Pixmap>) { if let Some(p) = screen { self.glass.set(p); } }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        if self.alive.is_none() {
            let alive = Arc::new(AtomicBool::new(true));
            self.alive = Some(alive.clone());
            if std::env::var_os("ZORUI_SAMPLE").is_none() { data::start(Arc::new(Config(cx.cfg.0.clone())), self.sh.clone(), alive); }
        }
        let look = look(cx);
        let s = lock(&self.sh).clone();
        let all = modules();
        let grid = cell(0.0, 0.0, COLS, 6.0);
        with_font(c, |c| {
            let label = "Edit Controls";
            let w = width(c.g, label, 12.0, 500) + 28.0;
            let edit = R::new(SHADOW + (grid.w - w) / 2.0, grid.y + grid.h + GAP, w, EDIT_H);
            let shapes: Vec<(R, f32)> = all.iter().map(|m| (m.1, radius(m.1))).chain([(edit, EDIT_H / 2.0)]).collect();
            self.glass.paint(c, look, &shapes);
            for (id, r) in all {
                if !matches!(id, DISPLAY | SOUND) { c.hit(r, id); }
                match id {
                    WIFI => {
                        let on = s.wifi.unwrap_or(cx.net.as_ref().is_some_and(|n| n.kind == "wifi"));
                        let name = cx.net.as_ref().filter(|n| n.kind == "wifi" && !n.ssid.is_empty()).map(|n| n.ssid.clone());
                        let sub = if on { name.unwrap_or_else(|| "Not Connected".into()) } else if s.loaded && s.wifi.is_none() { "No Adapter".into() } else { "Off".into() };
                        Self::wide(c, r, "wifi", "Wi-Fi", &sub, on, look);
                    }
                    EMPTY => self.now_playing(c, r, cx.media.as_ref(), look),
                    BLUETOOTH => Self::round(c, r, "bluetooth", s.bluetooth == Some(true), look),
                    DROP => Self::round(c, r, "wifi_tethering", false, look),
                    FOCUS => Self::wide(c, r, "bedtime", "Focus", "", false, look),
                    STAGE => Self::round(c, r, "view_carousel", false, look),
                    MIRROR => Self::round(c, r, "screen_share", false, look),
                    DISPLAY => self.slider(c, r, DISPLAY, "Display", ["light_mode", "light_mode"], s.brightness, look),
                    SOUND => {
                        let a = cx.audio.as_ref();
                        self.slider(c, r, SOUND, "Sound", ["volume_mute", "volume_up"], a.map(|a| if a.muted { 0.0 } else { a.volume }), look);
                        c.hit(R::new(r.x + PAD, r.y + 32.0, 22.0, 22.0), MUTE);
                    }
                    DARK => Self::round(c, r, "contrast", look.dark, look),
                    TIMER => Self::round(c, r, "timer", cx.countdown.active(), look),
                    CALC => Self::round(c, r, "calculate", false, look),
                    _ => Self::round(c, r, "screenshot_region", false, look),
                }
                if c.hover == id && !matches!(id, EMPTY | DISPLAY | SOUND) { c.rect(r, radius(r), super::wash(look, 0.05)); }
            }
            c.hit(edit, EDIT);
            let f = font(c.g, 12.0, 500);
            c.text(label, edit, f, look.ink, Align::Center);
        });
    }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        let close = |cx: &mut Ctx| cx.actions.push(Action::Close(super::CONTROL.into()));
        match ev {
            Input::Drag(id @ (DISPLAY | SOUND), x, _, ph) => {
                let Some(r) = modules().into_iter().find(|m| m.0 == id).map(|m| m.1) else { return };
                let t = Self::track(r);
                let v = ((x - t.x) / t.w).clamp(0.0, 1.0);
                self.drag = (ph != Phase::End).then_some((id, v));
                if id == DISPLAY { self.set_brightness(cx, v * 100.0); }
                else { if let Some(a) = cx.audio.as_mut() { (a.volume, a.muted) = (v * 100.0, false); } media::set_mute(false); media::set_volume(v * 100.0); }
            }
            Input::Wheel(SOUND, d) => media::step_volume(if d > 0 { 5 } else { -5 }),
            Input::Click(id, Btn::Left) => {
                if !matches!(id, 0 | EMPTY | DISPLAY | SOUND) { log::line(&format!("macos control center: control {id} pressed")); }
                match id {
                    WIFI => self.radio(cx, true),
                    BLUETOOTH => self.radio(cx, false),
                    MUTE => if let Some(a) = cx.audio.as_mut() { a.muted = !a.muted; media::set_mute(a.muted); },
                    PREV => media::control("previous"),
                    PLAY => media::control("togglePlayPause"),
                    NEXT => media::control("next"),
                    DARK => { let cfg = Config(cx.cfg.0.clone()); std::thread::spawn(move || { proc::run(&cfg, "switchwall", &["-ToggleMode"]); }); }
                    DROP => { close(cx); cx.actions.push(Action::open("island-panel")); }
                    FOCUS => { close(cx); menus::start("ms-settings:quiethours".into()); }
                    STAGE => { close(cx); menus::press(0, "w", windows::Win32::UI::Input::KeyboardAndMouse::VK_TAB); }
                    MIRROR => { close(cx); menus::press(0, "w", windows::Win32::UI::Input::KeyboardAndMouse::VK_K); }
                    TIMER => { close(cx); hub::set("zor-ui.rightTab", Some("timer".into())); cx.actions.push(Action::open("sidebar-right")); }
                    CALC => { close(cx); menus::start("calc.exe".into()); }
                    SHOT => { close(cx); proc::run_bg(&cx.cfg, "toggles", &["-Action", "snip"]); }
                    EDIT => { close(cx); hub::set(crate::settings::GOTO, Some("coastal|Menu bar".into())); cx.actions.push(Action::open("settings")); }
                    _ => {}
                }
            }
            Input::Click(WIFI, Btn::Right) => { close(cx); menus::start("ms-settings:network-wifi".into()); }
            Input::Click(BLUETOOTH, Btn::Right) => { close(cx); menus::start("ms-settings:bluetooth".into()); }
            _ => {}
        }
    }
    fn hand(&self, _: u32) -> bool { false }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modules_keep_their_gap_and_stay_in_the_window() {
        let all = modules();
        let g = cell(0.0, 0.0, COLS, 6.0);
        for (i, (_, a)) in all.iter().enumerate() {
            assert!(a.x >= g.x && a.x + a.w <= g.x + g.w + 0.01 && a.y + a.h <= g.y + g.h + 0.01);
            for (_, b) in &all[i + 1..] {
                let apart = a.x + a.w + GAP <= b.x + 0.01 || b.x + b.w + GAP <= a.x + 0.01 || a.y + a.h + GAP <= b.y + 0.01 || b.y + b.h + GAP <= a.y + 0.01;
                assert!(apart, "two modules are closer than the gap");
            }
        }
    }
    #[test]
    fn dragging_the_sound_slider_sets_the_volume_from_the_pointer() {
        let mut v = ControlCenter::new();
        let mut cx = Ctx::new(false);
        cx.audio = Some(media::Audio { volume: 10.0, muted: true, mic_muted: None, mic_volume: None });
        let t = ControlCenter::track(modules().into_iter().find(|m| m.0 == SOUND).unwrap().1);
        v.input(Input::Drag(SOUND, t.x + t.w * 0.5, t.y, Phase::Move), &mut cx);
        let a = cx.audio.unwrap();
        assert!((a.volume - 50.0).abs() < 0.1 && !a.muted);
    }
}
