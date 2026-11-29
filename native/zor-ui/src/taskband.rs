//! Progress bars and badges that apps report to the taskbar through ITaskbarList3 (a download's progress, Discord's
//! unread badge). Windows sends each call as a message to the window named by the `TaskbandHWND` property of
//! Explorer's `Shell_TrayWnd`. While the dock is on, that property points at a hidden window of ours: it records each
//! window's progress and badge for the dock, then passes the message on to Explorer's own task band, so the Windows
//! taskbar keeps showing them too. Turning the dock off or quitting points the property back at Explorer.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use tiny_skia::{IntSize, Pixmap};
use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateWindowExW, DestroyIcon, EnumChildWindows, GetClassNameW, GetPropW, GetWindowThreadProcessId, IsWindow, SendMessageTimeoutW, SetPropW,
    HICON, HWND_MESSAGE, SMTO_ABORTIFHUNG, WINDOW_EX_STYLE, WINDOW_STYLE,
};

/// SetProgressValue: lp is done / total scaled to 0..=VALUE_MAX.
const SET_VALUE: u32 = 0x440;
/// SetProgressState: lp is the TBPF flags (0 none, 1 busy, 2 normal, 4 error, 8 paused).
const SET_STATE: u32 = 0x441;
/// SetOverlayIcon: lp is the badge's HICON, 0 to clear it.
const SET_BADGE: u32 = 0x44f;
const VALUE_MAX: f32 = 65534.0;
/// TBPF_INDETERMINATE: busy with no known amount done.
pub const BUSY: u32 = 1;
const NORMAL: u32 = 2;
pub const ERROR: u32 = 4;
pub const PAUSED: u32 = 8;
/// How long Explorer gets to take a passed-on message before we give up on it.
const PASS_MS: u32 = 1000;

/// What one window reported: its progress (state 0 means none) and its badge (a copy of the app's icon, 0 for none).
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Mark { pub state: u32, pub value: f32, pub badge: isize }

static MARKS: Mutex<Vec<(isize, Mark)>> = Mutex::new(vec![]);
/// Our hidden window that the property points at (0 until the first claim).
static BAND: AtomicIsize = AtomicIsize::new(0);
/// Explorer's task band (MSTaskSwWClass): where every message goes on to, and what the property goes back to.
static REAL: AtomicIsize = AtomicIsize::new(0);
/// The property points at our band (the dock is on).
static HELD: AtomicBool = AtomicBool::new(false);
/// The last thing `note` logged, so a state that lasts (no Explorer) logs once, not every guard tick.
static NOTED: Mutex<String> = Mutex::new(String::new());

fn note(s: &str) {
    let mut last = NOTED.lock().unwrap_or_else(|e| e.into_inner());
    if *last != s { crate::log::line(s); *last = s.to_string(); }
}

fn hwnd(h: isize) -> HWND { HWND(h as _) }

/// Whether `h` is our band window (its WM_USER messages go to `on_msg`).
pub fn is_band(h: HWND) -> bool { let b = BAND.load(Ordering::Relaxed); b != 0 && h.0 as isize == b }

/// Every Shell_TrayWnd: Explorer's first, then the tray library's stand-in in this process. ITaskbarList::HrInit
/// fails (E_NOTIMPL) while any of them lacks the property, and apps then drop their progress and badges, even on
/// Explorer's taskbar, so each one gets it.
fn trays() -> Vec<HWND> {
    let mut all = crate::tray::windows_of("Shell_TrayWnd", false);
    all.extend(crate::tray::ours("Shell_TrayWnd"));
    all
}

/// Points the property of every Shell_TrayWnd at `to`; returns how many it changed, or the first refusal.
fn point_all(all: &[HWND], to: isize) -> Result<usize, windows::core::Error> {
    let mut changed = 0;
    for &t in all {
        if unsafe { GetPropW(t, w!("TaskbandHWND")) }.0 as isize != to {
            unsafe { SetPropW(t, w!("TaskbandHWND"), HANDLE(to as _)) }?;
            changed += 1;
        }
    }
    Ok(changed)
}

