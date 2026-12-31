//! The macOS Dock, used by the coastal desktop: Finder first, the Trash last, icons on one rounded-square shape
//! that swell under the pointer, and each app's name above it.

use super::*;
use crate::macos::{font, icons, width, with_font};
use std::sync::atomic::AtomicBool;

pub(super) const FINDER: &str = "explorer";
pub(super) const TRASH_ID: u32 = 903;
/// The shelf's inside edge to a cell, as `pill_rect` lays it out.
const EDGE: f32 = 7.0;
/// Space between two cells, as `offsets` lays it out.
const CELL_GAP: f32 = 4.0;
/// The divider before the Trash, with the space around it.
const SEP: f32 = 9.0;
/// An icon's picture inside its cell.
const ART: f32 = 0.92;
/// An icon on a plate, as a share of the plate.
const PLATE: f32 = 0.72;
/// How far from the pointer icons still swell, in cells.
const REACH: f32 = 2.6;
/// The name bubble's height, its side padding, and the space between it and the icon.
const LABEL_H: f32 = 26.0;
const LABEL_PAD: f32 = 12.0;
const LABEL_GAP: f32 = 8.0;
/// Wallpaper left around the Dock in the Settings preview.
const PREVIEW_PAD: f32 = 12.0;
/// A starting app's icon jumps this share of its size, once per BOUNCE seconds.
const HOP: f32 = 0.45;
const BOUNCE: f64 = 0.75;

/// Room above the shelf for the largest icon and its name.
pub(super) fn headroom(icon: f32, amount: f32) -> f32 { (icon * amount.max(HOP) + LABEL_GAP + LABEL_H + 4.0).ceil() }
/// The Trash's length along the shelf.
pub(super) fn extra(item: f32) -> f32 { CELL_GAP + SEP + item }

/// Swelling around the pointer. Every point of the shelf moves away from the pointer by the growth between them, so
/// icons keep their spacing and the spot under the pointer stays where it is.
#[derive(Clone, Copy)]
pub(super) struct Eye { pub p: f32, pub amount: f32, pub reach: f32 }

impl Eye {
    fn new(p: f32, amount: f32, item: f32) -> Eye { Eye { p, amount, reach: REACH * (item + CELL_GAP) } }
    /// How much larger things are at `x` (0: their own size).
    fn grow(&self, x: f32) -> f32 {
        let d = (x - self.p).abs() / self.reach;
        if d >= 1.0 { 0.0 } else { self.amount * (d * std::f32::consts::FRAC_PI_2).cos().powi(2) }
    }
    /// Where the point `x` of the resting shelf is now.
    fn at(&self, x: f32) -> f32 {
        let u = (x - self.p).clamp(-self.reach, self.reach);
        x + self.amount * (u / 2.0 + self.reach / std::f32::consts::TAU * (std::f32::consts::PI * u / self.reach).sin())
    }
}

/// dock.pinned with the Finder first, where macOS keeps it.
pub(super) fn pins(saved: &Value) -> Value {
    let mut list = saved.as_array().cloned().unwrap_or_default();
    let is_finder = |p: &Value| p["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(FINDER));
    let finder = list.iter().position(is_finder).map(|i| list.remove(i)).unwrap_or_else(|| {
        let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        json!({ "name": FINDER, "path": format!(r"{windows}\explorer.exe") })
    });
    list.insert(0, finder);
    Value::Array(list)
}

pub(super) fn name(app: &str) -> String { if app == FINDER { "Finder".into() } else { label(app) } }

// ------------------------------------------------------------------ the Trash

static FULL: AtomicBool = AtomicBool::new(false);
static CHECKED: Mutex<Option<Instant>> = Mutex::new(None);

/// Whether the Recycle Bin holds anything, looked up every 10 s off the UI thread (a full bin is slow to count).
pub(super) fn trash_full() -> bool {
    if let Ok(mut at) = CHECKED.lock() {
        if at.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) { *at = Some(Instant::now()); std::thread::spawn(check_trash); }
    }
    FULL.load(Ordering::Relaxed)
}

fn check_trash() {
    use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    if unsafe { SHQueryRecycleBinW(None, &mut info) }.is_err() { return; } // an empty bin that was never used
    let full = info.i64NumItems > 0;
    if FULL.swap(full, Ordering::Relaxed) != full { log::line(&format!("dock: the Trash is {}", if full { "holding items" } else { "empty" })); }
}

pub(super) fn open_trash() {
    crate::app::post(Box::new(|cx| if crate::macos::finder::on(&cx.cfg) { crate::macos::finder::open(cx, Some(crate::macos::finder::files::TRASH.into()), None, false) } else { crate::macos::menus::start("shell:RecycleBinFolder".into()) }));
}

pub(super) fn trash_menu() -> Vec<Item> {
    vec![
        Item::new("folder_open", "Open", |_| open_trash()),
        Item::new("delete", "Empty Trash", |_| { std::thread::spawn(|| { crate::macos::menus::empty_trash(); check_trash(); }); }),
    ]
}

