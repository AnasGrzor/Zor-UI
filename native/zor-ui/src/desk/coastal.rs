//! The opt-in coastal desktop. The wallpaper stays in Zor's desktop layer.

use std::{cell::{Cell, RefCell}, rc::{Rc, Weak}};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, POINT, RECT, SYSTEMTIME},
        Graphics::Gdi::ScreenToClient,
        UI::WindowsAndMessaging::{
            FindWindowExW, FindWindowW, GetWindowLongPtrW, IsWindow, IsWindowVisible, SetWindowPos, GWL_EXSTYLE,
            HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_LAYERED,
        },
    },
};

use crate::{
    app::{App, Ctx},
    conf::{parse_hex, Config},
    gfx::{alpha, ico, polygon, txt, Align, Canvas, Color, Gfx, Pixmap, R},
    util::{self, date_fmt},
    weather::{self, Weather},
    win::{View, Win, Z},
};

const DAY: &[u8] = include_bytes!("../../assets/coastal-day.jpg");
const NIGHT: &[u8] = include_bytes!("../../assets/coastal-night.jpg");
// The units positions in the bundled 3840 x 2161 pictures are given in.
const IMAGE_W: f32 = 1672.0;
const IMAGE_H: f32 = 941.0;
// The small widget of macOS: a square, its padding, and the space between widgets.
pub(super) const PAD: f32 = 16.0;
pub(super) const GAP: f32 = 16.0;
const CARD_W: f32 = 164.0;
const CARD_H: f32 = 164.0;
pub(super) const CARD_RADIUS: f32 = 22.0;
pub const WINDOW_MARGIN: f32 = 4.0;
pub const TITLE: &str = "Zor UI / coastal-wallpaper";
thread_local! {
    // The scene owns the decoded wallpaper. Readers sample the same fitted image without retaining a second copy.
    static WALLPAPER_FRAME: RefCell<Option<(RECT, Weak<Pixmap>)>> = const { RefCell::new(None) };
}

pub fn publish_wallpaper(bounds: RECT, image: &Rc<Pixmap>) {
    WALLPAPER_FRAME.with(|frame| *frame.borrow_mut() = Some((bounds, Rc::downgrade(image))));
}

pub fn wallpaper_frame(x: i32, y: i32) -> Option<(RECT, Rc<Pixmap>)> {
    WALLPAPER_FRAME.with(|frame| {
        let frame = frame.borrow();
        let (r, image) = frame.as_ref()?;
        ((r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)).then_some(())?;
        Some((*r, image.upgrade()?))
    })
}
const PART: &str = "coastal-wallpaper";

#[derive(Clone, Copy, PartialEq)]
pub enum Widget { Weather, Calendar }

impl Widget {
    pub fn for_card(id: &str) -> Option<Self> { match id { "weather" => Some(Self::Weather), "calendar" => Some(Self::Calendar), _ => None } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockStyle { Raised, Minimal, Flip, Frosted }

impl ClockStyle {
    pub const OPTIONS: [(&'static str, &'static str); 4] = [("raised", "Raised"), ("minimal", "Minimal"), ("flip", "Flip"), ("frosted", "Frosted Glass")];

    pub fn parse(value: &str) -> Self {
        match value { "minimal" => Self::Minimal, "flip" => Self::Flip, "frosted" => Self::Frosted, _ => Self::Raised }
    }

    pub fn default_transparency(self) -> f32 { if self == Self::Frosted { 0.30 } else { 0.0 } }
}

const DEFAULT_RIDGE_OVERLAP: f32 = 0.09;

fn clock_ridge_overlap(cfg: &Config) -> f32 { number(cfg, "clockRidgeOverlap", DEFAULT_RIDGE_OVERLAP, 0.0, 0.65) }

pub fn clock_sample() -> SYSTEMTIME {
    SYSTEMTIME { wYear: 2026, wMonth: 12, wDayOfWeek: 4, wDay: 10, wHour: 21, wMinute: 41, ..Default::default() }
}

pub fn sample_weather() -> Weather {
    Weather { status: "clear_night", celsius: 22.0, wind: None, city: "Karachi".into(), feels: None, humidity: None,
        rain: None, visibility_km: None, sunrise: String::new(), sunset: String::new(), solar_days: vec![],
        hourly: (21..=27).map(|h| weather::Hourly { time: format!("2026-12-{}T{:02}:00", 10 + h / 24, h % 24),
            celsius: 22.0 - (h - 21) as f64, status: if h > 24 { "cloudy_night" } else { "clear_night" } }).collect(), observed_at: String::new() }
}

/// The ridge in the bundled pictures, traced from their pixels: for day and then night, the y of the first land pixel in
/// each of `RIDGE_COLUMNS` columns across the picture, in 1/64 of the `IMAGE_W` x `IMAGE_H` units. Little-endian u16.
const RIDGES: &[u8] = include_bytes!("../../assets/coastal-ridge.bin");
const RIDGE_COLUMNS: usize = 3840;

/// The ridge in `area`, from its left edge to its right one, under the same cover crop as the wallpaper.
fn skyline(area: R, night: bool) -> Vec<(f32, f32)> {
    let cover = Cover::new(area.w, area.h);
    let rows = RIDGES.chunks_exact(2).skip(if night { RIDGE_COLUMNS } else { 0 }).take(RIDGE_COLUMNS).map(|b| u16::from_le_bytes([b[0], b[1]]) as f32 / 64.0);
    let mut line: Vec<(f32, f32)> = rows.enumerate().map(|(i, y)| cover.at((i as f32 + 0.5) * IMAGE_W / RIDGE_COLUMNS as f32, y)).collect();
    // the outermost columns reach the picture's edges
    if let (Some(a), Some(b)) = (line.first().copied(), line.last().copied()) {
        line.insert(0, (cover.at(0.0, 0.0).0, a.1));
        line.push((cover.at(IMAGE_W, 0.0).0, b.1));
    }
    line
}

fn horizon_at(skyline: &[(f32, f32)], x: f32) -> f32 {
    let i = skyline.partition_point(|&(px, _)| px < x).clamp(1, skyline.len() - 1);
    let (left, top) = skyline[i - 1];
    let (right, bottom) = skyline[i];
    top + (bottom - top) * ((x - left) / (right - left)).clamp(0.0, 1.0)
}

fn overlap_anchor(skyline: &[(f32, f32)], left: f32, right: f32, overlap: f32) -> f32 {
    let center = horizon_at(skyline, (left + right) * 0.5);
    if overlap >= DEFAULT_RIDGE_OVERLAP { return center; }
    let edge = horizon_at(skyline, left).min(horizon_at(skyline, right));
    let peak = skyline.iter().filter(|&&(x, _)| x > left && x < right)
        .fold(edge, |high, &(_, y)| high.min(y));
    peak + (center - peak) * overlap / DEFAULT_RIDGE_OVERLAP
}

fn clip_sky(c: &mut Canvas, area: R, skyline: &[(f32, f32)], draw: impl FnOnce(&mut Canvas)) {
    let mut path = vec![(area.x, area.y), (area.x + area.w, area.y)];
    path.push((area.x + area.w, area.y + horizon_at(skyline, area.w)));
    path.extend(skyline.iter().rev().filter(|&&(x, _)| 0.0 < x && x < area.w).map(|&(x, y)| (area.x + x, area.y + y)));
    path.push((area.x, area.y + horizon_at(skyline, 0.0)));
    c.clip(polygon(&path), draw);
}

/// Component overrides take precedence over the original Coastal preset.
pub fn selected(cfg: &Config, component: &str) -> bool {
    match string(cfg, component) {
        "coastal" => true,
        "standard" => false,
        _ => cfg.bool("desktop.coastal"),
    }
}

fn scene_enabled(cx: &Ctx) -> bool {
    cx.native("desktop") && (selected(&cx.cfg, "wallpaperStyle") || overlay_clock(&cx.cfg))
}

fn overlay_clock(cfg: &Config) -> bool {
    selected(cfg, "clockLayout") && on(cfg, "clockVisible")
}

pub fn opt<'a>(cfg: &'a Config, name: &str) -> &'a serde_json::Value {
    cfg.get("desktop.coastalOptions").get(name).unwrap_or(&serde_json::Value::Null)
}

