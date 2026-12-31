//! The macOS menu bar: the Apple menu and the front app's menus on the left, status items and the clock on the right.

use super::{font, icons, menus::{self, Front, Owner}, width, with_font};
use crate::{
    app::{Action, Ctx},
    bar::{self, Bar, Edge},
    conf::Config,
    desk::coastal,
    gfx::{alpha, ico, Align, Canvas, Color, Gfx, Pixmap, R},
    hub, log, media, proc, sys, util,
    win::{Btn, Input, Phase, View},
};
use std::{cell::RefCell, collections::HashMap, sync::Arc};
use windows::Win32::{
    Foundation::{HWND, SYSTEMTIME},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
};

/// The menu bar of macOS 26 on a display without a notch.
pub const HEIGHT: f32 = 31.0;
const TEXT: f32 = 13.0;
/// From the screen edge to the first and last item, and from an item's edge to its content.
const EDGE: f32 = 10.0;
const PAD: f32 = 10.0;
const STATUS_PAD: f32 = 7.0;
/// The lit capsule's space above and below.
const LIT_GAP: f32 = 4.0;
const TRAY_ICON: f32 = 16.0;
/// Between the island and the items beside it.
const ISLAND_GAP: f32 = 8.0;
/// The least space the island needs, and what it leaves for the last status items on a narrow bar.
const ISLAND_MIN: f32 = 150.0;
const STATUS_KEEP: f32 = 190.0;

const APPLE: u32 = 1;
const TITLE: u32 = 10; // + index
const REC: u32 = 100;
const TIMER: u32 = 101;
const PLAYING: u32 = 102;
const BATTERY: u32 = 103;
pub const WIFI: u32 = 104;
pub const SEARCH: u32 = 105;
pub const CONTROL: u32 = 106;
pub const CLOCK: u32 = 107;
const AGENT: u32 = 108;
const EMPTY: u32 = 200;
const TRAY: u32 = 0x400; // + index

pub fn height(cfg: &Config) -> f32 { coastal::number(cfg, "barHeight", HEIGHT, 24.0, 56.0) }

/// The optional tint behind the bar (macOS 26 draws none).
pub fn paint_background(c: &mut Canvas, cfg: &Config, r: R) {
    let opacity = coastal::number(cfg, "barOpacity", 0.0, 0.0, 0.9);
    if opacity > 0.0 { c.rect(r, 0.0, alpha(coastal::tint(cfg, "barTint", 0xFF101B30), opacity)); }
}

/// "Wed Dec 23  8:25 PM", the macOS default clock.
pub fn clock(now: &SYSTEMTIME, h24: bool) -> String {
    let (h, m) = (now.wHour, now.wMinute);
    let time = if h24 { format!("{h:02}:{m:02}") } else { format!("{}:{m:02} {}", if h.is_multiple_of(12) { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }) };
    format!("{}  {time}", util::date_fmt(now, "ddd MMM d"))
}

thread_local! {
    /// Status items whose panel is open: their capsules stay lit.
    static SHOWN: RefCell<Vec<u32>> = const { RefCell::new(vec![]) };
}
/// Held by a panel's view: its status item is lit until the panel closes.
pub struct Lit(u32);
impl Lit { pub fn new(id: u32) -> Lit { SHOWN.with_borrow_mut(|v| v.push(id)); Lit(id) } }
impl Drop for Lit {
    fn drop(&mut self) { SHOWN.with_borrow_mut(|v| if let Some(i) = v.iter().position(|x| *x == self.0) { v.remove(i); }); }
}

