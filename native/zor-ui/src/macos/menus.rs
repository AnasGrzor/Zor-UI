//! macOS menus: the drop-down view, and what the Apple menu and the active app's menus hold.
//! An app with a classic Windows menu bar shows its real menus. Any other app gets the standard macOS set,
//! whose items press that app's own shortcuts.

use super::{font, look, on_accent, switch, width, with_font, Glass, SHADOW};
use crate::{
    app::{self, Action, Ctx},
    bridge::sys::shell_open,
    gfx::{alpha, ico, Align, Canvas, Gfx, Pixmap, R},
    glaze::{self, GWin},
    log, proc,
    win::{Btn, Input, View},
};
use std::{cell::{Cell, RefCell}, rc::Rc};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, WPARAM},
        System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
        UI::{
            Input::KeyboardAndMouse::*,
            Shell::SHEmptyRecycleBinW,
            WindowsAndMessaging::*,
        },
    },
};

pub type Run = Rc<dyn Fn(&mut Ctx)>;

/// One row of a menu. An empty label is a separator.
#[derive(Clone, Default)]
pub struct Entry {
    pub label: String,
    pub icon: &'static str,
    /// The shortcut as macOS prints it.
    pub keys: String,
    pub checked: bool,
    /// A bold heading that can't be picked, with a switch at its end when it holds one.
    pub heading: bool,
    pub switch: Option<bool>,
    pub sub: Vec<Entry>,
    /// None: greyed out (a submenu's parent has `sub` instead).
    pub run: Option<Run>,
}

/// A right-click menu item as macOS draws it: the "check" icon is the tick beside a label.
impl From<crate::menu::Item> for Entry {
    fn from(item: crate::menu::Item) -> Entry {
        if item.label.is_empty() { return Entry::line(); }
        if !item.sub.is_empty() { return Entry::sub(item.icon, item.label, item.sub.into_iter().map(Into::into).collect()); }
        let (checked, run) = (item.icon == "check", Cell::new(Some(item.run)));
        let label = if item.label == "Select all" { "Select All".into() } else { item.label }; // the shared text box menu
        Entry::new(if checked { "" } else { item.icon }, label, move |cx| if let Some(run) = run.take() { run(cx) }).check(checked)
    }
}

impl Entry {
    pub fn new(icon: &'static str, label: impl Into<String>, run: impl Fn(&mut Ctx) + 'static) -> Entry {
        Entry { icon, label: label.into(), run: Some(Rc::new(run)), ..Default::default() }
    }
    pub fn off(icon: &'static str, label: impl Into<String>) -> Entry { Entry { icon, label: label.into(), ..Default::default() } }
    pub fn line() -> Entry { Entry::default() }
    pub fn head(label: impl Into<String>) -> Entry { Entry { label: label.into(), heading: true, ..Default::default() } }
    pub fn keys(mut self, keys: &str) -> Entry { self.keys = keys.into(); self }
    pub fn check(mut self, on: bool) -> Entry { self.checked = on; self }
    pub fn sub(icon: &'static str, label: impl Into<String>, sub: Vec<Entry>) -> Entry { Entry { icon, label: label.into(), sub, ..Default::default() } }
    /// Opens a file, folder, URI or program.
    pub fn open(icon: &'static str, label: impl Into<String>, target: &'static str) -> Entry { Entry::new(icon, label, move |_| start(target.to_string())) }
    /// Presses `mods` ("c" Ctrl, "s" Shift, "a" Alt, "w" Win) and `vk` in the window `to`.
    fn press(icon: &'static str, label: impl Into<String>, to: isize, mods: &'static str, vk: VIRTUAL_KEY) -> Entry {
        Entry::new(icon, label, move |_| press(to, mods, vk)).keys(&mac_keys(mods, vk))
    }
    fn live(&self) -> bool { !self.heading && !self.label.is_empty() && (self.run.is_some() || !self.sub.is_empty()) }
    fn h(&self) -> f32 { if self.label.is_empty() { LINE_H } else if self.heading { HEAD_H } else { ROW } }
}

/// Opens `target` off the UI thread (a slow shell folder must not freeze the bar) and logs a refusal.
pub fn start(target: String) {
    std::thread::spawn(move || if !shell_open(&target) { log::line(&format!("macos menu: Windows did not open {target}")); });
}

/// A shortcut the way macOS prints it. Ctrl plays the part of Command on a PC keyboard.
fn mac_keys(mods: &str, vk: VIRTUAL_KEY) -> String {
    let key = match vk {
        VK_LEFT => "←".into(), VK_RIGHT => "→".into(), VK_UP => "↑".into(), VK_DOWN => "↓".into(),
        VK_DELETE => "⌫".into(), VK_RETURN => "↩".into(), VK_ESCAPE => "⎋".into(), VK_OEM_COMMA => ",".into(),
        VK_OEM_PLUS => "+".into(), VK_OEM_MINUS => "−".into(), VK_OEM_PERIOD => ".".into(),
        k if (VK_F1.0..=VK_F12.0).contains(&k.0) => format!("F{}", k.0 - VK_F1.0 + 1),
        k => char::from_u32(k.0 as u32).map(String::from).unwrap_or_default(),
    };
    let mut s = String::new();
    for (m, glyph) in [('w', "⌃"), ('a', "⌥"), ('s', "⇧"), ('c', "⌘")] { if mods.contains(m) { s.push_str(glyph); } }
    s + &key
}

/// "Ctrl+Shift+S" from a Windows menu, as macOS prints it.
fn mac_keys_text(keys: &str) -> String {
    let parts: Vec<&str> = keys.split('+').map(str::trim).collect();
    let (mut mods, mut key) = ([false; 3], String::new());
    for p in parts {
        match p.to_lowercase().as_str() {
            "ctrl" | "strg" => mods[2] = true, "shift" => mods[1] = true, "alt" => mods[0] = true,
            "del" | "delete" => key = "⌫".into(), "enter" => key = "↩".into(), "esc" => key = "⎋".into(), "" => key = "+".into(),
            _ => key = p.to_string(),
        }
    }
    ["⌥", "⇧", "⌘"].iter().zip(mods).filter(|m| m.1).map(|m| *m.0).collect::<String>() + &key
}

/// Presses a shortcut in window `to`, bringing it forward first when it isn't.
pub fn press(to: isize, mods: &'static str, vk: VIRTUAL_KEY) {
    std::thread::spawn(move || {
        let h = HWND(to as _);
        unsafe {
            if to != 0 && GetForegroundWindow() != h {
                let _ = SetForegroundWindow(h);
                std::thread::sleep(std::time::Duration::from_millis(80));
                if GetForegroundWindow() != h { return log::line("macos menu: shortcut not sent, its window could not be brought forward"); }
            }
            let held: Vec<VIRTUAL_KEY> = [('w', VK_LWIN), ('c', VK_CONTROL), ('s', VK_SHIFT), ('a', VK_MENU)].into_iter().filter(|m| mods.contains(m.0)).map(|m| m.1).collect();
            let key = |vk: VIRTUAL_KEY, up: bool| {
                let extended = matches!(vk, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_DELETE | VK_LWIN);
                let mut flags = KEYBD_EVENT_FLAGS(0);
                if up { flags |= KEYEVENTF_KEYUP; }
                if extended { flags |= KEYEVENTF_EXTENDEDKEY; }
                INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) as u16, dwFlags: flags, ..Default::default() } } }
            };
            let mut all: Vec<INPUT> = held.iter().map(|&k| key(k, false)).collect();
            all.extend([key(vk, false), key(vk, true)]);
            all.extend(held.iter().rev().map(|&k| key(k, true)));
            let sent = SendInput(&all, size_of::<INPUT>() as i32);
            log::line(&format!("macos menu: pressed {} ({sent} of {} key events)", mac_keys(mods, vk), all.len()));
        }
    });
}