/// Files dropped on the Trash go to the Recycle Bin, never deleted for good.
pub(super) fn throw_away(paths: &[std::path::PathBuf]) {
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW};
    use std::os::windows::ffi::OsStrExt;
    let list: Vec<u16> = paths.iter().flat_map(|p| p.as_os_str().encode_wide().chain(Some(0))).chain(Some(0)).collect();
    let n = paths.len();
    std::thread::spawn(move || {
        // Windows warns first about anything too large for the bin
        let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(list.as_ptr()), fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING).0 as u16, ..Default::default() };
        let r = unsafe { SHFileOperationW(&mut op) };
        log::line(&format!("dock: {n} item(s) dropped on the Trash: {}", if r != 0 { format!("Windows refused ({r:#x})") } else if op.fAnyOperationsAborted.as_bool() { "cancelled".into() } else { "moved to the Recycle Bin".into() }));
        check_trash();
    });
}

// ------------------------------------------------------------------ drawing

/// The picture already fills a rounded square, so it needs no plate behind it.
pub fn fills_square(img: &Pixmap) -> bool {
    let (w, h) = (img.width() as f32, img.height() as f32);
    [(0.08, 0.5), (0.92, 0.5), (0.5, 0.08), (0.5, 0.92), (0.14, 0.14), (0.86, 0.14), (0.14, 0.86), (0.86, 0.86)].into_iter()
        .all(|(x, y)| img.pixel((x * w) as u32, (y * h) as u32).is_some_and(|p| p.alpha() > 200))
}

/// Almost all of the picture is white, so a white plate would hide it.
fn white(img: &Pixmap) -> bool {
    let (all, light) = img.pixels().iter().filter(|p| p.alpha() > 40).fold((0u32, 0u32), |(n, l), p| { let q = p.demultiply(); (n + 1, l + (q.red().min(q.green()).min(q.blue()) > 225) as u32) });
    all > 0 && light * 10 > all * 9
}

/// In the Dock an icon stands on the shelf in its own shape. Only a white one keeps its dark plate, or a light shelf would hide it.
fn plated(img: &Pixmap) -> bool { !fills_square(img) && white(img) }

/// The sizes `shape` needs for a tile `px` across: the icon alone, and the smaller one that stands on a plate.
pub fn art_px(px: u32) -> (u32, u32) { let art = px as f32 * ART; (art.round() as u32, (art * PLATE).round() as u32) }

/// An icon in the macOS shape at `r`: clipped when it fills a square, else `inner` on a white plate (a dark one under a white icon).
fn shape(c: &mut Canvas, r: R, img: &Pixmap, inner: Option<&Pixmap>) {
    let (art, radius) = (r.w, r.w * 0.235);
    let Some(small) = inner else {
        // the picture's own empty edge falls outside the tile
        let m = shellapp::margin(img) as f32 / img.width() as f32;
        return c.clip_round(r, radius, |c| c.image_centered(img, r.x + r.w / 2.0, r.y + r.h / 2.0, 1.0 / (1.0 - 2.0 * m), 1.0));
    };
    let side = art * PLATE;
    c.rect(R::new(r.x, r.y + art / ART * 0.012, r.w, r.h), radius, 0x33000000);
    if white(small) { c.gradient_rect(r, radius, 0xFF48494E, 0xFF1E1F22, false) } else { c.gradient_rect(r, radius, 0xFFFFFFFF, 0xFFE6E8EC, false) };
    c.image(small, R::new(r.x + (art - side) / 2.0, r.y + (art - side) / 2.0, side, side), 1.0);
}

/// `shape` as a picture `px` across. `built_in` names one of the drawn icons instead.
pub fn app_tile(g: &Gfx, built_in: Option<&str>, img: Option<&Pixmap>, inner: Option<&Pixmap>, px: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(px, px)?;
    let mut c = Canvas::new(g, out.data_mut(), px, px, 1.0, 0)?;
    let (mid, art) = (px as f32 / 2.0, px as f32 * ART);
    match (built_in, img) {
        (Some(FINDER), _) => icons::finder(&mut c, mid, mid, art, 1.0),
        (Some(name), _) => paint_coastal_tile(&mut c, name, (mid, mid), art, 1.0),
        (None, Some(img)) => shape(&mut c, R::new(mid - art / 2.0, mid - art / 2.0, art, art), img, inner),
        (None, None) => paint_coastal_tile(&mut c, "", (mid, mid), art, 1.0),
    }
    drop(c);
    Some(out)
}

/// An app's icon in the macOS shape, `px` across.
fn tile(g: &Gfx, app: &str, px: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(px, px)?;
    let side = px as f32;
    let mut c = Canvas::new(g, out.data_mut(), px, px, 1.0, 0)?;
    let (mid, art) = (side / 2.0, side * ART);
    let r = R::new(mid - art / 2.0, mid - art / 2.0, art, art);
    let key = app.to_ascii_lowercase();
    if key == FINDER { icons::finder(&mut c, mid, mid, art, 1.0); }
    else if matches!(key.as_str(), "notepad" | "calc" | "calculatorapp" | "systemsettings") { paint_coastal_tile(&mut c, &key, (mid, mid), art, 1.0); }
    else {
        let full = app_icon(g, app, art.round() as u32);
        match full {
            Some(img) => {
                if fills_square(&img) { shape(&mut c, r, &img, None); }
                else if let Some(small) = plated(&img).then(|| app_icon(g, app, art_px(px).1)).flatten() { shape(&mut c, r, &img, Some(&small)); }
                else { c.image(&img, r, 1.0); }
            }
            None => paint_coastal_tile(&mut c, &key, (mid, mid), art, 1.0),
        }
    }
    drop(c);
    Some(out)
}

