//! The Finder: a macOS file window that stands in for File Explorer. `files` reads and changes the disk, `paint`
//! draws, `panels` holds Quick Look and Get Info, `takeover` turns new Explorer windows into Finder ones.

pub mod explorer;
pub mod files;
pub(super) mod paint;
pub mod panels;
pub mod takeover;

use super::pics::{self, Pics};
use crate::{
    app::{self, Action, Ctx},
    conf::Config,
    gfx::{Canvas, Gfx, Pixmap, R},
    hub, log, menu::Item as MenuItem,
    ui,
    win::{Btn, Input, Phase, View},
};
use files::{By, Item, Listing, Lists, Undo};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{atomic::{AtomicU64, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::{HWND, POINT}, UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*}};

pub const NAME: &str = "finder";
/// Where the window's size and view are kept.
const SAVED: &str = "zor-ui.finder";
const MIN: (f32, f32) = (640.0, 400.0);

/// The Finder replaces File Explorer: the macOS bar is on and Settings has not turned this off.
pub fn on(cfg: &Config) -> bool { super::on(cfg) && cfg.get("desktop.coastalOptions.finder").as_bool() != Some(false) }
/// A window's popup name: "finder", "finder-2"...
pub fn named(name: &str) -> bool { name == NAME || name.strip_prefix(NAME).and_then(|r| r.strip_prefix('-')).is_some_and(|n| n.parse::<u32>().is_ok()) }

// ------------------------------------------------------------------ open windows

thread_local! {
    /// Open windows, the one used last at the end.
    static OPEN: RefCell<Vec<(String, isize)>> = const { RefCell::new(vec![]) };
    /// What the next new window shows.
    static NEXT: RefCell<Option<(Option<PathBuf>, Option<PathBuf>)>> = const { RefCell::new(None) };
    /// Commands waiting for a window.
    static TOLD: RefCell<Vec<(String, Cmd)>> = const { RefCell::new(vec![]) };
    /// Files a drag is about to carry out of a window. `wndproc` starts the drag once the app is free.
    static CARRY: RefCell<Option<(isize, Vec<PathBuf>)>> = const { RefCell::new(None) };
}
/// The same windows for the Dock's scan, which runs on its own thread.
static WINDOWS: Mutex<Vec<isize>> = Mutex::new(vec![]);

pub fn is_window(h: isize) -> bool { WINDOWS.lock().is_ok_and(|w| w.contains(&h)) }

pub fn name_of(h: isize) -> Option<String> { OPEN.with_borrow(|o| o.iter().find(|w| w.1 == h).map(|w| w.0.clone())) }

/// Opens `place` in the window used last, or in a new one. `select`: the file to pick there.
pub fn open(cx: &mut Ctx, place: Option<PathBuf>, select: Option<PathBuf>, new: bool) { cx.actions.push(Action::Finder { place, select, new }); }
/// `open` from any thread.
pub fn open_later(place: Option<PathBuf>, select: Option<PathBuf>, new: bool) { app::post(Box::new(move |cx| open(cx, place, select, new))); }

/// The window `open` should use: the last one, or a name for a new one with what it shows put aside.
pub fn route(place: Option<PathBuf>, select: Option<PathBuf>, new: bool) -> (String, Option<isize>) {
    let last = OPEN.with_borrow(|o| o.last().cloned());
    match last {
        Some((name, h)) if !new => { if let Some(p) = place { tell(&name, Cmd::Go(p, select)); } (name, Some(h)) }
        _ => {
            NEXT.set(Some((place, select)));
            let name = OPEN.with_borrow(|o| (1..).map(|n| if n == 1 { NAME.to_string() } else { format!("{NAME}-{n}") }).find(|n| !o.iter().any(|w| &w.0 == n)).expect("some number is free"));
            (name, None)
        }
    }
}

/// Makes the window a normal one: it is in Alt+Tab and the Dock, and it minimizes.
pub fn attach(name: &str, h: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, (ex & !(WS_EX_TOOLWINDOW.0 as isize)) | WS_EX_APPWINDOW.0 as isize);
        SetWindowLongPtrW(h, GWL_STYLE, GetWindowLongPtrW(h, GWL_STYLE) | WS_MINIMIZEBOX.0 as isize);
    }
    OPEN.with_borrow_mut(|o| o.push((name.into(), h.0 as isize)));
    if let Ok(mut w) = WINDOWS.lock() { w.push(h.0 as isize); }
}

pub fn detach(name: &str) {
    OPEN.with_borrow_mut(|o| if let Some(i) = o.iter().position(|w| w.0 == name) { let (_, h) = o.remove(i); if let Ok(mut w) = WINDOWS.lock() { w.retain(|x| *x != h); } });
}

/// Hands a command to a window. It runs with the window's next input, which `Action::Poke` brings.
pub(super) fn tell(name: &str, cmd: Cmd) { TOLD.with_borrow_mut(|t| t.push((name.into(), cmd))); }

/// The window used last.
pub(super) fn last() -> Option<String> { OPEN.with_borrow(|o| o.last().map(|w| w.0.clone())) }

/// Brings the window used last forward, or opens one, at `place` when given, then runs `cmd` there.
pub(super) fn open_and(cx: &mut Ctx, place: Option<PathBuf>, cmd: Cmd) {
    open(cx, place, None, false);
    app::post(Box::new(move |cx| if !tell_front(cx, cmd) { log::line("finder: a menu command had no window to run in"); }));
}

/// `tell` for the window used last. False: none is open.
pub(super) fn tell_front(cx: &mut Ctx, cmd: Cmd) -> bool {
    let Some(name) = last() else { return false };
    tell(&name, cmd);
    cx.actions.push(Action::Poke(name));
    true
}

/// Has `wndproc` start a drag of these files out of the window `h`.
pub(super) fn carry_out(h: isize, paths: Vec<PathBuf>) { CARRY.set(Some((h, paths))); }

/// Runs a drag that a window asked for. It returns when the button is up; called with the app not borrowed.
pub fn carry(h: HWND) -> bool {
    let Some((_, paths)) = CARRY.with_borrow_mut(|c| c.take_if(|c| c.0 == h.0 as isize)) else { return false };
    use windows::{core::HSTRING, Win32::{System::{Com::IDataObject, Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE}}, UI::Shell::*}};
    unsafe {
        let mut ids = vec![];
        for p in &paths {
            let mut id = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(p.as_os_str()), None, &mut id, 0, None).is_ok() { ids.push(id as *const _); }
        }
        let r = SHCreateShellItemArrayFromIDLists(&ids).and_then(|a| a.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
            .and_then(|d| SHDoDragDrop(h, &d, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK));
        for id in ids { ILFree(Some(id)); }
        log::line(&format!("finder: dragged {} item(s), {}", paths.len(), match r { Ok(e) if e.0 == 0 => "dropped nowhere".into(), Ok(_) => "dropped".to_string(), Err(e) => format!("the drag failed: {}", e.message()) }));
    }
    true
}

// ------------------------------------------------------------------ the window

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Go(PathBuf, Option<PathBuf>), Open, OpenTab, OpenWindow, OpenWith, Explorer, Quick, Look(u32), Info, Rename, Trash, PutBack, EmptyTrash, Duplicate, Compress, Alias,
    Copy, Cut, Paste(bool), CopyPath, NewFolder, SelectAll, Undo, View(Mode), Sort(By), Icons(f32), Hidden, PathBar, StatusBar, NewTab, CloseTab, Refresh,
    /// Files dropped at a point of the window (CSS px), with Ctrl or Shift held.
    Drop(Vec<PathBuf>, f32, f32, bool, bool),
    /// A file operation ended: what undoes it, what to select, and whether to start typing its name.
    Done(Option<Undo>, Vec<PathBuf>, bool),
    Alert(String),
}