// ------------------------------------------------------------------ the active app

/// The app whose menus the bar shows.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Front {
    pub hwnd: isize,
    /// Its process, without ".exe" ("" for the desktop).
    pub process: String,
    pub name: String,
    pub finder: bool,
    /// The titles of its own Windows menu bar, when it has one.
    pub native: Vec<String>,
}

impl Front {
    pub fn desktop() -> Front { Front { name: "Finder".into(), finder: true, ..Default::default() } }

    /// Menu titles after the Apple menu; the first is the app's name.
    pub fn titles(&self) -> Vec<String> {
        let fixed = |names: &[&str]| std::iter::once(self.name.clone()).chain(names.iter().map(|s| s.to_string())).collect();
        if self.finder { return fixed(&["File", "Edit", "View", "Go", "Window", "Help"]); }
        if self.native.is_empty() { return fixed(&["File", "Edit", "View", "Window", "Help"]); }
        // the app's own menus, with Window kept before Help as macOS orders them
        let mut all: Vec<String> = std::iter::once(self.name.clone()).chain(self.native.iter().cloned()).collect();
        if !self.native.iter().any(|t| t == "Window") {
            let at = all.iter().position(|t| t == "Help" || t == "?").unwrap_or(all.len());
            all.insert(at, "Window".into());
        }
        all
    }
}

fn window_text(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn exe_of(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        ok.then(|| String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// The app in front now. `last` stays when a shell surface or one of our panels has focus, as on macOS.
pub fn front(last: &Front) -> Front {
    let h = unsafe { GetForegroundWindow() };
    if h.is_invalid() { return last.clone(); }
    if h.0 as isize == last.hwnd && !last.process.is_empty() { return last.clone(); }
    let class = class_of(h);
    if matches!(class.as_str(), "Progman" | "WorkerW") { return Front { hwnd: h.0 as isize, ..Front::desktop() }; }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
    let title = window_text(h);
    if super::stacks::is_window(h.0 as isize) { return Front { hwnd: h.0 as isize, ..Front::desktop() }; }
    if super::finder::is_window(h.0 as isize) { return Front { hwnd: h.0 as isize, process: "explorer".into(), ..Front::desktop() }; }
    if pid == std::process::id() {
        // Settings and the chat are real windows; every other Zor window is a panel over the app
        if !title.ends_with("settings") && !title.ends_with(crate::buddy_chat::NAME) { return last.clone(); }
        return Front { hwnd: h.0 as isize, process: "zorui".into(), name: "Zor UI".into(), ..Default::default() };
    }
    let Some(exe) = exe_of(pid) else { return last.clone() };
    let process = std::path::Path::new(&exe).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let explorer = process.eq_ignore_ascii_case("explorer");
    if explorer && !matches!(class.as_str(), "CabinetWClass" | "ExploreWClass") { return last.clone(); } // the taskbar, the Alt+Tab list
    if matches!(process.as_str(), "ShellExperienceHost" | "StartMenuExperienceHost" | "SearchHost" | "ShellHost" | "LockApp") { return last.clone(); }
    let name = if explorer { "Finder".into() }
        else if process == "ApplicationFrameHost" { title.rsplit(" - ").next().filter(|t| !t.is_empty()).unwrap_or("App").to_string() }
        else { crate::bar::pretty_app(&process) };
    let native = if explorer { vec![] } else { native_titles(h) };
    Front { hwnd: h.0 as isize, process, name, finder: explorer, native }
}

// ------------------------------------------------------------------ an app's own Windows menu

/// Windows menu text as (label, shortcut): "&Save\tCtrl+S" is ("Save", "⌘S").
pub(crate) fn menu_text(raw: &str) -> (String, String) {
    let (label, keys) = raw.split_once('\t').unwrap_or((raw, ""));
    let label = label.replace("&&", "\u{1}").replace('&', "").replace('\u{1}', "&");
    (label.trim().to_string(), if keys.is_empty() { String::new() } else { mac_keys_text(keys) })
}

pub(crate) fn item(menu: HMENU, at: u32) -> Option<(MENUITEMINFOW, String)> {
    let mut buf = [0u16; 512];
    let mut info = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_ID | MIIM_STATE | MIIM_FTYPE | MIIM_SUBMENU | MIIM_STRING,
        dwTypeData: PWSTR(buf.as_mut_ptr()), cch: buf.len() as u32 - 1, ..Default::default() };
    unsafe { GetMenuItemInfoW(menu, at, true, &mut info) }.ok()?;
    let text = String::from_utf16_lossy(&buf[..(info.cch as usize).min(buf.len())]);
    info.dwTypeData = PWSTR::null();
    Some((info, text))
}

fn native_titles(h: HWND) -> Vec<String> {
    let menu = unsafe { GetMenu(h) };
    if menu.is_invalid() { return vec![]; }
    let count = unsafe { GetMenuItemCount(menu) }.max(0) as u32;
    let titles: Vec<String> = (0..count).filter_map(|i| item(menu, i)).filter(|(info, _)| !info.hSubMenu.is_invalid())
        .map(|(_, t)| menu_text(&t).0).filter(|t| !t.is_empty()).collect();
    if !titles.is_empty() { log::line(&format!("macos bar: the front app has its own menu bar with {} menus", titles.len())); }
    titles
}

/// Most levels read from an app's own menus, and most rows of one: past these a menu would not fit the screen.
const NATIVE_DEPTH: u32 = 3;
const NATIVE_ROWS: u32 = 38;

fn native_entries(h: HWND, menu: HMENU, at: usize, depth: u32) -> Vec<Entry> {
    // the app fills in and greys its items when a menu is about to open
    unsafe { SendMessageTimeoutW(h, WM_INITMENUPOPUP, WPARAM(menu.0 as usize), LPARAM(at as isize), SMTO_ABORTIFHUNG, 150, None); }
    let count = unsafe { GetMenuItemCount(menu) }.max(0) as u32;
    if count > NATIVE_ROWS { log::line(&format!("macos menu: showing {NATIVE_ROWS} of an app menu's {count} items")); }
    let target = h.0 as isize;
    (0..count.min(NATIVE_ROWS)).filter_map(|i| {
        let (info, text) = item(menu, i)?;
        if info.fType.contains(MFT_SEPARATOR) { return Some(Entry::line()); }
        let (label, keys) = menu_text(&text);
        if label.is_empty() { return None; } // an owner-drawn row has no text to show
        let grey = info.fState.0 & MFS_DISABLED.0 != 0; // two bits, and apps set either one
        let mut e = Entry { label, keys, checked: info.fState.contains(MFS_CHECKED), ..Default::default() };
        if !info.hSubMenu.is_invalid() {
            if depth > 1 && !grey { e.sub = native_entries(h, info.hSubMenu, i as usize, depth - 1); }
        } else if !grey {
            let id = info.wID as usize;
            e.run = Some(Rc::new(move |_| unsafe {
                let r = PostMessageW(HWND(target as _), WM_COMMAND, WPARAM(id), LPARAM(0));
                log::line(&format!("macos menu: sent the app its menu command {id}{}", if r.is_ok() { "" } else { ", Windows refused it" }));
            }));
        }
        Some(e)
    }).collect()
}

fn native_menu(front: &Front, title: &str) -> Option<Vec<Entry>> {
    let h = HWND(front.hwnd as _);
    let menu = unsafe { GetMenu(h) };
    if menu.is_invalid() { return None; }
    let count = unsafe { GetMenuItemCount(menu) }.max(0) as u32;
    let (i, sub) = (0..count).find_map(|i| item(menu, i).filter(|(info, t)| !info.hSubMenu.is_invalid() && menu_text(t).0 == title).map(|(info, _)| (i, info.hSubMenu)))?;
    Some(native_entries(h, sub, i as usize, NATIVE_DEPTH))
}

// ------------------------------------------------------------------ what each menu holds

fn toggle(action: &'static str) -> impl Fn(&mut Ctx) { move |cx| proc::run_bg(&cx.cfg, "toggles", &["-Action", action]) }

/// Asks first, as macOS does for Restart, Shut Down and Log Out.
fn ask(what: &'static str) -> impl Fn(&mut Ctx) {
    move |cx| { super::dialogs::ask(what); cx.actions.push(Action::open(super::CONFIRM)); }
}

fn recent() -> Vec<(String, std::path::PathBuf)> {
    let dir = std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Recent");
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut all: Vec<_> = rd.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p))).collect();
    all.sort_by_key(|x| std::cmp::Reverse(x.0));
    all.into_iter().take(10).filter_map(|(_, p)| Some((p.file_stem()?.to_string_lossy().into_owned(), p))).collect()
}