fn paint_label(c: &mut Canvas, text: &str, at: (f32, f32), right: bool, night: bool) {
    let w = width(c.g, text, 13.0, 500).ceil() + 2.0 * LABEL_PAD;
    let (x, y) = if right { (at.0 - LABEL_GAP - w, at.1 - LABEL_H / 2.0) } else { ((at.0 - w / 2.0).clamp(4.0, (c.w - w - 4.0).max(4.0)), at.1 - LABEL_GAP - LABEL_H) };
    let r = R::new(x, y, w, LABEL_H);
    c.rect(R::new(r.x, r.y + 1.0, r.w, r.h), LABEL_H / 2.0, 0x33000000);
    c.rect(r, LABEL_H / 2.0, if night { 0xF03A3A3D } else { 0xF0F6F6F8 });
    c.outline(r, LABEL_H / 2.0, 1.0, if night { 0x33FFFFFF } else { 0x1A000000 });
    with_font(c, |c| { let f = font(c.g, 13.0, 500); c.text(text, r, f, if night { 0xFFFFFFFF } else { 0xE6000000 }, Align::Center); });
}

fn divider(c: &mut Canvas, a: f32, across: f32, item: f32, right: bool, night: bool) {
    let r = if right { R::new(across + 5.0, a, item - 10.0, 1.0) } else { R::new(a, across + 5.0, 1.0, item - 10.0) };
    c.rect(r, 0.0, if night { 0x47FFFFFF } else { 0x40000000 });
}

/// The Settings preview's height: the whole Dock with its largest icon, and its length too when it stands on a side.
pub fn coastal_preview_height(cfg: &Config, right: bool) -> f32 {
    let k = coastal_look(cfg);
    let grown = Eye::new(0.0, coastal_magnification(cfg), k.item).amount * REACH * (k.item + CELL_GAP);
    if right { pill_rect(true, 0.0, 0.0, 3, false, &k, extra(k.item)).1 + grown + 2.0 * PREVIEW_PAD } else { k.h + PREVIEW_PAD }
}

/// The Settings preview: three apps and the Trash with the pointer on the second app, at the real sizes.
pub fn paint_coastal_preview(c: &mut Canvas, cfg: &Config, area: R, night: bool, right: bool, wallpaper: Option<&Pixmap>) {
    let k = coastal_look(cfg);
    let apps = [FINDER, "notepad", "calc"];
    let amount = coastal_magnification(cfg);
    let (mut shelf, len) = pill_rect(right, area.w, area.h, apps.len(), false, &k, extra(k.item));
    shelf.x += area.x;
    shelf.y += area.y + if right { 0.0 } else { area.h - k.h };
    let (start, across) = if right { (shelf.y, shelf.x + EDGE) } else { (shelf.x, shelf.y + EDGE) };
    let cells = offsets(apps.len(), None, k.item);
    let middle = |i: usize| start + EDGE + cells[i] + k.item / 2.0;
    let eye = Eye::new(middle(1), amount, k.item);
    let (from, to) = (eye.at(start), eye.at(start + len));
    if right { (shelf.y, shelf.h) = (from, to - from); } else { (shelf.x, shelf.w) = (from, to - from); }
    let blur = coastal_blur_radius(cfg, c.scale);
    if let Some(wallpaper) = wallpaper.filter(|_| blur > 0 && coastal_opacity(cfg) > 0.0) {
        let x = (((shelf.x - area.x) * c.scale).floor() as i32 - 1).max(0);
        let y = (((shelf.y - area.y) * c.scale).floor() as i32 - 1).max(0);
        let r = (((shelf.x + shelf.w - area.x) * c.scale).ceil() as i32 + 1).min(wallpaper.width() as i32);
        let b = (((shelf.y + shelf.h - area.y) * c.scale).ceil() as i32 + 1).min(wallpaper.height() as i32);
        if let Some(soft) = tiny_skia::IntRect::from_ltrb(x, y, r, b).and_then(|rect| crate::glass::blur_region(wallpaper, rect, blur)) {
            paint_coastal_blur(c, cfg, shelf, k.radius, &soft, R::new(area.x + x as f32 / c.scale, area.y + y as f32 / c.scale, 0.0, 0.0));
        }
    }
    paint_coastal_shelf(c, cfg, shelf, k.radius, night, right);
    let place = |x: f32| { let s = 1.0 + eye.grow(x); let b = across + k.item / 2.0 - k.icon * (s - 1.0) / 2.0; let a = eye.at(x); (if right { (b, a) } else { (a, b) }, s) };
    for (i, app) in apps.into_iter().enumerate() {
        let (at, s) = place(middle(i));
        if let Some(img) = tile(c.g, app, (k.icon * s * c.scale).round().max(1.0) as u32) { c.image_centered(&img, at.0, at.1, 1.0, 1.0); }
        if i != 1 { let e = across + k.item + EDGE / 2.0; coastal_running_dot(c, if right { (e, at.1) } else { (at.0, e) }, night, 1.0); }
        if i == 1 { let top = k.icon * s / 2.0; paint_label(c, "Notepad", if right { (at.0 - top, at.1) } else { (at.0, at.1 - top) }, right, night); }
    }
    let end = start + EDGE + cells[2] + k.item + CELL_GAP;
    divider(c, eye.at(end + SEP / 2.0 - 2.0), across, k.item, right, night);
    let (at, s) = place(end + SEP + k.item / 2.0);
    icons::trash(c, at.0, at.1, k.icon * s * ART, true, 1.0);
}