/// Runs on the guard tick: while `want` (the dock is on) the property points at our band, otherwise at Explorer's
/// own. It is set again on any tray window that lacks it (Explorer restarted, the stand-in was just made), and
/// windows that closed are forgotten.
pub fn keep(want: bool) {
    let all = trays();
    let Some(&tray) = all.first().filter(|&&t| !crate::tray::ours("Shell_TrayWnd").contains(&t)) else {
        return note("taskband: Explorer has no taskbar window (not running?); progress bars and badges wait for it");
    };
    let mut real = REAL.load(Ordering::Relaxed);
    if real == 0 || !unsafe { IsWindow(hwnd(real)) }.as_bool() {
        let Some(r) = task_band(tray) else { return note("taskband: Explorer's taskbar has no task band (MSTaskSwWClass); progress bars and badges are off") };
        real = r;
        REAL.store(r, Ordering::Relaxed);
    }
    let to = if want {
        match band_window() { Some(b) => b, None => return note("taskband: could not create the hidden band window; progress bars and badges are off") }
    } else { real };
    match point_all(&all, to) {
        Err(e) => note(&format!("taskband: a taskbar window refused the TaskbandHWND property ({e}); some apps' progress bars and badges may not show")),
        Ok(0) => {}
        Ok(n) if want => note(&format!("taskband: apps' progress bars and badges now come to the dock ({n} of {} tray windows pointed at it); each is passed on to Explorer's task band 0x{real:x}", all.len())),
        Ok(n) => note(&format!("taskband: apps' progress bars and badges go to Explorer's task band 0x{real:x} ({n} of {} tray windows pointed at it)", all.len())),
    }
    HELD.store(want, Ordering::Relaxed);
    prune();
}

/// Points the property back at Explorer's task band (quit, restart, crash). `why` goes to the log.
pub fn release(why: &str) {
    let real = REAL.load(Ordering::Relaxed);
    if !HELD.swap(false, Ordering::Relaxed) || real == 0 { return; }
    let ok = point_all(&trays(), real).is_ok();
    note(&format!("taskband: {} Explorer's taskbar its progress bars and badges ({why})", if ok { "gave back" } else { "could not give back" }));
}

/// Explorer's MSTaskSwWClass window under `tray`.
fn task_band(tray: HWND) -> Option<isize> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::Win32::Foundation::BOOL {
        let mut name = [0u16; 32];
        let n = GetClassNameW(h, &mut name).max(0) as usize;
        if String::from_utf16_lossy(&name[..n]) == "MSTaskSwWClass" { *(l.0 as *mut isize) = h.0 as isize; return false.into(); }
        true.into()
    }
    let mut out = 0isize;
    unsafe { let _ = EnumChildWindows(tray, Some(each), LPARAM(&mut out as *mut isize as isize)); }
    (out != 0).then_some(out)
}

fn band_window() -> Option<isize> {
    let b = BAND.load(Ordering::Relaxed);
    if b != 0 { return Some(b); }
    let h = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), crate::win::CLASS, w!("zor-ui / taskband"), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, None, None) }.ok()?;
    BAND.store(h.0 as isize, Ordering::Relaxed);
    Some(h.0 as isize)
}

/// A message an app sent the task band: record it, then pass it on to Explorer's while the app still waits
/// (so the icon and any atom it names are still alive) and answer with Explorer's reply.
pub fn on_msg(msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    record(msg, wp.0 as isize, lp.0);
    let real = REAL.load(Ordering::Relaxed);
    let mut out = 0usize;
    if real != 0 && unsafe { SendMessageTimeoutW(hwnd(real), msg, wp, lp, SMTO_ABORTIFHUNG, PASS_MS, Some(&mut out)) }.0 == 0 {
        note(&format!("taskband: Explorer's task band did not take message 0x{msg:x} (hung or gone); the dock still shows it"));
    }
    LRESULT(out as isize)
}

fn state_name(s: u32) -> &'static str {
    if s == 0 { "none" } else if s & ERROR != 0 { "error" } else if s & PAUSED != 0 { "paused" } else if s & BUSY != 0 { "busy" } else { "normal" }
}

fn who(h: isize) -> String {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
    format!("window 0x{h:x} ({})", crate::playsong::exe_name(pid).unwrap_or_else(|| "?".into()))
}