pub fn apple(front: &Front) -> Vec<Entry> {
    let mut recents: Vec<Entry> = recent().into_iter().map(|(name, p)| Entry::new("draft", name, move |_| start(p.to_string_lossy().into_owned()))).collect();
    if recents.is_empty() { recents.push(Entry::off("", "No Recent Items")); }
    recents.insert(0, Entry::head("Documents"));
    let user = std::env::var("USERNAME").unwrap_or_default();
    vec![
        Entry::new("laptop_mac", "About This Mac", |cx| cx.actions.push(Action::open(super::ABOUT))),
        Entry::line(),
        Entry::open("settings", "System Settings…", "ms-settings:"),
        Entry::open("storefront", "App Store", "ms-windows-store:"),
        Entry::line(),
        Entry::sub("schedule", "Recent Items", recents),
        Entry::line(),
        Entry::open("cancel_presentation", if front.finder { "Force Quit…".into() } else { format!("Force Quit {}…", front.name) }, "taskmgr.exe").keys("⌥⌘⎋"),
        Entry::line(),
        Entry::new("bedtime", "Sleep", toggle("sleep")),
        Entry::new("restart_alt", "Restart…", ask("restart")),
        Entry::new("power_settings_new", "Shut Down…", ask("shutdown")),
        Entry::line(),
        Entry::new("lock", "Lock Screen", toggle("lock")).keys("⌃⌘Q"),
        Entry::new("logout", format!("Log Out {user}…"), ask("logout")).keys("⇧⌘Q"),
    ]
}

/// Zor's own panels, on a right-click of the Apple logo.
pub fn zor() -> Vec<Entry> {
    let open = |icon, label: &str, name: &'static str| Entry::new(icon, label, move |cx| cx.actions.push(Action::open(name)));
    vec![
        open("settings", "Zor UI Settings…", "settings"), Entry::line(),
        open("auto_awesome", "AI Sidebar", "sidebar-left"), open("tune", "Quick Settings", "sidebar-right"),
        open("pill", "Activity Panel", "island-panel"), open("grid_view", "Workspaces", "overview"),
    ]
}

fn windows_of(cx: &Ctx, process: &str) -> Vec<GWin> {
    crate::dock_windows::windows(&cx.wm.windows).into_iter().filter(|w| w.process.eq_ignore_ascii_case(process)).collect()
}

fn show(h: isize, how: SHOW_WINDOW_CMD) { unsafe { let _ = ShowWindowAsync(HWND(h as _), how); } }
/// Minimizes windows: the nearest thing Windows has to hiding an app.
pub fn hide(all: &[isize]) { for h in all { show(*h, SW_MINIMIZE); } }
fn close_window(h: isize) { unsafe { let _ = PostMessageW(HWND(h as _), WM_CLOSE, WPARAM(0), LPARAM(0)); } }

/// Hide and quit, shared by every app's own menu.
fn app_tail(front: &Front) -> Vec<Entry> {
    let process = if front.finder { "explorer".to_string() } else { front.process.clone() }; // the desktop has no process of its own here
    let (name, p1, p2, p3) = (&front.name, process.clone(), process.clone(), process);
    let own = !p1.is_empty();
    let mut v = vec![
        Entry { run: own.then(|| Rc::new(move |cx: &mut Ctx| for w in windows_of(cx, &p1) { show(w.hwnd, SW_MINIMIZE); }) as Run), ..Entry::off("visibility_off", format!("Hide {name}")).keys("⌘H") },
        Entry::new("", "Hide Others", move |cx| {
            for w in crate::dock_windows::windows(&cx.wm.windows) { if !w.process.eq_ignore_ascii_case(&p2) && !w.minimized { show(w.hwnd, SW_MINIMIZE); } }
        }).keys("⌥⌘H"),
        Entry::new("", "Show All", |cx| for w in crate::dock_windows::windows(&cx.wm.windows) { if w.minimized { show(w.hwnd, SW_RESTORE); } }),
    ];
    if !front.finder {
        v.extend([Entry::line(), Entry::new("exit_to_app", format!("Quit {name}"), move |cx| {
            let all = windows_of(cx, &p3);
            log::line(&format!("macos menu: asking {} window(s) of the front app to close", all.len()));
            for w in all { close_window(w.hwnd); }
        }).keys("⌘Q")]);
    }
    v
}

fn window_menu(front: &Front, cx: &Ctx) -> Vec<Entry> {
    let h = front.hwnd;
    let has = h != 0 && !front.process.is_empty();
    let on = |e: Entry| if has { e } else { Entry { run: None, sub: vec![], ..e } };
    let snap = |icon, label: &str, vk| Entry::press(icon, label, h, "w", vk);
    let mut v = vec![
        on(Entry::new("minimize", "Minimize", move |_| show(h, SW_MINIMIZE)).keys("⌘M")),
        on(Entry::new("open_in_full", "Zoom", move |_| show(h, if unsafe { IsZoomed(HWND(h as _)) }.as_bool() { SW_RESTORE } else { SW_MAXIMIZE }))),
        on(Entry::sub("splitscreen_left", "Move & Resize", vec![
            Entry::head("Halves"), snap("splitscreen_left", "Left", VK_LEFT), snap("splitscreen_right", "Right", VK_RIGHT),
            snap("splitscreen_top", "Top", VK_UP), snap("splitscreen_bottom", "Bottom", VK_DOWN),
        ])),
        Entry::line(),
    ];
    let mine = if has { windows_of(cx, &front.process) } else { vec![] };
    let all = mine.clone();
    v.push(on(Entry::new("", "Bring All to Front", move |_| for w in &all { if w.minimized { show(w.hwnd, SW_RESTORE); } })));
    if !mine.is_empty() { v.push(Entry::line()); }
    for w in mine.into_iter().take(12) {
        let (id, min) = (w.id.clone(), w.minimized);
        v.push(Entry::new("", crate::dock::menu_title(&w.title, &w.process, 48), move |_| glaze::focus(&id, min)).check(w.hwnd == h));
    }
    v
}