/// Saves one setting; the bridge writes config.json, which reloads it.
fn save(cfg: &Config, key: &'static str, value: Value) {
    log::line(&format!("dock: menu sets {key} to {value}"));
    let cfg = Config(cfg.0.clone());
    std::thread::spawn(move || { proc::bridge(&cfg, "config-set", &[key, &value.to_string()]); });
}

/// The menu of the Dock's own shelf.
fn shelf_menu(cx: &Ctx) -> Vec<Item> {
    let set = |icon, label: &str, key: &'static str, value: Value| { let cfg = Config(cx.cfg.0.clone()); Item::new(icon, label, move |_| save(&cfg, key, value)) };
    let (hides, swells, right) = (!reserves(cx), coastal_magnification(&cx.cfg) > 0.0, on_right(cx));
    let tick = |on| if on { "check" } else { "" };
    vec![
        set("", if hides { "Turn Hiding Off" } else { "Turn Hiding On" }, "dock.show", json!(if hides { "always" } else { "edge" })),
        set("", if swells { "Turn Magnification Off" } else { "Turn Magnification On" }, "desktop.coastalOptions.dockMagnification", json!(if swells { 0.0 } else { 0.5 })),
        Item::sub("", "Position on Screen", vec![set(tick(!right), "Bottom", "dock.position", json!("bottom")), set(tick(right), "Right", "dock.position", json!("right"))]),
        Item::line(),
        Item::new("", "Task Manager", |_| task_manager()),
        Item::new("", "Dock Settings\u{2026}", |cx| {
            log::line("dock: opening Settings at coastal|Dock");
            hub::set(crate::settings::GOTO, Some("coastal|Dock".into()));
            cx.actions.push(Action::open("settings"));
        }),
    ]
}

impl Dock {
    /// The right-click menu as macOS has it: an app's windows, its recent files, Options, then hide and quit.
    pub(super) fn mac_menu(&self, id: u32, cx: &Ctx) -> Vec<Item> {
        if id == TRASH_ID { log::line("dock: right-click on the Trash"); return trash_menu(); }
        let Some(app) = self.slots.get((id as usize).wrapping_sub(1)).cloned() else { log::line("dock: right-click on the shelf"); return shelf_menu(cx) };
        let all: &[GWin] = if self.wins.is_empty() { &crate::dock_windows::windows(&cx.wm.windows) } else { &self.wins };
        let wins: Vec<GWin> = self.items(cx).iter().find(|g| g.name == app).map_or(vec![], |g| g.wins.iter().filter_map(|(id, _)| all.iter().find(|w| &w.id == id).cloned()).collect());
        let (finder, seen) = (app == FINDER, self.seen_exe(&app));
        let exe = exe_for(cx, &app, seen.clone());
        let file = exe.clone().filter(|e| !e.starts_with("shell:"));
        let mut parts: Vec<Vec<Item>> = vec![];
        parts.push(wins.iter().take(MENU_WINDOWS).map(|w| {
            let (wid, min) = (w.id.clone(), w.minimized);
            Item::new(if w.focus { "check" } else { "" }, &menu_title(&w.title, &app, MENU_TITLE), move |_| { log::line("dock: menu -> a window"); glaze::focus(&wid, min); })
        }).collect());
        let jumps = self.jump_key(cx, &app).map_or(vec![], |(id, _)| shellapp::jump_list_now(&id, file.as_deref()));
        for tasks in [false, true] {
            parts.push(jumps.iter().filter(|j| j.task == tasks).map(|j| {
                let (j, exe) = (j.clone(), file.clone());
                Item::new("", &menu_title(&j.title, &app, MENU_TITLE), move |_| {
                    let ok = shellapp::run_jump(&j, exe.as_deref());
                    log::line(&format!("dock: jump list -> a {}{}", if tasks { "task" } else { "recent file" }, if ok { "" } else { ", Windows refused it" }));
                })
            }).collect());
        }
        let new = |label: &str| exe.clone().map(|exe| { let (n, count) = (app.clone(), wins.len()); Item::new("", label, move |_| launch(&n, Some(exe), count, "menu")) });
        if !wins.is_empty() { parts.push(new(if finder { "New Finder Window" } else { "New Window" }).into_iter().collect()); }
        let mut options = vec![];
        if !finder { // the Finder can't leave the Dock
            match repinned(&super::pins(cx), &app, seen.as_deref()) {
                Some(list) => {
                    let (cfg, kept) = (Config(cx.cfg.0.clone()), Self::pinned(cx).contains(&app));
                    options.push(Item::new(if kept { "check" } else { "" }, "Keep in Dock", move |_| save(&cfg, PINS, list)));
                }
                None => log::line("dock: no Keep in Dock, the app's exe path is unknown (elevated app?)"),
            }
            if let Some(f) = file.map(std::path::PathBuf::from) {
                options.push(Item::new("", "Show in Finder", move |cx| crate::macos::finder::open(cx, f.parent().map(Into::into), Some(f.clone()), false)));
            }
        }
        if !options.is_empty() { parts.push(vec![Item::sub("", "Options", options)]); }
        let hwnds: Vec<isize> = wins.iter().map(|w| w.hwnd).collect();
        parts.push(if wins.is_empty() { new("Open").into_iter().collect() } else {
            let (up, down, end, n) = (wins.clone(), hwnds.clone(), hwnds, app.clone());
            let mut v = vec![
                Item::new("", "Show All Windows", move |_| { log::line(&format!("dock: showing {} window(s)", up.len())); for w in &up { glaze::focus(&w.id, w.minimized); } }),
                Item::new("", "Hide", move |_| { log::line(&format!("dock: hiding {} window(s)", down.len())); crate::macos::menus::hide(&down); }),
            ];
            let ids: Vec<String> = wins.iter().map(|w| w.id.clone()).collect();
            v.push(Item::new("", if finder { "Close All Windows" } else { "Quit" }, move |_| { log::line(&format!("dock: closing {} window(s)", ids.len())); for id in &ids { glaze::command_on(id, "close"); } }));
            // Explorer's process is the desktop too
            if !finder { v.push(Item::new("", "Force Quit", move |_| end_task(&n, &end))); }
            v
        });
        log::line(&format!("dock: right-click on {app}, {} window(s), {} jump list item(s)", wins.len(), jumps.len()));
        parts.retain(|p| !p.is_empty());
        let mut out = vec![];
        for p in parts { if !out.is_empty() { out.push(Item::line()); } out.extend(p); }
        out
    }

