//! Windows' own right-click menu for the desktop, a folder or files, without showing it: `zorui.exe --bridge
//! shell-menu desktop|folder|items [paths]` prints its rows as one JSON line, then runs the row that arrives on stdin as
//! {"id", "path"}. It is a child process because the menu loads other programs' extensions, which may hang or crash.

use crate::macos::menus::{item, menu_text};
use serde_json::{json, Value};
use std::{sync::mpsc, time::{Duration, Instant}};
use windows::{
    core::{w, Interface, HSTRING, PCSTR, PSTR},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Ole::{OleFlushClipboard, OleInitialize},
        UI::{Shell::{Common::ITEMIDLIST, *}, WindowsAndMessaging::*},
    },
};

const FIRST: u32 = 1;
/// Deepest submenu read. Windows' own go two down (Send to, New).
const DEPTH: u32 = 3;

fn context_menu(kind: &str, paths: &[String], h: HWND) -> windows::core::Result<IContextMenu> {
    unsafe {
        if kind == "desktop" { return SHGetDesktopFolder()?.CreateViewObject(h); }
        let mut ids: Vec<*const ITEMIDLIST> = vec![];
        for p in paths {
            let mut id = std::ptr::null_mut();
            SHParseDisplayName(&HSTRING::from(p.as_str()), None, &mut id, 0, None)?;
            ids.push(id); // freed when this short process ends
        }
        if kind == "folder" {
            let id = *ids.first().ok_or(windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG))?;
            return SHBindToObject::<_, _, IShellFolder>(None, id, None)?.CreateViewObject(h);
        }
        SHCreateShellItemArrayFromIDLists(&ids)?.BindToHandler(None, &BHID_SFUIObject)
    }
}

/// A row's fixed name ("properties"), when its handler gives one.
fn verb(menu: &IContextMenu, id: u32) -> String {
    let mut buf = [0u16; 128];
    let ok = unsafe { menu.GetCommandString((id - FIRST) as usize, GCS_VERBW, None, PSTR(buf.as_mut_ptr() as _), buf.len() as u32 - 1) }.is_ok();
    if ok { String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)]) } else { String::new() }
}

fn rows(menu: &IContextMenu, m: HMENU, at: u32, depth: u32) -> Vec<Value> {
    // New, Send to and Open with fill in when they are about to open
    unsafe {
        if let Ok(m3) = menu.cast::<IContextMenu3>() { let _ = m3.HandleMenuMsg2(WM_INITMENUPOPUP, WPARAM(m.0 as usize), LPARAM(at as isize), None); }
        else if let Ok(m2) = menu.cast::<IContextMenu2>() { let _ = m2.HandleMenuMsg(WM_INITMENUPOPUP, WPARAM(m.0 as usize), LPARAM(at as isize)); }
    }
    let count = unsafe { GetMenuItemCount(m) }.max(0) as u32;
    let mut out: Vec<Value> = vec![];
    for i in 0..count {
        let Some((info, text)) = item(m, i) else { continue };
        if info.fType.contains(MFT_SEPARATOR) { out.push(json!({ "line": true })); continue; }
        let (label, keys) = menu_text(&text);
        if label.is_empty() { continue; }
        let sub = if info.hSubMenu.is_invalid() || depth == 0 { vec![] } else { rows(menu, info.hSubMenu, i, depth - 1) };
        if !info.hSubMenu.is_invalid() && sub.is_empty() { continue; } // it opens on nothing
        let command = sub.is_empty() && info.wID >= FIRST;
        out.push(json!({ "label": label, "keys": keys, "sub": sub, "id": info.wID, "off": info.fState.0 & MFS_DISABLED.0 != 0,
            "checked": info.fState.contains(MFS_CHECKED), "verb": if command { verb(menu, info.wID) } else { String::new() } }));
    }
    tidy(out)
}

/// No separator first, last or twice in a row.
pub fn tidy(rows: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for r in rows { if r["line"] != true || out.last().is_some_and(|l| l["line"] != true) { out.push(r); } }
    if out.last().is_some_and(|l| l["line"] == true) { out.pop(); }
    out
}

/// The number of the picked row: its labels must match, since the pick may come from an older reading with other numbers.
fn find(rows: &[Value], pick: &Value) -> Option<u32> {
    let path = pick["path"].as_array()?;
    let (last, subs) = path.split_last()?;
    let rows = subs.iter().try_fold(rows, |rows, label| rows.iter().find(|r| &r["label"] == label && r["sub"].as_array().is_some_and(|s| !s.is_empty()))?["sub"].as_array().map(Vec::as_slice))?;
    let same: Vec<&Value> = rows.iter().filter(|r| &r["label"] == last && r["off"] != true).collect();
    same.iter().find(|r| r["id"] == pick["id"]).or(same.first())?["id"].as_u64().map(|i| i as u32).filter(|i| *i >= FIRST)
}