/// The menus of our own Finder. With the desktop in front they work on the Finder window used last. With none open, rows
/// about a folder open the Desktop in one, and only rows that need a picked file are grey.
fn finder_menu(title: &str, h: isize) -> Option<Vec<Entry>> {
    use super::finder::{self, files::{self, By}, Cmd, MODES};
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads};
    let (front, name) = (finder::name_of(h), finder::name_of(h).or_else(finder::last));
    let c = |icon, label: &str, keys: &str, cmd: Cmd| match (front.clone(), &name) {
        (Some(n), _) => Entry::new(icon, label, move |cx| { finder::tell(&n, cmd.clone()); cx.actions.push(Action::Poke(n.clone())); }),
        (None, None) if cmd.needs_pick() => Entry::off(icon, label),
        (None, last) => {
            let place = if last.is_some() { None } else { files::known(&FOLDERID_Desktop) };
            Entry::new(icon, label, move |cx| finder::open_and(cx, place.clone(), cmd.clone()))
        }
    }.keys(keys);
    let go = |icon, label: &str, keys: &str, to: Option<std::path::PathBuf>| match to {
        Some(p) => Entry::new(icon, label, move |cx| finder::open(cx, Some(p.clone()), None, false)),
        None => Entry::off(icon, label),
    }.keys(keys);
    Some(match title {
        "File" => vec![
            Entry::new("folder_open", "New Finder Window", |cx| finder::open(cx, None, None, true)).keys("⌘N"),
            c("create_new_folder", "New Folder", "⇧⌘N", Cmd::NewFolder), c("tab", "New Tab", "⌘T", Cmd::NewTab),
            c("open_in_new", "Open", "⌘O", Cmd::Open), c("", "Open With…", "", Cmd::OpenWith), c("", "Close Tab", "⌘W", Cmd::CloseTab), Entry::line(),
            c("info", "Get Info", "⌘I", Cmd::Info), c("edit", "Rename", "↩", Cmd::Rename), c("folder_zip", "Compress", "", Cmd::Compress),
            c("content_copy", "Duplicate", "⌘D", Cmd::Duplicate), c("shortcut", "Make Alias", "", Cmd::Alias), c("visibility", "Quick Look", "⌘Y", Cmd::Quick), Entry::line(),
            c("folder", "Show in File Explorer", "", Cmd::Explorer), Entry::line(), c("delete", "Move to Trash", "⌘⌫", Cmd::Trash),
        ],
        "Edit" => vec![
            c("undo", "Undo", "⌘Z", Cmd::Undo), Entry::line(),
            c("content_cut", "Cut", "⌘X", Cmd::Cut), c("content_copy", "Copy", "⌘C", Cmd::Copy), c("content_paste", "Paste", "⌘V", Cmd::Paste(false)),
            c("", "Move Item Here", "⌥⌘V", Cmd::Paste(true)), c("", "Copy as Pathname", "⌥⌘C", Cmd::CopyPath), c("select_all", "Select All", "⌘A", Cmd::SelectAll),
        ],
        "View" => {
            let mut v: Vec<Entry> = MODES.iter().enumerate().map(|(i, m)| c(m.1, &format!("as {}", m.2), &format!("⌘{}", i + 1), Cmd::View(m.0))).collect();
            let by = [("Name", By::Name), ("Kind", By::Kind), ("Date Modified", By::Modified), ("Size", By::Size)].map(|(l, b)| c("", l, "", Cmd::Sort(b))).to_vec();
            v.extend([Entry::line(), Entry::sub("sort", "Sort By", by), Entry::line(),
                c("", "Path Bar", "⌥⌘P", Cmd::PathBar), c("", "Status Bar", "⌘/", Cmd::StatusBar), c("", "Hidden Files", "⇧⌘.", Cmd::Hidden), Entry::line(), c("refresh", "Refresh", "F5", Cmd::Refresh)]);
            v
        }
        "Go" => vec![
            Entry::press("arrow_back", "Back", h, "a", VK_LEFT), Entry::press("arrow_forward", "Forward", h, "a", VK_RIGHT), Entry::press("arrow_upward", "Enclosing Folder", h, "a", VK_UP), Entry::line(),
            go("schedule", "Recents", "⇧⌘F", Some(files::RECENTS.into())), go("description", "Documents", "⇧⌘O", files::known(&FOLDERID_Documents)),
            go("desktop_mac", "Desktop", "⇧⌘D", files::known(&FOLDERID_Desktop)), go("download", "Downloads", "⌥⌘L", files::known(&FOLDERID_Downloads)),
            go("home", "Home", "⇧⌘H", Some(files::home())), go("computer", "Computer", "⇧⌘C", Some(files::COMPUTER.into())),
            Entry::open("public", "Network", "shell:NetworkPlacesFolder").keys("⇧⌘K"), go("apps", "Applications", "⇧⌘A", Some(files::APPS.into())),
            Entry::open("construction", "Utilities", "shell:Common Administrative Tools").keys("⇧⌘U"), go("delete", "Trash", "", Some(files::TRASH.into())), Entry::line(),
            Entry::press("", "Go to Folder…", h, "w", VK_R),
        ],
        "Window" => {
            let n = name.clone()?; // a File Explorer window keeps Windows' own moves
            let part = |icon, label: &str, p: [f32; 4]| { let n = n.clone(); Entry::new(icon, label, move |cx| cx.actions.push(Action::Fill(n.clone(), p))) };
            let min = n.clone();
            let mut v = vec![
                Entry::new("minimize", "Minimize", move |cx| cx.actions.push(Action::Minimize(min.clone()))).keys("⌘M"), part("open_in_full", "Zoom", [0.0, 0.0, 1.0, 1.0]),
                Entry::sub("splitscreen_left", "Move & Resize", vec![Entry::head("Halves"), part("splitscreen_left", "Left", [0.0, 0.0, 0.5, 1.0]), part("splitscreen_right", "Right", [0.5, 0.0, 0.5, 1.0]),
                    part("splitscreen_top", "Top", [0.0, 0.0, 1.0, 0.5]), part("splitscreen_bottom", "Bottom", [0.0, 0.5, 1.0, 0.5])]),
                Entry::line(),
            ];
            v.push(Entry::new("", "Bring All to Front", |cx| for w in windows_of(cx, "explorer") { if w.minimized { show(w.hwnd, SW_RESTORE); } unsafe { let _ = BringWindowToTop(HWND(w.hwnd as _)); } }));
            v
        }
        _ => return None,
    })
}

fn edit_menu(h: isize) -> Vec<Entry> {
    let k = |icon, label: &str, mods, vk| Entry::press(icon, label, h, mods, vk);
    vec![
        k("undo", "Undo", "c", VK_Z), k("redo", "Redo", "c", VK_Y), Entry::line(),
        k("content_cut", "Cut", "c", VK_X), k("content_copy", "Copy", "c", VK_C), k("content_paste", "Paste", "c", VK_V),
        k("", "Paste and Match Style", "cs", VK_V), k("", "Delete", "", VK_DELETE), k("select_all", "Select All", "c", VK_A), Entry::line(),
        k("search", "Find…", "c", VK_F), Entry::line(),
        k("mic", "Start Dictation…", "w", VK_H), k("mood", "Emoji & Symbols", "w", VK_OEM_PERIOD),
    ]
}

