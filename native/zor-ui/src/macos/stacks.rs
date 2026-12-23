//! The files on the desktop, in macOS' columns from the top right, with Stacks: files of one kind share a pile that a
//! click opens. The coastal wallpaper is a window over Explorer's desktop, so Explorer's own icons can't be seen there.

use super::{finder::{self, files::{self, By, Item}, paint::{shorten, split, Art}, panels, Cmd}, font, menus::{self, Entry}, on_accent, pics, shellmenu, with_font};
use crate::{
    app::{self, App, Ctx},
    conf::Config,
    desk::{self, coastal},
    gfx::{ico, Align, Canvas, Gfx, R},
    log,
    menu::Item as MenuItem,
    util,
    win::{Btn, Input, Phase, View, Win, Z},
};
use serde_json::{json, Value};
use std::{cell::RefCell, collections::HashSet, path::PathBuf, sync::{atomic::Ordering, Arc}};
use windows::Win32::{Foundation::{HWND, POINT}, UI::{HiDpi::GetDpiForSystem, Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT}, Shell::{FOLDERID_Desktop, FOLDERID_PublicDesktop}, WindowsAndMessaging::*}};

const PART: &str = "desktop-files";
const TITLE: &str = "Zor UI / desktop-files";
/// Around an icon, for the plate behind a picked one.
const PLATE: f32 = 6.0;
/// Between the plate and the name, and the name's two lines.
const NAME_GAP: f32 = 4.0;
const NAME_LINE: f32 = 17.0;
/// Between two files.
const GAP: f32 = 10.0;
/// What a name gets on top of the icon's width.
const NAME_ROOM: f32 = 32.0;
/// Icon sizes of the desktop's View menu.
pub const SIZES: [(&str, i64); 3] = [("Large Icons", 96), ("Medium Icons", 64), ("Small Icons", 48)];
pub const SORTS: [(&str, &str, By); 4] = [("Name", "name", By::Name), ("Kind", "kind", By::Kind), ("Date Modified", "modified", By::Modified), ("Size", "size", By::Size)];

// ------------------------------------------------------------------ settings

/// The desktop's files are ours to draw: the coastal wallpaper covers Explorer's.
pub fn ours(cfg: &Config) -> bool { cfg.bool("native.desktop") && coastal::selected(cfg, "wallpaperStyle") }
pub fn shown(cfg: &Config) -> bool { ours(cfg) && coastal::on(cfg, "desktopIcons") }
pub fn stacked(cfg: &Config) -> bool { coastal::on(cfg, "stacks") }
pub fn icon_size(cfg: &Config) -> f32 { coastal::number(cfg, "iconSize", 64.0, 48.0, 96.0) }
fn sorted_by(cfg: &Config) -> By { let k = coastal::string(cfg, "iconSort"); SORTS.iter().find(|s| s.1 == k).map_or(By::Name, |s| s.2) }

/// Changes one of these settings from a menu: at once here, and in config.json.
pub fn set(cx: &mut Ctx, name: &'static str, v: Value) {
    log::line(&format!("desktop files: {name} set to {v}"));
    cx.cfg.0["desktop"]["coastalOptions"][name] = v.clone();
    cx.ver += 1;
    let cfg = Config(cx.cfg.0.clone());
    std::thread::spawn(move || {
        let r = crate::proc::bridge(&cfg, "config-set", &[&format!("desktop.coastalOptions.{name}"), &v.to_string()]);
        if r["ok"] != true { log::line(&format!("desktop files: {name} was not saved: {}", r["error"].as_str().unwrap_or("no answer"))); }
    });
}

// ------------------------------------------------------------------ what is on the desktop