/// One status item: its hit id and the width of its content.
enum Status { Icon(&'static str, Color), Text(String), Tray(Pixmap), Battery(sys::Battery), Wifi(u32, bool), Search, Control(Color), Playing }

type TrayPicture = (Arc<(Vec<u8>, u32, u32)>, u32, Pixmap);

pub struct MenuBar {
    /// This bar's monitor (physical px): x, y, width, height.
    mon: (i32, i32, i32, i32),
    front: RefCell<Front>,
    /// Hit id and rect of every item painted last.
    spots: Vec<(u32, R)>,
    tray: HashMap<String, TrayPicture>,
    tray_ids: Vec<String>,
    scale: f32,
    /// The Dynamic Island in the middle of the bar, and whether it shows (None: not painted yet).
    island: Bar,
    island_state: Option<&'static str>,
    /// Made-up data: nothing to log.
    sample: bool,
}

/// Where the island may go, between the end of the menus and the status items (`status`: their left edge). On a narrow bar
/// status items give way to it, as they do to a Mac's notch. None: the menus leave no room.
fn island_room(menus: f32, status: f32, w: f32) -> Option<(f32, f32)> {
    let lo = menus + ISLAND_GAP;
    let need = lo + ISLAND_MIN;
    let free = status - ISLAND_GAP;
    if free >= need { Some((lo, free)) } else { (need <= w - STATUS_KEEP).then_some((lo, need)) }
}

impl MenuBar {
    pub fn new(mon: (i32, i32, i32, i32)) -> MenuBar {
        MenuBar { mon, front: RefCell::new(Front::desktop()), spots: vec![], tray: HashMap::new(), tray_ids: vec![], scale: 1.0, island: Bar::mac_island(mon), island_state: None, sample: false }
    }

    /// `--render` and tests: the bar with a made-up front app.
    pub fn sample(mon: (i32, i32, i32, i32), front: Front) -> MenuBar { MenuBar { front: RefCell::new(front), sample: true, ..MenuBar::new(mon) } }

    fn owner(&self, id: u32) -> Owner { (id, self.mon.0, self.mon.1) }

    /// The front app's window is on another monitor: macOS dims the menu bar there.
    fn away(&self) -> bool {
        let h = self.front.borrow().hwnd;
        if h == 0 { return false; }
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let known = unsafe { GetMonitorInfoW(MonitorFromWindow(HWND(h as _), MONITOR_DEFAULTTONEAREST), &mut info) }.as_bool();
        // the desktop window spans every monitor, so it belongs to all of them
        known && !self.front.borrow().process.is_empty() && (info.rcMonitor.left, info.rcMonitor.top) != (self.mon.0, self.mon.1)
    }

    /// A tray icon in the menu bar's single-tone style, at `px`.
    fn tray_icon(&mut self, icon: &crate::tray::Icon, px: u32) -> Option<Pixmap> {
        let rgba = icon.rgba.as_ref()?;
        if !self.tray.get(&icon.id).is_some_and(|e| Arc::ptr_eq(&e.0, rgba) && e.1 == px) {
            let mut img = crate::bar::rgba_to_pixmap(&rgba.0, rgba.1, rgba.2, px)?;
            for p in img.data_mut().as_chunks_mut::<4>().0 {
                let grey = ((p[0] as u32 * 18 + p[1] as u32 * 183 + p[2] as u32 * 55) >> 8) as u8;
                (p[0], p[1], p[2]) = (grey, grey, grey);
            }
            self.tray.insert(icon.id.clone(), (rgba.clone(), px, img));
        }
        self.tray.get(&icon.id).map(|e| e.2.clone())
    }

    /// The status items from the left, each with its content width. `island`: the island shows, so what it reports gets no item.
    fn status(&mut self, c: &Canvas, cx: &Ctx, island: bool) -> Vec<(u32, f32, Status)> {
        let shows = |key: &str| coastal::on(&cx.cfg, key);
        let mut v = vec![];
        self.tray_ids.clear();
        if shows("tray") {
            let px = (TRAY_ICON * c.scale).round() as u32;
            let icons: Vec<_> = cx.tray.iter().filter(|i| i.rgba.is_some()).cloned().collect();
            self.tray.retain(|id, _| icons.iter().any(|i| &i.id == id));
            for i in icons {
                let Some(img) = self.tray_icon(&i, px) else { continue };
                v.push((TRAY + self.tray_ids.len() as u32, TRAY_ICON, Status::Tray(img)));
                self.tray_ids.push(i.id);
            }
        }
        let alone = |key: &str| !island || cx.cfg.get(&format!("island.{key}")).as_bool() == Some(false);
        // without the island, a coding agent waiting for an answer gets a status item of its own
        if alone("agents") && cx.agents.iter().any(|a| a["state"] == "waiting") { v.push((AGENT, 16.0, Status::Icon("notifications_active", 0xFFFF9F0A))); }
        if alone("recording") && hub::get("zor-ui.rec").is_some() { v.push((REC, 16.0, Status::Icon("stop_circle", 0xFFFF453A))); }
        if let Some((_, _, text)) = Bar::timer_chip(cx).filter(|_| alone("timer")) { v.push((TIMER, width(c.g, &text, TEXT, 500).ceil(), Status::Text(text))); }
        if alone("media") && cx.media.as_ref().is_some_and(|m| m.playing) { v.push((PLAYING, 16.0, Status::Playing)); }
        if shows("system") {
            if let Some(b) = cx.battery.clone() { v.push((BATTERY, 25.0, Status::Battery(b))); }
            let net = cx.net.as_ref();
            let bars = net.map_or(0, |n| if n.kind != "wifi" || n.signal >= 60 { 3 } else if n.signal >= 30 { 2 } else { 1 });
            v.push((WIFI, 17.0, Status::Wifi(bars, net.is_none())));
            v.push((SEARCH, 15.0, Status::Search));
            // the orange or green dot beside Control Center while an app listens or films
            let live = if cx.privacy.cam.is_some() { 0xFF30D158 } else if cx.privacy.mic.is_some() { 0xFFFF9F0A } else { 0 };
            v.push((CONTROL, if live == 0 { 17.0 } else { 26.0 }, Status::Control(live)));
        }
        if shows("clock") {
            let text = clock(&util::now(), cx.cfg.get("use24h").as_bool() != Some(false));
            v.push((CLOCK, width(c.g, &text, TEXT, 500).ceil(), Status::Text(text)));
        }
        v
    }

    #[cfg(test)]
    fn island_rect(&self) -> Option<R> { self.island.island_at() }

    fn draw_status(c: &mut Canvas, s: &Status, x: f32, y: f32, ink: Color) {
        match s {
            Status::Icon(name, col) => c.icon(name, R::new(x, y - 10.0, 16.0, 20.0), ico(17.0, true), *col),
            Status::Text(t) => { let f = font(c.g, TEXT, 500); c.text(t, R::new(x, y - 10.0, 400.0, 20.0), f, ink, Align::Left) }
            Status::Tray(img) => c.image(img, R::new(x, y - TRAY_ICON / 2.0, TRAY_ICON, TRAY_ICON), (ink >> 24) as f32 / 255.0),
            Status::Battery(b) => icons::battery(c, x, y, b.percent, b.charging, ink, if b.percent < 20.0 && !b.charging { 0xFFFF453A } else { ink }),
            Status::Wifi(bars, off) => icons::wifi(c, x + 8.5, y, 17.0, *bars, *off, ink),
            Status::Search => icons::search(c, x + 7.5, y, 15.0, ink),
            Status::Control(live) => { icons::control(c, x + 8.5, y, 16.0, ink); if *live != 0 { c.circle(x + 23.0, y, 3.0, *live); } }
            Status::Playing => icons::now_playing(c, x + 8.0, y, 16.0, ink),
        }
    }

    /// The point a menu or panel hangs from: the item's left edge (or right, for panels) at the bar's lower edge, physical px.
    pub fn below(&self, id: u32, right: bool) -> (i32, i32) {
        let r = self.spots.iter().find(|s| s.0 == id).map_or(R::default(), |s| s.1);
        let x = if right { r.x + r.w } else { r.x };
        (self.mon.0 + (x * self.scale).round() as i32, self.mon.1 + ((r.y + r.h) * self.scale).round() as i32)
    }

    fn open_menu(&self, id: u32, cx: &mut Ctx) {
        let front = self.front.borrow().clone();
        let (owner, at) = (self.owner(id), self.below(id, false));
        let rows = match id {
            APPLE => menus::apple(&front),
            WIFI => { menus::load_wifi(cx, owner, at); menus::wifi(None, None) }
            BATTERY => match &cx.battery { Some(b) => menus::battery(b), None => return },
            _ => { let at = (id - TITLE) as usize; match front.titles().get(at) { Some(t) => menus::entries(&front, at, t, cx), None => return } }
        };
        cx.actions.push(Action::MacMenu(rows, at, owner));
    }

    /// Logs the island coming and going.
    fn note_island(&mut self, state: &'static str) {
        if self.island_state.replace(state) == Some(state) || self.sample { return; }
        log::line(&format!("macos bar: Dynamic Island on display {},{}: {state}", self.mon.0, self.mon.1));
    }

    fn has_menu(&self, id: u32) -> bool { matches!(id, APPLE | WIFI | BATTERY) || (TITLE..REC).contains(&id) }

    fn panel(&self, cx: &mut Ctx, name: &str) {
        cx.actions.push(Action::CloseMenu);
        cx.actions.push(Action::Open { name: name.into(), mon: Some((self.mon.0, self.mon.1)), at: None, pill: None });
    }
}

/// Black or white, whichever reads on the wallpaper under the bar.
fn ink_on_wallpaper(mon: (i32, i32, i32, i32)) -> Color {
    thread_local! { static KEPT: RefCell<Vec<(usize, Color)>> = const { RefCell::new(vec![]) }; }
    let Some((_, image)) = coastal::wallpaper_frame(mon.0 + mon.2 / 2, mon.1 + mon.3 / 2) else { return 0xFFFFFFFF };
    let key = std::rc::Rc::as_ptr(&image) as usize;
    KEPT.with_borrow_mut(|kept| {
        if let Some(k) = kept.iter().find(|k| k.0 == key) { return k.1; }
        let light = super::brightness(&image, HEIGHT as u32);
        let ink = if light > 0.62 { 0xD9000000 } else { 0xFFFFFFFF };
        log::line(&format!("macos bar: wallpaper brightness {light:.2} under the bar, {} text", if light > 0.62 { "black" } else { "white" }));
        kept.clear();
        kept.push((key, ink));
        ink
    })
}

/// Made-up app icons for the Settings preview, in the place of the real tray.
fn sample_tray() -> Vec<crate::tray::Icon> {
    [("sample-a", [90, 160, 250, 255]), ("sample-b", [240, 200, 120, 255])].into_iter().map(|(id, color): (&str, [u8; 4])| {
        const SIDE: u32 = 32;
        let dot = |i: u32| { let (x, y) = ((i % SIDE) as f32 - 15.5, (i / SIDE) as f32 - 15.5); x.hypot(y) <= 14.0 };
        let rgba = (0..SIDE * SIDE).flat_map(|i| if dot(i) { color } else { [0; 4] }).collect();
        crate::tray::Icon { id: id.into(), rgba: Some(Arc::new((rgba, SIDE, SIDE))), ..Default::default() }
    }).collect()
}

/// The Settings preview: this same bar over the desktop's sample state, across `r`.
pub fn paint_preview(c: &mut Canvas, cfg: &Config, r: R) {
    let mut cx = Ctx::new(false);
    cx.cfg = Config(cfg.0.clone());
    cx.tray = sample_tray();
    cx.motion = false;
    cx.media = Some(crate::bar::island_sample_media());
    cx.net = Some(sys::Net { kind: "wifi", signal: 90, ..Default::default() });
    cx.battery = None;
    let px = |v: f32| (v * c.scale).round().max(1.0) as u32;
    let (w, h) = (px(r.w), px(r.h));
    // few menus and no battery, so the island and the app icons both fit in the narrow Settings row
    let front = Front { name: "Finder".into(), native: vec!["File".into()], ..Default::default() };
    let mut bar = MenuBar::sample((0, 0, w as i32, h as i32), front);
    let Some(mut layer) = Pixmap::new(w, h) else { return };
    let Some(mut to) = Canvas::new(c.g, layer.data_mut(), w, h, c.scale, 0) else { return };
    bar.paint(&mut to, &cx);
    drop(to);
    c.image(&layer, r, 1.0);
}

impl View for MenuBar {
    fn size(&self, _: &Gfx, cx: &Ctx, scale: f32) -> (f32, f32) { (self.mon.2 as f32 / scale, height(&cx.cfg)) }

    fn accepts_files(&self) -> bool { true }
    fn file_regions(&self, hits: &[(R, u32)], w: f32, h: f32) -> Vec<R> { self.island.file_regions(hits, w, h) }

    fn key(&self, cx: &Ctx) -> String {
        let last = self.front.borrow().clone();
        let now = menus::front(&last);
        if now != last {
            log::line(&format!("macos bar: front app is {} with {} menus", now.name, now.titles().len()));
            *self.front.borrow_mut() = now;
        }
        let t = util::now();
        format!("{}:{}:{}:{:?}:{}:{:?}", t.wDay, t.wHour, t.wMinute, menus::open(), self.away(), SHOWN.with_borrow(|v| v.clone())) + &self.front.borrow().name + &self.front.borrow().hwnd.to_string()
            + &if bar::island_side(&cx.cfg).is_some() { self.island.key(cx) } else { String::new() }
    }

    /// How soon the menus follow a change of the front app.
    fn poll_ms(&self) -> u32 { 200 }

    fn frame_ms(&self) -> u32 { self.island.frame_ms() }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        self.scale = c.scale;
        self.spots.clear();
        let h = height(&cx.cfg);
        let bar = R::new(0.0, 0.0, c.w, h);
        paint_background(c, &cx.cfg, bar);
        // a nearly clear fill, so clicks on the empty bar don't fall through to the wallpaper
        c.rect(bar, 0.0, 0x0100_0000);
        c.hit(bar, EMPTY);
        let ink = ink_on_wallpaper(self.mon);
        let ink = if self.away() { alpha(ink, 0.45) } else { ink };
        let (cy, lit_col) = (h / 2.0, alpha(ink | 0xFF00_0000, 0.20));
        let lit_ids: Vec<u32> = menus::open().filter(|o| (o.1, o.2) == (self.mon.0, self.mon.1)).map(|o| o.0).into_iter().chain(SHOWN.with_borrow(|v| v.clone())).collect();
        with_font(c, |c| {
            // the app's menus keep their place; status items that don't fit give way from the left, as on macOS
            let front = self.front.borrow().clone();
            let titles = front.titles();
            let mut left: Vec<(u32, f32, Option<(String, u16)>)> = vec![(APPLE, 15.0, None)];
            for (i, t) in titles.into_iter().enumerate() {
                let weight = if i == 0 { 700 } else { 500 };
                left.push((TITLE + i as u32, width(c.g, &t, TEXT, weight).ceil(), Some((t, weight))));
            }
            let capsule = |x: f32, w: f32| R::new(x, LIT_GAP, w, h - 2.0 * LIT_GAP);
            let mut x = EDGE - 2.0;
            for (id, w, text) in left {
                let r = R::new(x, 0.0, w + 2.0 * PAD, h);
                if r.x + r.w > c.w - EDGE { break; }
                c.hit(r, id);
                if lit_ids.contains(&id) { let lit = capsule(r.x, r.w); c.rect(lit, lit.h / 2.0, lit_col); }
                match text {
                    None => icons::apple(c, r.x + r.w / 2.0, cy - 0.5, 15.0, ink),
                    Some((t, weight)) => { let f = font(c.g, TEXT, weight); c.text(&t, R::new(r.x + PAD, cy - 10.0, w + 2.0, 20.0), f, ink, Align::Left) }
                }
                self.spots.push((id, r));
                x += r.w;
            }
            let wanted = bar::island_side(&cx.cfg).is_some();
            let mut status = self.status(c, cx, wanted);
            let start = |c: &Canvas, s: &[(u32, f32, Status)]| c.w - EDGE + 3.0 - s.iter().map(|s| s.1 + 2.0 * STATUS_PAD).sum::<f32>();
            let room = if wanted { island_room(x, start(c, &status), c.w) } else { None };
            if wanted && room.is_none() { status = self.status(c, cx, false); }
            let island = room.and_then(|room| self.island.paint_mac_island(c, cx, bar, room, None));
            if island.is_none() { self.island.rest(); }
            self.note_island(match (wanted, room, island) {
                (false, ..) => "off, status items take over",
                (_, None, _) => "no room beside the menus, status items take over",
                (.., None) => "on, nothing to show",
                _ => "on",
            });
            let taken = island.map_or(x + PAD, |r| r.x + r.w + ISLAND_GAP);
            let mut sx = start(c, &status);
            for (id, w, item) in status {
                let r = R::new(sx, 0.0, w + 2.0 * STATUS_PAD, h);
                sx += r.w;
                if r.x < taken { continue; }
                c.hit(r, id);
                if lit_ids.contains(&id) { let lit = capsule(r.x, r.w); c.rect(lit, lit.h / 2.0, lit_col); }
                Self::draw_status(c, &item, r.x + STATUS_PAD, cy, ink);
                self.spots.push((id, r));
            }
        });
    }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        let open = menus::open();
        // the island follows the pointer in and out, and takes what lands on it
        match &ev {
            Input::Hover(id) => self.island.input(Input::Hover(*id), cx),
            Input::Click(id, _) | Input::Wheel(id, _) | Input::Files(id, _) if Bar::island_id(*id) => {
                if matches!(ev, Input::Click(..)) { log::line(&format!("macos bar: island clicked ({id:#x})")); }
                return self.island.input(ev, cx);
            }
            _ => {}
        }
        match ev {
            // macOS menus open on the press, not the release
            Input::Drag(id, _, _, Phase::Start) => {
                if self.has_menu(id) {
                    let me = self.owner(id);
                    if open == Some(me) { cx.actions.push(Action::CloseMenu); } else { self.open_menu(id, cx); }
                } else if open.is_some() { cx.actions.push(Action::CloseMenu); }
            }
            // with one menu open, the pointer opens the next
            Input::Hover(id) if self.has_menu(id) && open.is_some_and(|o| o != self.owner(id)) => self.open_menu(id, cx),
            Input::Click(APPLE, Btn::Right) => { let at = self.below(APPLE, false); cx.actions.push(Action::MacMenu(menus::zor(), at, self.owner(APPLE))); }
            Input::Click(SEARCH, Btn::Left) => self.panel(cx, super::SPOTLIGHT),
            Input::Click(CONTROL | PLAYING, Btn::Left) => self.panel(cx, super::CONTROL),
            Input::Click(CLOCK, Btn::Left) => self.panel(cx, super::CENTER),
            Input::Click(AGENT, Btn::Left) => self.panel(cx, "island-panel"),
            Input::Click(TIMER, Btn::Left) => self.panel(cx, if cx.countdown.active() { "island-panel" } else { hub::set("zor-ui.rightTab", Some("timer".into())); hub::set("zor-ui.timerDone", None); "sidebar-right" }),
            Input::Click(REC, Btn::Left) => {
                hub::set("zor-ui.rec", None);
                let cfg = Config(cx.cfg.0.clone());
                std::thread::spawn(move || { proc::bridge(&cfg, "record", &["stop"]); });
            }
            Input::Click(id, b) if (TRAY..TRAY + 0x100).contains(&id) => if let Some(t) = self.tray_ids.get((id - TRAY) as usize) { crate::tray::click_btn(t, b); },
            Input::Wheel(CONTROL, d) => media::step_volume(if d > 0 { 5 } else { -5 }),
            _ => {}
        }
    }