fn record(msg: u32, win: isize, lp: isize) {
    if !matches!(msg, SET_VALUE | SET_STATE | SET_BADGE) { return; }
    let mut all = MARKS.lock().unwrap_or_else(|e| e.into_inner());
    let i = all.iter().position(|m| m.0 == win).unwrap_or_else(|| { all.push((win, Mark::default())); all.len() - 1 });
    let m = &mut all[i].1;
    match msg {
        SET_VALUE => {
            m.value = (lp as f32 / VALUE_MAX).clamp(0.0, 1.0);
            if m.state == 0 { m.state = NORMAL; } // as Explorer does: a value with no progress shown starts a normal bar
        }
        SET_STATE => {
            if m.state != lp as u32 { crate::log::line(&format!("taskband: {} progress {}", who(win), state_name(lp as u32))); }
            m.state = lp as u32;
        }
        SET_BADGE => {
            if m.badge != 0 { unsafe { let _ = DestroyIcon(HICON(m.badge as _)); } }
            m.badge = if lp == 0 { 0 } else { unsafe { CopyIcon(HICON(lp as _)) }.map_or(0, |c| c.0 as isize) };
            let what = if lp == 0 { "badge cleared" } else if m.badge == 0 { "sent a badge the dock could not copy; it shows none" } else { "badge set" };
            crate::log::line(&format!("taskband: {} {what}", who(win)));
        }
        _ => {}
    }
    if m.state == 0 && m.badge == 0 { all.remove(i); }
}

/// Drops windows that closed, and their badge icons.
fn prune() {
    let mut all = MARKS.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(h, m)| {
        let alive = unsafe { IsWindow(hwnd(*h)) }.as_bool();
        if !alive && m.badge != 0 { unsafe { let _ = DestroyIcon(HICON(m.badge as _)); } }
        alive
    });
}

/// What window `h` reported, if anything.
pub fn mark(h: isize) -> Option<Mark> {
    MARKS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|m| m.0 == h).map(|m| m.1.clone())
}

/// The badge icon `icon` drawn at `px` × `px`, premultiplied BGRA like every image the canvas loads (gfx::load_image).
pub fn icon_pixmap(icon: isize, px: u32) -> Option<Pixmap> {
    use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS};
    use windows::Win32::UI::WindowsAndMessaging::{DrawIconEx, DI_NORMAL};
    let side = px as i32;
    let mut v = unsafe {
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: side, biHeight: -side, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let dc = CreateCompatibleDC(None);
        let Ok(bmp) = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { let _ = DeleteDC(dc); return None };
        let old = SelectObject(dc, bmp);
        let ok = DrawIconEx(dc, 0, 0, HICON(icon as _), side, side, 0, None, DI_NORMAL).is_ok();
        let v = std::slice::from_raw_parts(bits as *const u8, (side * side * 4) as usize).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(dc);
        if !ok { return None; }
        v
    };
    fix_alpha(&mut v);
    Pixmap::from_vec(v, IntSize::from_wh(px, px)?)
}

/// Keeps GDI's premultiplied BGRA valid: an old icon with a mask and no alpha comes out all transparent, so then
/// every drawn pixel is made opaque, and no colour may exceed its alpha.
fn fix_alpha(v: &mut [u8]) {
    let masked = v.chunks(4).all(|p| p[3] == 0);
    for p in v.chunks_mut(4) {
        if masked && (p[0] | p[1] | p[2]) != 0 { p[3] = 255; }
        for c in 0..3 { p[c] = p[c].min(p[3]); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_and_badges_are_kept_per_window_until_cleared() {
        let w = 0x7777_0001;
        record(SET_STATE, w, 2);
        record(SET_VALUE, w, 0x7fff);
        let m = mark(w).unwrap();
        assert_eq!((m.state, (m.value * 100.0).round()), (2, 50.0));
        record(SET_STATE, w, 0);
        assert!(mark(w).is_none(), "no progress and no badge forgets the window");
        record(SET_VALUE, w, 0xfffe);
        assert_eq!(mark(w).map(|m| (m.state, m.value)), Some((NORMAL, 1.0)), "a value alone starts a normal bar");
        record(SET_STATE, w, 0);
    }

    #[test]
    fn state_names_follow_the_strongest_flag() {
        assert_eq!([0, 1, 2, 4, 8, 2 | 8].map(state_name), ["none", "busy", "normal", "error", "paused", "paused"]);
    }

    #[test]
    fn gdi_pixels_stay_valid_premultiplied_bgra() {
        let mut alpha = vec![10, 20, 200, 128, 0, 0, 0, 0];
        fix_alpha(&mut alpha);
        assert_eq!(alpha, [10, 20, 128, 128, 0, 0, 0, 0]);
        let mut masked = vec![10, 20, 30, 0, 0, 0, 0, 0];
        fix_alpha(&mut masked);
        assert_eq!(masked, [10, 20, 30, 255, 0, 0, 0, 0]);
    }
}
