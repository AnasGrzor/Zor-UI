//! The left sidebar (sidebar-left.js): a tab row (home, AI, translate, anime, football) over the open tab.
//! Each tab is a submodule in sidebar_left/. Slow work (bridge commands, downloads) runs on threads that
//! drop their answer in a tab's `Inbox` and call `wake()`; the tab drains it on its next paint.
//!
//! Testing aid: ZORUI_RENDER_TAB=<home|ai|translate|anime|football> makes `zorui.exe --render sidebar-left` open
//! that tab and do its network loads inline (so the PNG shows data); ZORUI_RENDER_DEMO=1 adds sample chat /
//! translator text. Neither is read by the running app's popup (they only exist in a shell you set them in).

mod ai;
mod anime;
mod football;
mod home;
mod img;
mod translate;

use crate::{
    app::{Action, Ctx},
    conf::Config,
    gfx::{alpha, Canvas, Gfx, Pixmap, R},
    macos, proc, ui,
    win::{Input, View},
};
use serde_json::{json, Value};

const TABS: [(&str, &str, &str); 5] = [("home", "home", "Home"), ("ai", "neurology", "AI"), ("translate", "translate", "Translate"), ("anime", "photo_library", "Anime"), ("football", "sports_soccer", "Football")];
/// Space around the panel in the desktop look.
const EDGE: f32 = 6.0;
const TAB0: u32 = 1; // hit ids 1..=5
const PIN: u32 = 10;
const PAGE_UP: u32 = 0x21;
const PAGE_DOWN: u32 = 0x22;
const TAB_KEY: u32 = 0x09;

/// What a tab does for the shell. `r` is the body below the tab row; hit ids are in the tab's own range.
trait Tab {
    /// The tab became visible (first time: start its loads).
    fn show(&mut self, _cx: &Ctx) {}
    fn paint(&mut self, c: &mut Canvas, cx: &Ctx, r: R);
    fn input(&mut self, ev: &Input, cx: &mut Ctx, hover: u32);
    fn frame_ms(&self) -> u32 { 0 }
    fn captures_esc(&self) -> bool { false }
    /// Shows the hand over spot `id`. False for background spots (scroll areas, panels), so the hand shows only on controls.
    fn hand(&self, id: u32) -> bool { id != 0 }
    /// Right-click menu for spot `id`. Empty: no menu.
    fn context(&mut self, _id: u32, _cx: &Ctx) -> Vec<crate::menu::Item> { vec![] }
}

pub struct SidebarLeft {
    area: (f32, f32),
    /// The macOS look (the coastal menu bar is on): glass, the system font and the system colors.
    mac: bool,
    glass: macos::Glass,
    tab: usize,
    started: bool,
    pinned: bool,
    hover: u32,
    home: home::Home,
    ai: ai::Ai,
    tr: translate::Translate,
    an: anime::Anime,
    fb: football::Football,
}

/// Ctrl+PageDown / Ctrl+Tab -> 1, Ctrl+PageUp / Ctrl+Shift+Tab -> -1.
fn tab_step(vk: u32, shift: bool) -> Option<i32> {
    match vk { PAGE_DOWN => Some(1), PAGE_UP => Some(-1), TAB_KEY => Some(if shift { -1 } else { 1 }), _ => None }
}

fn wrap_tab(cur: usize, dir: i32, n: usize) -> usize { (cur as i32 + dir).rem_euclid(n as i32) as usize }

impl SidebarLeft {
    /// `area`: the CSS-px size the popup placement gives the view (popup::area).
    pub fn new(area: (f32, f32)) -> SidebarLeft {
        SidebarLeft {
            area, mac: false, glass: Default::default(), tab: 0, started: false, pinned: false, hover: 0,
            home: Default::default(), ai: ai::Ai::new(), tr: translate::Translate::new(), an: anime::Anime::new(), fb: football::Football::new(),
        }
    }

    /// Draws in the macOS look. The window grows by the room the glass needs for its shadow, so the content keeps its width.
    pub fn with_mac(mut self, on: bool) -> Self {
        self.mac = on;
        if on { self.area.0 += macos::SHADOW + macos::EDGE_GAP - 2.0 * EDGE; }
        crate::log::line(&format!("sidebar left: panel in the {} look", if on { "macOS" } else { "desktop" }));
        self
    }

    /// The panel inside the window.
    fn panel(&self) -> R {
        let (w, h) = self.area;
        if self.mac { R::new(macos::EDGE_GAP, macos::EDGE_GAP, w - macos::SHADOW - macos::EDGE_GAP, h - 2.0 * macos::EDGE_GAP) }
        else { R::new(EDGE, EDGE, w - 2.0 * EDGE, h - 2.0 * EDGE) }
    }