/// The rows of menu `title`, the `at`-th after the Apple menu.
pub fn entries(front: &Front, at: usize, title: &str, cx: &Ctx) -> Vec<Entry> {
    let h = front.hwnd;
    let k = |icon, label: &str, mods, vk| Entry::press(icon, label, h, mods, vk);
    if at == 0 {
        let mut v = if front.finder {
            vec![Entry::new("info", "About Finder", |cx| cx.actions.push(Action::open(super::ABOUT))), Entry::line(),
                Entry::open("settings", "Settings…", "shell:::{6DFD7C5C-2451-11d3-A299-00C04F8EF6AF}").keys("⌘,"), Entry::line(),
                // Windows asks before it empties the bin
                Entry::new("delete", "Empty Trash…", |_| { std::thread::spawn(empty_trash); }).keys("⇧⌘⌫"), Entry::line()]
        } else if front.process == "zorui" {
            vec![Entry::new("settings", "Settings…", |cx| cx.actions.push(Action::open("settings"))).keys("⌘,"), Entry::line()]
        } else {
            vec![k("settings", "Settings…", "c", VK_OEM_COMMA), Entry::line()]
        };
        v.extend(app_tail(front));
        return v;
    }
    if front.finder && super::finder::on(&cx.cfg) { if let Some(v) = finder_menu(title, h) { return v; } }
    if front.native.iter().any(|t| t == title) {
        return native_menu(front, title).filter(|v| !v.is_empty()).unwrap_or_else(|| {
            log::line("macos menu: the app's own menu was empty or gone");
            vec![Entry::off("", "No Items")]
        });
    }
    let finder = front.finder;
    match title {
        "File" if finder => vec![
            Entry::open("folder_open", "New Finder Window", "explorer.exe").keys("⌘N"), k("create_new_folder", "New Folder", "cs", VK_N),
            k("open_in_new", "Open", "", VK_RETURN), k("", "Close Window", "c", VK_W), Entry::line(),
            k("info", "Get Info", "a", VK_RETURN), k("edit", "Rename", "", VK_F2), Entry::line(),
            k("delete", "Move to Trash", "", VK_DELETE), Entry::line(), k("search", "Find", "c", VK_F),
        ],
        "File" => vec![
            k("add", "New", "c", VK_N), k("tab", "New Tab", "c", VK_T), k("folder_open", "Open…", "c", VK_O), Entry::line(),
            k("", "Close Tab", "c", VK_W), Entry { run: (h != 0).then(|| Rc::new(move |_: &mut Ctx| close_window(h)) as Run), ..Entry::off("close", "Close Window").keys("⇧⌘W") },
            k("save", "Save", "c", VK_S), k("", "Save As…", "cs", VK_S), Entry::line(), k("print", "Print…", "c", VK_P),
        ],
        "Edit" => edit_menu(h),
        "View" if finder => vec![
            k("grid_view", "as Icons", "cs", VK_2), k("list", "as List", "cs", VK_6), k("view_column", "as Columns", "cs", VK_5), k("gallery_thumbnail", "as Gallery", "cs", VK_1),
            Entry::line(), k("preview", "Show Preview", "a", VK_P), k("refresh", "Refresh", "", VK_F5), Entry::line(), k("fullscreen", "Enter Full Screen", "", VK_F11),
        ],
        "View" => vec![
            k("refresh", "Reload", "c", VK_R), Entry::line(),
            k("", "Actual Size", "c", VK_0), k("zoom_in", "Zoom In", "c", VK_OEM_PLUS), k("zoom_out", "Zoom Out", "c", VK_OEM_MINUS), Entry::line(),
            k("fullscreen", "Enter Full Screen", "", VK_F11),
        ],
        "Go" => vec![
            k("arrow_back", "Back", "a", VK_LEFT), k("arrow_forward", "Forward", "a", VK_RIGHT), k("arrow_upward", "Enclosing Folder", "a", VK_UP), Entry::line(),
            Entry::open("schedule", "Recents", "shell:Recent").keys("⇧⌘F"), Entry::open("description", "Documents", "shell:Personal").keys("⇧⌘O"),
            Entry::open("desktop_mac", "Desktop", "shell:Desktop").keys("⇧⌘D"), Entry::open("download", "Downloads", "shell:Downloads").keys("⌥⌘L"),
            Entry::open("home", "Home", "shell:UsersFilesFolder").keys("⇧⌘H"), Entry::open("computer", "Computer", "shell:MyComputerFolder").keys("⇧⌘C"),
            Entry::open("public", "Network", "shell:NetworkPlacesFolder").keys("⇧⌘K"),
            Entry::open("apps", "Applications", "shell:AppsFolder").keys("⇧⌘A"), Entry::open("construction", "Utilities", "shell:Common Administrative Tools").keys("⇧⌘U"),
            Entry::line(), k("", "Go to Folder…", "w", VK_R),
        ],
        "Window" => window_menu(front, cx),
        _ => vec![
            Entry::new("search", "Search", |cx| cx.actions.push(Action::open(super::SPOTLIGHT))), Entry::line(),
            if finder { Entry::open("help", "Finder Help", "https://support.microsoft.com/windows") } else { k("help", &format!("{} Help", front.name), "", VK_F1) },
        ],
    }
}

pub fn empty_trash() {
    let r = unsafe { SHEmptyRecycleBinW(None, None, 0) };
    log::line(&format!("macos: Empty Trash {}", match r { Ok(()) => "done".into(), Err(e) => format!("did nothing: {}", e.message()) }));
}

/// Wi-Fi networks, once `toggles wifi-list` has them. None: still looking.
pub fn wifi(on: Option<bool>, list: Option<&serde_json::Value>) -> Vec<Entry> {
    let mut v = vec![Entry { switch: Some(on.unwrap_or(true)), run: Some(Rc::new(toggle("wifi"))), ..Entry::head("Wi-Fi") }, Entry::line()];
    match list {
        None => v.push(Entry::off("", "Looking for Networks…")),
        Some(l) => {
            let nets = l["networks"].as_array().cloned().unwrap_or_default();
            if nets.is_empty() { v.push(Entry::off("", l["error"].as_str().unwrap_or("No Networks Found"))); }
            for (known, title) in [(true, "Known Networks"), (false, "Other Networks")] {
                let some: Vec<_> = nets.iter().filter(|n| (n["saved"].as_bool() == Some(true) || n["connected"].as_bool() == Some(true)) == known).take(8).collect();
                if some.is_empty() { continue; }
                v.push(Entry::head(title));
                for n in some {
                    let ssid = n["ssid"].as_str().unwrap_or("").to_string();
                    if ssid.is_empty() { continue; }
                    let to = ssid.clone();
                    v.push(Entry { keys: if n["secure"].as_bool() == Some(true) { "\u{1}".into() } else { String::new() }, ..Entry::new("wifi", ssid, move |cx| {
                        let (cfg, to) = (crate::conf::Config(cx.cfg.0.clone()), to.clone());
                        std::thread::spawn(move || {
                            let r = proc::run(&cfg, "toggles", &["-Action", "wifi-connect", "-Value", &to]);
                            log::line(&format!("macos wifi: connect {}", r["error"].as_str().map_or("started".to_string(), |e| format!("failed: {e}"))));
                        });
                    }).check(n["connected"].as_bool() == Some(true)) });
                }
            }
        }
    }
    v.extend([Entry::line(), Entry::open("", "Wi-Fi Settings…", "ms-settings:network-wifi")]);
    v
}

