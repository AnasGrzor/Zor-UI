//! The desktop's right-click menu. The desktop belongs to Explorer, so a mouse hook catches right-clicks on it and
//! shows the macOS menu instead of Windows' own. Shift + right-click still opens the Windows one.

use super::{finder::{self, files, Cmd}, menus::Entry, stacks};
use crate::{app::{self, Action, Ctx}, conf::Config, desk::coastal, hub, log};
use std::{path::{Path, PathBuf}, sync::{atomic::{AtomicBool, AtomicU32, Ordering}, mpsc, Mutex, OnceLock}};
use windows::{
    core::{w, Interface, GUID, PCWSTR, VARIANT},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{Com::{CoCreateInstance, IServiceProvider, CLSCTX_ALL}, Threading::GetCurrentThreadId},
        UI::{
            Accessibility::AccessibleObjectFromPoint,
            Input::KeyboardAndMouse::{GetAsyncKeyState, SendInput, INPUT, INPUT_MOUSE, VK_SHIFT},
            Shell::{PropertiesSystem::PROPERTYKEY, *},
            WindowsAndMessaging::*,
        },
    },
};

// ------------------------------------------------------------------ the hook

static ON: AtomicBool = AtomicBool::new(false);
/// Our own files cover Explorer's icons (see `stacks`).
static OURS: AtomicBool = AtomicBool::new(false);
/// The hook's thread, 0 while there is none.
static THREAD: AtomicU32 = AtomicU32::new(0);
/// The press was taken, so its release is ours too.
static TAKEN: AtomicBool = AtomicBool::new(false);
static CLICKS: OnceLock<Mutex<mpsc::Sender<(i32, i32)>>> = OnceLock::new();

/// Follows the settings: the hook exists only while the macOS bar is on, since Windows calls it for every mouse move.
pub fn sync(cfg: &Config) {
    OURS.store(stacks::ours(cfg), Ordering::Relaxed);
    let on = super::on(cfg);
    if ON.swap(on, Ordering::Relaxed) == on { return; }
    if !on {
        log::line("macos desktop: right-clicks go to Windows again");
        let t = THREAD.swap(0, Ordering::Relaxed);
        if t != 0 { unsafe { let _ = PostThreadMessageW(t, WM_QUIT, WPARAM(0), LPARAM(0)); } }
        return;
    }
    CLICKS.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || { crate::shellapp::com(); for at in rx { clicked(at); } });
        Mutex::new(tx)
    });
    super::shellmenu::warm();
    std::thread::spawn(|| unsafe {
        let hook = match SetWindowsHookExW(WH_MOUSE_LL, Some(hook), None, 0) {
            Ok(h) => h,
            Err(e) => { ON.store(false, Ordering::Relaxed); return log::line(&format!("macos desktop: Windows refused the mouse hook, the desktop keeps Windows' menu: {}", e.message())); }
        };
        THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
        log::line("macos desktop: right-clicks on the desktop open the macOS menu");
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
        let _ = UnhookWindowsHookEx(hook);
    });
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 32];
    let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// The desktop itself is at this point, with no window over it.
fn over_desktop(p: POINT) -> bool { unsafe { matches!(class_of(GetAncestor(WindowFromPoint(p), GA_ROOT)).as_str(), "Progman" | "WorkerW") } }