pub fn on(cfg: &Config, name: &str) -> bool { opt(cfg, name).as_bool() != Some(false) }

pub fn number(cfg: &Config, name: &str, default: f32, min: f32, max: f32) -> f32 {
    opt(cfg, name).as_f64().map_or(default, |v| (v as f32).clamp(min, max))
}

pub fn string<'a>(cfg: &'a Config, name: &str) -> &'a str { opt(cfg, name).as_str().unwrap_or("") }

pub fn tint(cfg: &Config, name: &str, default: Color) -> Color {
    parse_hex(string(cfg, name)).unwrap_or(default)
}

pub fn wallpaper_name(cfg: &Config, night: bool) -> &str { string(cfg, if night { "wallNight" } else { "wallDay" }) }

fn picture_path(file: &str) -> Option<std::path::PathBuf> {
    let path = std::path::Path::new(file);
    (path.file_name()?.to_str()? == file).then(|| crate::conf::pack_dir().join("images").join(path))
}

/// Decodes either the selected image or the bundled image. The second result indicates the built-in ridge is valid.
pub fn wallpaper(g: &Gfx, file: &str, night: bool, w: u32, h: u32) -> (Option<Pixmap>, bool) {
    if let Some(image) = picture_path(file).and_then(|p| g.load_image(&p, w, h)) { return (Some(image), false); }
    (g.load_image_bytes(if night { NIGHT } else { DAY }, w, h), true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Phase {
    night: bool,
    source: &'static str,
}

pub fn minute(t: &str) -> Option<u16> {
    let (h, m) = t.split_once(':')?;
    let (h, m) = (h.parse::<u16>().ok()?, m.parse::<u16>().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub(super) fn iso_date(now: &SYSTEMTIME) -> String {
    format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay)
}

fn phase(now: &SYSTEMTIME, weather: Option<&Weather>, cfg: &Config) -> Phase {
    let time = now.wHour * 60 + now.wMinute;
    match string(cfg, "mode") {
        "day" => return Phase { night: false, source: "always day" },
        "night" => return Phase { night: true, source: "always night" },
        "fixed" => {
            let rise = minute(string(cfg, "dayAt")).unwrap_or(6 * 60);
            let set = minute(string(cfg, "nightAt")).unwrap_or(18 * 60);
            let daylight = if rise <= set { (rise..set).contains(&time) } else { time >= rise || time < set };
            return Phase { night: !daylight, source: "custom schedule" };
        }
        _ => {}
    }
    let date = iso_date(now);
    let solar = weather.and_then(|w| w.solar_days.iter().find(|d| d.date == date))
        .and_then(|d| Some((minute(&d.sunrise)?, minute(&d.sunset)?)))
        .filter(|(rise, set)| rise < set);
    let (rise, set) = solar.unwrap_or((6 * 60, 18 * 60));
    Phase { night: !(rise..set).contains(&time),
        source: if solar.is_some() { "local sunrise and sunset" } else { "06:00 to 18:00 fallback" } }
}

pub fn night(cx: &Ctx) -> bool {
    phase(&util::now(), cx.weather.as_ref(), &cx.cfg).night
}

/// Explorer can restart without changing the monitor layout.
pub fn recover(app: &mut App) {
    if scene_enabled(&app.cx) && !app.wins.iter().any(|win| win.part_name() == PART && unsafe { IsWindow(win.hwnd) }.as_bool()) {
        sync(app);
    }
}

pub fn sync(app: &mut App) {
    let want = scene_enabled(&app.cx);
    let (monitors, work) = util::monitors();
    let (x, y) = ((work.left + work.right) / 2, (work.top + work.bottom) / 2);
    let Some(m) = monitors.into_iter().find(|m| (m.left..m.right).contains(&x) && (m.top..m.bottom).contains(&y)) else {
        if want { crate::log::line("coastal desktop: primary display unavailable"); }
        return;
    };
    if let Some(i) = app.wins.iter().position(|win| win.part_name() == PART) {
        if want && app.wins[i].rect() == m {
            return;
        }
        app.wins.remove(i);
        if !want { crate::log::line("coastal desktop: disabled"); }
    }
    if !want { return; }
    let (w, h) = (m.right - m.left, m.bottom - m.top);
    match open(m, crate::macos::stacks::ours(&app.cx.cfg)) {
        Ok((mut win, layer)) => {
            win.update(&app.g, &app.cx, true);
            win.show();
            app.wins.push(win);
            crate::log::line(&format!("coastal desktop: enabled on primary display ({w}x{h}), {layer}"));
        }
        Err(error) => crate::log::line(&format!("coastal desktop: could not open wallpaper window: {error}")),
    }
}

/// `ours`: we draw the desktop's files too, so nothing of Explorer's has to show through.
fn open(m: RECT, ours: bool) -> windows::core::Result<(Win, &'static str)> {
    let size = (m.right - m.left, m.bottom - m.top);
    match desktop_layer() {
        Some((parent, below)) => {
            // A raised desktop can accept and size a layered child without compositing it.
            // With Explorer's shortcuts hidden, a desktop widget can safely paint the whole scene.
            if below != HWND_TOP && (ours || unsafe {
                FindWindowExW(below, None, w!("SysListView32"), PCWSTR::null())
                    .is_ok_and(|list| !IsWindowVisible(list).as_bool())
            }) {
                let widget = Scene::on_monitor(m);
                return Win::new(Box::new(widget), TITLE, m.left, m.top, Z::Bottom, true)
                    .map(|win| (win, "desktop window layer"));
            }
            let mut at = POINT { x: m.left, y: m.top };
            if unsafe { ScreenToClient(parent, &mut at) }.as_bool() {
                let widget = Scene::on_monitor(m);
                match Win::desktop_child(Box::new(widget), TITLE, (at.x, at.y), parent) {
                    Ok(win) => match unsafe { SetWindowPos(win.hwnd, below, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) } {
                        Ok(()) => return Ok((win, "Explorer wallpaper layer")),
                        Err(error) => crate::log::line(&format!("coastal desktop: could not place the window below the desktop icons: {error}")),
                    },
                    Err(error) => crate::log::line(&format!("coastal desktop: could not create a layered window in Explorer: {error}")),
                }
            } else {
                crate::log::line("coastal desktop: could not map the display into Explorer's wallpaper layer");
            }
        }
        None => crate::log::line("coastal desktop: Explorer wallpaper layer unavailable"),
    }
    // A transparent clock and widgets keep wallpaper and shortcuts usable on older desktop layouts.
    let mut widget = Scene::new(size);
    widget.draw_wallpaper = false;
    Win::new(Box::new(widget), TITLE, m.left, m.top, Z::Bottom, true).map(|win| (win, "transparent clock and widgets"))
}

/// The offscreen renderer can exercise the real Win32 path without showing a window.
#[cfg(debug_assertions)]
pub fn probe_layer(g: &Gfx, cx: &Ctx) {
    use windows::Win32::{Foundation::{LPARAM, LRESULT, WPARAM}, UI::WindowsAndMessaging::{DefWindowProcW, GetParent, GetWindow, GW_HWNDNEXT}};
    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        crate::win::early(hwnd, msg, wp, lp).unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp))
    }
    crate::win::register(Some(wndproc));
    let probe = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
    match open(probe, false) {
        Ok((mut win, layer)) => {
            win.update(g, cx, true);
            let (w, h) = win.size_px();
            let ordered = desktop_layer().is_some_and(|(parent, below)| unsafe {
                GetParent(win.hwnd).ok() == Some(parent)
                    && (below == HWND_TOP || GetWindow(below, GW_HWNDNEXT).ok() == Some(win.hwnd))
            });
            crate::log::line(&format!("coastal desktop probe: {layer} ordered={ordered} window={w}x{h} hidden={}", !win.visible()));
        }
        Err(error) => crate::log::line(&format!("coastal desktop probe: {error}")),
    }
}