pub fn battery(b: &crate::sys::Battery) -> Vec<Entry> {
    let mut v = vec![Entry { keys: format!("{}%", b.percent.round()), ..Entry::head("Battery") },
        Entry::off("", format!("Power Source: {}", if b.charging || b.full { "Power Adapter" } else { "Battery" }))];
    if let (false, Some(s)) = (b.charging, b.secs_left) { v.push(Entry::off("", format!("{}:{:02} Remaining", s / 3600, s / 60 % 60))); }
    v.extend([Entry::line(), Entry::open("", "Battery Settings…", "ms-settings:powersleep")]);
    v
}

// ------------------------------------------------------------------ the menu window

/// The open menu's bar item and monitor, so the bar lights its title and moves between menus on hover.
pub type Owner = (u32, i32, i32);
thread_local! {
    /// The open menu's owner and its serial number: a refreshed menu has the owner of the one it replaces.
    static OPEN: Cell<Option<(Owner, u64)>> = const { Cell::new(None) };
    static MADE: Cell<u64> = const { Cell::new(0) };
    /// The open menu's open submenus and its lit row, so a menu that is filled in late stays as it was.
    static AT: RefCell<(Vec<usize>, u32)> = const { RefCell::new((vec![], 0)) };
    /// The open menu's panels in window CSS px. The window is larger, to leave room for submenus.
    static PANELS: RefCell<Vec<R>> = const { RefCell::new(vec![]) };
}

pub fn open() -> Option<Owner> { OPEN.get().map(|o| o.0) }
pub fn on_panel(x: f32, y: f32) -> bool { PANELS.with_borrow(|p| p.iter().any(|r| r.contains(x, y))) }

const ROW: f32 = 24.0;
const LINE_H: f32 = 11.0;
const HEAD_H: f32 = 26.0;
/// A panel's space above its first row and below its last.
const PAD: f32 = 6.0;
/// From a panel's edge to its row highlight.
const INSET: f32 = 5.0;
const RADIUS: f32 = 13.0;
/// Between the menu bar and the menu.
const TOP: f32 = 5.0;
const TEXT: f32 = 13.0;
/// The check mark's column and the icon's.
const MARK: f32 = 16.0;
const ICON: f32 = 22.0;
/// How far a submenu overlaps its parent.
const OVERLAP: f32 = 4.0;

pub struct MacMenu { root: Vec<Entry>, made: u64, path: Vec<usize>, hover: u32, glass: Glass, fit: Fit }

/// How a menu's submenus stay on the screen.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Fit {
    /// Submenus open to the left.
    flip: bool,
    /// How far submenus may rise above the first panel's top.
    up: f32,
    /// The space from the first panel's top to the lowest point a submenu may reach.
    down: f32,
}

impl Fit {
    /// `full`: the size with every submenu open where it wants to be. `tallest`: the tallest panel. `right`, `down`: the room.
    fn new(full: (f32, f32), tallest: f32, right: f32, down: f32) -> Fit {
        if full.1 <= down { return Fit { flip: full.0 > right, up: 0.0, down: full.1 }; }
        Fit { flip: full.0 > right, up: (tallest - down).max(0.0), down }
    }
}

/// Where a right-click menu's first panel (`w` x `h`) goes for a click at `at`: right of and below it, else moved to
/// stay inside `room` (left, top, right, bottom).
fn place(at: (i32, i32), (w, h): (i32, i32), room: [i32; 4]) -> (i32, i32) {
    let x = if at.0 + w > room[2] { at.0.min(room[2]) - w } else { at.0 };
    (x.max(room[0]), at.1.min(room[3] - h).max(room[1]))
}

fn tallest(g: &Gfx, rows: &[Entry]) -> f32 {
    rows.iter().filter(|e| !e.sub.is_empty()).map(|e| tallest(g, &e.sub)).fold(panel_size(g, rows).1, f32::max)
}

struct Panel { r: R, icons: bool }

fn panel_size(g: &Gfx, rows: &[Entry]) -> (f32, f32, bool) {
    let icons = rows.iter().any(|e| !e.icon.is_empty());
    let left = INSET + MARK + if icons { ICON } else { 0.0 };
    let w = rows.iter().map(|e| {
        let keys = if e.switch.is_some() { 56.0 } else if !e.sub.is_empty() || e.keys == "\u{1}" { 30.0 } else if e.keys.is_empty() { 0.0 } else { 28.0 + width(g, &e.keys, TEXT, 400) };
        left + width(g, &e.label, TEXT, if e.heading { 600 } else { 400 }).ceil() + keys + 22.0
    }).fold(160.0, f32::max).min(420.0);
    (w, 2.0 * PAD + rows.iter().map(Entry::h).sum::<f32>(), icons)
}

/// The size that fits this menu with its largest chain of submenus open.
fn extent(g: &Gfx, rows: &[Entry]) -> (f32, f32) {
    let (w, h, _) = panel_size(g, rows);
    let (mut most_w, mut most_h, mut y) = (0.0f32, h, 0.0);
    for e in rows {
        if !e.sub.is_empty() { let (sw, sh) = extent(g, &e.sub); most_w = most_w.max(sw - OVERLAP); most_h = most_h.max(y + sh); }
        y += e.h();
    }
    (w + most_w, most_h)
}

impl MacMenu {
    pub fn new(root: Vec<Entry>, owner: Owner) -> MacMenu {
        let made = MADE.get() + 1;
        // only a right-click menu is filled in with its rows in the same order
        let (path, hover) = if owner.0 == 0 && open() == Some(owner) { AT.with_borrow(Clone::clone) } else { AT.set(Default::default()); Default::default() };
        MADE.set(made);
        OPEN.set(Some((owner, made)));
        MacMenu { root, made, path, hover, glass: Glass::default(), fit: Fit { flip: false, up: 0.0, down: f32::MAX } }
    }

    /// Lays a right-click menu out for a click at `at` (physical px) inside `room`, and gives its window's corner.
    pub fn context_at(&mut self, g: &Gfx, at: (i32, i32), room: [i32; 4], scale: f32) -> (i32, i32) {
        let (full, (w, h, _)) = (extent(g, &self.root), panel_size(g, &self.root));
        let px = |v: f32| (v * scale).round() as i32;
        let (x, y) = place(at, (px(w), px(h)), room);
        self.fit = Fit::new(full, tallest(g, &self.root), (room[2] - x) as f32 / scale, (room[3] - y) as f32 / scale);
        (x - px(SHADOW + if self.fit.flip { full.0 - w } else { 0.0 }), y - px(TOP + self.fit.up))
    }

    fn rows(&self, level: usize) -> &[Entry] {
        self.path.iter().take(level).fold(&self.root[..], |rows, &i| rows.get(i).map_or(&[][..], |e| &e.sub))
    }