impl Cmd {
    /// It does nothing without a picked file, or without a window that is already open.
    pub(super) fn needs_pick(&self) -> bool {
        matches!(self, Cmd::Open | Cmd::OpenWith | Cmd::Rename | Cmd::Compress | Cmd::Duplicate | Cmd::Alias | Cmd::Quick | Cmd::Trash | Cmd::Copy | Cmd::Cut | Cmd::CloseTab | Cmd::Undo)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Mode { #[default] Icons, List, Columns, Gallery }
pub(super) const MODES: [(Mode, &str, &str); 4] = [(Mode::Icons, "grid_view", "Icons"), (Mode::List, "format_list_bulleted", "List"), (Mode::Columns, "view_column", "Columns"), (Mode::Gallery, "gallery_thumbnail", "Gallery")];

#[derive(Clone)]
struct Row { item: Item, depth: usize }

/// A clickable item on screen: its row's path, its column, and whether this spot is its disclosure triangle.
#[derive(Clone)]
struct Spot { item: Item, col: usize, twist: bool, r: R }

struct Tab {
    place: PathBuf, back: Vec<PathBuf>, fwd: Vec<PathBuf>,
    /// Picked items; the last one is what the arrow keys move from.
    sel: Vec<PathBuf>,
    anchor: Option<PathBuf>,
    scroll: ui::Scroll,
    /// Folders opened in place in the list.
    unfolded: HashSet<PathBuf>,
    /// The folders of the column view, from `place` down.
    cols: Vec<PathBuf>,
    col_scroll: Vec<ui::Scroll>,
}

impl Tab {
    fn new(place: PathBuf) -> Tab { Tab { cols: vec![place.clone()], place, back: vec![], fwd: vec![], sel: vec![], anchor: None, scroll: Default::default(), unfolded: HashSet::new(), col_scroll: vec![] } }
}

/// The found files of a search, filled by its thread. `n` tells an old search to stop.
#[derive(Default)]
struct Found { n: AtomicU64, items: Mutex<(u64, Vec<Item>, bool)> }

struct Rename { path: PathBuf, text: ui::TextBox }

/// A press on an item or on empty space that may become a drag.
struct Press { at: (f32, f32), now: (f32, f32), item: Option<Item>, was_only: bool, kept: Vec<PathBuf>, moved: bool }

pub struct Finder {
    name: String,
    size: (f32, f32),
    mode: Mode, by: By, down: bool, hidden: bool, pathbar: bool, statusbar: bool, icon: f32,
    tabs: Vec<Tab>, cur: usize,
    lists: Arc<Lists>, art: paint::Art,
    rows: Rc<Vec<Row>>, rows_key: String,
    query: ui::TextBox, searching: bool, found: Arc<Found>,
    renaming: Option<Rename>, rename_at: Option<(Instant, PathBuf)>,
    typed: (String, Option<Instant>),
    undo: Vec<Undo>,
    alert: Option<String>,
    focus: bool,
    press: Option<Press>,
    spots: Vec<Spot>, cells: Vec<R>, content: R, content_h: f32, follow: bool,
    sides: Vec<(String, &'static str, PathBuf)>, targets: Vec<(R, PathBuf)>,
    side_scroll: ui::Scroll,
    select_next: Option<PathBuf>,
    rev: Cell<u64>, title: RefCell<String>,
}

// Hit ids.
const CLOSE: u32 = 1; const MINI: u32 = 2; const ZOOM: u32 = 3; const GO_BACK: u32 = 4; const GO_FWD: u32 = 5;
const MODE: u32 = 6; // + mode, 4 of them
const MODE_MENU: u32 = 10; const SORT: u32 = 11; const MORE: u32 = 12; const SEARCH: u32 = 13; const QUERY: u32 = 14; const CLEAR: u32 = 15;
const NEW_TAB: u32 = 16; const EMPTY: u32 = 17; const RENAME: u32 = 18; const OK: u32 = 19; const SHADE: u32 = 20;
const HEAD: u32 = 22; // + column, 4 of them
const SIDE: u32 = 30; // + row
const TAB: u32 = 100; const TAB_X: u32 = 150; // + tab
const CRUMB: u32 = 200; // + folder
const SPOT: u32 = 1000; // + spot

fn held(k: VIRTUAL_KEY) -> bool { unsafe { GetKeyState(k.0 as i32) < 0 } }

fn cursor() -> (i32, i32) { let mut p = POINT::default(); unsafe { let _ = GetCursorPos(&mut p); } (p.x, p.y) }

/// A folder's name as the title and the path bar show it.
fn place_name(p: &Path) -> String {
    if files::special(p) { return p.to_string_lossy()[4..].to_string(); }
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().trim_end_matches('\\').to_string())
}

/// The folders from the drive down to `p`.
fn trail(p: &Path) -> Vec<PathBuf> { let mut v: Vec<PathBuf> = p.ancestors().map(Path::to_path_buf).collect(); v.reverse(); v }

/// The items a click selects. `list` is what shows, in order.
fn pick(sel: &[PathBuf], anchor: Option<&PathBuf>, list: &[PathBuf], on: &PathBuf, toggle: bool, range: bool) -> Vec<PathBuf> {
    if range {
        let at = |p: &PathBuf| list.iter().position(|x| x == p);
        if let (Some(a), Some(b)) = (anchor.and_then(at), at(on)) {
            let mut v: Vec<PathBuf> = list[a.min(b)..=a.max(b)].to_vec();
            if a > b { v.reverse(); }
            return v;
        }
    }
    if toggle {
        let mut v = sel.to_vec();
        match v.iter().position(|p| p == on) { Some(i) => { v.remove(i); } None => v.push(on.clone()) }
        return v;
    }
    vec![on.clone()]
}

/// A drop moves files on the same drive and copies them to another one. Ctrl always copies, Shift always moves.
fn moves(paths: &[PathBuf], dir: &Path, ctrl: bool, shift: bool) -> bool {
    let drive = |p: &Path| p.components().next().map(|c| c.as_os_str().to_ascii_lowercase());
    shift || (!ctrl && paths.iter().all(|p| drive(p) == drive(dir)))
}

impl Finder {
    pub fn new(name: &str, area: (f32, f32)) -> Finder {
        let v = hub::get_json(SAVED);
        let num = |k: &str, d: f32| v[k].as_f64().map_or(d, |n| n as f32);
        let (place, select) = NEXT.take().unwrap_or_default();
        let place = place.or_else(|| std::env::var_os("ZORUI_FINDER_PATH").map(PathBuf::from)).unwrap_or_else(files::home);
        let by = match v["by"].as_str() { Some("Kind") => By::Kind, Some("Modified") => By::Modified, Some("Size") => By::Size, _ => By::Name };
        let mode = match v["mode"].as_str() { Some("List") => Mode::List, Some("Columns") => Mode::Columns, Some("Gallery") => Mode::Gallery, _ => Mode::Icons };
        log::line(&format!("{name}: opened, {mode:?} view"));
        Finder {
            name: name.into(), size: (num("w", 940.0).clamp(MIN.0, area.0.max(MIN.0)), num("h", 600.0).clamp(MIN.1, area.1.max(MIN.1))), mode, by, down: v["down"].as_bool() == Some(true), hidden: v["hidden"].as_bool() == Some(true),
            pathbar: v["path"].as_bool() == Some(true), statusbar: v["status"].as_bool() == Some(true), icon: num("icon", 64.0).clamp(32.0, 128.0),
            tabs: vec![Tab::new(place)], cur: 0, lists: Lists::start(), art: Default::default(), rows: Default::default(), rows_key: String::new(),
            query: ui::TextBox::new(false), searching: false, found: Default::default(), renaming: None, rename_at: None, typed: (String::new(), None), undo: vec![], alert: None, focus: true, press: None,
            spots: vec![], cells: vec![], content: R::default(), content_h: 0.0, follow: false, sides: vec![], targets: vec![], side_scroll: Default::default(), select_next: select, rev: Cell::new(0), title: RefCell::new(String::new()),
        }
    }

    fn save(&self) {
        let v = serde_json::json!({ "w": self.size.0, "h": self.size.1, "mode": format!("{:?}", self.mode), "by": format!("{:?}", self.by), "down": self.down, "hidden": self.hidden, "path": self.pathbar, "status": self.statusbar, "icon": self.icon });
        hub::set(SAVED, Some(v.to_string()));
    }

    fn tab(&self) -> &Tab { &self.tabs[self.cur] }
    fn tab_mut(&mut self) -> &mut Tab { &mut self.tabs[self.cur] }
    /// The folder that new files and pastes go to.
    fn dir(&self) -> PathBuf { let t = self.tab(); if self.mode == Mode::Columns { t.cols.last().cloned().unwrap_or_else(|| t.place.clone()) } else { t.place.clone() } }
    fn hwnd(&self) -> isize { OPEN.with_borrow(|o| o.iter().find(|w| w.0 == self.name).map_or(0, |w| w.1)) }
    fn q(&self) -> String { self.query.text.trim().to_string() }

    // ---------------------------------------------------------------- what is listed

    fn shown(&self, l: &Listing) -> Vec<Item> {
        let mut v: Vec<Item> = l.items.iter().filter(|i| self.hidden || !i.hidden).cloned().collect();
        files::sort(&mut v, self.by, self.down);
        v
    }

    fn unfold(&self, dir: &Path, depth: usize, out: &mut Vec<Row>) {
        for item in self.shown(&self.lists.get(dir)) {
            let open = item.dir && self.tab().unfolded.contains(&item.path);
            let p = item.path.clone();
            out.push(Row { item, depth });
            if open && depth < 24 { self.unfold(&p, depth + 1, out); }
        }
    }

    /// Fills `rows` when the folder, its contents, the order or the search changed.
    fn relist(&mut self) -> Listing {
        let place = self.tab().place.clone();
        let q = self.q();
        let mut l = self.lists.get(&place);
        let deep = !q.is_empty() && !files::special(&place);
        let mut unfolded: Vec<&PathBuf> = if self.mode == Mode::List { self.tab().unfolded.iter().collect() } else { vec![] };
        unfolded.sort();
        let inner: Vec<u64> = unfolded.iter().map(|p| self.lists.get(p).version).collect();
        let found = if deep { self.found.items.lock().map(|f| (f.0, f.1.len(), f.2)).unwrap_or_default() } else { (0, 0, false) };
        // in the order the user picked, places keep their own order
        let own = files::is(&place, files::RECENTS) && self.by == By::Name;
        let key = format!("{}|{}|{:?}|{}|{}|{q}|{found:?}|{unfolded:?}|{inner:?}", place.display(), l.version, self.by, self.down, self.hidden);
        if key != self.rows_key {
            let mut rows = vec![];
            if deep {
                let mut v = self.found.items.lock().map(|f| f.1.clone()).unwrap_or_default();
                files::sort(&mut v, self.by, self.down);
                rows.extend(v.into_iter().map(|item| Row { item, depth: 0 }));
            } else if own {
                rows.extend(l.items.iter().map(|i| Row { item: i.clone(), depth: 0 }));
            } else if self.mode == Mode::List {
                self.unfold(&place, 0, &mut rows);
            } else {
                rows.extend(self.shown(&l).into_iter().map(|item| Row { item, depth: 0 }));
            }
            if !deep && !q.is_empty() { let q = q.to_lowercase(); rows.retain(|r| r.item.name.to_lowercase().contains(&q)); }
            self.rows = Rc::new(rows);
            self.rows_key = key;
        }
        if deep { l.ready = found.2 || found.1 > 0; l.error = None; }
        l
    }

    /// The items the arrow keys and Select All run over: the rows, or the deepest column.
    fn paths(&self) -> Vec<PathBuf> {
        if self.mode == Mode::Columns && self.q().is_empty() { return self.column_of_sel().1; }
        self.rows.iter().map(|r| r.item.path.clone()).collect()
    }

    /// The column that holds the selection, and what it lists.
    fn column_of_sel(&self) -> (usize, Vec<PathBuf>) {
        let t = self.tab();
        let last = t.sel.last();
        let list = |i: usize| self.shown(&self.lists.get(&t.cols[i])).into_iter().map(|i| i.path).collect::<Vec<_>>();
        for i in (0..t.cols.len()).rev() { let v = list(i); if last.is_none_or(|l| v.contains(l)) { return (i, v); } }
        (0, list(0))
    }

    fn picked(&self) -> Vec<Item> {
        let t = self.tab();
        let known = |p: &PathBuf| self.rows.iter().map(|r| &r.item).find(|i| &i.path == p).cloned().or_else(|| self.spots.iter().map(|s| &s.item).find(|i| &i.path == p).cloned()).or_else(|| Item::read(p));
        t.sel.iter().filter_map(known).collect()
    }

    // ---------------------------------------------------------------- moving around

    fn go(&mut self, place: PathBuf, select: Option<PathBuf>) {
        self.finish_rename(false);
        self.stop_search();
        let t = self.tab_mut();
        if t.place != place {
            log::line(&format!("finder: showing {}", if files::special(&place) { place_name(&place) } else { "a folder".into() }));
            t.back.push(std::mem::replace(&mut t.place, place));
            t.fwd.clear();
        }
        self.arrived(select);
    }

    fn arrived(&mut self, select: Option<PathBuf>) {
        let t = self.tab_mut();
        (t.sel, t.anchor, t.scroll, t.col_scroll) = (vec![], None, Default::default(), vec![]);
        t.cols = vec![t.place.clone()];
        self.select_next = select;
        let p = self.tab().place.clone();
        self.lists.load(&p); // what is kept may be old
    }

    fn turn(&mut self, back: bool) {
        self.finish_rename(false);
        self.stop_search();
        let t = self.tab_mut();
        let Some(p) = (if back { t.back.pop() } else { t.fwd.pop() }) else { return };
        let was = std::mem::replace(&mut t.place, p);
        if back { t.fwd.push(was.clone()) } else { t.back.push(was.clone()) }
        self.arrived(Some(was)); // coming back up, the folder just left is picked
    }

    fn up(&mut self) {
        let here = self.dir();
        let to = if files::special(&here) { None } else { here.parent().map(Path::to_path_buf).or_else(|| Some(files::COMPUTER.into())) };
        if let Some(to) = to { self.go(to, Some(here)); }
    }

    fn open_items(&mut self, items: Vec<Item>, new_tab: bool, cx: &mut Ctx) {
        if self.tab().place.as_os_str() == files::TRASH && !items.is_empty() {
            return self.alert = Some(format!("\u{201c}{}\u{201d} can\u{2019}t be opened because it\u{2019}s in the Trash. To use this item, first put it back.", items[0].name));
        }
        for i in items {
            let link = (files::ext(&i.path) == "lnk").then(|| files::target(&i.path)).flatten().filter(|t| t.is_dir());
            let folder = if i.dir { Some(i.path.clone()) } else { link };
            if let Some(d) = folder {
                if new_tab { self.add_tab(d) } else { return self.go(d, None); }
            } else if i.app() {
                let id = i.path.to_string_lossy()[files::APP_PREFIX.len()..].to_string();
                super::apps::launch(cx, &i.name, &id, false);
            } else if files::ext(&i.path) == "zip" {
                let p = i.path.clone();
                self.op("expand an archive", move || files::extract(&p).map(|to| Cmd::Done(Some(Undo::Made(vec![to.clone()])), vec![to], false)));
            } else {
                log::line(&format!("finder: opening a {}", i.kind()));
                super::menus::start(i.path.to_string_lossy().into_owned());
            }
        }
    }

    fn add_tab(&mut self, place: PathBuf) {
        self.finish_rename(false);
        self.stop_search();
        if self.tabs.len() >= 20 { return log::line("finder: no new tab, 20 are open"); }
        self.tabs.insert(self.cur + 1, Tab::new(place));
        self.cur += 1;
    }

    fn close_tab(&mut self, i: usize, cx: &mut Ctx) {
        if self.tabs.len() == 1 { return cx.actions.push(Action::Close(self.name.clone())); }
        self.stop_search();
        self.renaming = None;
        self.tabs.remove(i);
        if self.cur > i || self.cur == self.tabs.len() { self.cur -= 1; }
    }

    // ---------------------------------------------------------------- search

    fn search(&mut self) {
        let n = self.found.n.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut f) = self.found.items.lock() { *f = (n, vec![], false); }
        let (q, dir, hidden, found) = (self.q(), self.tab().place.clone(), self.hidden, self.found.clone());
        let t = self.tab_mut();
        (t.sel, t.scroll) = (vec![], Default::default());
        if q.is_empty() || files::special(&dir) { return; }
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(180)); // the next letter usually follows
            let old = || found.n.load(Ordering::SeqCst) != n;
            let mut told = Instant::now();
            files::search(&dir, &q, hidden, &old, &mut |i| {
                if let Ok(mut f) = found.items.lock() { if f.0 == n { f.1.push(i); } }
                if told.elapsed() > Duration::from_millis(200) { told = Instant::now(); pics::changed(); }
            });
            if old() { return; }
            let count = found.items.lock().map(|mut f| { f.2 = true; f.1.len() }).unwrap_or(0);
            log::line(&format!("finder: a search found {count} item(s)"));
            pics::changed();
        });
    }

    fn stop_search(&mut self) {
        self.found.n.fetch_add(1, Ordering::SeqCst);
        self.query.set("");
        self.searching = false;
    }

    // ---------------------------------------------------------------- changing files

    /// Runs a file operation off the UI thread; its result comes back as a command.
    fn op(&self, what: &'static str, f: impl FnOnce() -> Result<Cmd, String> + Send + 'static) {
        let name = self.name.clone();
        std::thread::spawn(move || {
            crate::shellapp::com();
            let r = f();
            log::line(&format!("finder: {what}: {}", match &r { Ok(_) => "done".to_string(), Err(e) => format!("failed: {e}") }));
            let cmd = r.unwrap_or_else(Cmd::Alert);
            app::post(Box::new(move |cx| { tell(&name, cmd); cx.actions.push(Action::Poke(name)); }));
        });
    }

    fn start_rename(&mut self) {
        self.rename_at = None;
        let Some(i) = self.picked().pop().filter(|i| self.tab().sel.len() == 1 && !i.drive() && !i.app() && i.from.is_none()) else { return };
        let mut text = ui::TextBox::new(false);
        text.set(&i.name);
        // the name without its extension is selected, as macOS does
        let stem = if i.dir || matches!(files::ext(&i.path).as_str(), "" | "lnk" | "url") { i.name.len() } else { i.name.rfind('.').filter(|n| *n > 0).unwrap_or(i.name.len()) };
        (text.anchor, text.caret) = (Some(0), stem);
        self.renaming = Some(Rename { path: i.path, text });
    }

    fn finish_rename(&mut self, keep: bool) {
        let Some(r) = self.renaming.take() else { return };
        if !keep { return; }
        match files::rename(&r.path, &r.text.text) {
            Ok(to) if to == r.path => {}
            Ok(to) => {
                log::line("finder: renamed an item");
                self.undo.push(Undo::Move(vec![(r.path.clone(), to.clone())]));
                self.settle(vec![to]);
            }
            Err(e) => { log::line(&format!("finder: rename refused: {e}")); self.alert = Some(e); }
        }
    }

    /// After a change on disk: read again, forget old previews, pick the result.
    fn settle(&mut self, select: Vec<PathBuf>) {
        self.lists.refresh(true);
        self.art.pics.forget();
        if !select.is_empty() { self.tab_mut().sel = select; self.follow = true; }
    }

    fn bring(&mut self, paths: Vec<PathBuf>, dir: PathBuf, moving: bool) {
        if files::is(&dir, files::TRASH) { return self.op("move to the Trash", move || files::throw_away(&paths).map(|u| Cmd::Done(u, vec![], false))); }
        if files::special(&dir) { return self.alert = Some(format!("Items can\u{2019}t be put in {}.", place_name(&dir))); }
        log::line(&format!("finder: {} {} item(s)", if moving { "moving" } else { "copying" }, paths.len()));
        self.op(if moving { "move" } else { "copy" }, move || files::transfer(&paths, &dir, moving).map(|u| {
            let new = match &u { Some(Undo::Move(v)) => v.iter().map(|p| p.1.clone()).collect(), Some(Undo::Made(v)) => v.clone(), _ => vec![] };
            Cmd::Done(u, new, false)
        }));
    }

    fn zoom_to(&mut self, m: Mode) {
        if self.mode == m { return; }
        self.mode = m;
        let t = self.tab_mut();
        t.cols = vec![t.place.clone()];
        (t.col_scroll, t.scroll) = (vec![], Default::default());
        self.follow = true;
        self.save();
        log::line(&format!("finder: {m:?} view"));
    }

    fn run(&mut self, cmd: Cmd, cx: &mut Ctx) {
        let items = self.picked();
        let paths: Vec<PathBuf> = items.iter().map(|i| i.path.clone()).collect();
        let real = !items.is_empty() && items.iter().all(|i| !i.app() && !i.drive());
        let in_trash = files::is(&self.tab().place, files::TRASH);
        match cmd {
            Cmd::Go(p, s) => self.go(p, s),
            Cmd::Open => self.open_items(items, false, cx),
            Cmd::OpenTab => self.open_items(items, true, cx),
            Cmd::OpenWindow => { let p = items.first().filter(|i| i.dir).map(|i| i.path.clone()).unwrap_or_else(|| self.dir()); open(cx, Some(p), None, true); }
            Cmd::OpenWith => if let Some(i) = items.first() { panels::verb(&i.path, "openas"); },
            Cmd::Explorer => takeover::explorer(items.first().map(|i| i.path.clone()), self.dir()),
            Cmd::Quick => if let Some(i) = items.first() { panels::quick(cx, i.clone(), panels::From::Finder(self.name.clone()), None); },
            // an arrow key in Quick Look
            Cmd::Look(vk) => { self.arrow(vk, false); if let Some(i) = self.picked().pop() { panels::show(cx, i); } }
            Cmd::Info => { let i = items.first().cloned().or_else(|| Item::read(&self.dir())); if let Some(i) = i { panels::info(cx, i); } }
            Cmd::Rename => self.start_rename(),
            Cmd::Trash if real && !in_trash => {
                log::line(&format!("finder: moving {} item(s) to the Trash", paths.len()));
                self.op("move to the Trash", move || files::throw_away(&paths).map(|u| Cmd::Done(u, vec![], false)));
            }
            Cmd::PutBack if in_trash => self.op("put back", move || files::put_back(&items).map(|_| Cmd::Done(None, vec![], false))),
            Cmd::EmptyTrash => { let n = self.name.clone(); std::thread::spawn(move || { super::menus::empty_trash(); app::post(Box::new(move |cx| { tell(&n, Cmd::Refresh); cx.actions.push(Action::Poke(n)); })); }); } // Windows asks first
            Cmd::Duplicate if real && !in_trash => { let d = paths[0].parent().map(Path::to_path_buf).unwrap_or_default(); self.bring(paths, d, false); }
            Cmd::Compress if real && !in_trash => self.op("compress", move || files::compress(&paths).map(|z| Cmd::Done(Some(Undo::Made(vec![z.clone()])), vec![z], false))),
            Cmd::Alias if real && !in_trash => self.op("make an alias", move || files::alias(&paths).map(|v| Cmd::Done(Some(Undo::Made(v.clone())), v, false))),
            Cmd::Copy | Cmd::Cut if real && !in_trash => { let ok = files::copy(&paths, cmd == Cmd::Cut); log::line(&format!("finder: {} item(s) {}", paths.len(), if ok { "on the clipboard" } else { "not copied, the clipboard is busy" })); }
            Cmd::Paste(moving) => match files::pasted() {
                Some((p, cut)) => { let d = self.dir(); self.bring(p, d, moving || cut); if cut { crate::util::clipboard_set(""); } }
                None => log::line("finder: nothing to paste, the clipboard holds no files"),
            },
            Cmd::CopyPath => { let t = if paths.is_empty() { vec![self.dir()] } else { paths }; crate::util::clipboard_set(&t.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n")); }
            Cmd::NewFolder => {
                let d = self.dir();
                if files::special(&d) { return self.alert = Some(format!("A folder can\u{2019}t be made in {}.", place_name(&d))); }
                self.op("new folder", move || files::new_folder(&d).map(|p| Cmd::Done(Some(Undo::Made(vec![p.clone()])), vec![p], true)));
            }
            Cmd::SelectAll => { let v = self.paths(); self.tab_mut().sel = v; }
            Cmd::Undo => match self.undo.pop() {
                Some(u) => self.op("undo", move || files::undo(&u).map(|()| Cmd::Done(None, vec![], false))),
                None => log::line("finder: nothing to undo"),
            },
            Cmd::View(m) => self.zoom_to(m),
            Cmd::Sort(by) => { self.down = if self.by == by { !self.down } else { matches!(by, By::Modified | By::Size) }; self.by = by; self.save(); }
            Cmd::Icons(px) => { self.icon = px.clamp(32.0, 128.0); self.follow = true; self.save(); }
            Cmd::Hidden => { self.hidden = !self.hidden; self.save(); }
            Cmd::PathBar => { self.pathbar = !self.pathbar; self.save(); }
            Cmd::StatusBar => { self.statusbar = !self.statusbar; self.save(); }
            Cmd::NewTab => self.add_tab(files::home()),
            Cmd::CloseTab => self.close_tab(self.cur, cx),
            Cmd::Refresh => self.settle(vec![]),
            Cmd::Drop(p, x, y, ctrl, shift) => {
                let to = self.targets.iter().rev().find(|t| t.0.contains(x, y)).map(|t| t.1.clone()).unwrap_or_else(|| self.dir());
                if p.contains(&to) { return; } // let go on itself
                let mv = moves(&p, &to, ctrl, shift);
                self.bring(p, to, mv);
            }
            Cmd::Done(u, select, name) => {
                if let Some(u) = u { self.undo.push(u); if self.undo.len() > 50 { self.undo.remove(0); } }
                self.settle(select);
                if name { self.start_rename(); }
            }
            Cmd::Alert(t) => self.alert = Some(t),
            Cmd::Trash | Cmd::PutBack | Cmd::Duplicate | Cmd::Compress | Cmd::Alias | Cmd::Copy | Cmd::Cut => log::line("finder: that does nothing to what is selected"),
        }
    }

    // ---------------------------------------------------------------- pointer and keys

    fn select(&mut self, v: Vec<PathBuf>, col: usize, item: &Item) {
        let columns = self.mode == Mode::Columns;
        let t = self.tab_mut();
        t.sel = v;
        if columns {
            t.cols.truncate(col + 1);
            t.col_scroll.truncate(col + 1);
            if item.dir && t.sel.len() == 1 && t.sel[0] == item.path { t.cols.push(item.path.clone()); }
        }
    }

    fn press(&mut self, id: u32, x: f32, y: f32) {
        self.finish_rename(true);
        self.searching = self.searching && !self.query.text.is_empty();
        self.rename_at = None;
        let (toggle, range) = (held(VK_CONTROL), held(VK_SHIFT));
        let spot = id.checked_sub(SPOT).and_then(|i| self.spots.get(i as usize)).cloned();
        let kept = if toggle || range { self.tab().sel.clone() } else { vec![] };
        let Some(s) = spot else {
            if !toggle && !range { self.tab_mut().sel.clear(); }
            self.press = Some(Press { at: (x, y), now: (x, y), item: None, was_only: false, kept, moved: false });
            return;
        };
        if s.twist { return; }
        let sel = &self.tab().sel;
        let was = sel.contains(&s.item.path);
        let was_only = was && sel.len() == 1;
        // a press on one of several picked items may start dragging them all: the click decides
        if !was || toggle || range {
            let list = if self.mode == Mode::Columns && self.q().is_empty() { self.shown(&self.lists.get(&self.tab().cols[s.col.min(self.tab().cols.len() - 1)])).into_iter().map(|i| i.path).collect() } else { self.paths() };
            let v = pick(sel, self.tab().anchor.as_ref(), &list, &s.item.path, toggle, range);
            if !range { self.tab_mut().anchor = Some(s.item.path.clone()); }
            self.select(v, s.col, &s.item);
        }
        self.press = Some(Press { at: (x, y), now: (x, y), item: Some(s.item), was_only, kept, moved: false });
    }

    fn drag(&mut self, x: f32, y: f32) {
        let Some(p) = &mut self.press else { return };
        p.now = (x, y);
        if !p.moved && (x - p.at.0).hypot(y - p.at.1) < 5.0 { return; }
        let first = !std::mem::replace(&mut p.moved, true);
        if p.item.is_some() {
            // a thing in the Trash is not a file to hand out
            if first && self.tab().place.as_os_str() != files::TRASH { let (h, v) = (self.hwnd(), self.tab().sel.clone()); CARRY.set(Some((h, v))); }
            return;
        }
        // rubber band: the items it touches, on top of what was picked before
        let band = R::new(p.at.0.min(x), p.at.1.min(y), (x - p.at.0).abs(), (y - p.at.1).abs());
        let mut v = p.kept.clone();
        for s in self.spots.iter().filter(|s| !s.twist && s.r.x < band.x + band.w && s.r.x + s.r.w > band.x && s.r.y < band.y + band.h && s.r.y + s.r.h > band.y) {
            if !v.contains(&s.item.path) { v.push(s.item.path.clone()); }
        }
        self.tab_mut().sel = v;
    }

    fn click(&mut self, id: u32, btn: Btn, cx: &mut Ctx) {
        let press = self.press.take();
        if let Some(s) = id.checked_sub(SPOT).and_then(|i| self.spots.get(i as usize)).cloned() {
            match btn {
                Btn::Left if s.twist => {
                    let t = self.tab_mut();
                    if !t.unfolded.remove(&s.item.path) { t.unfolded.insert(s.item.path.clone()); }
                }
                Btn::Left if press.as_ref().is_some_and(|p| !p.moved) && !held(VK_CONTROL) && !held(VK_SHIFT) => {
                    if self.tab().sel.len() > 1 { self.select(vec![s.item.path.clone()], s.col, &s.item); }
                    else if press.is_some_and(|p| p.was_only) && self.focus { self.rename_at = Some((Instant::now() + Duration::from_millis(700), s.item.path)); }
                }
                Btn::Double => { self.rename_at = None; let new_tab = held(VK_CONTROL); let v = self.picked(); self.open_items(if v.is_empty() { vec![s.item] } else { v }, new_tab, cx); }
                Btn::Middle if s.item.dir => self.add_tab(s.item.path),
                _ => {}
            }
            return;
        }
        if btn == Btn::Double && id != MINI { return if id == 0 || id == EMPTY { } else { self.click(id, Btn::Left, cx) }; }
        if btn != Btn::Left { return; }
        match id {
            CLOSE => cx.actions.push(Action::Close(self.name.clone())),
            MINI => cx.actions.push(Action::Minimize(self.name.clone())),
            ZOOM => cx.actions.push(Action::Fill(self.name.clone(), [0.0, 0.0, 1.0, 1.0])),
            GO_BACK => self.turn(true),
            GO_FWD => self.turn(false),
            MODE_MENU => { let v = self.view_menu(); cx.actions.push(Action::Menu(v, cursor())); }
            SORT => cx.actions.push(Action::Menu(self.sort_menu(), cursor())),
            MORE => { let v = self.menu(); cx.actions.push(Action::Menu(v, cursor())); }
            SEARCH | QUERY => self.searching = true,
            CLEAR => self.stop_search(),
            NEW_TAB => self.add_tab(files::home()),
            OK | SHADE => self.alert = None,
            _ if (MODE..MODE + 4).contains(&id) => self.zoom_to(MODES[(id - MODE) as usize].0),
            _ if (HEAD..HEAD + 4).contains(&id) => self.run(Cmd::Sort([By::Name, By::Modified, By::Size, By::Kind][(id - HEAD) as usize]), cx),
            _ if (SIDE..TAB).contains(&id) => if let Some(s) = self.sides.get((id - SIDE) as usize).cloned() { if held(VK_CONTROL) { self.add_tab(s.2) } else { self.go(s.2, None) } },
            _ if (TAB_X..CRUMB).contains(&id) => self.close_tab((id - TAB_X) as usize, cx),
            _ if (TAB..TAB_X).contains(&id) => { self.finish_rename(true); self.stop_search(); self.cur = ((id - TAB) as usize).min(self.tabs.len() - 1); }
            _ if (CRUMB..SPOT).contains(&id) => if let Some(p) = trail(&self.dir()).get((id - CRUMB) as usize).cloned() { self.go(p, None); },
            _ => {}
        }
    }

    fn arrow(&mut self, vk: u32, shift: bool) {
        let columns = self.mode == Mode::Columns && self.q().is_empty();
        let (col, list) = if columns { self.column_of_sel() } else { (0, self.paths()) };
        if list.is_empty() { return; }
        let at = self.tab().sel.last().and_then(|p| list.iter().position(|x| x == p));
        if columns && matches!(vk, 0x25 | 0x27) {
            let to = if vk == 0x25 { if col == 0 { return; } let up = self.tab().cols[col].clone(); (col - 1, up) } else {
                if self.tab().cols.len() <= col + 1 { return; }
                let Some(first) = self.shown(&self.lists.get(&self.tab().cols[col + 1])).into_iter().next() else { return };
                (col + 1, first.path)
            };
            let Some(item) = Item::read(&to.1) else { return };
            self.follow = true;
            return self.select(vec![to.1], to.0, &item);
        }
        if self.mode == Mode::List && matches!(vk, 0x25 | 0x27) {
            let Some(p) = self.tab().sel.last().cloned() else { return };
            let t = self.tab_mut();
            if vk == 0x27 { t.unfolded.insert(p); } else if !t.unfolded.remove(&p) { if let Some(up) = p.parent().map(Path::to_path_buf).filter(|u| list.contains(u)) { t.sel = vec![up]; } }
            return;
        }
        let to = match (at, self.mode) {
            (None, _) => 0,
            (Some(i), Mode::Icons) if self.cells.len() == list.len() => super::apps::step(&self.cells, i, vk),
            (Some(i), _) => if matches!(vk, 0x25 | 0x26) { i.saturating_sub(1) } else { (i + 1).min(list.len() - 1) },
        };
        let p = list[to].clone();
        let v = pick(&self.tab().sel, self.tab().anchor.as_ref(), &list, &p, false, shift);
        if !shift { self.tab_mut().anchor = Some(p.clone()); }
        self.follow = true;
        let item = if columns { Item::read(&p).unwrap_or_default() } else { Item::default() };
        self.select(v, col, &item);
    }

    /// Letters typed one after the other pick the first name that starts with them.
    fn type_ahead(&mut self, ch: char) {
        if self.typed.1.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) { self.typed.0.clear(); }
        self.typed.0.extend(ch.to_lowercase());
        self.typed.1 = Some(Instant::now());
        let q = self.typed.0.clone();
        let hit = self.paths().into_iter().find(|p| self.rows.iter().find(|r| r.item.path == *p).map(|r| r.item.name.to_lowercase()).unwrap_or_else(|| place_name(p).to_lowercase()).starts_with(&q));
        let Some(p) = hit else { return };
        let (col, item) = (self.column_col(), Item::read(&p).unwrap_or_default());
        self.follow = true;
        self.tab_mut().anchor = Some(p.clone());
        self.select(vec![p], col, &item);
    }
    fn column_col(&self) -> usize { if self.mode == Mode::Columns { self.column_of_sel().0 } else { 0 } }

    fn on_key(&mut self, vk: u32, ctrl: bool, shift: bool, alt: bool, cx: &mut Ctx) {
        if self.alert.is_some() { if matches!(vk, 0x0D | 0x1B) { self.alert = None; } return; }
        if let Some(r) = &mut self.renaming {
            match vk { 0x1B => self.renaming = None, 0x0D => self.finish_rename(true), _ => { r.text.key(vk, ctrl, shift, alt); } }
            return;
        }
        if self.searching && !(ctrl && matches!(vk, 0x46 | 0x57)) {
            match vk {
                0x1B => return self.stop_search(),
                0x0D | 0x28 => { self.searching = false; if self.tab().sel.is_empty() { self.arrow(0x28, false); } return; }
                _ => { if self.query.key(vk, ctrl, shift, alt) == ui::Edit::Changed { self.search(); } return; }
            }
        }
        if let Some(cmd) = shortcut(vk, ctrl, shift, alt, self.icon) { return self.run(cmd, cx); }
        match (vk, ctrl, alt) {
            (0x1B, ..) => if self.query.text.is_empty() { self.tab_mut().sel.clear() } else { self.stop_search() },
            (0x46, true, _) => self.searching = true,
            (0x4E, true, _) if !shift => open(cx, Some(files::home()), None, true),
            (0xDB, true, _) | (0x25, _, true) | (0x08, false, _) => self.turn(true),
            (0xDD, true, _) | (0x27, _, true) => self.turn(false),
            (0x26, true, _) | (0x26, _, true) => self.up(),
            (0x09, true, _) => { let n = self.tabs.len(); self.finish_rename(true); self.stop_search(); self.cur = (self.cur + if shift { n - 1 } else { 1 }) % n; }
            (0x25..=0x28, false, false) => self.arrow(vk, shift),
            (0x24 | 0x23, ..) => { let v = self.paths(); if let Some(p) = if vk == 0x24 { v.first() } else { v.last() } { self.tab_mut().sel = vec![p.clone()]; self.follow = true; } }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- menus

    fn item(&self, icon: &'static str, label: &str, cmd: Cmd) -> MenuItem {
        let name = self.name.clone();
        MenuItem::new(icon, label, move |cx| { tell(&name, cmd); cx.actions.push(Action::Poke(name)); })
    }

    fn view_menu(&self) -> Vec<MenuItem> { MODES.iter().map(|(m, icon, label)| self.item(if *m == self.mode { "check" } else { icon }, &format!("as {label}"), Cmd::View(*m))).collect() }

    fn sort_menu(&self) -> Vec<MenuItem> {
        [(By::Name, "Name"), (By::Kind, "Kind"), (By::Modified, "Date Modified"), (By::Size, "Size")].iter().map(|(b, l)| self.item(if *b == self.by { "check" } else { "" }, l, Cmd::Sort(*b))).collect()
    }

    /// The right-click menu of what is selected, or of the folder when nothing is.
    fn menu(&self) -> Vec<MenuItem> {
        let line = MenuItem::line;
        let i = |icon, label: &str, cmd| self.item(icon, label, cmd);
        let sel = self.picked();
        if files::is(&self.tab().place, files::TRASH) {
            let mut v = if sel.is_empty() { vec![] } else { vec![i("undo", "Put Back", Cmd::PutBack), line()] };
            v.push(i("delete", "Empty Trash\u{2026}", Cmd::EmptyTrash));
            return v;
        }
        let Some(first) = sel.first() else {
            let mut v = vec![i("create_new_folder", "New Folder", Cmd::NewFolder), line(), i("info", "Get Info", Cmd::Info), line()];
            if files::can_paste() { v.extend([i("content_paste", "Paste Item", Cmd::Paste(false)), line()]); }
            v.extend([{
                let tick = |on| if on { "check" } else { "" };
                let mut view = self.view_menu();
                view.extend([line(), i(tick(self.hidden), "Show Hidden Files", Cmd::Hidden), i(tick(self.pathbar), "Show Path Bar", Cmd::PathBar), i(tick(self.statusbar), "Show Status Bar", Cmd::StatusBar)]);
                MenuItem::sub("visibility", "View", view)
            }, MenuItem::sub("sort", "Sort By", self.sort_menu()), line(), i("", "Copy as Pathname", Cmd::CopyPath), i("folder", "Show in File Explorer", Cmd::Explorer)]);
            return v;
        };
        let mut v = vec![i("open_in_new", "Open", Cmd::Open)];
        if first.app() { return v; }
        if first.dir { v.extend([i("", "Open in New Tab", Cmd::OpenTab), i("", "Open in New Window", Cmd::OpenWindow)]); } else { v.push(i("", "Open With\u{2026}", Cmd::OpenWith)); }
        if first.drive() { v.extend([line(), i("info", "Get Info", Cmd::Info)]); return v; }
        let what = if sel.len() == 1 { format!("\u{201c}{}\u{201d}", first.name) } else { format!("{} Items", sel.len()) };
        v.extend([line(), i("delete", "Move to Trash", Cmd::Trash), line(), i("info", "Get Info", Cmd::Info)]);
        if sel.len() == 1 { v.push(i("edit", "Rename", Cmd::Rename)); }
        v.extend([i("folder_zip", &format!("Compress {what}"), Cmd::Compress), i("content_copy", "Duplicate", Cmd::Duplicate), i("shortcut", "Make Alias", Cmd::Alias), i("visibility", "Quick Look", Cmd::Quick),
            line(), i("content_cut", "Cut", Cmd::Cut), i("content_copy", "Copy", Cmd::Copy)]);
        if files::can_paste() { v.push(i("content_paste", "Paste Item", Cmd::Paste(false))); }
        v.extend([line(), i("", "Copy as Pathname", Cmd::CopyPath), i("folder", "Show in File Explorer", Cmd::Explorer)]);
        v
    }

    /// The right-click menu with everything Windows and other programs offer for these files behind "Windows Options".
    fn full_menu(&self) -> Vec<MenuItem> {
        let (rows, sel, dir) = (self.menu(), self.picked(), self.dir());
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let args = if sel.is_empty() && !files::special(&dir) { vec!["folder".to_string(), text(&dir)] }
            else if !sel.is_empty() && sel.iter().all(|i| !i.app() && i.from.is_none()) { std::iter::once("items".to_string()).chain(sel.iter().map(|i| text(&i.path))).collect() }
            else { return rows };
        // shortcut: the paths go on a command line, which holds 32,767 characters. Send them on stdin if someone picks more.
        if args.iter().map(|a| a.len() + 3).sum::<usize>() > 30_000 { log::line("finder: too many files picked for Windows' own rows"); return rows; }
        super::shellmenu::open_soon(rows.into_iter().map(Into::into).collect(), args, cursor(), super::shellmenu::behind_one);
        vec![]
    }
}

/// What a shortcut does. Ctrl plays the part of Command.
pub(super) fn shortcut(vk: u32, ctrl: bool, shift: bool, alt: bool, icon: f32) -> Option<Cmd> {
    let folder = |id| files::known(id).map(|p| Cmd::Go(p, None));
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads};
    Some(match (vk, ctrl, shift, alt) {
        (0x0D | 0x71, false, false, false) => Cmd::Rename,
        (0x4F | 0x28, true, false, false) => Cmd::Open,
        (0x20, false, ..) | (0x59, true, false, false) => Cmd::Quick,
        (0x2E, false, false, false) | (0x08, true, false, false) => Cmd::Trash,
        (0x08, true, true, _) => Cmd::EmptyTrash,
        (0x49, true, false, _) | (0x0D, _, false, true) => Cmd::Info,
        (0x44, true, false, false) => Cmd::Duplicate,
        (0x43, true, false, true) => Cmd::CopyPath,
        (0x43, true, false, false) => Cmd::Copy, (0x58, true, false, false) => Cmd::Cut, (0x56, true, false, _) => Cmd::Paste(alt),
        (0x41, true, false, false) => Cmd::SelectAll, (0x5A, true, false, false) => Cmd::Undo,
        (0x4E, true, true, _) => Cmd::NewFolder,
        (0x54, true, false, _) => Cmd::NewTab, (0x57, true, false, _) => Cmd::CloseTab,
        (0x31..=0x34, true, false, _) => Cmd::View(MODES[(vk - 0x31) as usize].0),
        (0xBB, true, ..) => Cmd::Icons(icon + 16.0), (0xBD, true, ..) => Cmd::Icons(icon - 16.0),
        (0xBE, true, true, _) => Cmd::Hidden, (0xBF, true, false, _) => Cmd::StatusBar, (0x50, true, false, true) => Cmd::PathBar,
        (0x74, false, ..) => Cmd::Refresh,
        (0x48, true, true, _) => Cmd::Go(files::home(), None), (0x44, true, true, _) => folder(&FOLDERID_Desktop)?, (0x4F, true, true, _) => folder(&FOLDERID_Documents)?, (0x4C, true, _, true) => folder(&FOLDERID_Downloads)?,
        (0x46, true, true, _) => Cmd::Go(files::RECENTS.into(), None), (0x41, true, true, _) => Cmd::Go(files::APPS.into(), None), (0x43, true, true, _) => Cmd::Go(files::COMPUTER.into(), None),
        _ => return None,
    })
}

impl View for Finder {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { (self.size.0 + 2.0 * super::SHADOW, self.size.1 + 2.0 * super::SHADOW) }
    fn limits(&self) -> Option<((f32, f32), (f32, f32))> { let s = 2.0 * super::SHADOW; Some(((MIN.0 + s, MIN.1 + s), (4000.0, 3000.0))) }
    fn inset(&self) -> f32 { super::SHADOW }
    fn resize(&mut self, w: f32, h: f32) { self.size = (w - 2.0 * super::SHADOW, h - 2.0 * super::SHADOW); self.rev.set(self.rev.get() + 1); }
    fn resize_end(&mut self) { self.save(); }
    fn movable(&self) -> f32 { super::SHADOW + paint::BAR }
    fn captures_esc(&self) -> bool { true }
    fn accepts_files(&self) -> bool { true }
    fn file_receiver(&self) -> Option<crate::filedrop::Receiver> {
        let name = self.name.clone();
        Some(Box::new(move |paths| {
            let Some((_, x, y)) = crate::filedrop::over() else { return };
            let (name, ctrl, shift) = (name.clone(), held(VK_CONTROL), held(VK_SHIFT));
            app::post(Box::new(move |cx| { tell(&name, Cmd::Drop(paths, x, y, ctrl, shift)); cx.actions.push(Action::Poke(name)); }));
        }))
    }
    fn key_only(&self) -> bool { true }
    fn key(&self, cx: &Ctx) -> String {
        let over = crate::filedrop::over().filter(|o| o.0 == self.hwnd()).and_then(|(_, x, y)| self.targets.iter().rposition(|t| t.0.contains(x, y)));
        format!("{}|{}|{}|{over:?}|{}", self.rev.get(), pics::CHANGES.load(Ordering::Relaxed), super::look(cx).dark, self.lists.version())
    }
    fn frame_ms(&self) -> u32 {
        if self.tab().scroll.moving() || self.side_scroll.moving() || self.tab().col_scroll.iter().any(|s| s.moving()) { crate::win::SMOOTH }
        else if self.rename_at.is_some() { 100 } else if self.focus && (self.renaming.is_some() || self.searching) { 500 } else { 0 }
    }
    fn poll_ms(&self) -> u32 { 500 }
    fn hand(&self, _: u32) -> bool { false }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        if self.rename_at.as_ref().is_some_and(|r| r.0 <= Instant::now()) {
            let (_, p) = self.rename_at.take().expect("just seen");
            if self.tab().sel == [p] { self.start_rename(); }
        }
        self.draw(c, cx);
        // Alt+Tab and the Dock show the folder's name
        let t = place_name(&self.dir());
        let h = self.hwnd();
        if h != 0 && *self.title.borrow() != t { unsafe { let _ = SetWindowTextW(HWND(h as _), &windows::core::HSTRING::from(t.as_str())); } *self.title.borrow_mut() = t; }
    }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        for cmd in TOLD.with_borrow_mut(|t| { let mut mine = vec![]; t.retain(|(n, c)| if *n == self.name { mine.push(c.clone()); false } else { true }); mine }) { self.run(cmd, cx); }
        match ev {
            Input::Focus(on) => {
                if on && !self.focus {
                    let name = self.name.clone();
                    OPEN.with_borrow_mut(|o| if let Some(i) = o.iter().position(|w| w.0 == name) { let w = o.remove(i); o.push(w); });
                    self.lists.refresh(false);
                }
                self.focus = on;
            }
            Input::Drag(QUERY, x, y, Phase::Start) => { self.searching = true; self.query.press(x, y); }
            Input::Drag(QUERY, x, y, Phase::Move) => self.query.drag(x, y),
            Input::Drag(RENAME, x, y, p) => if let Some(r) = &mut self.renaming { match p { Phase::Start => r.text.press(x, y), Phase::Move => r.text.drag(x, y), Phase::End => {} } },
            Input::Drag(id, x, y, Phase::Start) if id == EMPTY || id >= SPOT => self.press(id, x, y),
            Input::Drag(_, _, _, Phase::Start) => self.finish_rename(true),
            Input::Drag(id, x, y, Phase::Move) if id == EMPTY || id >= SPOT => self.drag(x, y),
            Input::Drag(_, _, _, Phase::End) => if self.press.as_ref().is_some_and(|p| p.moved) { self.press = None; },
            Input::Drag(..) => return,
            Input::Click(id, b) => self.click(id, b, cx),
            Input::Wheel(id, d) => self.wheel(id, d),
            Input::Char(ch) => {
                if self.alert.is_some() { return; }
                if let Some(r) = &mut self.renaming { r.text.ch(ch); }
                else if self.searching { if self.query.ch(ch) == ui::Edit::Changed { self.search(); } }
                else if ch != ' ' && !held(VK_CONTROL) { self.type_ahead(ch); }
            }
            Input::Key { vk, ctrl, shift, alt } => self.on_key(vk, ctrl, shift, alt, cx),
            Input::Hover(_) | Input::Files(..) => return,
        }
        self.rev.set(self.rev.get() + 1);
        cx.ver += 1;
    }

    fn context(&mut self, id: u32, _: &Ctx) -> Vec<MenuItem> {
        self.finish_rename(true);
        self.rev.set(self.rev.get() + 1);
        if let Some(s) = id.checked_sub(SPOT).and_then(|i| self.spots.get(i as usize)).cloned() {
            if !self.tab().sel.contains(&s.item.path) { self.select(vec![s.item.path.clone()], s.col, &s.item); }
            return self.full_menu();
        }
        if let Some((label, _, p)) = id.checked_sub(SIDE).filter(|i| *i < TAB - SIDE).and_then(|i| self.sides.get(i as usize)).cloned() {
            if files::is(&p, files::TRASH) { return vec![self.item("", "Open", Cmd::Go(p, None)), self.item("", "Empty Trash\u{2026}", Cmd::EmptyTrash)]; }
            let name = self.name.clone();
            let to = p.clone();
            return vec![self.item("", "Open", Cmd::Go(p, None)), MenuItem::new("", "Open in New Window", move |cx| open(cx, Some(to), None, true)), MenuItem::new("", &format!("Show {label} in a New Tab"), { let p = self.sides[(id - SIDE) as usize].2.clone(); move |cx| { tell(&name, Cmd::NewTab); tell(&name, Cmd::Go(p, None)); cx.actions.push(Action::Poke(name)); } })];
        }
        if id == EMPTY { self.tab_mut().sel.clear(); return self.full_menu(); }
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf { s.into() }

    #[test]
    fn clicks_toggle_extend_and_replace_the_selection() {
        let list: Vec<PathBuf> = ["a", "b", "c", "d"].map(p).to_vec();
        assert_eq!(pick(&[p("a")], None, &list, &p("c"), false, false), [p("c")]);
        assert_eq!(pick(&[p("a")], None, &list, &p("c"), true, false), [p("a"), p("c")]);
        assert_eq!(pick(&[p("a"), p("c")], None, &list, &p("a"), true, false), [p("c")]);
        assert_eq!(pick(&[p("b")], Some(&p("b")), &list, &p("d"), false, true), [p("b"), p("c"), p("d")]);
        assert_eq!(pick(&[p("c")], Some(&p("c")), &list, &p("a"), false, true), [p("c"), p("b"), p("a")], "the end that moves stays last");
        assert_eq!(pick(&[], Some(&p("gone")), &list, &p("b"), false, true), [p("b")]);
    }

    #[test]
    fn a_drop_moves_on_one_drive_and_copies_between_drives() {
        let f = [p(r"C:\a\x"), p(r"c:\b\y")];
        assert!(moves(&f, Path::new(r"C:\z"), false, false));
        assert!(!moves(&f, Path::new(r"D:\z"), false, false));
        assert!(!moves(&f, Path::new(r"C:\z"), true, false));
        assert!(moves(&f, Path::new(r"D:\z"), false, true));
    }

    #[test]
    fn window_names_and_place_names() {
        assert!(named("finder") && named("finder-12"));
        assert!(!named("finder-info") && !named("finders") && !named("finder-"));
        assert_eq!([place_name(Path::new(files::TRASH)), place_name(Path::new(r"C:\")), place_name(Path::new(r"C:\a\b"))], ["Trash", "C:", "b"]);
        assert_eq!(trail(Path::new(r"C:\a\b")), [p(r"C:\"), p(r"C:\a"), p(r"C:\a\b")]);
    }

    #[test]
    fn keys_do_what_they_do_on_a_mac() {
        assert_eq!(shortcut(0x0D, false, false, false, 64.0), Some(Cmd::Rename), "Return renames");
        assert_eq!(shortcut(0x28, true, false, false, 64.0), Some(Cmd::Open));
        assert_eq!(shortcut(0x56, true, false, true, 64.0), Some(Cmd::Paste(true)));
        assert_eq!(shortcut(0x33, true, false, false, 64.0), Some(Cmd::View(Mode::Columns)));
        assert_eq!(shortcut(0x08, false, false, false, 64.0), None, "Backspace alone deletes nothing");
        assert_eq!(shortcut(0x28, false, false, false, 64.0), None);
    }

    #[test]
    fn it_follows_the_macos_bar_and_its_own_switch() {
        assert!(on(&Config::parse(r#"{"desktop":{"coastal":true}}"#)));
        assert!(!on(&Config::parse("{}")));
        assert!(!on(&Config::parse(r#"{"desktop":{"coastal":true,"coastalOptions":{"finder":false}}}"#)));
    }
}