fn desktop_layer() -> Option<(HWND, HWND)> {
    // On raised Windows 11 desktops DefView is transparent and WorkerW paints below it.
    // On a legacy split desktop the wallpaper WorkerW is the next top-level sibling.
    unsafe {
        let shell = FindWindowW(w!("Progman"), PCWSTR::null()).ok()?;
        let icons = FindWindowExW(shell, None, w!("SHELLDLL_DefView"), PCWSTR::null());
        if let Ok(icons) = icons {
            if GetWindowLongPtrW(icons, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize != 0
                && FindWindowExW(shell, icons, w!("WorkerW"), PCWSTR::null()).is_ok() {
                return Some((shell, icons));
            }
        }
        let mut host = HWND::default();
        while let Ok(next) = FindWindowExW(None, host, w!("WorkerW"), PCWSTR::null()) {
            host = next;
            if FindWindowExW(host, None, w!("SHELLDLL_DefView"), PCWSTR::null()).is_ok() {
                let wallpaper = FindWindowExW(None, host, w!("WorkerW"), PCWSTR::null()).ok()?;
                return Some((wallpaper, HWND_TOP));
            }
        }
        None
    }
}

#[derive(Clone, Copy)]
struct Cover {
    scale: f32,
    x: f32,
    y: f32,
}

impl Cover {
    fn new(w: f32, h: f32) -> Self {
        let scale = (w / IMAGE_W).max(h / IMAGE_H);
        Self { scale, x: (w - IMAGE_W * scale) / 2.0, y: (h - IMAGE_H * scale) / 2.0 }
    }

    fn at(self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.y + y * self.scale)
    }
}

pub struct Scene {
    pixels: (i32, i32),
    monitor: Option<RECT>,
    backdrop: Option<((bool, u32, u32, String), Option<Rc<Pixmap>>, bool)>,
    shown: Cell<Option<Phase>>,
    clock_appearance: RefCell<String>,
    sample_time: Option<SYSTEMTIME>,
    draw_wallpaper: bool,
}

impl Scene {
    pub fn new(pixels: (i32, i32)) -> Self {
        Self { pixels, monitor: None, backdrop: None, shown: Cell::new(None), clock_appearance: RefCell::new(String::new()), sample_time: None, draw_wallpaper: true }
    }

    fn on_monitor(monitor: RECT) -> Self {
        let mut scene = Self::new((monitor.right - monitor.left, monitor.bottom - monitor.top));
        scene.monitor = Some(monitor);
        scene
    }

    pub fn for_render(pixels: (i32, i32)) -> Self {
        let mut scene = Self::new(pixels);
        if let Some(time) = std::env::var("ZORUI_COASTAL_TIME").ok().and_then(|t| minute(&t)) {
            scene.sample_time = Some(SYSTEMTIME { wHour: time / 60, wMinute: time % 60, ..util::now() });
        }
        scene
    }

    /// The wallpaper as painted last.
    pub fn picture(&self) -> Option<Rc<Pixmap>> { self.backdrop.as_ref()?.1.clone() }

    fn now(&self) -> SYSTEMTIME {
        self.sample_time.unwrap_or_else(util::now)
    }
}

impl View for Scene {
    fn size(&self, _: &Gfx, _: &Ctx, scale: f32) -> (f32, f32) {
        (self.pixels.0 as f32 / scale, self.pixels.1 as f32 / scale)
    }

    fn key_only(&self) -> bool { true }

    fn key(&self, cx: &Ctx) -> String {
        let now = self.now();
        let light = phase(&now, cx.weather.as_ref(), &cx.cfg);
        let style = ClockStyle::parse(cx.cfg.str("desktop.coastalClock"));
        let ridge = on(&cx.cfg, "clockDepth");
        let family = string(&cx.cfg, "clockFont");
        let settings = format!("clock style {style:?}, {}% transparency, ridge depth {} at {}%, font {}",
            (clock_transparency(&cx.cfg, style) * 100.0).round(), if ridge { "on" } else { "off" },
            (clock_ridge_overlap(&cx.cfg) * 100.0).round(), if family.is_empty() { "desktop font" } else { family });
        if *self.clock_appearance.borrow() != settings {
            crate::log::line(&format!("coastal desktop: {settings}"));
            self.clock_appearance.replace(settings);
        }
        let previous = self.shown.replace(Some(light));
        if previous != Some(light) {
            crate::log::line(&format!("coastal desktop: {} at {:02}:{:02} ({})",
                if light.night { "night" } else { "day" }, now.wHour, now.wMinute, light.source));
        }
        format!("{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{:?}:{}", iso_date(&now), now.wHour, now.wMinute, light.night,
            cx.cfg.get("use24h"), cx.cfg.str("tempUnit"), cx.cfg.get("desktopWidgets"), cx.cfg.get("font"),
            cx.native("bar"), cx.cfg.str("bar.position"), cx.cfg.str("desktop.coastalClock"),
            (cx.cfg.bool("desktop.coastal"), cx.cfg.get("desktop.coastalOptions")),
            cx.weather.as_ref().map_or("", |w| w.observed_at.as_str()))
    }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        let now = self.now();
        let night = phase(&now, cx.weather.as_ref(), &cx.cfg).night;
        let w = (c.w * c.scale).round() as u32;
        let h = (c.h * c.scale).round() as u32;
        let file = wallpaper_name(&cx.cfg, night);
        let key = (night, w, h, file.to_string());
        let show_wallpaper = self.draw_wallpaper && selected(&cx.cfg, "wallpaperStyle");
        if !show_wallpaper {
            self.backdrop = None;
        }
        if show_wallpaper && self.backdrop.as_ref().is_none_or(|(last, _, _)| *last != key) {
            let (image, bundled) = wallpaper(c.g, file, night, w, h);
            if image.is_none() { crate::log::line("coastal desktop: wallpaper decode failed, drawing the clock over the Windows wallpaper"); }
            else if bundled && !file.is_empty() { crate::log::line("coastal desktop: selected wallpaper could not be loaded, using the bundled image"); }
            else if !bundled { crate::log::line(&format!("coastal desktop: selected {} wallpaper loaded", if night { "night" } else { "day" })); }
            let image = image.map(Rc::new);
            if let (Some(monitor), Some(image)) = (self.monitor, &image) { publish_wallpaper(monitor, image); }
            self.backdrop = Some((key, image, bundled));
        }
        let backdrop = self.backdrop.as_ref().and_then(|(_, image, _)| image.as_ref());
        if let Some(image) = backdrop {
            c.image(image, R::default(), 1.0);
        }
        let ridge = self.backdrop.as_ref().is_some_and(|(_, img, bundled)| img.is_some() && *bundled);
        if overlay_clock(&cx.cfg) {
            draw_clock(c, &cx.cfg, &now, R::new(0.0, 0.0, c.w, c.h), night, ridge, backdrop.map(Rc::as_ref));
        }
    }
}