    fn panels(&self, g: &Gfx) -> Vec<Panel> {
        let mut out: Vec<Panel> = vec![];
        let (fit, top) = (self.fit, TOP + self.fit.up);
        let left = SHADOW + if fit.flip { extent(g, &self.root).0 - panel_size(g, &self.root).0 } else { 0.0 };
        for level in 0..=self.path.len() {
            let (w, h, icons) = panel_size(g, self.rows(level));
            let (x, y) = out.last().map_or((left, top), |p| {
                let above: f32 = self.rows(level - 1).iter().take(self.path[level - 1]).map(Entry::h).sum();
                (if fit.flip { p.r.x - w + OVERLAP } else { p.r.x + p.r.w - OVERLAP }, (p.r.y + above).min(top + fit.down - h).max(TOP))
            });
            out.push(Panel { r: R::new(x, y, w, h), icons });
        }
        out
    }
}

/// Hit id of row `row` in the panel at `level`.
fn row_id(level: usize, row: usize) -> u32 { (level as u32 + 1) * 1000 + row as u32 }

impl Drop for MacMenu {
    fn drop(&mut self) {
        // a menu that replaced this one already owns the cell
        if OPEN.get().is_some_and(|o| o.1 == self.made) { OPEN.set(None); }
    }
}

impl View for MacMenu {
    fn size(&self, g: &Gfx, _: &Ctx, _: f32) -> (f32, f32) {
        let (w, h) = extent(g, &self.root);
        ((w + 2.0 * SHADOW).ceil(), (self.fit.up + h.min(self.fit.down) + TOP + SHADOW).ceil())
    }

    fn wants_behind(&self) -> bool { true }
    fn behind(&mut self, screen: Option<Pixmap>) { if let Some(p) = screen { self.glass.set(p); } }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        let look = look(cx);
        let panels = self.panels(c.g);
        PANELS.with_borrow_mut(|p| *p = panels.iter().map(|p| p.r).collect());
        self.glass.paint(c, look, &panels.iter().map(|p| (p.r, RADIUS)).collect::<Vec<_>>());
        with_font(c, |c| for (level, panel) in panels.iter().enumerate() {
            let r = panel.r;
            let mut y = r.y + PAD;
            for (i, e) in self.rows(level).iter().enumerate() {
                let h = e.h();
                let row = R::new(r.x + INSET, y, r.w - 2.0 * INSET, h);
                y += h;
                if e.label.is_empty() { c.rect(R::new(row.x + 9.0, row.y + h / 2.0 - 0.5, row.w - 18.0, 1.0), 0.0, look.line); continue; }
                let lit = e.live() && (self.hover == row_id(level, i) || self.path.get(level) == Some(&i));
                if e.live() || e.switch.is_some() { c.hit(row, row_id(level, i)); }
                if lit { c.rect(row, 8.0, look.accent); }
                let ink = if e.live() || e.heading { on_accent(lit, look) } else { alpha(look.ink, 0.35) };
                let end = R::new(row.x, row.y, row.w - 10.0, h);
                if e.heading {
                    c.text(&e.label, R::new(row.x + 9.0, row.y, row.w - 18.0, h), font(c.g, if e.switch.is_some() || !e.keys.is_empty() { TEXT } else { 11.0 }, 600), if e.switch.is_some() || !e.keys.is_empty() { look.ink } else { look.dim }, Align::Left);
                    if let Some(on) = e.switch { switch(c, row.x + row.w - 46.0, row.y + (h - 22.0) / 2.0, on, look); }
                    if !e.keys.is_empty() { c.text(&e.keys, end, font(c.g, TEXT, 400), look.dim, Align::Right); }
                    continue;
                }
                if e.checked { c.icon("check", R::new(row.x + 3.0, row.y, MARK, h), ico(14.0, false), ink); }
                let mut x = row.x + MARK + 4.0;
                if panel.icons {
                    if !e.icon.is_empty() { c.icon(e.icon, R::new(x, row.y, 16.0, h), ico(16.0, false), ink); }
                    x += ICON;
                }
                c.text(&e.label, R::new(x, row.y, end.x + end.w - x, h), font(c.g, TEXT, 400), ink, Align::Left);
                let side = if lit { 0xD9FFFFFF } else { look.dim };
                if !e.sub.is_empty() { c.icon("chevron_right", R::new(end.x + end.w - 14.0, row.y, 16.0, h), ico(16.0, false), side); }
                else if e.keys == "\u{1}" { c.icon("lock", R::new(end.x + end.w - 14.0, row.y, 14.0, h), ico(13.0, true), side); }
                else if !e.keys.is_empty() { c.text(&e.keys, end, font(c.g, TEXT, 400), if e.live() { side } else { alpha(look.ink, 0.25) }, Align::Right); }
            }
        });
    }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        let at = |id: u32| (id >= 1000).then(|| ((id / 1000) as usize - 1, (id % 1000) as usize));
        match ev {
            Input::Hover(id) => {
                self.hover = id;
                // off every row, an open submenu stays: the pointer may be on its way there
                let Some((level, row)) = at(id) else { return };
                let opens = self.rows(level).get(row).is_some_and(|e| !e.sub.is_empty());
                self.path.truncate(level);
                if opens { self.path.push(row); }
                AT.set((self.path.clone(), id));
                cx.ver += 1;
            }
            Input::Click(id, Btn::Left) => {
                let Some(e) = at(id).and_then(|(level, row)| self.rows(level).get(row)) else { return };
                if !e.sub.is_empty() { return; }
                let (label, run) = (e.label.clone(), e.run.clone());
                // window titles and file names are private, so only fixed commands are named in the log
                log::line(&format!("macos menu: picked {}", if e.icon.is_empty() && e.keys.is_empty() { "an item" } else { &label }));
                cx.actions.push(Action::CloseMenu);
                if let Some(run) = run { run(cx); }
            }
            _ => {}
        }
    }

    fn hand(&self, _: u32) -> bool { false }
    /// The app polls for the click or Esc that dismisses it.
    fn frame_ms(&self) -> u32 { 50 }
}