    fn hand(&self, _: u32) -> bool { false }
    fn popup_edge(&self) -> Option<Edge> { Some(Edge::Top) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::Weather;

    fn painted(json: &str, front: Front, w: u32) -> (MenuBar, Vec<u8>) {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut cx = Ctx::new(false);
        cx.cfg = Config::parse(json);
        cx.battery = Some(sys::Battery { percent: 80.0, charging: false, full: false, secs_left: None });
        cx.weather = None::<Weather>;
        let mut bar = MenuBar::sample((0, 0, w as i32, 1080), front);
        let mut px = vec![0; (w * HEIGHT as u32 * 4) as usize];
        let mut c = Canvas::new(&g, &mut px, w, HEIGHT as u32, 1.0, 0).unwrap();
        bar.paint(&mut c, &cx);
        drop(c);
        (bar, px)
    }
    const MAC: &str = r#"{"desktop":{"coastal":true}}"#;

    #[test]
    fn the_clock_reads_like_macos() {
        let t = SYSTEMTIME { wYear: 2026, wMonth: 12, wDayOfWeek: 3, wDay: 23, wHour: 20, wMinute: 5, ..Default::default() };
        assert_eq!(clock(&t, false), "Wed Dec 23  8:05 PM");
        assert_eq!(clock(&t, true), "Wed Dec 23  20:05");
        assert_eq!(clock(&SYSTEMTIME { wHour: 0, ..t }, false), "Wed Dec 23  12:05 AM");
    }

    #[test]
    fn items_keep_macos_order_and_never_overlap() {
        let (bar, px) = painted(MAC, Front::desktop(), 1440);
        let ids: Vec<u32> = bar.spots.iter().map(|s| s.0).collect();
        assert_eq!(ids[..8], [APPLE, TITLE, TITLE + 1, TITLE + 2, TITLE + 3, TITLE + 4, TITLE + 5, TITLE + 6]);
        assert_eq!(ids[ids.len() - 5..], [BATTERY, WIFI, SEARCH, CONTROL, CLOCK]);
        assert!(bar.spots.windows(2).all(|w| w[0].1.x + w[0].1.w <= w[1].1.x + 0.01));
        let last = bar.spots.last().unwrap().1;
        assert!(last.x + last.w <= 1440.0, "the clock stays on the screen");
        assert!(px.as_chunks::<4>().0.iter().all(|p| p[3] != 0), "the empty bar still takes clicks");
    }

    #[test]
    fn a_narrow_bar_drops_status_items_before_the_menus() {
        let (bar, _) = painted(MAC, Front::desktop(), 560);
        let ids: Vec<u32> = bar.spots.iter().map(|s| s.0).collect();
        assert!(ids.contains(&(TITLE + 6)) && !ids.contains(&BATTERY));
        assert!(bar.spots.windows(2).all(|w| w[0].1.x + w[0].1.w <= w[1].1.x + 0.01));
    }

    #[test]
    fn the_island_sits_between_the_menus_and_the_status_items() {
        for w in [1920, 1440, 900, 800] {
            let (bar, _) = painted(MAC, Front::desktop(), w);
            let r = bar.island_rect().unwrap_or_else(|| panic!("no island at {w}"));
            assert!(r.y >= 3.0 && r.y + r.h <= HEIGHT - 3.0, "{r:?}");
            assert!(bar.spots.iter().all(|(_, s)| s.x + s.w <= r.x - 7.9 || s.x >= r.x + r.w + 7.9), "{w}: {r:?} {:?}", bar.spots);
            assert!(bar.spots.iter().any(|s| s.0 == CLOCK), "the clock stays at {w}");
            if w >= 1440 { assert!((r.x + r.w / 2.0 - w as f32 / 2.0).abs() < 1.0, "centred at {w}: {r:?}"); }
        }
        assert!(painted(MAC, Front::desktop(), 560).0.island_rect().is_none(), "no room on a very narrow bar");
        assert_eq!(island_room(400.0, 700.0, 1000.0), Some((408.0, 692.0)));
        assert_eq!(island_room(400.0, 500.0, 1000.0), Some((408.0, 558.0)), "status items give way");
        assert_eq!(island_room(700.0, 720.0, 1000.0), None);
    }

    #[test]
    fn the_switch_swaps_the_island_for_status_items() {
        const OFF: &str = r#"{"desktop":{"coastal":true,"coastalOptions":{"island":false}}}"#;
        let (off, _) = painted(OFF, Front::desktop(), 1440);
        assert!(off.island_rect().is_none() && off.frame_ms() == 0);
        assert!(painted(r#"{"desktop":{"coastal":true},"island":{"visible":false}}"#, Front::desktop(), 1440).0.island_rect().is_none());
        let with_song = |json: &str| {
            let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
            let mut cx = Ctx::new(false);
            cx.cfg = Config::parse(json);
            cx.motion = false;
            cx.media = Some(crate::bar::island_sample_media());
            let mut bar = MenuBar::sample((0, 0, 1440, 1080), Front::desktop());
            let mut px = vec![0; 1440 * HEIGHT as usize * 4];
            let mut c = Canvas::new(&g, &mut px, 1440, HEIGHT as u32, 1.0, 0).unwrap();
            bar.paint(&mut c, &cx);
            (bar.island_rect().is_some(), bar.spots.iter().any(|s| s.0 == PLAYING), bar.frame_ms() > 0)
        };
        assert_eq!(with_song(MAC), (true, false, true), "the island shows the song");
        assert_eq!(with_song(OFF), (false, true, false), "the status item does");
        assert_eq!(with_song(r#"{"desktop":{"coastal":true},"island":{"media":false}}"#), (true, true, false), "the island leaves songs out");
    }

    #[test]
    fn a_click_on_the_island_opens_its_panel_under_it() {
        let (mut bar, _) = painted(r#"{"desktop":{"coastal":true},"island":{"click":"panel"}}"#, Front::desktop(), 1440);
        let r = bar.island_rect().unwrap();
        let mut cx = Ctx::new(false);
        bar.input(Input::Click(crate::bar::ISLAND, Btn::Left), &mut cx);
        let Some(Action::Open { name, at: Some((_, y)), pill: Some(_), .. }) = cx.actions.pop() else { panic!("no panel") };
        assert!(name == "island-panel" && y as f32 >= r.y + r.h);
    }

    #[test]
    fn a_press_opens_a_menu_and_hovering_moves_to_the_next() {
        let (mut bar, _) = painted(MAC, Front::desktop(), 1440);
        let mut cx = Ctx::new(false);
        bar.input(Input::Hover(TITLE + 1), &mut cx);
        assert!(cx.actions.is_empty(), "hovering alone opens nothing");
        bar.input(Input::Drag(APPLE, 0.0, 0.0, Phase::Start), &mut cx);
        let Some(Action::MacMenu(rows, _, owner)) = cx.actions.pop() else { panic!("no menu") };
        let menu = menus::MacMenu::new(rows, owner);
        bar.input(Input::Hover(TITLE + 1), &mut cx);
        assert!(matches!(cx.actions.pop(), Some(Action::MacMenu(_, _, o)) if o.0 == TITLE + 1));
        bar.input(Input::Drag(APPLE, 0.0, 0.0, Phase::Start), &mut cx);
        assert!(matches!(cx.actions.pop(), Some(Action::CloseMenu)), "pressing the open title closes it");
        drop(menu);
    }

    #[test]
    fn the_settings_preview_follows_the_height_tint_and_icon_switch() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let draw = |json: &str| {
            let cfg = Config::parse(json);
            let mut px = vec![0; 700 * 60 * 4];
            let mut c = Canvas::new(&g, &mut px, 700, 60, 1.0, 0).unwrap();
            paint_preview(&mut c, &cfg, R::new(0.0, 0.0, 700.0, height(&cfg)));
            assert!(c.hits.is_empty(), "the preview takes no clicks");
            drop(c);
            px
        };
        let plain = draw(MAC);
        let tinted = draw(r##"{"desktop":{"coastal":true,"coastalOptions":{"barHeight":40,"barOpacity":0.9,"barTint":"#FF0000"}}}"##);
        let at = |px: &[u8], y: usize| px[(y * 700 + 400) * 4 + 3];
        assert!(at(&plain, 1) < 10 && at(&tinted, 38) > 200 && at(&tinted, 42) == 0);
        assert_ne!(plain, draw(r#"{"desktop":{"coastal":true,"coastalOptions":{"tray":false}}}"#));
        assert_ne!(plain, draw(r#"{"desktop":{"coastal":true,"coastalOptions":{"island":false}}}"#));
    }

    #[test]
    fn status_items_open_the_mac_panels() {
        let (mut bar, _) = painted(MAC, Front::desktop(), 1440);
        for (id, want) in [(CLOCK, super::super::CENTER), (CONTROL, super::super::CONTROL), (SEARCH, super::super::SPOTLIGHT)] {
            let mut cx = Ctx::new(false);
            bar.input(Input::Click(id, Btn::Left), &mut cx);
            assert!(matches!(cx.actions.last(), Some(Action::Open { name, .. }) if name == want));
        }
    }
}