    /// `rest`: the picture for an icon at its own size, kept next to the swelled one.
    fn mac_tile(&mut self, g: &Gfx, app: &str, px: u32, rest: bool) -> Option<Pixmap> {
        let stamp = self.sh.lock().map_or(0, |s| s.stamp);
        let key = if rest { format!("{app}|rest") } else { app.to_string() };
        if self.icons.get(&key).is_none_or(|e| e.0 != stamp || e.1 != px) { self.icons.insert(key.clone(), (stamp, px, tile(g, app, px))); }
        self.icons.get(&key).and_then(|e| e.2.clone())
    }

    /// The pointer in this window (CSS px), and whether it is on the shelf or an icon standing out of it.
    fn mac_pointer(&self, look: &Look, shelf: R, scale: f32) -> Option<f32> {
        let mut p = POINT::default();
        unsafe { GetCursorPos(&mut p) }.ok()?;
        let (ox, oy) = self.origin(look.h, scale);
        let (x, y) = ((p.x - ox) as f32 / scale, (p.y - oy) as f32 / scale);
        let out = if self.swell > 0.3 { look.h - look.gap - shelf.w.min(shelf.h) - LABEL_H - LABEL_GAP } else { 0.0 };
        let over = if self.right { x >= shelf.x - out && y >= shelf.y && y < shelf.y + shelf.h } else { y >= shelf.y - out && x >= shelf.x && x < shelf.x + shelf.w };
        (over && x >= 0.0 && y >= 0.0).then_some(if self.right { y } else { x })
    }