/// Runs `make` with the current networks on the UI thread, if the Wi-Fi menu of `owner` is still open.
pub fn load_wifi(cx: &Ctx, owner: Owner, at: (i32, i32)) {
    let cfg = crate::conf::Config(cx.cfg.0.clone());
    std::thread::spawn(move || {
        let on = proc::run(&cfg, "toggles", &["-Action", "status", "-Monitor", "active"])["wifi"].as_bool();
        let list = proc::run(&cfg, "toggles", &["-Action", "wifi-list"]);
        log::line(&format!("macos wifi: {} networks in range{}", list["networks"].as_array().map_or(0, Vec::len), list["error"].as_str().map_or(String::new(), |e| format!(", error: {e}"))));
        app::post(Box::new(move |cx| if open() == Some(owner) { cx.actions.push(Action::MacMenu(wifi(on, Some(&list)), at, owner)); }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_right_click_item_becomes_a_macos_row() {
        let row = Entry::from(crate::menu::Item::new("check", "Small", |cx| cx.ver += 1));
        assert!(row.checked && row.icon.is_empty());
        let mut cx = Ctx::new(false);
        let before = cx.ver;
        for _ in 0..2 { row.run.as_ref().unwrap()(&mut cx); }
        assert_eq!(cx.ver, before + 1, "the item runs once");
        assert!(Entry::from(crate::menu::Item::new("", "", |_| {})).run.is_none(), "no label is a separator");
    }

    #[test]
    fn an_item_with_items_becomes_a_submenu() {
        use crate::menu::Item;
        let row = Entry::from(Item::sub("tune", "Options", vec![Item::new("check", "Keep in Dock", |_| {}), Item::line()]));
        assert!(row.run.is_none() && row.live() && row.sub[0].checked && row.sub[1].label.is_empty());
        assert_eq!(Entry::from(Item::new("", "Select all", |_| {})).label, "Select All");
    }

    #[test]
    fn a_right_click_menu_stays_on_the_screen() {
        let room = [0, 0, 1000, 800];
        assert_eq!(place((100, 100), (200, 300), room), (100, 100), "its corner is at the pointer");
        assert_eq!(place((900, 700), (200, 300), room), (700, 500), "left of the pointer, up from the bottom");
        assert_eq!(Fit::new((400.0, 300.0), 200.0, 500.0, 400.0), Fit { flip: false, up: 0.0, down: 300.0 });
        assert_eq!(Fit::new((400.0, 500.0), 350.0, 300.0, 300.0), Fit { flip: true, up: 50.0, down: 300.0 }, "a tall submenu rises above the menu");
    }

    #[test]
    fn windows_menu_text_becomes_a_mac_label_and_shortcut() {
        assert_eq!(menu_text("&Save As...\tCtrl+Shift+S"), ("Save As...".into(), "⇧⌘S".into()));
        assert_eq!(menu_text("Find && &Replace"), ("Find & Replace".into(), String::new()));
        assert_eq!(menu_text("E&xit\tAlt+F4").1, "⌥F4");
        assert_eq!(mac_keys("cs", VK_N), "⇧⌘N");
        assert_eq!(mac_keys("", VK_F11), "F11");
    }

    #[test]
    fn titles_match_macos_and_keep_an_apps_own_menus() {
        assert_eq!(Front::desktop().titles(), ["Finder", "File", "Edit", "View", "Go", "Window", "Help"]);
        let app = Front { name: "Editor".into(), process: "editor".into(), hwnd: 1, ..Default::default() };
        assert_eq!(app.titles(), ["Editor", "File", "Edit", "View", "Window", "Help"]);
        let own = Front { native: vec!["File".into(), "Format".into(), "Help".into()], ..app };
        assert_eq!(own.titles(), ["Editor", "File", "Format", "Window", "Help"]);
    }

    #[test]
    fn a_real_windows_menu_is_read_and_its_command_reaches_the_app() {
        use windows::{core::w, Win32::UI::WindowsAndMessaging::*};
        unsafe {
            let (bar, file, more) = (CreateMenu().unwrap(), CreatePopupMenu().unwrap(), CreatePopupMenu().unwrap());
            AppendMenuW(more, MF_STRING, 43, w!("Deep")).unwrap();
            AppendMenuW(file, MF_STRING, 42, w!("&Save\tCtrl+S")).unwrap();
            AppendMenuW(file, MF_SEPARATOR, 0, None).unwrap();
            AppendMenuW(file, MF_STRING | MF_GRAYED, 44, w!("Greyed")).unwrap();
            AppendMenuW(file, MF_POPUP, more.0 as usize, w!("More")).unwrap();
            AppendMenuW(bar, MF_POPUP, file.0 as usize, w!("&File")).unwrap();
            let h = CreateWindowExW(Default::default(), w!("STATIC"), w!("menu test"), WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, None, bar, None, None).unwrap(); // never shown
            assert_eq!(native_titles(h), ["File"]);
            let front = Front { name: "Test".into(), process: "test".into(), hwnd: h.0 as isize, native: vec!["File".into()], ..Default::default() };
            let mut cx = Ctx::new(false);
            let rows = entries(&front, 1, "File", &cx);
            assert_eq!(rows.iter().map(|e| (e.label.as_str(), e.live())).collect::<Vec<_>>(), [("Save", true), ("", false), ("Greyed", false), ("More", true)]);
            assert_eq!((rows[0].keys.as_str(), rows[3].sub[0].label.as_str()), ("⌘S", "Deep"));
            (rows[0].run.as_ref().unwrap())(&mut cx);
            let mut msg = MSG::default();
            assert!(PeekMessageW(&mut msg, h, WM_COMMAND, WM_COMMAND, PM_REMOVE).as_bool());
            assert_eq!(msg.wParam.0, 42);
            let _ = DestroyWindow(h);
        }
    }

    #[test]
    fn every_standard_menu_has_rows_and_no_stray_separators() {
        let cx = Ctx::new(false);
        for front in [Front::desktop(), Front { name: "Editor".into(), process: "editor".into(), hwnd: 1, ..Default::default() }] {
            for (i, title) in front.titles().iter().enumerate() {
                let rows = entries(&front, i, title, &cx);
                // with no window open the desktop's Window menu is all grey, as on macOS
                assert!(rows.iter().any(Entry::live) || (front.finder && title == "Window"), "{title}");
                assert!(!rows[0].label.is_empty() && !rows.last().unwrap().label.is_empty(), "{title} starts or ends with a line");
                assert!(rows.windows(2).all(|w| !w[0].label.is_empty() || !w[1].label.is_empty()), "{title} has two lines in a row");
            }
        }
        let apple: Vec<_> = apple(&Front::desktop()).into_iter().map(|e| e.label).collect();
        assert_eq!(apple.iter().filter(|l| !l.is_empty()).take(4).collect::<Vec<_>>(), ["About This Mac", "System Settings…", "App Store", "Recent Items"]);
    }

    #[test]
    fn our_finder_has_its_own_menus_and_the_desktop_greys_only_what_needs_a_file() {
        let mut cx = Ctx::new(false);
        cx.cfg = crate::conf::Config::parse(r#"{"desktop":{"coastal":true}}"#);
        assert!(super::super::finder::on(&cx.cfg));
        let row = |rows: &[Entry], l: &str| rows.iter().find(|e| e.label == l).unwrap().live();
        let file = entries(&Front::desktop(), 1, "File", &cx);
        assert!(row(&file, "New Finder Window") && row(&file, "New Folder") && row(&file, "Get Info") && !row(&file, "Rename"));
        assert!(entries(&Front::desktop(), 3, "View", &cx).iter().all(|e| e.label.is_empty() || e.live()), "no row of View needs a picked file");
        let go = entries(&Front::desktop(), 4, "Go", &cx);
        go.iter().find(|e| e.label == "Trash").unwrap().run.as_ref().unwrap()(&mut cx);
        assert!(matches!(&cx.actions[..], [Action::Finder { place: Some(p), .. }] if p.as_os_str() == super::super::finder::files::TRASH));
    }

    #[test]
    fn power_commands_ask_before_they_run() {
        for label in ["Restart…", "Shut Down…"] {
            let mut cx = Ctx::new(false);
            let e = apple(&Front::desktop()).into_iter().find(|e| e.label == label).unwrap();
            (e.run.unwrap())(&mut cx);
            assert!(matches!(&cx.actions[..], [Action::Open { name, .. }] if name == super::super::CONFIRM), "{label}");
        }
    }

    #[test]
    fn a_menu_reports_open_until_it_is_replaced_or_dropped() {
        let first = MacMenu::new(vec![], (1, 0, 0));
        assert_eq!(open(), Some((1, 0, 0)));
        let second = MacMenu::new(vec![], (1, 0, 0));
        drop(first);
        assert_eq!(open(), Some((1, 0, 0)), "dropping the old menu keeps the new one's mark");
        drop(second);
        assert!(open().is_none());
    }
}