/// Runs for every mouse event on the PC: it only looks and hands on.
unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp.0 as u32, WM_RBUTTONDOWN | WM_RBUTTONUP) {
        let at = (*(lp.0 as *const MSLLHOOKSTRUCT)).pt;
        if wp.0 as u32 == WM_RBUTTONDOWN {
            let ours = ON.load(Ordering::Relaxed) && GetAsyncKeyState(VK_SHIFT.0 as i32) >= 0 && over_desktop(at);
            TAKEN.store(ours, Ordering::Relaxed);
            if ours { return LRESULT(1); }
        } else if TAKEN.swap(false, Ordering::Relaxed) {
            if let Some(Ok(tx)) = CLICKS.get().map(|t| t.lock()) { let _ = tx.send((at.x, at.y)); }
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// The window that holds the desktop's icons.
fn def_view() -> Option<HWND> {
    unsafe {
        let find = |parent| FindWindowExW(parent, None, w!("SHELLDLL_DefView"), None).ok();
        // the view moves to a WorkerW when a program such as Wallpaper Engine draws the wallpaper
        let mut view = find(FindWindowW(w!("Progman"), PCWSTR::null()).ok()?);
        let mut worker = HWND::default();
        while view.is_none() {
            worker = FindWindowExW(None, worker, w!("WorkerW"), None).ok()?;
            view = find(worker);
        }
        view
    }
}

/// Explorer's icon list, when the desktop shows icons.
fn icons() -> Option<HWND> { unsafe { FindWindowExW(def_view()?, None, w!("SysListView32"), None).ok().filter(|l| IsWindowVisible(*l).as_bool()) } }

/// An icon is at this point.
fn on_icon(p: POINT) -> bool {
    const LIST_ITEM: i32 = 0x22; // ROLE_SYSTEM_LISTITEM
    let (mut acc, mut child) = (None, VARIANT::default());
    unsafe {
        AccessibleObjectFromPoint(p, &mut acc, &mut child).is_ok()
            && acc.and_then(|a| a.get_accRole(&child).ok()).and_then(|r| i32::try_from(&r).ok()) == Some(LIST_ITEM)
    }
}

fn clicked((x, y): (i32, i32)) {
    let (p, list) = (POINT { x, y }, icons().filter(|_| !OURS.load(Ordering::Relaxed)));
    if let Some(list) = list.filter(|_| on_icon(p)) {
        // shortcut: an icon keeps Windows' menu, give it the Finder's item menu if someone shows desktop icons
        log::line("macos desktop: a right-click on an icon, handed to Windows");
        let mut c = p;
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(list, &mut c);
            let at = LPARAM(((c.y as u16 as u32) << 16 | c.x as u16 as u32) as isize);
            let _ = PostMessageW(list, WM_RBUTTONDOWN, WPARAM(2), at);
            let _ = PostMessageW(list, WM_RBUTTONUP, WPARAM(0), at);
        }
        return;
    }
    // Explorer never saw the click, so bring the desktop forward here: open panels and menus of other programs close.
    // Windows lets the program behind the last input do that, and an empty mouse event makes us that program.
    let front = unsafe {
        SendInput(&[INPUT { r#type: INPUT_MOUSE, ..Default::default() }], size_of::<INPUT>() as i32);
        FindWindowW(w!("Progman"), PCWSTR::null()).is_ok_and(|h| SetForegroundWindow(h).as_bool())
    };
    log::line(&format!("macos desktop: right-click at {x},{y}, icons {}{}", if list.is_some() { "shown" } else { "hidden" }, if front { "" } else { ", the desktop could not come forward" }));
    let look = Look::read(list.is_some());
    app::post(Box::new(move |cx| { let rows = menu(cx, look); super::shellmenu::open(cx, rows, vec!["desktop".into()], (x, y), with_windows) }));
}

// ------------------------------------------------------------------ the menu

const ORDER: [(&str, u32); 4] = [("Name", 10), ("Kind", 4), ("Date Modified", 14), ("Size", 12)];

fn goto(cx: &mut Ctx, route: &str) {
    log::line(&format!("macos desktop: opening Settings at {route}"));
    hub::set(crate::settings::GOTO, Some(route.into()));
    cx.actions.push(Action::open("settings"));
}

fn desktop() -> Option<PathBuf> { files::known(&FOLDERID_Desktop) }

/// A change to the desktop folder, off the UI thread.
fn change(what: &'static str, f: impl FnOnce(&Path) -> Result<(), String> + Send + 'static) {
    std::thread::spawn(move || {
        crate::shellapp::com();
        let r = desktop().ok_or("Windows did not name the desktop folder".to_string()).and_then(|d| f(&d));
        log::line(&format!("macos desktop: {what}: {}", r.map_or_else(|e| format!("failed: {e}"), |()| "done".into())));
    });
}

/// How the desktop shows its files now.
#[derive(Clone, Copy, Default)]
pub struct Look { pub icons: bool, px: i32, auto: bool, grid: bool }

impl Look {
    fn read(icons: bool) -> Look {
        let got = || unsafe {
            let v = view()?;
            let (mut mode, mut px) = (FOLDERVIEWMODE::default(), 0);
            v.GetViewModeAndIconSize(&mut mode, &mut px)?;
            let flags = v.GetCurrentFolderFlags()?;
            windows::core::Result::Ok(Look { icons, px, auto: flags & FWF_AUTOARRANGE.0 as u32 != 0, grid: flags & FWF_SNAPTOGRID.0 as u32 != 0 })
        };
        got().unwrap_or_else(|e| { log::line(&format!("macos desktop: Explorer did not say how it shows icons: {}", e.message())); Look { icons, ..Default::default() } })
    }
}

/// Windows' rows for the desktop follow ours.
fn with_windows(mut own: Vec<Entry>, windows: Vec<Entry>) -> Vec<Entry> {
    if windows.is_empty() { return own; }
    own.push(Entry::line());
    own.extend(windows);
    own
}

/// The menu of the empty desktop: macOS' rows in its order, with Windows' View and Refresh. Windows' other rows
/// (New, Paste, Display settings, other programs') come after them.
pub fn menu(cx: &Ctx, look: Look) -> Vec<Entry> {
    let by = |keep: bool| ORDER.iter().map(|&(label, pid)| Entry::new("", label, move |_| change("sorting", move |_| arrange(Some(pid), keep)))).collect::<Vec<_>>();
    let ours = stacks::ours(&cx.cfg);
    let in_finder = finder::on(&cx.cfg) && (ours || !look.icons);
    let wall = if coastal::selected(&cx.cfg, "wallpaperStyle") { "coastal|Scene" } else { "quick|Wallpaper & colors" };
    let size = |label: &str, px: i32| Entry::new("", label, move |_| change("icon size", move |_| with_view(|v| unsafe { v.SetViewModeAndIconSize(FVM_ICON, px) }))).check(look.px == px);
    let flag = |label: &str, bit: FOLDERFLAGS, on: bool| Entry::new("", label, move |_| change("icon layout", move |_| { let bit = bit.0 as u32; with_view(|v| unsafe { v.SetCurrentFolderFlags(bit, if on { 0 } else { bit }) }) })).check(on);
    let mut v = vec![
        Entry::new("create_new_folder", "New Folder", move |cx| match desktop().filter(|_| in_finder) {
            // files are out of sight here, so the folder is made, and named, in a Finder window
            Some(d) => finder::open_and(cx, Some(d), Cmd::NewFolder),
            None => change("new folder", |d| files::new_folder(d).map(|_| ())),
        }),
        Entry::line(),
        Entry::new("info", "Get Info", |cx| match desktop().and_then(|d| files::Item::read(&d)) {
            Some(i) => finder::panels::info(cx, i),
            None => log::line("macos desktop: no Get Info, the desktop folder can't be read"),
        }),
        Entry::new("wallpaper", "Change Wallpaper\u{2026}", move |cx| goto(cx, wall)),
        Entry::new("widgets", "Edit Widgets\u{2026}", |cx| goto(cx, "widgets|Widgets")),
        Entry::line(),
    ];
    if ours { v.extend(our_view(&cx.cfg)); } else { v.extend([
        Entry::sub("visibility", "View", vec![size("Large Icons", 96), size("Medium Icons", 48), size("Small Icons", 32), Entry::line(),
            flag("Auto Arrange Icons", FWF_AUTOARRANGE, look.auto), flag("Align Icons to Grid", FWF_SNAPTOGRID, look.grid), Entry::line(),
            Entry::new("", "Show Desktop Icons", |_| change("showing or hiding icons", |_| toggle_icons())).check(look.icons)]),
        Entry::sub("sort", "Sort By", by(true)),
        Entry::new("grid_view", "Clean Up", |_| change("clean up", |_| arrange(None, false))),
        Entry::sub("", "Clean Up By", by(false)),
        // Windows' own box for what the desktop shows
        Entry::new("tune", "Show View Options", |_| { std::thread::spawn(|| {
            let r = unsafe { ShellExecuteW(HWND::default(), w!("open"), w!("rundll32.exe"), w!("shell32.dll,Control_RunDLL desk.cpl,,0"), None, SW_SHOWNORMAL) }.0 as isize;
            log::line(&format!("macos desktop: view options {}", if r > 32 { "opened".into() } else { format!("did not open ({r})") }));
        }); }),
        Entry::new("refresh", "Refresh", |_| change("refresh", |_| with_view(|v| unsafe { v.cast::<IShellView>()?.Refresh() }))),
    ]); }
    if files::can_paste() {
        v.extend([Entry::line(), Entry::new("content_paste", "Paste Item", |_| change("paste", |d| {
            let (paths, cut) = files::pasted().ok_or("the clipboard holds no files")?;
            files::transfer(&paths, d, cut)?;
            if cut { crate::util::clipboard_set(""); }
            Ok(())
        }))]);
    }
    v
}

/// The rows for files we draw ourselves.
fn our_view(cfg: &Config) -> Vec<Entry> {
    use serde_json::json;
    let (shown, stacked, px, by) = (stacks::shown(cfg), stacks::stacked(cfg), stacks::icon_size(cfg) as i64, coastal::string(cfg, "iconSort"));
    let mut view: Vec<Entry> = stacks::SIZES.iter().map(|&(label, n)| Entry::new("", label, move |cx| stacks::set(cx, "iconSize", json!(n))).check(n == px)).collect();
    view.extend([Entry::line(), Entry::new("", "Show Desktop Icons", move |cx| stacks::set(cx, "desktopIcons", json!(!shown))).check(shown)]);
    vec![
        Entry::new("stacks", "Use Stacks", move |cx| stacks::set(cx, "stacks", json!(!stacked))).check(stacked),
        Entry::sub("sort", "Sort By", stacks::SORTS.iter().map(|&(label, key, _)| Entry::new("", label, move |cx| stacks::set(cx, "iconSort", json!(key))).check(key == by)).collect()),
        Entry::sub("visibility", "View", view),
        Entry::new("refresh", "Refresh", stacks::refresh),
    ]
}

fn with_view(f: impl FnOnce(&IFolderView2) -> windows::core::Result<()>) -> Result<(), String> { view().and_then(|v| f(&v)).map_err(|e| e.message()) }

/// What View > Show desktop icons does in Windows' own menu.
fn toggle_icons() -> Result<(), String> {
    const TOGGLE: usize = 0x7402;
    let h = def_view().ok_or("Explorer's desktop was not found")?;
    unsafe { SendMessageW(h, WM_COMMAND, WPARAM(TOGGLE), LPARAM(0)); }
    Ok(())
}

/// Explorer's view of the desktop.
pub(super) fn view() -> windows::core::Result<IFolderView2> {
    unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let mut h = 0;
        let found = all.FindWindowSW(&VARIANT::from(0), &VARIANT::default(), SWC_DESKTOP, &mut h, SWFO_NEEDDISPATCH)?; // 0: CSIDL_DESKTOP
        shell_view(&found)?.cast()
    }
}

/// The folder view of an Explorer window, a tab or the desktop.
pub(super) fn shell_view(browser: &impl Interface) -> windows::core::Result<IShellView> {
    const TOP_LEVEL: GUID = GUID::from_u128(0x4C96BE40_915C_11CF_99D3_00AA004AE837); // SID_STopLevelBrowser
    unsafe { browser.cast::<IServiceProvider>()?.QueryService::<IShellBrowser>(&TOP_LEVEL)?.QueryActiveShellView() }
}

/// Puts the icons in rows, sorted by a file property (its number in Windows' storage set). `keep`: new ones line up too.
fn arrange(by: Option<u32>, keep: bool) -> Result<(), String> {
    let go = || unsafe {
        let v = view()?;
        if let Some(pid) = by {
            // newest and largest first, as macOS sorts them
            let direction = if matches!(pid, 12 | 14) { SORT_DESCENDING } else { SORT_ASCENDING };
            v.SetSortColumns(&[SORTCOLUMN { propkey: PROPERTYKEY { fmtid: GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC), pid }, direction }])?;
        }
        let auto = FWF_AUTOARRANGE.0 as u32;
        v.SetCurrentFolderFlags(auto, auto)?;
        if !keep { v.SetCurrentFolderFlags(auto, 0)?; }
        windows::core::Result::Ok(())
    };
    go().map_err(|e| e.message())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_menu_keeps_what_windows_offers_and_greys_nothing() {
        let mut cx = Ctx::new(false);
        cx.cfg = Config::parse(r#"{"desktop":{"coastal":true}}"#);
        let ours: Vec<String> = menu(&cx, Look::default()).into_iter().filter(|e| !e.label.is_empty() && e.label != "Paste Item").map(|e| e.label).collect();
        assert_eq!(ours, ["New Folder", "Get Info", "Change Wallpaper\u{2026}", "Edit Widgets\u{2026}", "Use Stacks", "Sort By", "View", "Refresh"]);
        cx.cfg = Config::parse(r#"{"desktop":{"coastal":true,"coastalOptions":{"wallpaperStyle":"standard"}}}"#);
        let own = menu(&cx, Look { icons: true, px: 48, ..Default::default() });
        let labels = |v: &[Entry]| v.iter().filter(|e| !e.label.is_empty() && e.label != "Paste Item").map(|e| e.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels(&own), ["New Folder", "Get Info", "Change Wallpaper\u{2026}", "Edit Widgets\u{2026}", "View", "Sort By", "Clean Up", "Clean Up By", "Show View Options", "Refresh"]);
        assert!(own.iter().all(|e| e.label.is_empty() || e.run.is_some() || !e.sub.is_empty()));
        let view = &own.iter().find(|e| e.label == "View").unwrap().sub;
        assert_eq!(view.iter().filter(|e| e.checked).map(|e| e.label.as_str()).collect::<Vec<_>>(), ["Medium Icons", "Show Desktop Icons"]);
    }

    /// Reads the real desktop, changes nothing: `cargo test -- --ignored explorers_desktop`.
    #[test]
    #[ignore]
    fn explorers_desktop_view_can_be_reached() {
        crate::shellapp::com();
        assert!(unsafe { view().unwrap().GetCurrentFolderFlags() }.is_ok());
    }
}