    fn cur(&mut self) -> &mut dyn Tab {
        match self.tab { 0 => &mut self.home, 1 => &mut self.ai, 2 => &mut self.tr, 3 => &mut self.an, _ => &mut self.fb }
    }
    fn cur_ref(&self) -> &dyn Tab {
        match self.tab { 0 => &self.home, 1 => &self.ai, 2 => &self.tr, 3 => &self.an, _ => &self.fb }
    }

    fn go(&mut self, tab: usize, cx: &mut Ctx) {
        self.tab = tab.min(TABS.len() - 1);
        if !sync() {
            cx.state.update(|v| v["leftTab"] = json!(TABS[self.tab].0));
        }
        self.cur().show(cx);
    }
}

impl View for SidebarLeft {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { self.area }

    fn hand(&self, id: u32) -> bool { self.cur_ref().hand(id) }

    fn key(&self, _: &Ctx) -> String {
        match self.cur_ref().frame_ms() { 0 => String::new(), ms => ((crate::hub::now_ms() / ms as f64) as u64).to_string() }
    }

    fn frame_ms(&self) -> u32 { self.cur_ref().frame_ms() }
    fn context(&mut self, id: u32, cx: &Ctx) -> Vec<crate::menu::Item> { self.cur().context(id, cx) }
    fn captures_esc(&self) -> bool { self.cur_ref().captures_esc() }

    fn wants_behind(&self) -> bool { self.mac }
    fn behind(&mut self, screen: Option<Pixmap>) { if let Some(p) = screen { self.glass.set(p); } }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        if !self.mac { return self.paint_panel(c, cx); }
        let was = crate::conf::set_preview(Some(macos::palette(macos::look(cx))));
        macos::with_font(c, |c| self.paint_panel(c, cx));
        crate::conf::set_preview(was);
    }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        match &ev {
            Input::Key { vk, ctrl: true, shift, .. } if tab_step(*vk, *shift).is_some() => {
                let next = wrap_tab(self.tab, tab_step(*vk, *shift).unwrap_or(1), TABS.len());
                return self.go(next, cx);
            }
            Input::Click(id, _) if (TAB0..TAB0 + TABS.len() as u32).contains(id) => return self.go((*id - TAB0) as usize, cx),
            Input::Click(PIN, _) => {
                self.pinned = !self.pinned;
                cx.actions.push(Action::TogglePin("sidebar-left".into()));
                return;
            }
            Input::Hover(id) => self.hover = *id,
            _ => {}
        }
        let hover = self.hover;
        self.cur().input(&ev, cx, hover);
    }
}

impl SidebarLeft {
    fn paint_panel(&mut self, c: &mut Canvas, cx: &Ctx) {
        if !self.started {
            self.started = true;
            let name = std::env::var("ZORUI_RENDER_TAB").ok().or_else(|| cx.state.v["leftTab"].as_str().map(String::from)).unwrap_or_default();
            self.tab = TABS.iter().position(|t| t.0 == name).unwrap_or(0);
            self.cur().show(cx);
        }
        let panel = self.panel();
        if self.mac { self.glass.paint(c, macos::look(cx), &[(panel, macos::SIDEBAR_RADIUS)]); } else { ui::panel(c, cx, panel, 30.0); }
        let (x, y, w) = (panel.x + 12.0, panel.y + 12.0, panel.w - 24.0);
        // the tab row: only the open tab shows its label
        let items: Vec<(&str, &str)> = TABS.iter().enumerate().map(|(i, t)| (t.1, if i == self.tab { t.2 } else { "" })).collect();
        ui::tabs(c, cx, R::new(x, y, w - 42.0, 46.0), TAB0, &items, self.tab, self.mac.then(|| macos::segment(macos::look(cx))));
        let pin = R::new(x + w - 36.0, y + 5.0, 36.0, 36.0);
        let kind = if self.pinned { ui::IconKind::Tonal } else { ui::IconKind::Plain };
        ui::icon_btn(c, cx, pin, PIN, "keep", kind, 24.0, self.pinned);
        let body = R::new(x, y + 56.0, w, panel.y + panel.h - 12.0 - (y + 56.0));
        self.cur().paint(c, cx, body);
    }
}

// ------------------------------------------------------------------ helpers the tabs share

/// `--render` mode: loads run inline so one paint shows their result.
fn sync() -> bool { std::env::var_os("ZORUI_RENDER_TAB").is_some() }