#[derive(Clone, Debug, PartialEq)]
enum Cell { File(Item), Stack { name: &'static str, items: Vec<Item>, open: bool } }

impl Cell {
    /// What the selection holds for it.
    fn key(&self) -> PathBuf { match self { Cell::File(i) => i.path.clone(), Cell::Stack { name, .. } => format!("zor:stack:{name}").into() } }
}

const KINDS: [&str; 11] = ["Applications", "Documents", "PDF Documents", "Spreadsheets", "Presentations", "Images", "Screenshots", "Movies", "Music", "Archives", "Developer"];
const OTHER: &str = "Other";

/// The stack a file goes in.
fn kind(i: &Item) -> &'static str {
    match files::ext(&i.path).as_str() {
        "lnk" | "exe" | "url" | "msi" | "appref-ms" => "Applications",
        "txt" | "md" | "rtf" | "doc" | "docx" | "odt" | "pages" | "epub" => "Documents",
        "pdf" => "PDF Documents",
        "xls" | "xlsx" | "csv" | "ods" | "numbers" => "Spreadsheets",
        "ppt" | "pptx" | "odp" | "key" => "Presentations",
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" | "tif" | "tiff" | "ico" | "avif" | "svg" | "psd" => if i.name.to_lowercase().starts_with("screenshot") { "Screenshots" } else { "Images" },
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "wmv" | "m4v" => "Movies",
        "mp3" | "m4a" | "wav" | "flac" | "ogg" | "aac" => "Music",
        "zip" | "7z" | "rar" | "gz" | "tgz" | "tar" | "iso" => "Archives",
        "html" | "htm" | "css" | "js" | "ts" | "json" | "rs" | "py" | "ipynb" | "xml" | "yaml" | "yml" | "bat" | "cmd" | "ps1" | "sh" | "c" | "cpp" | "h" | "cs" | "java" | "go" => "Developer",
        _ => OTHER,
    }
}

/// Files in the order they are shown. In stacks: the stacks, each open one followed by its files, then files with no
/// other of their kind, then folders, which never stack.
fn cells(mut items: Vec<Item>, by: By, stacks: bool, open: impl Fn(&str) -> bool) -> Vec<Cell> {
    files::sort(&mut items, by, matches!(by, By::Modified | By::Size)); // newest and largest first
    if !stacks { return items.into_iter().map(Cell::File).collect(); }
    let (folders, rest): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|i| i.dir);
    let (mut out, mut alone) = (vec![], vec![]);
    for name in KINDS.into_iter().chain([OTHER]) {
        let items: Vec<Item> = rest.iter().filter(|i| kind(i) == name).cloned().collect();
        if items.len() < 2 { alone.extend(items); continue; }
        let open = open(name);
        out.push(Cell::Stack { name, items: items.clone(), open });
        if open { out.extend(items.into_iter().map(Cell::File)); }
    }
    out.extend(alone.into_iter().chain(folders).map(Cell::File));
    out
}

/// Places for `n` files in an area `w` x `h`: columns from the right, each filled downward, around the widgets in `taken`.
fn slots(n: usize, (w, h): (f32, f32), (cw, ch): (f32, f32), taken: &[R]) -> Vec<R> {
    let (cols, rows) = ((w / cw).floor().max(1.0) as usize, (h / ch).floor().max(1.0) as usize);
    (0..cols).flat_map(|c| (0..rows).map(move |r| R::new(w - (c + 1) as f32 * cw, r as f32 * ch, cw, ch)))
        .filter(|s| !taken.iter().any(|t| s.x < t.x + t.w && t.x < s.x + s.w && s.y < t.y + t.h && t.y < s.y + s.h)).take(n).collect()
}

fn cell_size(icon: f32) -> (f32, f32) { (icon + NAME_ROOM + GAP, 2.0 * PLATE + icon + NAME_GAP + 2.0 * NAME_LINE + GAP) }

/// The cell an arrow key goes to from `at`: down a column, or across to the nearest one in the next column.
fn step(at: usize, spots: &[R], vk: u32) -> usize {
    let a = spots[at];
    match vk {
        0x26 => at.saturating_sub(1),
        0x28 => (at + 1).min(spots.len() - 1),
        _ => spots.iter().enumerate().filter(|(_, b)| if vk == 0x25 { b.x < a.x - 1.0 } else { b.x > a.x + 1.0 })
            .min_by(|(_, p), (_, q)| ((p.x - a.x).abs() * 1000.0 + (p.y - a.y).abs()).total_cmp(&((q.x - a.x).abs() * 1000.0 + (q.y - a.y).abs()))).map_or(at, |(i, _)| i),
    }
}

// ------------------------------------------------------------------ shared by the window, its menus and Quick Look

#[derive(Default)]
struct State {
    /// The free part of the screen (CSS px from the monitor's corner), and that corner in physical px.
    area: R,
    corner: (i32, i32),
    /// The widgets, in the area's coordinates.
    taken: Vec<R>,
    hwnd: isize,
    /// What the last paint put where, in the window's coordinates.
    drawn: Vec<(R, Cell)>,
    sel: Vec<PathBuf>,
    open: HashSet<&'static str>,
    /// Quick Look has the keyboard, and the selection stays lit.
    quick: bool,
    reload: bool,
    rev: u64,
}