fn clock_transparency(cfg: &Config, style: ClockStyle) -> f32 {
    number(cfg, "clockTransparency", style.default_transparency(), 0.0, 1.0)
}

pub fn draw_clock(c: &mut Canvas, cfg: &Config, now: &SYSTEMTIME, area: R, night: bool, has_ridge: bool, wallpaper: Option<&Pixmap>) {
    let style = ClockStyle::parse(cfg.str("desktop.coastalClock"));
    let opacity = 1.0 - clock_transparency(cfg, style);
    if !on(cfg, "clockVisible") || opacity == 0.0 { return; }
    let h24 = match string(cfg, "clockFormat") { "12h" => false, "24h" => true, _ => cfg.get("use24h").as_bool() != Some(false) };
    let time = util::clock(now.wHour, now.wMinute, h24);
    let g = c.g;
    g.with_text_family(string(cfg, "clockFont"), || {
        paint_desktop_clock(c, cfg, now, &time, area, night, has_ridge, wallpaper, style, opacity);
    });
}

fn paint_desktop_clock(c: &mut Canvas, cfg: &Config, now: &SYSTEMTIME, time: &str, area: R, night: bool, has_ridge: bool,
    wallpaper: Option<&Pixmap>, style: ClockStyle, opacity: f32) {
    let depth = has_ridge && on(cfg, "clockDepth");
    if style == ClockStyle::Frosted {
        let skyline = depth.then(|| skyline(area, night));
        draw_frosted_clock(c, cfg, now, time, area, night, wallpaper, skyline.as_deref(), opacity);
        return;
    }
    let skyline = skyline(area, night);
    let size = (area.w * 0.082).min(area.h * 0.18) * number(cfg, "clockSize", 1.0, 0.5, 1.6);
    let horizon = horizon_at(&skyline, area.w / 2.0);
    let offset = (number(cfg, "clockX", 0.5, 0.25, 0.75) - 0.5) * area.w;
    let dy = number(cfg, "clockY", 0.0, -0.25, 0.3) * area.h;
    let overlap = if depth { size * (clock_ridge_overlap(cfg) - DEFAULT_RIDGE_OVERLAP) } else { 0.0 };
    let r = R::new(area.x + offset, area.y + horizon - size * 0.83 + dy + overlap, area.w, size * 1.25);
    let face = tint(cfg, "clockColor", if night { 0xFFDFEBFF } else { 0xFFFFFCF5 });
    let paint = |c: &mut Canvas| paint_clock_with_opacity(c, time, r, size, night, face, style, opacity);
    // Keep the clock usable when it is moved entirely down onto the land.
    if depth && dy < size * 0.44 {
        clip_sky(c, area, &skyline, paint);
    } else {
        paint(c);
    }
}

fn paint_clock_with_opacity(c: &mut Canvas, time: &str, r: R, size: f32, night: bool, face: Color, style: ClockStyle, opacity: f32) {
    if opacity == 1.0 { return paint_clock(c, time, r, size, night, face, style); }
    let pad = size * 0.08;
    let width = if style == ClockStyle::Flip { size * 3.5 } else { c.g.measure(time, txt(size, 730)).0 + 2.0 * pad };
    let width = width.min(r.w);
    let pw = (width * c.scale).ceil() as u32;
    let ph = ((r.h + pad) * c.scale).ceil() as u32;
    let Some(mut layer) = Pixmap::new(pw, ph) else { return };
    if let Some(mut surface) = Canvas::new(c.g, layer.data_mut(), pw, ph, c.scale, 0) {
        paint_clock(&mut surface, time, R::new(0.0, 0.0, width, r.h), size, night, face, style);
    }
    c.image(&layer, R::new(r.x + (r.w - width) / 2.0, r.y, width, r.h + pad), opacity);
}

fn paint_clock(c: &mut Canvas, time: &str, r: R, size: f32, night: bool, face: Color, style: ClockStyle) {
    let offset = |x, y| R::new(r.x + size * x, r.y + size * y, r.w, r.h);
    match style {
        ClockStyle::Raised => {
            let edge = if night { 0xFF758EBC } else { 0xFF9AA9B6 };
            let font = txt(size, 730);
            c.text(time, offset(0.024, 0.029), font, 0x70101C3A, Align::Center);
            for i in (1..=4).rev() {
                let d = i as f32;
                c.text(time, offset(0.0045 * d, 0.0055 * d), font, edge, Align::Center);
            }
            c.text(time, r, font, face, Align::Center);
        }
        ClockStyle::Minimal => {
            let font = txt(size, 420);
            c.text(time, offset(0.0, 0.016), font, 0x60101C3A, Align::Center);
            c.text(time, r, font, face, Align::Center);
        }
        ClockStyle::Flip => {
            let tile = size * 0.62;
            let gap = size * 0.05;
            let advance = |ch| if ch == ':' { tile * 0.24 } else { tile };
            let length: f32 = time.chars().map(|ch| advance(ch) + gap).sum::<f32>() - gap;
            let mut x = r.x + (r.w - length) / 2.0;
            let y = r.y + size * 0.11;
            let (fill, highlight) = if night { (0xF0223453, 0x387C9EC9) } else { (0xF0E3EDF6, 0x45FFFFFF) };
            let ink = if !night && face == 0xFFFFFCF5 { 0xFF243D56 } else { face };
            for ch in time.chars() {
                let w = advance(ch);
                let cell = R::new(x, y, w, size * 0.95);
                if ch != ':' {
                    c.rect(R::new(x, y + size * 0.02, w, cell.h), size * 0.10, 0x63101C3A);
                    c.rect(cell, size * 0.10, fill);
                    c.outline(cell, size * 0.10, 1.0, highlight);
                }
                c.text(&ch.to_string(), cell, txt(size * 0.69, 650), if ch == ':' { face } else { ink }, Align::Center);
                if ch != ':' {
                    let mid = y + cell.h * 0.5;
                    c.line((x + gap, mid), (x + w - gap, mid), (size * 0.012).max(1.0), 0x44101C3A);
                }
                x += w + gap;
            }
        }
        ClockStyle::Frosted => unreachable!("the glass clock uses its own material and layout"),
    }
}