    pub(super) fn paint_mac(&mut self, c: &mut Canvas, cx: &Ctx) {
        let night = crate::desk::coastal::night(cx);
        let list = self.items(cx);
        let all: Vec<GWin> = if self.wins.is_empty() { crate::dock_windows::windows(&cx.wm.windows) } else { self.wins.clone() };
        self.want_icons(cx, &list.iter().map(|g| g.name.clone()).collect::<Vec<_>>());
        self.slots = list.iter().map(|g| g.name.clone()).collect();
        settle_launches(|n| list.iter().find(|g| g.name == n).map_or(0, |g| g.wins.len()));
        let starting: Vec<(String, Instant)> = LAUNCHING.lock().map(|l| l.iter().filter(|x| list.iter().any(|g| g.name == x.0)).map(|x| (x.0.clone(), x.1)).collect()).unwrap_or_default();
        let flashing = flashing(&all);
        self.tips.clear();
        self.pinned_spans.clear();
        let now = Instant::now();
        let dt = self.last.replace(now).map_or(0.0, |l| now.duration_since(l).as_secs_f32()).min(0.05);
        let kk = if cx.motion { 1.0 - (-dt * EASE_RATE).exp() } else { 1.0 };
        let mut moving = cx.motion && (!starting.is_empty() || flashing.iter().any(|f| f.1.elapsed() < FLASH_PULSE));
        moving |= ease(&mut self.show, if self.up.get() { 1.0 } else { 0.0 }, kk, 0.004);
        self.scale.set(c.scale);
        if self.show <= 0.0 { self.mo.clear(); self.moving.set(moving); return; }

        let (ver, n) = (self.right, list.len());
        let sep0 = list.iter().position(|g| !g.pinned).filter(|&i| i > 0);
        let full = coastal_look(&cx.cfg);
        let k = fit(full, n, sep0.is_some(), extra(full.item), if ver { c.h } else { c.w } - 2.0 * EDGE_ROOM);
        let (item, icon) = (k.item, k.icon);
        // a dragged icon leaves a gap where it would land, and the others slide aside
        let held = self.held.as_ref().filter(|h| h.moved).and_then(|h| list.iter().position(|g| g.name == h.name));
        let (shelf_s, len_s) = pill_rect(ver, c.w, c.h, n, sep0.is_some(), &k, extra(item));
        let center = if ver { shelf_s.y + shelf_s.h / 2.0 } else { shelf_s.x + shelf_s.w / 2.0 };
        let still = offsets(n, sep0, item);
        for (i, g) in list.iter().enumerate() { let a = center - len_s / 2.0 + EDGE + still[i]; if g.pinned { self.pinned_spans.push((a, a + item)); } }
        let to = self.drag_target().map(|t| t.max(1));
        let order = shown_order(n, held, to);
        let pinned_n = list.iter().filter(|g| g.pinned).count() + held.is_some_and(|h| !list[h].pinned && to.is_some()) as usize;
        let sep_d = Some(pinned_n).filter(|&p| p > 0 && p < n);
        let (shelf_d, len_d) = pill_rect(ver, c.w, c.h, n, sep_d.is_some(), &k, extra(item));
        let offs = offsets(n, sep_d, item);
        let first = self.mo.is_empty();
        if first { self.span = len_d; }
        moving |= ease(&mut self.span, len_d, kk, 0.2);
        let start = center - self.span / 2.0;
        let mut shelf = shelf_d;
        if ver { (shelf.y, shelf.h) = (start, self.span) } else { (shelf.x, shelf.w) = (start, self.span) }

        // the pointer's spot on the resting shelf, and how far the shelf has swelled for it
        let mut pointer = self.mac_pointer(&k, shelf, c.scale);
        #[cfg(debug_assertions)]
        if std::env::var_os("ZORUI_SAMPLE").is_some() { pointer = (self.hover as usize).checked_sub(1).filter(|&i| i < n).map(|i| start + EDGE + offs[i] + item / 2.0); }
        if held.is_some() || self.menu_at.get().is_some() { pointer = None; }
        if let Some(p) = pointer { moving |= (p - self.pointer).abs() > 0.1; self.pointer = p; }
        moving |= ease(&mut self.swell, pointer.is_some() as u8 as f32, kk, 0.004);
        let eye = Eye::new(self.pointer, coastal_magnification(&cx.cfg) * self.swell, item);
        let (from, till) = (eye.at(start), eye.at(start + self.span));
        let hide = (1.0 - self.show) * (item + 2.0 * EDGE + k.gap + 8.0); // slides in from past the edge
        if ver { (shelf.y, shelf.h) = (from, till - from); shelf.x += hide } else { (shelf.x, shelf.w) = (from, till - from); shelf.y += hide }
        self.paint_wallpaper_blur(c, cx, shelf, &k);
        paint_coastal_shelf(c, &cx.cfg, shelf, k.radius, night, ver);
        let across = if ver { shelf.x } else { shelf.y } + EDGE;
        let base = start + EDGE;
        if let Some(s) = sep_d { divider(c, eye.at(base + offs[s] - SEP + 2.0), across, item, ver, night); }
        let dot_at = across + item + EDGE / 2.0;
        let (win_w, win_h) = (c.w, c.h);
        // an icon's middle and size now, `hop` px above its place, and the area that takes its clicks
        let place = |x: f32, hop: f32| {
            let s = 1.0 + eye.grow(x);
            let (a, b) = (eye.at(x), across + item / 2.0 - icon * (s - 1.0) / 2.0 - hop);
            let (len, top) = ((item + CELL_GAP) * s, b - icon * s / 2.0);
            let hit = if ver { R::new(top, a - len / 2.0, win_w - top, len) } else { R::new(a - len / 2.0, top, len, win_h - top) };
            (if ver { (b, a) } else { (a, b) }, s, hit)
        };
        let bounce = |since: f64| (since / BOUNCE * std::f64::consts::PI).sin().abs() as f32 * icon * HOP;
        self.mo.retain(|name, _| list.iter().any(|g| &g.name == name));
        self.tips = vec![(R::default(), String::new()); n];
        // pictures are kept at the largest size they swell to, so growing never blurs them
        let amount = coastal_magnification(&cx.cfg);
        let px = (icon * (1.0 + amount) * c.scale).round().max(1.0) as u32;
        let mut named: Option<(String, (f32, f32), f32)> = None;
        for (j, &i) in order.iter().enumerate() {
            let (g, id) = (&list[i], 1 + i as u32);
            let mark = g.wins.iter().filter_map(|w| all.iter().find(|x| x.id == w.0)).find_map(|w| taskband::mark(w.hwnd));
            let prog = mark.as_ref().filter(|m| m.state != 0);
            let badge = mark.as_ref().map_or(0, |m| m.badge);
            let pressed = self.held.as_ref().is_some_and(|h| !h.moved && h.name == g.name);
            let running = !g.wins.is_empty() as u8 as f32;
            let m = self.mo.entry(g.name.clone()).or_insert(Mo { at: offs[j], grow: if first { 1.0 } else { 0.0 }, lift: 0.0, press: 0.0, bar: running, focus: 0.0, prog: 0.0, badge: 0.0 });
            moving |= ease(&mut m.at, offs[j], kk, 0.2) | ease(&mut m.grow, 1.0, kk, 0.004) | ease(&mut m.press, pressed as u8 as f32, kk, 0.004)
                | ease(&mut m.bar, running, kk, 0.02) | ease(&mut m.prog, prog.map_or(0.0, |k| k.value), kk, 0.002) | ease(&mut m.badge, (badge != 0) as u8 as f32, kk, 0.004);
            let m = *m;
            if held == Some(i) { continue; } // drawn under the pointer, after the rest
            let since = starting.iter().find(|s| s.0 == g.name).map(|s| s.1)
                .or_else(|| g.wins.iter().filter_map(|w| all.iter().find(|x| x.id == w.0)).find_map(|w| flashing.iter().find(|f| f.0 == w.hwnd).map(|f| f.1)).filter(|t| t.elapsed() < FLASH_PULSE));
            let hop = since.filter(|_| cx.motion).map_or(0.0, |t| bounce(t.elapsed().as_secs_f64()));
            let (at, s, hit) = place(base + m.at + item / 2.0, hop);
            c.hit(hit, id);
            self.tips[i].0 = hit;
            let name = g.name.clone();
            if s * m.grow == 1.0 {
                // at its own size an icon is drawn pixel for pixel, never resampled
                let own = (icon * c.scale).round().max(1.0) as u32;
                let half = own as f32 / c.scale / 2.0;
                if let Some(img) = self.mac_tile(c.g, &name, own, true) { c.image(&img, R::new(at.0 - half, at.1 - half, 2.0 * half, 2.0 * half), 1.0); }
            } else if let Some(img) = self.mac_tile(c.g, &name, px, false) { c.image_centered(&img, at.0, at.1, s / (1.0 + amount) * m.grow, 1.0); }
            let art = icon * s * ART;
            if m.press > 0.01 { c.rect(R::new(at.0 - art / 2.0, at.1 - art / 2.0, art, art), art * 0.235, alpha(0xFF000000, 0.35 * m.press)); }
            if let Some(state) = prog {
                let len = art * 0.8;
                let track = R::new(at.0 - len / 2.0, at.1 + art * 0.26, len, 5.0);
                c.rect(track, 2.5, 0x99000000);
                let failed = state.state & taskband::ERROR != 0;
                c.rect(R::new(track.x + 1.0, track.y + 1.0, ((len - 2.0) * m.prog).max(3.0), 3.0), 1.5, if failed { 0xFFFF453A } else { 0xFFFFFFFF });
            }
            if badge != 0 && m.badge > 0.01 {
                let bpx = (BADGE * c.scale).round() as u32;
                if self.badges.len() > 64 { self.badges.clear(); }
                if let Some(p) = self.badges.entry((badge, bpx)).or_insert_with(|| taskband::icon_pixmap(badge, bpx)).clone() { c.image_centered(&p, at.0 + art * 0.44, at.1 - art * 0.44, m.badge * s, 1.0); }
            }
            if m.bar > 0.02 { coastal_running_dot(c, if ver { (dot_at, at.1) } else { (at.0, dot_at) }, night, m.bar); }
            if self.hover == id { named = Some((self::name(&g.name), at, s)); }
        }
        let end = base + offs.last().map_or(0.0, |o| o + item) + CELL_GAP;
        divider(c, eye.at(end + SEP / 2.0 - 2.0), across, item, ver, night);
        let (at, s, hit) = place(end + SEP + item / 2.0, 0.0);
        c.hit(hit, TRASH_ID);
        icons::trash(c, at.0, at.1, icon * s * ART, trash_full(), 1.0);
        if self.hover == TRASH_ID { named = Some(("Trash".into(), at, s)); }
        if let Some((text, at, s)) = named.filter(|_| held.is_none() && self.menu_at.get().is_none()) {
            let top = icon * s * ART / 2.0;
            paint_label(c, &text, if ver { (at.0 - top, at.1) } else { (at.0, at.1 - top) }, ver, night);
        }
        self.moving.set(moving);
        self.drag_hover(&list, cx, c.scale, k.h); // turns the frames back on while something is dragged over the Dock
        if let (Some(i), Some(h)) = (held, self.held.as_ref()) {
            let a = (self.along(h.now) - item / 2.0).clamp(start, (start + self.span - item).max(start)) + item / 2.0;
            let b = across + item / 2.0 - 4.0;
            let name = list[i].name.clone();
            if let Some(img) = self.mac_tile(c.g, &name, px, false) { let at = if ver { (b, a) } else { (a, b) }; c.image_centered(&img, at.0, at.1, 1.1 / (1.0 + amount), 0.9); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shelfs_menu_offers_what_macos_has_and_flips_the_settings() {
        let labels = |cfg: &str| { let mut cx = Ctx::new(false); cx.cfg = Config::parse(cfg); shelf_menu(&cx).into_iter().map(|i| i.label).filter(|l| !l.is_empty()).collect::<Vec<_>>() };
        assert_eq!(labels(r#"{"desktop":{"coastal":true}}"#), ["Turn Hiding On", "Turn Magnification Off", "Position on Screen", "Task Manager", "Dock Settings\u{2026}"]);
        assert_eq!(labels(r#"{"desktop":{"coastal":true,"coastalOptions":{"dockMagnification":0}},"dock":{"show":"edge"}}"#)[..2], ["Turn Hiding Off", "Turn Magnification On"]);
    }

    #[test]
    fn icons_swell_under_the_pointer_without_touching_or_moving_it() {
        let item = 50.0;
        let eye = Eye::new(200.0, 1.0, item);
        assert_eq!((eye.at(200.0), eye.grow(200.0)), (200.0, 1.0), "the spot under the pointer stays put at full size");
        assert_eq!(eye.grow(200.0 + eye.reach), 0.0);
        let cells: Vec<f32> = (0..9).map(|i| i as f32 * (item + CELL_GAP) + item / 2.0).collect();
        for w in cells.windows(2) {
            let half = |x: f32| item * (1.0 + eye.grow(x)) / 2.0;
            assert!(eye.at(w[1]) - eye.at(w[0]) >= half(w[0]) + half(w[1]), "icons at {w:?} overlap");
        }
        let flat = Eye::new(200.0, 0.0, item);
        assert_eq!((flat.at(77.0), flat.grow(77.0)), (77.0, 0.0));
    }

    #[test]
    fn a_settled_dock_stops_asking_for_frames() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut cx = Ctx::new(false);
        cx.cfg = Config::parse(r#"{"desktop":{"coastal":true,"coastalOptions":{"dockBlur":0}},"dock":{"pinned":[]}}"#);
        let mut dock = Dock::for_render([-9000, -9000, -8400, -8000], false); // no pointer there
        dock.mac.set(true);
        dock.wins = vec![GWin { id: "1".into(), process: "notepad".into(), ..Default::default() }];
        let mut px = vec![0; 600 * 200 * 4];
        let mut animated = false;
        for _ in 0..80 {
            let mut c = Canvas::new(&g, &mut px, 600, 200, 1.0, 0).unwrap();
            dock.paint_mac(&mut c, &cx);
            animated |= dock.frame_ms() == crate::win::SMOOTH;
            std::thread::sleep(Duration::from_millis(12));
        }
        assert!(animated, "it slides in");
        assert_eq!(dock.frame_ms(), 0, "and then rests");
    }

    #[test]
    fn the_largest_icon_and_its_name_fit_above_the_shelf() {
        for amount in [0.0, 0.5, 1.0] {
            let cfg = Config::parse(&format!(r#"{{"desktop":{{"coastalOptions":{{"dockSize":64,"dockMagnification":{amount}}}}}}}"#));
            let k = coastal_look(&cfg);
            let (shelf, _) = pill_rect(false, 1200.0, k.h, 4, true, &k, extra(k.item));
            let top = shelf.y + EDGE + k.item / 2.0 - k.icon * amount / 2.0 - k.icon * (1.0 + amount) * ART / 2.0;
            assert!(top - LABEL_GAP - LABEL_H >= 0.0, "{amount}: {top}");
        }
    }

    #[test]
    fn a_white_icon_gets_a_dark_plate() {
        let filled = |r, g, b| { let mut p = Pixmap::new(8, 8).unwrap(); p.fill(tiny_skia::Color::from_rgba8(r, g, b, 200)); p };
        assert!(white(&filled(255, 255, 255)) && !white(&filled(40, 120, 220)) && !white(&Pixmap::new(8, 8).unwrap()));
    }

    #[test]
    fn the_finder_is_always_first_and_only_once() {
        let names = |v: Value| pins(&v).as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(json!([{"name":"a"}, {"name":"explorer"}, {"name":"b"}])), ["explorer", "a", "b"]);
        assert_eq!(names(json!([{"name":"a"}])), ["explorer", "a"]);
        assert_eq!(names(json!(null)), ["explorer"]);
    }

    #[test]
    fn a_picture_with_clear_corners_gets_a_plate() {
        let mut img = Pixmap::new(40, 40).unwrap();
        assert!(!fills_square(&img));
        img.fill(tiny_skia::Color::WHITE);
        assert!(fills_square(&img));
        img.data_mut()[(6 * 40 + 6) * 4 + 3] = 0;
        img.data_mut()[(5 * 40 + 5) * 4 + 3] = 0;
        assert!(!fills_square(&img));
    }

    #[test]
    fn a_square_icon_with_an_empty_edge_fills_its_tile() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut img = Pixmap::new(92, 92).unwrap();
        let mut red = tiny_skia::Paint::default();
        red.set_color_rgba8(84, 70, 255, 255);
        img.fill_rect(tiny_skia::Rect::from_xywh(5.0, 5.0, 82.0, 82.0).unwrap(), &red, Default::default(), None);
        assert!(fills_square(&img), "it needs no plate");
        let out = app_tile(&g, None, Some(&img), None, 100).unwrap();
        for (x, y) in [(5, 50), (94, 50), (50, 5), (50, 94)] { assert!(out.pixel(x, y).unwrap().alpha() > 200, "empty at {x},{y}"); }
        assert_eq!(out.pixel(5, 5).unwrap().alpha(), 0, "the corner is rounded");
    }

    #[test]
    fn only_a_white_icon_gets_a_plate_in_the_dock() {
        let round = |r, g, b| {
            let mut img = Pixmap::new(100, 100).unwrap();
            let mut p = tiny_skia::Paint::default();
            p.set_color_rgba8(r, g, b, 255);
            img.fill_path(&tiny_skia::PathBuilder::from_circle(50.0, 50.0, 48.0).unwrap(), &p, Default::default(), Default::default(), None);
            img
        };
        assert!(!plated(&round(88, 101, 242)), "a coloured icon has no background");
        assert!(plated(&round(255, 255, 255)));
    }
}