thread_local! { static ME: RefCell<State> = RefCell::new(State::default()); }

fn change<T>(f: impl FnOnce(&mut State) -> T) -> T { ME.with_borrow_mut(|s| { s.rev += 1; f(s) }) }

pub fn is_window(h: isize) -> bool { h != 0 && ME.with_borrow(|s| s.hwnd == h) }

/// Reads the folders and the pictures again.
pub fn refresh(cx: &mut Ctx) { change(|s| s.reload = true); cx.ver += 1; }

fn toggle(name: &'static str) {
    let open = change(|s| if s.open.remove(name) { false } else { s.open.insert(name) });
    log::line(&format!("desktop files: stack {name} {}", if open { "opened" } else { "closed" }));
}

/// An arrow key. In Quick Look it goes from file to file and shows each.
pub(super) fn arrow(cx: &mut Ctx, vk: u32, quick: bool) {
    let to = change(|s| {
        let spots: Vec<R> = s.drawn.iter().map(|d| d.0).collect();
        if spots.is_empty() { return None; }
        let mut at = s.sel.last().and_then(|k| s.drawn.iter().position(|d| d.1.key() == *k));
        loop {
            let to = at.map_or(0, |i| step(i, &spots, vk));
            if at == Some(to) { return None; }
            at = Some(to);
            // a stack has nothing to preview
            match &s.drawn[to].1 { Cell::Stack { .. } if quick => continue, c => { let c = c.clone(); s.sel = vec![c.key()]; return Some(c); } }
        }
    });
    cx.ver += 1;
    if let (true, Some(Cell::File(i))) = (quick, to) { panels::show(cx, i); }
}

/// Does something to files on the desktop.
fn act(cx: &mut Ctx, cmd: Cmd, items: Vec<Item>) {
    let Some(first) = items.first().cloned() else { return };
    let paths: Vec<PathBuf> = items.iter().map(|i| i.path.clone()).collect();
    let dir = first.path.parent().map(PathBuf::from).unwrap_or_default();
    let op = |what: &'static str, f: Box<dyn FnOnce() -> Result<(), String> + Send>| { std::thread::spawn(move || {
        crate::shellapp::com();
        log::line(&format!("desktop files: {what}: {}", f().map_or_else(|e| format!("failed: {e}"), |()| "done".into())));
    }); };
    match cmd {
        Cmd::Open => for i in items {
            log::line(&format!("desktop files: opening a {}", i.kind()));
            if i.dir { finder::open(cx, Some(i.path), None, false) } else { menus::start(i.path.to_string_lossy().into_owned()) }
        },
        Cmd::OpenWith => panels::verb(&first.path, "openas"),
        Cmd::Quick => {
            change(|s| s.quick = true);
            let at = ME.with_borrow(|s| s.corner);
            panels::quick(cx, first, panels::From::Desktop, Some(at));
        }
        Cmd::Info => panels::info(cx, first),
        Cmd::Trash => op("move to the Trash", Box::new(move || files::throw_away(&paths).map(|_| ()))),
        Cmd::Compress => op("compress", Box::new(move || files::compress(&paths).map(|_| ()))),
        Cmd::Duplicate => op("duplicate", Box::new(move || files::transfer(&paths, &dir, false).map(|_| ()))),
        Cmd::Copy | Cmd::Cut => { let ok = files::copy(&paths, cmd == Cmd::Cut); log::line(&format!("desktop files: {} file(s) {}", paths.len(), if ok { "on the clipboard" } else { "not copied, the clipboard is busy" })); }
        // the Finder has the field to type the name in
        Cmd::Rename if finder::on(&cx.cfg) => { finder::open(cx, Some(dir), Some(first.path), false); app::post(Box::new(|cx| if !finder::tell_front(cx, Cmd::Rename) { log::line("desktop files: no Finder window to rename in"); })); }
        Cmd::Go(..) => finder::open(cx, Some(dir), Some(first.path), false),
        _ => log::line("desktop files: that key does nothing on the desktop"),
    }
}