fn draw_frosted_clock(c: &mut Canvas, cfg: &Config, now: &SYSTEMTIME, time: &str, area: R, night: bool,
    wallpaper: Option<&Pixmap>, skyline: Option<&[(f32, f32)]>, opacity: f32) {
    let scale = number(cfg, "clockSize", 1.0, 0.5, 1.6);
    let size = ((area.w * 0.176).min(area.h * 0.31) * scale).min(area.w * 0.29).min(area.h * 0.45);
    let mut font = txt(size, 750);
    let measured = c.g.measure(time, font).0;
    if measured > area.w * 0.94 { font.size *= area.w * 0.94 / measured; }
    let size = font.size;
    let w = (c.g.measure(time, font).0 + size * 0.12).min(area.w);
    let h = (size * 1.23).max(c.g.measure(time, font).1 + size * 0.02);
    let center = number(cfg, "clockX", 0.5, 0.25, 0.75) * area.w;
    let dy = number(cfg, "clockY", 0.0, -0.25, 0.30) * area.h;
    let x = (center - w / 2.0).clamp(0.0, (area.w - w).max(0.0));
    let (pw, ph) = ((w * c.scale).floor() as u32, (h * c.scale).floor() as u32);
    // the glyphs are shaped and lit at GLASS_SS times the size, then averaged down, so every edge comes out smooth
    let fine = c.scale * GLASS_SS as f32;
    let mut mask = c.text_mask(time, pw * GLASS_SS, ph * GLASS_SS, crate::gfx::Font { size: size * GLASS_SS as f32, ..font });
    let (ink_top, ink_bottom) = mask.as_ref().map_or((size * 0.23, size), |mask| {
        let rows = mask.data().chunks_exact((pw * GLASS_SS) as usize);
        let occupied = |row: &[u8]| row.iter().any(|&a| a > 32);
        let top = rows.clone().position(occupied).unwrap_or(0);
        let bottom = (ph * GLASS_SS) as usize - rows.rev().position(occupied).unwrap_or(0);
        (top as f32 / fine, bottom as f32 / fine)
    });
    let ink_height = ink_bottom - ink_top;
    let y = if let Some(skyline) = skyline {
        let overlap = clock_ridge_overlap(cfg);
        overlap_anchor(skyline, x, x + w, overlap) - ink_bottom + ink_height * overlap + dy.min(ink_height * 0.30)
    } else {
        area.h * 0.465 + dy - h / 2.0
    }.clamp((size * 0.36 - ink_top).max(0.0), (area.h - h).max(size * 0.36));
    let (px, py) = ((x * c.scale).round() as i32, (y * c.scale).round() as i32);
    let r = R::new(area.x + px as f32 / c.scale, area.y + py as f32 / c.scale, pw as f32 / c.scale, ph as f32 / c.scale);
    let caption = R::new(r.x, (r.y + ink_top - size * 0.36).max(area.y), r.w, size * 0.30);
    if let Some(mask) = &mut mask {
        let width = c.g.measure(time, font).0;
        let left = (r.w - width) / 2.0;
        for (i, ch) in time.char_indices() {
            let start = left + c.g.measure(&time[..i], font).0;
            let end = left + c.g.measure(&time[..i + ch.len_utf8()], font).0;
            cut_glass_digit(mask, ch, (start * fine).round().max(0.0) as usize, (end * fine).round() as usize, size * fine);
        }
    }
    let date = date_fmt(now, "ddd MMM d");
    let date_font = txt(size * 0.245, 630);
    let caption_opacity = (opacity / (1.0 - ClockStyle::Frosted.default_transparency())).min(1.0);
    c.text(&date, R::new(caption.x, caption.y + 1.0, caption.w, caption.h), date_font, alpha(0x80283849, caption_opacity), Align::Center);
    c.text(&date, caption, date_font, alpha(0xF5F5FAFF, caption_opacity), Align::Center);
    let silver = tint(cfg, "clockColor", if night { 0xFFD6E8FF } else { 0xFFE5EFF6 });
    let Some(mask) = mask else {
        c.text(time, r, font, alpha(silver, opacity), Align::Center);
        return;
    };
    let blur = (size * c.scale * 0.03).round().max(1.0) as usize;
    let sampled = wallpaper.and_then(|image| {
        let rect = tiny_skia::IntRect::from_xywh(px, py, pw, ph)?;
        crate::glass::blur_region(image, rect, blur).filter(|p| p.width() == pw && p.height() == ph)
    });
    let Some(glass) = frosted_glyphs(&mask, sampled.as_ref(), silver, night, size * c.scale, opacity) else {
        c.text(time, r, font, alpha(silver, opacity), Align::Center);
        return;
    };
    let paint = |c: &mut Canvas| c.image(&glass, r, 1.0);
    if let Some(skyline) = skyline { clip_sky(c, area, skyline, paint); } else { paint(c); }
}

/// Cuts cross the strokes of each digit, while the colon keeps its circular glass dots.
fn cut_glass_digit(mask: &mut tiny_skia::Mask, digit: char, start: usize, end: usize, size: f32) {
    let cuts: &[(f32, f32, f32, f32)] = match digit {
        '1' => &[(0.41, -0.02, 0.43, 0.34)],
        '2' => &[(0.46, -0.04, 0.46, 0.30), (0.57, 0.68, 0.36, 1.04)],
        '3' => &[(0.49, -0.04, 0.48, 0.25), (0.46, 0.74, 0.49, 1.04)],
        '4' => &[(0.38, 0.48, 0.53, 0.78)],
        '5' => &[(0.48, -0.04, 0.48, 0.26), (0.49, 0.76, 0.49, 1.04)],
        '6' => &[(0.51, -0.04, 0.51, 0.30)],
        '7' => &[(0.43, -0.04, 0.52, 0.26)],
        '8' => &[(0.48, -0.04, 0.48, 0.25), (0.51, 0.77, 0.51, 1.04)],
        '9' => &[(0.45, -0.04, 0.44, 0.27)],
        '0' => &[(0.49, -0.04, 0.49, 0.24), (0.52, 0.76, 0.52, 1.04)],
        _ => return,
    };
    let width = mask.width() as usize;
    let end = end.min(width);
    if start >= end { return; }
    let (mut x0, mut y0, mut x1, mut y1) = (end, mask.height() as usize, 0, 0);
    for (y, row) in mask.data().chunks_exact(width).enumerate() {
        for (x, &ink) in row.iter().enumerate().take(end).skip(start) {
            if ink > 32 { x0 = x0.min(x); x1 = x1.max(x); y0 = y0.min(y); y1 = y1.max(y); }
        }
    }
    if x0 >= x1 || y0 >= y1 { return; }
    let point = |x: f32, y: f32| (x0 as f32 + x * (x1 - x0) as f32, y0 as f32 + y * (y1 - y0) as f32);
    let gap = (size * 0.015).max(0.85); // half the channel
    let ink = mask.data_mut();
    for &(ax, ay, bx, by) in cuts {
        let (a, b) = (point(ax, ay), point(bx, by));
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let length = dx * dx + dy * dy;
        let left = ((a.0.min(b.0) - gap - 1.0).floor() as usize).max(x0);
        let right = ((a.0.max(b.0) + gap + 1.0).ceil() as usize).min(x1);
        let top = ((a.1.min(b.1) - gap - 1.0).floor() as usize).max(y0);
        let bottom = ((a.1.max(b.1) + gap + 1.0).ceil() as usize).min(y1);
        for y in top..=bottom {
            for x in left..=right {
                let t = (((x as f32 - a.0) * dx + (y as f32 - a.1) * dy) / length).clamp(0.0, 1.0);
                let d = (x as f32 - a.0 - t * dx).hypot(y as f32 - a.1 - t * dy);
                let at = y * width + x;
                ink[at] = (ink[at] as f32 * (d - gap + 0.5).clamp(0.0, 1.0)).round() as u8;
            }
        }
    }
}

