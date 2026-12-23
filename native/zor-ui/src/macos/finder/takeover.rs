//! Turns a File Explorer window that opens on a normal folder into a Finder window. Other programs keep calling
//! Explorer ("Show in folder", a folder on the desktop), so this is what makes them look right too.

use super::files;
use crate::{conf::Config, log};
use std::{
    path::PathBuf,
    sync::{atomic::{AtomicBool, AtomicU64, Ordering}, mpsc, Mutex, Once, OnceLock},
    time::{Duration, Instant},
};
use windows::{
    core::{w, Interface, VARIANT},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::{CoCreateInstance, CLSCTX_ALL},
        UI::{Accessibility::{SetWinEventHook, HWINEVENTHOOK}, Shell::*, WindowsAndMessaging::*},
    },
};

static ON: AtomicBool = AtomicBool::new(false);
static START: Once = Once::new();
static SHOWN: OnceLock<Mutex<mpsc::Sender<isize>>> = OnceLock::new();
/// Explorer windows opening before this moment (ms) were asked for by name and stay.
static LEAVE_UNTIL: AtomicU64 = AtomicU64::new(0);
/// How long a new Explorer window gets to say which folder it shows.
const WAIT: Duration = Duration::from_millis(2500);

/// Follows the settings. The hook starts the first time it is wanted and stays idle when off.
pub fn sync(cfg: &Config) {
    let on = super::on(cfg) && cfg.get("desktop.coastalOptions.finderTakeover").as_bool() != Some(false);
    if ON.swap(on, Ordering::Relaxed) != on { log::line(&format!("finder: Explorer windows {}", if on { "open in the Finder" } else { "stay as they are" })); }
    if on { START.call_once(start); }
}

fn start() {
    let (tx, rx) = mpsc::channel::<isize>();
    let _ = SHOWN.set(Mutex::new(tx));
    std::thread::spawn(|| unsafe {
        let hook = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(shown), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        if hook.is_invalid() { return log::line("finder: Windows refused the window hook, so Explorer windows stay as they are"); }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
    });
    std::thread::spawn(move || {
        crate::shellapp::com();
        // windows that are open already are the user's; one that is shown again (a workspace switch) is not new
        let mut known: Vec<isize> = vec![];
        for (h, _) in folders() { known.push(h); }
        for h in rx {
            known.retain(|k| unsafe { IsWindow(HWND(*k as _)) }.as_bool());
            if known.contains(&h) { continue; }
            known.push(h);
            if crate::hub::now_ms() < LEAVE_UNTIL.load(Ordering::Relaxed) as f64 { log::line("finder: this Explorer window was asked for, it stays"); continue; }
            replace(h);
        }
    });
}

unsafe extern "system" fn shown(_: HWINEVENTHOOK, _: u32, h: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object != 0 || child != 0 || !ON.load(Ordering::Relaxed) { return; } // the window itself, not something in it
    let mut class = [0u16; 32];
    let n = GetClassNameW(h, &mut class).max(0) as usize;
    if String::from_utf16_lossy(&class[..n]) != "CabinetWClass" { return; }
    if let Some(Ok(tx)) = SHOWN.get().map(|t| t.lock()) { let _ = tx.send(h.0 as isize); }
}

/// "file:///C:/a%20b" as a path.
fn from_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file:///").map(String::from).or_else(|| url.strip_prefix("file://").map(|s| format!("//{s}")))?;
    let b = rest.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok())) {
            (b'%', Some(v)) => { out.push(v); i += 3; }
            (c, _) => { out.push(if c == b'/' { b'\\' } else { c }); i += 1; }
        }
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

/// Every Explorer window with its browser object.
pub(super) fn folders() -> Vec<(isize, IWebBrowser2)> {
    unsafe {
        let Ok(all) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) else { return vec![] };
        (0..all.Count().unwrap_or(0)).filter_map(|i| {
            let b: IWebBrowser2 = all.Item(&VARIANT::from(i)).ok()?.cast().ok()?;
            Some((b.HWND().ok()?.0 as isize, b))
        }).collect()
    }
}

/// What it shows and what is picked in it. None: it has not said yet. An empty place: not a normal folder.
fn showing(h: isize) -> Option<(Option<PathBuf>, Option<PathBuf>)> {
    let (_, b) = folders().into_iter().find(|f| f.0 == h)?;
    unsafe {
        let url = b.LocationURL().ok()?.to_string();
        if url.is_empty() {
            // a special folder has a name but no address
            return b.LocationName().ok().filter(|n| !n.is_empty()).map(|_| (None, None));
        }
        let dir = from_url(&url).filter(|p| p.is_dir());
        let picked = b.Document().ok().and_then(|d| d.cast::<IShellFolderViewDual>().ok()).and_then(|v| v.SelectedItems().ok())
            .and_then(|s| s.Item(&VARIANT::from(0)).ok()).and_then(|i| i.Path().ok()).map(|p| PathBuf::from(p.to_string()));
        Some((dir, picked))
    }
}

fn replace(h: isize) {
    let w = HWND(h as _);
    // out of sight while it says where it is, so nothing flashes
    unsafe { let _ = ShowWindow(w, SW_HIDE); }
    let from = Instant::now();
    let found = loop {
        if let Some(s) = showing(h) { break Some(s); }
        if from.elapsed() > WAIT || !unsafe { IsWindow(w) }.as_bool() { break None; }
        std::thread::sleep(Duration::from_millis(40));
    };
    let Some((Some(dir), mut select)) = found else {
        log::line(&format!("finder: an Explorer window stays: {}", if found.is_some() { "it shows a place the Finder has none for" } else { "it did not say what it shows" }));
        unsafe { let _ = ShowWindow(w, SW_SHOW); let _ = SetForegroundWindow(w); }
        return;
    };
    // "Show in folder" picks its file a moment after the folder is up
    let deadline = Instant::now() + Duration::from_millis(300);
    while select.is_none() && Instant::now() < deadline { std::thread::sleep(Duration::from_millis(60)); select = showing(h).and_then(|s| s.1); }
    log::line(&format!("finder: took over an Explorer window after {} ms{}", from.elapsed().as_millis(), if select.is_some() { ", with a file picked" } else { "" }));
    super::open_later(Some(dir), select, true);
    unsafe { let _ = PostMessageW(w, WM_CLOSE, WPARAM(0), LPARAM(0)); }
}

/// Opens File Explorer itself on a file or a folder.
pub fn explorer(file: Option<PathBuf>, dir: PathBuf) {
    LEAVE_UNTIL.store(crate::hub::now_ms() as u64 + 5000, Ordering::Relaxed);
    let args = match file { Some(f) => format!("/select,\"{}\"", f.display()), None if files::special(&dir) => String::new(), None => format!("\"{}\"", dir.display()) };
    std::thread::spawn(move || {
        let r = unsafe { ShellExecuteW(HWND::default(), w!("open"), w!("explorer.exe"), &windows::core::HSTRING::from(args), None, SW_SHOWNORMAL) }.0 as isize;
        log::line(&format!("finder: File Explorer {}", if r > 32 { "opened".to_string() } else { format!("did not open ({r})") }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explorer_addresses_become_paths() {
        assert_eq!(from_url("file:///C:/My%20Files/%C3%A9%23"), Some(PathBuf::from(r"C:\My Files\é#")));
        assert_eq!(from_url("file://server/share/x"), Some(PathBuf::from(r"\\server\share\x")));
        assert_eq!(from_url("file:///C:/100%"), Some(PathBuf::from(r"C:\100%")));
        assert_eq!(from_url("::{20D04FE0}"), None);
    }
}
