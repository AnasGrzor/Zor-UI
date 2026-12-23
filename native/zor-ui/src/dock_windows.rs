//! Windows taskbar candidates missing from GlazeWM, including ignored games.
use crate::glaze::GWin;
use std::{sync::{Mutex, Once}, time::Duration};
use windows::Win32::{Foundation::{BOOL, HWND, LPARAM}, Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED}, UI::WindowsAndMessaging::*};

static CACHE: Mutex<Vec<GWin>> = Mutex::new(Vec::new());
static START: Once = Once::new();

fn eligible(visible: bool, cloaked: bool, tool: bool, app: bool, owned: bool) -> bool {
    visible && !cloaked && !tool && (app || !owned)
}

fn scan() -> Vec<GWin> {
    unsafe extern "system" fn each(h: HWND, data: LPARAM) -> BOOL {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        if !eligible(IsWindowVisible(h).as_bool(), cloaked != 0,
            ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0,
            ex & WS_EX_APPWINDOW.0 != 0, GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())) { return true.into(); }
        if GetShellWindow() == h { return true.into(); }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        // our own windows are panels, except the Finder's: they stand under the Finder in the Dock
        let finder = pid == std::process::id();
        if finder && !crate::macos::finder::is_window(h.0 as isize) { return true.into(); }
        let exe = if finder { "explorer".to_string() } else { let Some(exe) = crate::playsong::exe_name(pid) else { return true.into() }; exe };
        let mut title = [0u16; 2048];
        let n = GetWindowTextW(h, &mut title).max(0) as usize;
        let out = &mut *(data.0 as *mut Vec<GWin>);
        out.push(GWin { id: format!("hwnd:{}", h.0 as isize), hwnd: h.0 as isize,
            process: exe.trim_end_matches(".exe").into(), title: String::from_utf16_lossy(&title[..n]),
            focus: GetForegroundWindow() == h, minimized: IsIconic(h).as_bool(), ..Default::default() });
        true.into()
    }
    let mut out = Vec::<GWin>::new();
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut _ as isize)); }
    out
}

pub fn windows(managed: &[GWin]) -> Vec<GWin> {
    START.call_once(|| { std::thread::spawn(|| loop {
        let found = scan();
        *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = found;
        std::thread::sleep(Duration::from_millis(500));
    }); });
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = managed.to_vec();
    for w in &*cache {
        if !out.iter().any(|m| m.hwnd == w.hwnd) { out.push(w.clone()); }
    }
    // Match GlazeWM's process spelling so ignored windows share existing pins/groups.
    for w in &mut out {
        if let Some(m) = managed.iter().find(|m| m.process.eq_ignore_ascii_case(&w.process)) {
            w.process = m.process.clone();
        }
    }
    out
}

/// Route synthetic IDs to Windows. Managed IDs retain GlazeWM workspace behavior.
pub fn command(id: &str, cmd: &str) -> bool {
    let Some(raw) = id.strip_prefix("hwnd:").and_then(|s| s.parse::<isize>().ok()) else { return false };
    let h = HWND(raw as _);
    unsafe {
        if !IsWindow(h).as_bool() { return true; }
        match cmd {
            "focus" => { if IsIconic(h).as_bool() { let _ = ShowWindowAsync(h, SW_RESTORE); } let _ = SetForegroundWindow(h); }
            "toggle-minimized" => { let _ = ShowWindowAsync(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_MINIMIZE }); }
            "close" => { let _ = PostMessageW(h, WM_CLOSE, None, None); }
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_window_scan() {
        let wins = scan();
        for w in &wins { println!("taskbar candidate: {} | {}", w.process, w.title); }
        assert!(wins.iter().all(|w| w.hwnd != 0 && w.id.starts_with("hwnd:")));
        assert!(wins.iter().enumerate().all(|(i, w)| wins[..i].iter().all(|m| m.hwnd != w.hwnd)));
    }
    #[test]
    fn taskbar_candidates_include_games_but_exclude_helpers() {
        assert!(eligible(true, false, false, false, false));
        assert!(eligible(true, false, false, true, true));
        assert!(!eligible(true, false, false, false, true));
        assert!(!eligible(true, false, true, false, false));
        assert!(!eligible(true, true, false, false, false));
        assert!(!eligible(false, false, false, true, false));
    }
}