/// How much finer than the screen the glass digits are worked out.
const GLASS_SS: u32 = 3;

/// Two box blurs of radius `r`, close to a gaussian.
fn soften(a: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut a = a.to_vec();
    let mut line = vec![0.0; w.max(h)];
    for _ in 0..2 {
        for (count, len, start, step) in [(h, w, w, 1), (w, h, 1, w)] {
            for i in 0..count {
                let at = |n: usize| i * start + n * step;
                let mut sum: f32 = (0..r.min(len)).map(|n| a[at(n)]).sum();
                for (n, out) in line.iter_mut().enumerate().take(len) {
                    if n + r < len { sum += a[at(n + r)]; }
                    if n > r { sum -= a[at(n - r - 1)]; }
                    *out = sum / (2 * r + 1) as f32;
                }
                for n in 0..len { a[at(n)] = line[n]; }
            }
        }
    }
    a
}

/// Frosted glass in the shape of `mask`, which is GLASS_SS times as fine as the result: rounded corners, the blurred
/// wallpaper behind a pale tint, and a rim that glows, most where it faces the light. `size`: the digits' height in px.
fn frosted_glyphs(mask: &tiny_skia::Mask, wallpaper: Option<&Pixmap>, silver: Color, night: bool, size: f32, strength: f32) -> Option<Pixmap> {
    let ss = GLASS_SS as usize;
    let (fw, fh) = (mask.width() as usize, mask.height() as usize);
    let (w, h) = (fw / ss, fh / ss);
    let fine = size * ss as f32;
    let ink: Vec<f32> = mask.data().iter().map(|&a| a as f32 / 255.0).collect();
    // a blurred shape cut at half its height is the same shape with rounded corners
    let corner = (fine * 0.012).round().max(1.0) as usize;
    let shape: Vec<f32> = soften(&ink, fw, fh, corner).into_iter().map(|a| ((a - 0.5) * corner as f32 + 0.5).clamp(0.0, 1.0)).collect();
    // how deep inside the glass a point is: a half at the edge, one in the middle of a stroke
    let bevel = (fine * 0.014).round().max(1.0) as usize;
    let deep = soften(&shape, fw, fh, bevel);
    let base = if night { 0.60 } else { 0.66 };
    let mut glass = Pixmap::new(w as u32, h as u32)?;
    for (i, pixel) in glass.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % w, i / w);
        let from = wallpaper.map(|p| &p.data()[i * 4..i * 4 + 4]);
        let tint = base + (1.0 - y as f32 / h as f32) * 0.14;
        let mut sum = [0.0f32; 4];
        for at in (0..ss * ss).map(|n| (y * ss + n / ss) * fw + x * ss + n % ss) {
            let a = shape[at];
            if a == 0.0 { continue; }
            let (fx, fy) = (at % fw, at / fw);
            let near = |x: usize, y: usize| deep[y * fw + x];
            let slope = |up: f32, down: f32| (down - up) * bevel as f32;
            let light = slope(near(fx.saturating_sub(1), fy), near((fx + 1).min(fw - 1), fy)) * 0.5
                + slope(near(fx, fy.saturating_sub(1)), near(fx, (fy + 1).min(fh - 1))) * 0.87;
            let rim = (2.0 - 2.0 * deep[at]).clamp(0.0, 1.0).powi(2);
            let glow = (rim * (0.55 + 0.6 * light.max(0.0))).min(0.9);
            let shade = rim * 0.10 * (-light).clamp(0.0, 1.0);
            let opacity = a * (strength + rim * strength * (1.0 - strength) * 0.9).min(1.0);
            for (n, out) in sum[..3].iter_mut().enumerate() {
                let cold = ((silver >> (8 * n)) & 255) as f32 / 255.0;
                let body = from.map_or(cold, |p| p[n] as f32 / 255.0) * (1.0 - tint) + cold * tint;
                *out += (body + (1.0 - body) * glow - shade).clamp(0.0, 1.0) * opacity;
            }
            sum[3] += opacity;
        }
        for (out, s) in pixel.iter_mut().zip(sum) { *out = (s / (ss * ss) as f32 * 255.0).round() as u8; }
    }
    Some(glass)
}

/// Today's highest and lowest forecast temperature.
pub(super) fn high_low(w: &Weather, today: &str) -> Option<(f64, f64)> {
    let mut day = w.hourly.iter().filter(|h| h.time.starts_with(today)).map(|h| h.celsius);
    let first = day.next()?;
    Some(day.fold((first, first), |(hi, lo), t| (hi.max(t), lo.min(t))))
}

/// "partly cloudy" as macOS words it.
pub(super) fn condition(status: &str) -> &'static str {
    match status {
        "clear_day" => "Sunny", "clear_night" => "Clear",
        "cloudy_day" | "cloudy_night" => "Partly Cloudy",
        "light_rain_day" | "light_rain_night" => "Light Rain",
        "heavy_rain_day" | "heavy_rain_night" => "Rain",
        "snow_day" | "snow_night" => "Snow",
        _ => "Thunderstorms",
    }
}

/// The Weather widget's top and bottom color.
pub(super) fn sky(night: bool) -> (Color, Color) { if night { (0xFF0B1433, 0xFF36456F) } else { (0xFF2F80CF, 0xFF74B4E8) } }

/// A weather symbol's color: the sun is yellow.
pub(super) fn sun(status: &str) -> Color { if matches!(status, "clear_day" | "cloudy_day") { 0xFFFFD60A } else { 0xFFFFFFFF } }

/// The dates of `now`'s month in Sunday-first weeks (None: a cell before the 1st).
fn month_days(now: &SYSTEMTIME) -> Vec<Option<u16>> {
    let first = (now.wDayOfWeek + 35 - (now.wDay - 1)) % 7;
    (0..first).map(|_| None).chain((1..=util::days_in_month(now.wYear, now.wMonth)).map(Some)).collect()
}

/// The small Weather and Calendar widgets of macOS.
pub fn draw_widget(c: &mut Canvas, cfg: &Config, current_weather: Option<&Weather>, now: &SYSTEMTIME, night: bool, widget: Widget, card: R) {
    crate::macos::with_font(c, |c| draw_mac_widget(c, cfg, current_weather, now, night, widget, card));
}

