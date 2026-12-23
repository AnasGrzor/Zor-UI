//! Quick Look (Space) for a file picked in File Explorer or on the desktop. The keyboard hook reports Space; a worker
//! asks Explorer over COM which file is picked, and moves the pick when an arrow is pressed in the preview.

use super::{files::Item, panels::{self, From}, takeover};
use crate::{app, conf::Config, log, macos::desktop};
use std::{path::PathBuf, sync::{atomic::{AtomicBool, Ordering}, mpsc, Mutex, OnceLock}};
use windows::Win32::{
    Foundation::{HWND, RECT},
    System::Com::CoTaskMemFree,
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT},
        Shell::*,
        WindowsAndMessaging::*,
    },
};

enum Ask { Look(isize), Step(isize, u32) }

static ON: AtomicBool = AtomicBool::new(false);
static TX: OnceLock<Mutex<mpsc::Sender<Ask>>> = OnceLock::new();
static KEYS: Mutex<Keys> = Mutex::new(Keys { space: false, letter: None });
/// Explorer picks files by typed name and forgets the letters after this long. A Space before that is part of the name.
const TYPING_MS: u32 = 1000;
/// How far an arrow looks for the next row or column before it takes the next file.
const REACH: usize = 64;

/// Follows the settings.
pub fn sync(cfg: &Config) {
    let on = cfg.bool("native.quick-look");
    if ON.swap(on, Ordering::Relaxed) != on { log::line(&format!("quick look: Space in File Explorer {}", if on { "previews the picked file" } else { "is left alone" })); }
    if on {
        TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || { crate::shellapp::com(); for a in rx { match a { Ask::Look(v) => look(v), Ask::Step(v, vk) => step(v, vk) } } });
            Mutex::new(tx)
        });
    }
}

fn ask(a: Ask) { if let Some(Ok(tx)) = TX.get().map(|t| t.lock()) { let _ = tx.send(a); } }

/// An arrow key in the preview of a file from this view.
pub(super) fn arrow(view: isize, vk: u32) { ask(Ask::Step(view, vk)); }

// ------------------------------------------------------------------ the key

struct Keys { space: bool, letter: Option<u32> }

impl Keys {
    /// True for a Space that asks for a preview: pressed alone, not held down, not part of a typed name. `now` is in ms.
    fn event(&mut self, down: bool, vk: u32, mods: bool, now: u32) -> bool {
        if vk != 0x20 {
            if down && !mods && matches!(vk, 0x30..=0x5A | 0x60..=0x6F | 0xBA..=0xDF) { self.letter = Some(now); }
            return false;
        }
        let repeat = std::mem::replace(&mut self.space, down);
        down && !repeat && !mods && self.letter.is_none_or(|t| now.wrapping_sub(t) >= TYPING_MS)
    }
}

/// Every key press and release on the PC, from the keyboard hook. It only looks: Explorer still gets the key.
pub fn key(down: bool, vk: u32, now: u32) {
    if !ON.load(Ordering::Relaxed) { return; }
    let held = |k: i32| unsafe { GetAsyncKeyState(k) < 0 };
    let mods = [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|k| held(k.0 as i32)) || vk == 0x20 && held(VK_SHIFT.0 as i32);
    let Ok(mut k) = KEYS.try_lock() else { return };
    if k.event(down, vk, mods, now) { if let Some(v) = file_list() { ask(Ask::Look(v)); } }
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 32];
    let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// The folder view whose file list has the keyboard. None: another program, or a text field (a rename, the search box).
fn file_list() -> Option<isize> {
    unsafe {
        let front = GetForegroundWindow();
        if !matches!(class_of(front).as_str(), "CabinetWClass" | "Progman" | "WorkerW") { return None; }
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(GetWindowThreadProcessId(front, None), &mut info).ok()?;
        let list = info.hwndFocus;
        if !matches!(class_of(list).as_str(), "DirectUIHWND" | "SysListView32") || !IsWindowVisible(list).as_bool() { return None; }
        let view = GetParent(list).ok()?;
        (class_of(view) == "SHELLDLL_DefView").then_some(view.0 as isize)
    }
}

// ------------------------------------------------------------------ Explorer

/// The view behind a window handle. Every tab of a window has its own.
fn view(h: isize) -> Option<IFolderView2> {
    use windows::core::Interface;
    let ours = |v: &IShellView| unsafe { v.GetWindow() }.is_ok_and(|w| w.0 as isize == h);
    takeover::folders().iter().filter_map(|(_, b)| desktop::shell_view(b).ok()).find(ours)
        .or_else(|| desktop::view().ok()?.cast::<IShellView>().ok().filter(ours))?.cast().ok()
}

fn item(i: &IShellItem) -> Option<Item> {
    let p = unsafe {
        let name = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let p = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as _));
        PathBuf::from(p?)
    };
    Item::read(&p)
}

fn look(h: isize) {
    let Some(v) = view(h) else { return log::line("quick look: Explorer did not give the folder it shows") };
    let Ok(first) = (unsafe { v.GetSelection(false).and_then(|s| s.GetItemAt(0)) }) else { return log::line("quick look: Space with no file picked") };
    let Some(i) = item(&first) else { return log::line("quick look: the picked item is not a file on a disk, nothing to preview") };
    // on the monitor the folder is on
    let mut r = RECT::default();
    let at = unsafe { GetWindowRect(HWND(h as _), &mut r) }.is_ok().then(|| ((r.left + r.right) / 2, (r.top + r.bottom) / 2));
    app::post(Box::new(move |cx| panels::quick(cx, i, From::Explorer(h), at)));
}