fn file_menu(cfg: &Config, items: Vec<Item>) -> Vec<Entry> {
    let row = |icon: &'static str, label: &str, cmd: Cmd| { let items = items.clone(); Entry::new(icon, label, move |cx| act(cx, cmd.clone(), items.clone())) };
    let mut v = vec![row("open_in_new", "Open", Cmd::Open)];
    if items.len() == 1 && !items[0].dir { v.push(row("apps", "Open With\u{2026}", Cmd::OpenWith)); }
    v.extend([Entry::line(), row("delete", "Move to Trash", Cmd::Trash), Entry::line(), row("info", "Get Info", Cmd::Info)]);
    if items.len() == 1 && finder::on(cfg) { v.extend([row("edit", "Rename", Cmd::Rename), row("folder_open", "Show in Finder", Cmd::Go(PathBuf::new(), None))]); }
    v.extend([row("folder_zip", "Compress", Cmd::Compress), row("content_copy", "Duplicate", Cmd::Duplicate), row("visibility", "Quick Look", Cmd::Quick), Entry::line(), row("content_copy", "Copy", Cmd::Copy)]);
    v
}

// ------------------------------------------------------------------ the window

/// Opens, closes and places the window. Called after the widgets and the wallpaper, and when a widget was dragged.
pub fn sync(app: &mut App) {
    let at = app.wins.iter().position(|w| w.part_name() == PART);
    if !shown(&app.cx.cfg) {
        if let Some(i) = at { app.wins.remove(i); change(|s| s.hwnd = 0); log::line("desktop files: hidden"); }
        return;
    }
    let (mons, work) = util::monitors();
    let mid = ((work.left + work.right) / 2, (work.top + work.bottom) / 2);
    let mon = mons.into_iter().find(|m| (m.left..m.right).contains(&mid.0) && (m.top..m.bottom).contains(&mid.1)).unwrap_or(work);
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let area = desk::free_area(&app.cx, mon, scale);
    let m = coastal::WINDOW_MARGIN;
    let taken: Vec<R> = app.wins.iter().filter(|w| w.drag_key.is_some()).map(|w| { let r = w.rect();
        R::new((r.left - mon.left) as f32 / scale + m - area.x, (r.top - mon.top) as f32 / scale + m - area.y, (r.right - r.left) as f32 / scale - 2.0 * m, (r.bottom - r.top) as f32 / scale - 2.0 * m) }).collect();
    place_in(area, (mon.left, mon.top), taken);
    if at.is_some() { app.cx.ver += 1; return; }
    let mut w = match Win::new(Box::new(Files::new()), TITLE, mon.left, mon.top, Z::AboveWallpaper, false) {
        Ok(w) => w,
        Err(e) => return log::line(&format!("desktop files: the window did not open: {e}")),
    };
    w.set_focusable(true); // Space, arrows and Delete work after a click
    change(|s| s.hwnd = w.hwnd.0 as isize);
    w.update(&app.g, &app.cx, true);
    w.show();
    app.wins.push(w);
    log::line(&format!("desktop files: shown, stacks {}", if stacked(&app.cx.cfg) { "on" } else { "off" }));
}

pub fn place_in(area: R, corner: (i32, i32), taken: Vec<R>) {
    ME.with_borrow_mut(|s| if s.area != area || s.corner != corner || s.taken != taken { (s.area, s.corner, s.taken) = (area, corner, taken); s.rev += 1; });
}

pub struct Files { lists: Arc<files::Lists>, dirs: Vec<PathBuf>, art: Art, press: Option<(f32, f32)>, focus: bool, at: Option<(i32, i32)>, told: String }

impl Files {
    pub fn new() -> Files {
        let dirs: Vec<PathBuf> = [&FOLDERID_Desktop, &FOLDERID_PublicDesktop].into_iter().filter_map(files::known).collect();
        if dirs.is_empty() { log::line("desktop files: Windows did not name the desktop folder, nothing to show"); }
        Files { lists: files::Lists::start(), dirs, art: Art::default(), press: None, focus: false, at: None, told: String::new() }
    }

    fn items(&self) -> Vec<Item> { self.dirs.iter().flat_map(|d| self.lists.get(d).items.iter().filter(|i| !i.hidden).cloned().collect::<Vec<_>>()).collect() }