fn draw_mac_widget(c: &mut Canvas, cfg: &Config, current_weather: Option<&Weather>, now: &SYSTEMTIME, night: bool, widget: Widget, card: R) {
    use crate::macos::font;
    let k = card.w / CARD_W;
    let u = |value: f32| value * k;
    let opacity = number(cfg, "widgetOpacity", 1.0, 0.35, 1.0);
    let radius = u(number(cfg, "widgetRadius", CARD_RADIUS, 4.0, 32.0));
    let area = |x, y, w, h| R::new(card.x + u(x), card.y + u(y), u(w), u(h));
    let inner = CARD_W - 2.0 * PAD;
    let custom = parse_hex(string(cfg, "widgetTint"));
    c.rect(R::new(card.x, card.y + u(1.0), card.w, card.h), radius, 0x26000000);
    if widget == Widget::Weather {
        let (top, bottom) = sky(night);
        let (top, bottom) = custom.map_or((top, bottom), |t| (t, t));
        c.gradient_rect(card, radius, alpha(top, opacity), alpha(bottom, opacity), false);
        let (ink, soft) = (0xFFFFFFFF, 0xD9FFFFFF);
        let line = |c: &mut Canvas, text: &str, y: f32, h: f32, size: f32, weight: u16, col| { let f = font(c.g, u(size), weight); c.text(text, area(PAD, y, inner, h), f, col, Align::Left); };
        let Some(info) = current_weather else {
            line(c, "Weather", PAD - 2.0, 20.0, 15.0, 600, ink);
            line(c, "Unavailable", 60.0, 20.0, 13.0, 400, soft);
            return;
        };
        let unit = cfg.str("tempUnit");
        line(c, if info.city.is_empty() { "Weather" } else { &info.city }, PAD - 2.0, 20.0, 15.0, 600, ink);
        line(c, &format!("{}\u{b0}", weather::degrees(info.celsius, unit)), 32.0, 50.0, 44.0, 300, ink);
        c.icon(weather::icon(info.status), area(PAD - 1.0, 90.0, 20.0, 20.0), ico(u(18.0), true), sun(info.status));
        line(c, condition(info.status), 112.0, 17.0, 13.0, 500, ink);
        if let Some((hi, lo)) = high_low(info, &iso_date(now)) {
            line(c, &format!("H:{}\u{b0} L:{}\u{b0}", weather::degrees(hi, unit), weather::degrees(lo, unit)), 130.0, 17.0, 13.0, 500, soft);
        }
        return;
    }
    let (fill, ink, dim) = if night { (0xFF1E1E1F, 0xFFFFFFFF, 0x8CFFFFFF) } else { (0xFFFFFFFF, 0xFF000000, 0x80000000) };
    let red = if night { 0xFFFF453A } else { 0xFFFF3B30 };
    c.rect(card, radius, alpha(custom.unwrap_or(fill), opacity));
    let title = font(c.g, u(11.0), 700);
    c.text(&date_fmt(now, "MMMM").to_uppercase(), area(PAD + 2.0, PAD - 3.0, inner, 16.0), title, red, Align::Left);
    let days = month_days(now);
    let (col, top) = (inner / 7.0, 48.0);
    // five or six weeks fill the same height
    let row = (CARD_H - top - PAD + 4.0) / days.len().div_ceil(7).max(5) as f32;
    let head = font(c.g, u(10.0), 600);
    for (i, day) in ["S", "M", "T", "W", "T", "F", "S"].into_iter().enumerate() {
        c.text(day, area(PAD + i as f32 * col, 31.0, col, 15.0), head, if matches!(i, 0 | 6) { dim } else { ink }, Align::Center);
    }
    for (i, day) in days.into_iter().enumerate() {
        let Some(day) = day else { continue };
        let r = area(PAD + (i % 7) as f32 * col, top + (i / 7) as f32 * row, col, row);
        let today = day == now.wDay;
        if today { c.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, u(9.0), red); }
        let f = font(c.g, u(10.5), if today { 700 } else { 500 });
        c.text(&day.to_string(), r, f, if today { 0xFFFFFFFF } else if matches!(i % 7, 0 | 6) { dim } else { ink }, Align::Center);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coastal_clock_styles_keep_the_original_default_and_a_valid_sample() {
        assert_eq!(ClockStyle::parse(""), ClockStyle::Raised);
        assert_eq!(crate::conf::Config::parse("").str("desktop.coastalClock"), "raised");
        assert_eq!(ClockStyle::OPTIONS.map(|(key, _)| ClockStyle::parse(key)),
            [ClockStyle::Raised, ClockStyle::Minimal, ClockStyle::Flip, ClockStyle::Frosted]);
        assert_eq!((clock_sample().wHour, clock_sample().wMinute), (21, 41));
    }

    #[test]
    fn the_calendar_widget_starts_weeks_on_sunday() {
        // 10 December 2026 is a Thursday, so the month starts on a Tuesday
        let days = month_days(&clock_sample());
        assert_eq!(days[..4], [None, None, Some(1), Some(2)]);
        assert_eq!((days.len(), days.last()), (33, Some(&Some(31))));
        // a month that starts on a Sunday has no empty cells
        assert_eq!(month_days(&SYSTEMTIME { wYear: 2026, wMonth: 11, wDay: 30, wDayOfWeek: 1, ..Default::default() })[0], Some(1));
    }

    #[test]
    fn the_weather_widget_reads_only_todays_high_and_low() {
        let mut w = sample_weather();
        assert_eq!(high_low(&w, "2026-12-10"), Some((22.0, 20.0)));
        w.hourly.push(weather::Hourly { time: "2026-12-11T00:00".into(), celsius: 40.0, status: "clear_night" });
        assert_eq!(high_low(&w, "2026-12-10"), Some((22.0, 20.0)));
        assert_eq!(high_low(&w, "2026-12-12"), None);
    }

    #[test]
    fn frosted_material_preserves_glyph_coverage_and_uses_the_wallpaper() {
        let ss = GLASS_SS as usize;
        let fine = 40 * ss;
        let mut mask = tiny_skia::Mask::new(fine as u32, fine as u32).unwrap();
        for y in 5 * ss..35 * ss { mask.data_mut()[y * fine + 5 * ss..y * fine + 35 * ss].fill(255); }
        let mut warm = Pixmap::new(40, 40).unwrap();
        let mut cool = Pixmap::new(40, 40).unwrap();
        for px in warm.data_mut().chunks_exact_mut(4) { px.copy_from_slice(&[18, 40, 170, 255]); }
        for px in cool.data_mut().chunks_exact_mut(4) { px.copy_from_slice(&[170, 40, 18, 255]); }
        let a = frosted_glyphs(&mask, Some(&warm), 0xFFE5EFF6, false, 100.0, 0.70).unwrap();
        let b = frosted_glyphs(&mask, Some(&cool), 0xFFE5EFF6, false, 100.0, 0.70).unwrap();
        assert_eq!(a.data()[3], 0);
        let center = (20 * 40 + 20) * 4;
        assert!((150..210).contains(&a.data()[center + 3]), "the glass face remains translucent");
        assert!(a.data()[center] < b.data()[center]);
        assert!(a.data()[center + 2] > b.data()[center + 2]);
        assert!(a.data()[(6 * 40 + 20) * 4] > a.data()[center], "the light-facing bevel catches light");
        let clear = frosted_glyphs(&mask, Some(&warm), 0xFFE5EFF6, false, 100.0, 0.2).unwrap();
        let solid = frosted_glyphs(&mask, Some(&warm), 0xFFE5EFF6, false, 100.0, 1.0).unwrap();
        assert_eq!(clear.data()[center + 3], 51);
        assert_eq!(solid.data()[center + 3], 255);
    }

    #[test]
    fn coastal_clock_preferences_use_defaults_and_clamp_saved_values() {
        let defaults = Config::parse("");
        assert_eq!(clock_transparency(&defaults, ClockStyle::Raised), 0.0);
        assert_eq!(clock_transparency(&defaults, ClockStyle::Frosted), 0.30);
        assert_eq!(clock_ridge_overlap(&defaults), DEFAULT_RIDGE_OVERLAP);
        let saved = Config::parse(r#"{"desktop":{"coastalOptions":{"clockTransparency":0.42,"clockRidgeOverlap":1.0}}}"#);
        assert_eq!(clock_transparency(&saved, ClockStyle::Frosted), 0.42);
        assert_eq!(clock_ridge_overlap(&saved), 0.65);
        let ridge = [(0.0, 35.0), (25.0, 20.0), (50.0, 40.0), (100.0, 45.0)];
        assert_eq!(overlap_anchor(&ridge, 0.0, 100.0, 0.0), 20.0);
        assert_eq!(overlap_anchor(&ridge, 0.0, 100.0, DEFAULT_RIDGE_OVERLAP), 40.0);
    }

    #[test]
    fn frosted_digit_cuts_clear_only_the_selected_strokes() {
        let mut mask = tiny_skia::Mask::new(80, 60).unwrap();
        mask.data_mut().fill(255);
        cut_glass_digit(&mut mask, '1', 10, 40, 130.0);
        let pixels = mask.data();
        assert!(pixels[20..26].contains(&0), "the shoulder cut should clear a channel");
        assert!(pixels[40 * 80..].iter().all(|&p| p == 255), "the foot stays intact");
        assert!((0..60).all(|y| pixels[y * 80 + 40..(y + 1) * 80].iter().all(|&p| p == 255)), "the next glyph stays intact");
        let before = pixels.to_vec();
        cut_glass_digit(&mut mask, ':', 40, 54, 130.0);
        assert_eq!(mask.data(), before, "colon dots remain solid");
    }

    #[test]
    fn coastal_skyline_interpolates_and_covers_the_full_cropped_wallpaper() {
        let area = R::new(0., 0., 1200., 675.);
        for night in [false, true] {
            let contour = skyline(area, night);
            assert!(contour.first().unwrap().0 <= 0.01);
            assert!(contour.last().unwrap().0 >= area.w - 0.01);
            assert!(contour.windows(2).all(|p| p[0].0 < p[1].0));
            assert_eq!(contour.len(), RIDGE_COLUMNS + 2);
            assert!(contour.windows(2).all(|p| (p[0].1 - p[1].1).abs() < 4.0), "a jump means the trace left the ridge");
            let (a, b) = (contour[10], contour[11]);
            assert!((horizon_at(&contour, (a.0 + b.0) / 2.0) - (a.1 + b.1) / 2.0).abs() < 0.001);
        }
    }

    #[test]
    fn custom_coastal_schedule_can_cross_midnight_or_lock_a_phase() {
        let fixed = Config::parse(r#"{"desktop":{"coastalOptions":{"mode":"fixed","dayAt":"20:30","nightAt":"06:15"}}}"#);
        let at = |cfg: &Config, h, m| phase(&SYSTEMTIME { wHour: h, wMinute: m, ..Default::default() }, None, cfg).night;
        assert!(at(&fixed, 20, 29));
        assert!(!at(&fixed, 20, 30));
        assert!(!at(&fixed, 0, 0));
        assert!(at(&fixed, 6, 15));
        let day = Config::parse(r#"{"desktop":{"coastalOptions":{"mode":"day"}}}"#);
        let night = Config::parse(r#"{"desktop":{"coastalOptions":{"mode":"night"}}}"#);
        assert!(!at(&day, 23, 0));
        assert!(at(&night, 12, 0));
    }

    #[test]
    fn wallpaper_paths_stay_in_the_images_folder() {
        let cfg = Config::parse(r#"{"desktop":{"coastal":true,"coastalOptions":{"wallDay":"day.jpg","wallNight":"night.jpg"}}}"#);
        assert_eq!(wallpaper_name(&cfg, false), "day.jpg");
        assert_eq!(wallpaper_name(&cfg, true), "night.jpg");
        assert!(picture_path("../night.jpg").is_none());
        assert!(picture_path(r"C:\night.jpg").is_none());
    }

    #[test]
    fn sunrise_and_sunset_change_at_their_exact_local_minute() {
        let weather = Weather {
            status: "clear_day", celsius: 22.0, wind: None, city: String::new(), feels: None,
            humidity: None, rain: None, visibility_km: None, sunrise: String::new(), sunset: String::new(),
            solar_days: vec![weather::SolarDay { date: "2026-12-10".into(), sunrise: "07:04".into(), sunset: "17:37".into() }],
            hourly: vec![], observed_at: String::new(),
        };
        let at = |day, h, m| phase(&SYSTEMTIME { wYear: 2026, wMonth: 12, wDay: day, wHour: h, wMinute: m, ..Default::default() }, Some(&weather), &Config::parse(""));
        assert_eq!(at(10, 7, 3), Phase { night: true, source: "local sunrise and sunset" });
        assert_eq!(at(10, 7, 4), Phase { night: false, source: "local sunrise and sunset" });
        assert_eq!(at(10, 17, 36), Phase { night: false, source: "local sunrise and sunset" });
        assert_eq!(at(10, 17, 37), Phase { night: true, source: "local sunrise and sunset" });
        assert_eq!(at(11, 6, 0), Phase { night: false, source: "06:00 to 18:00 fallback" });
        assert_eq!(at(11, 18, 0), Phase { night: true, source: "06:00 to 18:00 fallback" });
    }

    #[test]
    fn cover_keeps_the_ridge_aligned_in_panorama_and_portrait() {
        for (w, h) in [(1774.0, 443.0), (1920.0, 1080.0), (1080.0, 1920.0)] {
            let cover = Cover::new(w, h);
            assert!(cover.x <= 0.0 && cover.y <= 0.0);
            assert!((cover.at(IMAGE_W / 2.0, IMAGE_H / 2.0).0 - w / 2.0).abs() < 0.01);
            assert!(cover.at(IMAGE_W, IMAGE_H).1 >= h - 0.01);
        }
    }

    #[test]
    fn readers_only_sample_the_live_coastal_wallpaper_on_its_display() {
        let image = Rc::new(Pixmap::new(100, 60).unwrap());
        let bounds = RECT { left: -100, top: 0, right: 0, bottom: 60 };
        publish_wallpaper(bounds, &image);
        assert!(wallpaper_frame(0, 30).is_none());
        let (sampled_bounds, sampled) = wallpaper_frame(-50, 30).unwrap();
        assert_eq!(sampled_bounds, bounds);
        assert!(Rc::ptr_eq(&sampled, &image));
        drop(sampled);
        drop(image);
        assert!(wallpaper_frame(-50, 30).is_none());
    }
}