fn step(h: isize, vk: u32) {
    let Some(v) = view(h) else { return log::line("quick look: the folder is gone, the arrow does nothing") };
    let place = |i: usize| unsafe {
        let id = IFolderView::Item(&v, i as i32).ok()?;
        let p = v.GetItemPosition(id).ok();
        CoTaskMemFree(Some(id as _));
        p.map(|p| (p.x, p.y))
    };
    let (Ok(n), Ok(mut at)) = (unsafe { v.ItemCount(SVGIO_ALLVIEW) }.map(|n| n as usize), unsafe { v.GetFocusedItem() }.map(|i| i.max(0) as usize)) else {
        return log::line("quick look: Explorer did not say which file is picked, the arrow does nothing");
    };
    // things that are not files on a disk (Recycle Bin on the desktop) are passed over
    while let Some(to) = next(at, n, vk, &place) {
        at = to;
        let Some(i) = unsafe { v.GetItem::<IShellItem>(to as i32) }.ok().and_then(|i| item(&i)) else { continue };
        if let Err(e) = unsafe { v.SelectItem(to as i32, (SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0) as u32) } {
            log::line(&format!("quick look: Explorer did not move its pick: {}", e.message()));
        }
        return app::post(Box::new(move |cx| panels::show(cx, i)));
    }
    log::line(&format!("quick look: no file that way from {} of {n}", at + 1));
}

/// The file an arrow key goes to from file `at` of `n`: the nearest one in the same column (up, down) or row (left,
/// right), else the one before or after it. None: there is no other in that direction.
fn next(at: usize, n: usize, vk: u32, place: &impl Fn(usize) -> Option<(i32, i32)>) -> Option<usize> {
    let back = matches!(vk, 0x25 | 0x26);
    let go = |k: usize| if back { at.checked_sub(k) } else { Some(at + k).filter(|i| *i < n) };
    let line = |i| place(i).map(|p| if matches!(vk, 0x26 | 0x28) { p.0 } else { p.1 });
    let here = line(at);
    (1..=REACH).map_while(go).find(|i| here.is_some() && line(*i) == here).or_else(|| go(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_alone_previews_but_not_when_held_or_typed_in_a_name() {
        let mut k = Keys { space: false, letter: None };
        assert!(k.event(true, 0x20, false, 5000));
        assert!(!k.event(true, 0x20, false, 5500), "held down");
        assert!(!k.event(false, 0x20, false, 5600));
        assert!(!k.event(true, 0x20, true, 5700), "Ctrl+Space");
        k.event(false, 0x20, false, 5710);
        k.event(true, b'N' as u32, false, 6000);
        assert!(!k.event(true, 0x20, false, 6300), "a name being typed");
        k.event(false, 0x20, false, 6350);
        assert!(k.event(true, 0x20, false, 7001));
        k.event(false, 0x20, false, 7010);
        k.event(true, 0x87, false, 7020); // the F24 our own windows tap to come forward
        k.event(true, b'C' as u32, true, 7030);
        assert!(k.event(true, 0x20, false, 7100));
    }

    #[test]
    fn arrows_follow_rows_columns_and_lists() {
        let (left, up, right, down) = (0x25, 0x26, 0x27, 0x28);
        // 3 across, 8 files
        let grid = |i: usize| Some((i as i32 % 3 * 100, i as i32 / 3 * 100));
        assert_eq!((next(1, 8, down, &grid), next(4, 8, up, &grid), next(1, 8, right, &grid), next(1, 8, left, &grid)), (Some(4), Some(1), Some(2), Some(0)));
        // the desktop fills columns first, 4 down
        let desk = |i: usize| Some((i as i32 / 4 * 100, i as i32 % 4 * 100));
        assert_eq!((next(1, 8, down, &desk), next(1, 8, right, &desk), next(5, 8, left, &desk)), (Some(2), Some(5), Some(1)));
        let list = |i: usize| Some((0, i as i32 * 20));
        assert_eq!((next(1, 3, down, &list), next(2, 3, down, &list), next(0, 3, up, &list)), (Some(2), None, None));
        // Explorer gave no positions
        assert_eq!(next(1, 3, down, &|_| None), Some(2));
    }

    /// Steps through a real Explorer window: open one on a folder of files, then `cargo test -- --ignored steps_through --nocapture`.
    #[test]
    #[ignore]
    fn steps_through_a_real_explorer_window() {
        crate::shellapp::com();
        let t = std::time::Instant::now();
        let all = takeover::folders();
        println!("{} windows after {:?}", all.len(), t.elapsed());
        let h = unsafe { desktop::shell_view(&all.first().expect("an Explorer window").1).unwrap().GetWindow() }.unwrap().0 as isize;
        let v = view(h).expect("the view of that window");
        println!("view after {:?}", t.elapsed());
        unsafe {
            println!("count {:?} focused {:?}", v.ItemCount(SVGIO_ALLVIEW), v.GetFocusedItem());
            for i in 0..v.ItemCount(SVGIO_ALLVIEW).unwrap().min(6) {
                let id = IFolderView::Item(&v, i);
                println!("{i}: at {:?}, item {:?}", id.map(|id| v.GetItemPosition(id)), v.GetItem::<IShellItem>(i).map(|x| item(&x).map(|i| i.name)));
            }
        }
        println!("done after {:?}", t.elapsed());
    }
}