fn pump() {
    let mut m = MSG::default();
    unsafe { while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); } }
}

pub fn cli(args: &[String]) -> i32 {
    let fail = |what: &str, e: windows::core::Error| { println!("{}", json!({ "error": format!("{what}: {}", e.message()) })); 1 };
    unsafe {
        if let Err(e) = OleInitialize(None) { return fail("OLE", e); }
        let h = match CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!("Zor UI / shell menu"), WS_POPUP, 0, 0, 0, 0, None, None, None, None) { Ok(h) => h, Err(e) => return fail("window", e) }; // never shown
        let menu = match context_menu(args.first().map_or("", String::as_str), args.get(1..).unwrap_or_default(), h) { Ok(m) => m, Err(e) => return fail("no menu", e) };
        let Ok(popup) = CreatePopupMenu() else { return 1 };
        if let Err(e) = menu.QueryContextMenu(popup, 0, FIRST, 0x7FFF, CMF_NORMAL) { return fail("Windows built no menu", e); }
        let all = rows(&menu, popup, 0, DEPTH);
        println!("{}", json!({ "rows": &all }));

        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || { let mut s = String::new(); let _ = std::io::stdin().read_line(&mut s); let _ = tx.send(serde_json::from_str::<Value>(&s).ok()); });
        let pick = loop {
            pump();
            match rx.recv_timeout(Duration::from_millis(15)) { Ok(p) => break p, Err(mpsc::RecvTimeoutError::Timeout) => {} Err(_) => break None }
        };
        let Some(pick) = pick else { return 0 }; // the menu closed without a pick
        let Some(id) = find(&all, &pick) else { println!("{}", json!({ "error": "that row is gone" })); return 1 };
        let _ = SetForegroundWindow(h); // so what it opens comes forward
        let n = (id - FIRST) as usize;
        let dir = args.get(1).map(|p| std::path::Path::new(p)).and_then(|p| if args[0] == "folder" { Some(p) } else { p.parent() }).map(|p| p.to_path_buf())
            .or_else(|| crate::macos::finder::files::known(&FOLDERID_Desktop));
        let dir_w = HSTRING::from(dir.as_deref().unwrap_or(std::path::Path::new("")).as_os_str());
        let dir_a = std::ffi::CString::new(dir_w.to_string()).unwrap_or_default();
        let info = CMINVOKECOMMANDINFOEX { cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32, fMask: SEE_MASK_UNICODE | SEE_MASK_NOASYNC, hwnd: h, lpVerb: PCSTR(n as _), lpVerbW: windows::core::PCWSTR(n as _),
            lpDirectory: PCSTR(dir_a.as_ptr() as _), lpDirectoryW: windows::core::PCWSTR(dir_w.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
        let r = menu.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
        println!("{}", match &r { Ok(()) => json!({ "ran": true }), Err(e) => json!({ "error": format!("Windows refused it: {}", e.message()) }) });
        // a copy must outlive this process, and boxes such as Properties live on its threads
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until || own_window() { pump(); std::thread::sleep(Duration::from_millis(15)); }
        let _ = OleFlushClipboard();
        i32::from(r.is_err())
    }
}

/// This process still shows a window.
fn own_window() -> bool {
    use windows::Win32::Foundation::BOOL;
    unsafe extern "system" fn each(h: HWND, found: LPARAM) -> BOOL {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == std::process::id() && IsWindowVisible(h).as_bool() { *(found.0 as *mut bool) = true; return BOOL(0); }
        BOOL(1)
    }
    let mut found = false;
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut bool as isize)); }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pick_is_found_by_its_labels_even_when_the_numbers_moved() {
        let v = [json!({ "label": "Open", "id": 4, "sub": [] }), json!({ "label": "New", "id": 0, "sub": [{ "label": "Folder", "id": 9, "sub": [] }, { "label": "Folder", "id": 7, "sub": [] }] })];
        assert_eq!(find(&v, &json!({ "id": 7, "path": ["New", "Folder"] })), Some(7));
        assert_eq!(find(&v, &json!({ "id": 2, "path": ["New", "Folder"] })), Some(9));
        assert_eq!(find(&v, &json!({ "id": 4, "path": ["Delete"] })), None, "never another row with that number");
    }

    #[test]
    fn separators_only_stand_between_rows() {
        let (l, a) = (json!({ "line": true }), json!({ "label": "a" }));
        assert_eq!(tidy(vec![l.clone(), a.clone(), l.clone(), l.clone(), a.clone(), l.clone()]), [a.clone(), l, a]);
    }
}