    /// Room for every stack open, so opening one never resizes the window.
    fn width(&self, cfg: &Config) -> f32 {
        let n = cells(self.items(), By::Name, stacked(cfg), |_| true).len().max(1);
        ME.with_borrow(|s| slots(n, (s.area.w, s.area.h), cell_size(icon_size(cfg)), &s.taken).iter().map(|r| s.area.w - r.x).fold(1.0, f32::max))
    }

    fn picked() -> Vec<Item> { ME.with_borrow(|s| s.drawn.iter().filter(|d| s.sel.contains(&d.1.key())).filter_map(|d| match &d.1 { Cell::File(i) => Some(i.clone()), _ => None }).collect()) }
    fn at(id: u32) -> Option<Cell> { ME.with_borrow(|s| s.drawn.get(id.checked_sub(1)? as usize).map(|d| d.1.clone())) }

    fn cell(&mut self, c: &mut Canvas, cell: &Cell, r: R, icon: f32, id: u32, on: bool, look: super::Look) {
        let pic = R::new(r.x + (r.w - icon) / 2.0, r.y + PLATE, icon, icon);
        let plate = R::new(pic.x - PLATE, pic.y - PLATE, icon + 2.0 * PLATE, icon + 2.0 * PLATE);
        // Windows sends clicks on fully clear pixels to the desktop below, so the plate is never fully clear
        c.rect(plate, 10.0, if on { 0x40FFFFFF } else { 0x01000000 });
        let name = match cell {
            Cell::File(i) => { self.art.picture(c, i, pic, false); i.name.as_str() }
            Cell::Stack { name, open: true, .. } => {
                let t = R::new(pic.x + icon * 0.1, pic.y + icon * 0.1, icon * 0.8, icon * 0.8);
                c.rect(t, icon * 0.2, 0x66000000);
                c.outline(t, icon * 0.2, 1.0, 0x33FFFFFF);
                c.icon("keyboard_arrow_down", t, ico(icon * 0.5, false), 0xFFFFFFFF);
                name
            }
            Cell::Stack { name, items, .. } => {
                // the first file lies in front, the next two look out behind it
                let k = icon * 0.8;
                let off = (icon - k) / 2.0;
                for (n, i) in items.iter().take(3).enumerate().rev() { self.art.picture(c, i, R::new(pic.x + n as f32 * off, pic.y + (2 - n) as f32 * off, k, k), false); }
                name
            }
        };
        let f = font(c.g, 12.0, 500);
        let room = r.w - GAP;
        let (x, y) = (r.x + GAP / 2.0, plate.y + plate.h + NAME_GAP);
        let (w, _) = c.g.measure(name, f);
        let lines = if w > room - 8.0 { let (a, b) = split(c.g, name, f, room - 8.0); vec![a.to_string(), shorten(c.g, b, f, room - 8.0)] } else { vec![name.to_string()] };
        let wide = if lines.len() > 1 { room } else { w + 12.0 };
        let pill = R::new(r.x + (r.w - wide) / 2.0, y, wide, NAME_LINE * lines.len() as f32);
        c.rect(pill, 5.0, if on { look.accent } else { 0x01000000 });
        for (n, l) in lines.iter().enumerate() {
            let at = R::new(x, y + n as f32 * NAME_LINE, room, NAME_LINE);
            if !on { for (dy, a) in [(1.0, 0xB3000000), (2.0, 0x40000000)] { c.text(l, R::new(at.x, at.y + dy, at.w, at.h), f, a, Align::Center); } } // readable on any wallpaper
            c.text(l, at, f, on_accent(true, look), Align::Center);
        }
        c.hit(plate, id);
        c.hit(pill, id);
    }
}