fn bg(f: impl FnOnce() + Send + 'static) { if sync() { f() } else { std::thread::spawn(f); } }

// the chat pieces live in chat_ui, shared with the buddy chat window; the tabs reach them through here
pub use crate::chat_ui::{dots, field, md, wake, Inbox};

/// One bridge command on a thread; `done` gets its JSON line (Null when it failed) and then the UI wakes.
fn call(cx: &Ctx, name: &str, args: Vec<String>, done: impl FnOnce(Value) + Send + 'static) {
    let (cfg, name) = (Config(cx.cfg.0.clone()), name.to_string());
    bg(move || {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        done(proc::bridge(&cfg, &name, &a));
        wake();
    });
}

/// `bridge('config-set', key, JSON.stringify(v))` in the background.
fn config_set(cx: &Ctx, key: &str, v: Value) { if !sync() { call(cx, "config-set", vec![key.into(), v.to_string()], |_| {}); } }

/// `.err`: a red-tinted message box. Returns its height.
fn err_box(c: &mut Canvas, cx: &Ctx, r: R, msg: &str) -> f32 {
    use crate::gfx::{txt, Align};
    let h = c.g.measure_wrapped(msg, txt(13.0, 400), r.w - 24.0) + 20.0;
    c.rect(R::new(r.x, r.y, r.w, h), 17.0, alpha(cx.theme.c("error"), 0.18));
    c.para(msg, R::new(r.x + 12.0, r.y + 10.0, r.w - 24.0, h - 20.0), txt(13.0, 400), cx.theme.c("onSurface"), Align::Left);
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_macos_look_keeps_every_tab_in_the_glass() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut cx = Ctx::new(false);
        cx.cfg = Config::parse(r#"{"desktop":{"coastal":true}}"#);
        assert!(!SidebarLeft::new((480.0, 900.0)).wants_behind());
        let mut s = SidebarLeft::new((480.0, 900.0)).with_mac(true);
        s.started = true; // no loads: the tabs draw what they have
        let (w, h) = s.size(&g, &cx, 1.0);
        let p = s.panel();
        assert_eq!((p.x, p.w), (macos::EDGE_GAP, 468.0), "at the screen's edge and as wide as the desktop look");
        let mut screen = Pixmap::new(w as u32, h as u32).unwrap();
        screen.fill(tiny_skia::Color::from_rgba8(200, 60, 20, 255));
        s.behind(Some(screen));
        let mut px = vec![0u8; (w as u32 * h as u32 * 4) as usize];
        for tab in 0..TABS.len() {
            s.tab = tab;
            let mut c = Canvas::new(&g, &mut px, w as u32, h as u32, 1.0, 0).unwrap();
            s.paint(&mut c, &cx);
            for (id, x) in [(TAB0, p.x), (PIN, p.x + p.w)] { assert!(c.hits.iter().any(|h| h.1 == id && (h.0.x - x).abs() < 60.0), "tab {tab}: {id} is in the panel's top row"); }
            assert!(c.hits.iter().all(|h| h.0.x >= p.x), "tab {tab}");
        }
        let i = ((h as u32 / 2 * w as u32 + p.x as u32 + 5) * 4) as usize;
        assert!(px[i] != px[i + 2], "the glass shows the colour behind it: {:?}", &px[i..i + 4]);
        assert_eq!(cx.theme.c("primary"), crate::conf::Theme::parse("").c("primary"), "the system palette ends with the paint");
    }

    #[test]
    fn a_rings_track_differs_from_its_value_in_the_macos_palette() {
        let cx = Ctx::new(false);
        for look in [macos::LIGHT, macos::DARK] {
            let was = crate::conf::set_preview(Some(macos::palette(look)));
            assert_ne!(ui::tonal(&cx).0, cx.theme.c("primary"));
            crate::conf::set_preview(was);
        }
        assert_eq!(ui::tonal(&cx).0, cx.theme.c("secondaryContainer"), "the desktop look keeps its own");
    }

    #[test]
    fn tab_cycling() {
        assert_eq!(tab_step(PAGE_DOWN, false), Some(1));
        assert_eq!(tab_step(PAGE_UP, false), Some(-1));
        assert_eq!(tab_step(TAB_KEY, true), Some(-1));
        assert_eq!(tab_step(0x41, false), None);
        assert_eq!(wrap_tab(0, -1, 5), 4);
        assert_eq!(wrap_tab(4, 1, 5), 0);
        assert_eq!(wrap_tab(2, 1, 5), 3);
    }
}