fn held(k: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool { unsafe { GetKeyState(k.0 as i32) < 0 } }

impl View for Files {
    fn size(&self, _: &Gfx, cx: &Ctx, _: f32) -> (f32, f32) { (self.width(&cx.cfg), ME.with_borrow(|s| s.area.h.max(1.0))) }
    fn hand(&self, _: u32) -> bool { false }
    fn key_only(&self) -> bool { true }
    fn key(&self, cx: &Ctx) -> String {
        format!("{}|{}|{}|{}|{}|{}|{}", ME.with_borrow(|s| s.rev), pics::CHANGES.load(Ordering::Relaxed), self.lists.version(), self.focus, stacked(&cx.cfg), icon_size(&cx.cfg), coastal::string(&cx.cfg, "iconSort"))
    }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        self.art.pics.drain(c.g);
        if ME.with_borrow_mut(|s| std::mem::take(&mut s.reload)) { self.lists.refresh(true); self.art.pics.forget(); }
        let (icon, wide) = (icon_size(&cx.cfg), self.width(&cx.cfg));
        let (area, corner, taken, sel, lit, hwnd, open) = ME.with_borrow(|s| (s.area, s.corner, s.taken.clone(), s.sel.clone(), self.focus || s.quick, s.hwnd, s.open.clone()));
        let all = cells(self.items(), sorted_by(&cx.cfg), stacked(&cx.cfg), |n| open.contains(n));
        let places = slots(all.len(), (area.w, area.h), cell_size(icon), &taken);
        // its right edge stays, whatever its width
        let at = (corner.0 + ((area.x + area.w - wide) * c.scale).round() as i32, corner.1 + (area.y * c.scale).round() as i32);
        if hwnd != 0 && self.at != Some(at) {
            self.at = Some(at);
            unsafe { let _ = SetWindowPos(HWND(hwnd as _), None, at.0, at.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
        }
        let say = format!("desktop files: {} files, {} stacks{}", all.iter().filter(|c| matches!(c, Cell::File(_))).count(), all.iter().filter(|c| matches!(c, Cell::Stack { .. })).count(),
            if places.len() < all.len() { format!(", {} did not fit on the screen", all.len() - places.len()) } else { String::new() });
        if hwnd != 0 && say != self.told { log::line(&say); self.told = say; }
        // shortcut: files past the screen's last column are not shown. Shrink the icons if someone has that many.
        let drawn: Vec<(R, Cell)> = places.into_iter().map(|r| R::new(r.x - (area.w - wide), r.y, r.w, r.h)).zip(all).collect();
        let look = super::look(cx);
        with_font(c, |c| for (n, (r, cell)) in drawn.iter().enumerate() { self.cell(c, cell, *r, icon, n as u32 + 1, lit && sel.contains(&cell.key()), look); });
        ME.with_borrow_mut(|s| s.drawn = drawn);
    }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        match ev {
            Input::Focus(on) => { self.focus = on; if on { change(|s| s.quick = false); } }
            Input::Drag(id, x, y, Phase::Start) => {
                let Some(cell) = Files::at(id) else { return };
                self.press = Some((x, y));
                let (key, add) = (cell.key(), held(VK_CONTROL) || held(VK_SHIFT));
                // a press on one of several picked files may start dragging them all
                change(|s| if add { if s.sel.contains(&key) { s.sel.retain(|k| *k != key) } else { s.sel.push(key) } } else if !s.sel.contains(&key) { s.sel = vec![key] });
            }
            Input::Drag(id, x, y, Phase::Move) => {
                if self.press.is_none_or(|p| (x - p.0).hypot(y - p.1) < 5.0) { return; }
                self.press = None;
                let paths: Vec<PathBuf> = match Files::at(id) { Some(Cell::Stack { items, open: false, .. }) => items, _ => Files::picked() }.into_iter().map(|i| i.path).collect();
                if !paths.is_empty() { finder::carry_out(ME.with_borrow(|s| s.hwnd), paths); }
            }
            Input::Click(id, Btn::Left) if self.press.take().is_some() => match Files::at(id) {
                Some(Cell::Stack { name, .. }) => toggle(name),
                Some(c) if !held(VK_CONTROL) && !held(VK_SHIFT) => change(|s| s.sel = vec![c.key()]),
                _ => {}
            },
            Input::Click(id, Btn::Double) => if let Some(Cell::File(i)) = Files::at(id) { act(cx, Cmd::Open, vec![i]); },
            Input::Key { vk: vk @ 0x25..=0x28, ctrl: false, .. } => arrow(cx, vk, false),
            Input::Key { vk: 0x1B, .. } => change(|s| s.sel.clear()),
            Input::Key { vk, ctrl, shift, alt } => match finder::shortcut(vk, ctrl, shift, alt, 0.0) {
                Some(Cmd::SelectAll) => change(|s| s.sel = s.drawn.iter().map(|d| d.1.key()).collect()),
                Some(cmd) => {
                    let stack = ME.with_borrow(|s| s.drawn.iter().find_map(|d| match &d.1 { Cell::Stack { name, .. } if s.sel == [d.1.key()] => Some(*name), _ => None }));
                    match stack { Some(name) if matches!(cmd, Cmd::Rename | Cmd::Open | Cmd::Quick) => toggle(name), _ => act(cx, cmd, Files::picked()) }
                }
                None => return,
            },
            _ => return,
        }
        cx.ver += 1;
    }

    fn context(&mut self, id: u32, cx: &Ctx) -> Vec<MenuItem> {
        let mut at = POINT::default();
        unsafe { let _ = GetCursorPos(&mut at); }
        match Files::at(id) {
            Some(Cell::Stack { name, open, .. }) => return vec![MenuItem::new("", if open { "Close Stack" } else { "Open Stack" }, move |cx| { toggle(name); cx.ver += 1; }), MenuItem::new("", "Turn Off Stacks", |cx| set(cx, "stacks", json!(false)))],
            Some(c) => { let key = c.key(); change(|s| if !s.sel.contains(&key) { s.sel = vec![key] }); }
            None => return vec![],
        }
        let items = Files::picked();
        let args = std::iter::once("items".to_string()).chain(items.iter().map(|i| i.path.to_string_lossy().into_owned())).collect();
        shellmenu::open_soon(file_menu(&cx.cfg, items), args, (at.x, at.y), shellmenu::behind_one);
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(n: &str) -> Item { Item { path: format!(r"C:\d\{n}").into(), name: n.into(), dir: !n.contains('.'), ..Default::default() } }
    fn names(v: &[Cell]) -> Vec<String> { v.iter().map(|c| match c { Cell::File(i) => i.name.clone(), Cell::Stack { name, items, .. } => format!("[{name} {}]", items.len()) }).collect() }

    #[test]
    fn files_of_one_kind_stack_and_an_open_stack_is_followed_by_its_files() {
        let all: Vec<Item> = ["b.png", "Steam.lnk", "Work", "a.jpg", "song.mp3", "VLC.lnk", "Screenshot 1.png"].map(item).into();
        assert_eq!(names(&cells(all.clone(), By::Name, true, |_| false)), ["[Applications 2]", "[Images 2]", "Screenshot 1.png", "song.mp3", "Work"]);
        assert_eq!(names(&cells(all.clone(), By::Name, true, |n| n == "Images")), ["[Applications 2]", "[Images 2]", "a.jpg", "b.png", "Screenshot 1.png", "song.mp3", "Work"]);
        assert_eq!(cells(all, By::Name, false, |_| true).len(), 7);
    }

    #[test]
    fn files_fill_columns_from_the_right_around_widgets() {
        let at = |n, taken: &[R]| slots(n, (300.0, 250.0), (100.0, 100.0), taken).iter().map(|r| (r.x, r.y)).collect::<Vec<_>>();
        assert_eq!(at(3, &[]), [(200.0, 0.0), (200.0, 100.0), (100.0, 0.0)]);
        assert_eq!(at(3, &[R::new(210.0, 50.0, 60.0, 40.0)]), [(200.0, 100.0), (100.0, 0.0), (100.0, 100.0)]);
        assert_eq!(at(99, &[]).len(), 6, "only what fits");
    }

    #[test]
    fn a_name_of_two_lines_fits_its_cell() {
        for (_, s) in SIZES { let (w, h) = cell_size(s as f32); assert!(h >= s as f32 + 2.0 * PLATE + NAME_GAP + 2.0 * NAME_LINE + 8.0 && w >= s as f32 + 2.0 * PLATE + 8.0); }
    }

    #[test]
    fn arrows_move_along_and_between_columns() {
        let s = slots(5, (300.0, 250.0), (100.0, 100.0), &[]);
        assert_eq!((step(0, &s, 0x28), step(0, &s, 0x26), step(1, &s, 0x25), step(3, &s, 0x27), step(4, &s, 0x25)), (1, 0, 3, 1, 4));
    }

    #[test]
    fn they_show_only_over_our_wallpaper_and_follow_their_switch() {
        let on = |j: &str| shown(&Config::parse(j));
        assert!(on(r#"{"desktop":{"coastal":true}}"#));
        assert!(!on(r#"{"desktop":{"coastal":false}}"#));
        assert!(!on(r#"{"desktop":{"coastal":true,"coastalOptions":{"wallpaperStyle":"standard"}}}"#));
        assert!(!on(r#"{"desktop":{"coastal":true,"coastalOptions":{"desktopIcons":false}}}"#));
    }
}
