//! The app dock (dock.html, dock.js): a bottom app bar per monitor with the pinned apps, then every other app that has
//! a window. Icons are PNGs the bridge's `app-icons` writes into the pack's icons folder.

use crate::{
    app::{self, Action, App, Ctx},
    bar, taskband,
    conf::{self, Config},
    gfx::{alpha, txt, Align, Canvas, Gfx, Pixmap, R},
    glaze::{self, GWin},
    hub, log,
    menu::Item,
    peek, proc, shellapp, ui,
    win::{Btn, Input, Phase, View, Win, Z},
};
mod mac;
pub use mac::{app_tile, art_px, coastal_preview_height, fills_square, paint_coastal_preview};

use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
    sync::{atomic::{AtomicU32, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, POINT, RECT},
        UI::{
            Input::KeyboardAndMouse::{keybd_event, GetAsyncKeyState, GetKeyState, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_CONTROL, VK_D, VK_LBUTTON, VK_LWIN, VK_SHIFT},
            Shell::ShellExecuteW,
            WindowsAndMessaging::{FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetShellWindow, GetWindowRect, GetWindowThreadProcessId, RegisterShellHookWindow, RegisterWindowMessageW, SW_SHOWNORMAL},
        },
    },
};

/// How the dock looks, from config dock.style / iconSize / radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look { pub icon: f32, pub item: f32, pub h: f32, pub gap: f32, pub radius: f32, pub plain: bool }

/// "hug": the pill 4 px from the edge. "float": the pill 12 px from it. "plain": a square strip along the whole edge.
pub fn look(cfg: &Config) -> Look {
    let icon = cfg.get("dock.iconSize").as_f64().unwrap_or(30.0).clamp(20.0, 56.0) as f32;
    let item = icon + 14.0;
    let (gap, plain) = match cfg.str("dock.style") { "float" => (12.0, false), "plain" => (0.0, true), _ => (4.0, false) };
    let radius = if plain { 0.0 } else { cfg.get("dock.radius").as_f64().unwrap_or(30.0).clamp(0.0, 40.0) as f32 };
    Look { icon, item, h: item + 14.0 + gap + 2.0, gap, radius, plain }
}

fn desktop_look(cx: &Ctx) -> Look {
    if coastal_style(cx) {
        coastal_look(&cx.cfg)
    } else {
        look(&cx.cfg)
    }
}

pub fn coastal_look(cfg: &Config) -> Look {
    use crate::desk::coastal::number;
    let icon = number(cfg, "dockSize", 48.0, 20.0, 96.0);
    let item = icon + 2.0;
    let gap = number(cfg, "dockGap", 6.0, 0.0, 24.0);
    let radius = number(cfg, "dockRadius", 24.0, 0.0, 36.0);
    Look { icon, item, h: item + gap + 16.0 + mac::headroom(icon, coastal_magnification(cfg)), gap, radius, plain: false }
}

pub fn coastal_magnification(cfg: &Config) -> f32 {
    crate::desk::coastal::number(cfg, "dockMagnification", 0.5, 0.0, 1.0)
}

fn coastal_blur_radius(cfg: &Config, scale: f32) -> usize {
    (crate::desk::coastal::number(cfg, "dockBlur", 16.0, 0.0, 28.0) * scale).round() as usize
}

fn coastal_opacity(cfg: &Config) -> f32 { crate::desk::coastal::number(cfg, "dockOpacity", 1.0, 0.0, 1.0) }

pub fn paint_coastal_shelf(c: &mut Canvas, cfg: &Config, r: R, radius: f32, night: bool, right: bool) {
    use crate::{anim::mix, desk::coastal::tint};
    let opacity = coastal_opacity(cfg);
    // Liquid Glass: mostly the blurred wallpaper, a little lighter by day and darker by night
    let fill = tint(cfg, "dockTint", if night { 0xFF20242E } else { 0xFFF4F7FA });
    let (lit, shade) = (alpha(mix(fill, 0xFFFFFFFF, 0.12), opacity * 0.34), alpha(fill, opacity * 0.42));
    c.gradient_rect(r, radius, lit, shade, right);
    c.outline(r, radius, 1.0, alpha(0xFFFFFFFF, opacity * if night { 0.28 } else { 0.60 }));
    let inner = R::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0);
    c.outline(inner, (radius - 1.0).max(0.0), 1.0, alpha(0xFF000000, opacity * 0.08));
}

/// Original Windows utility tiles, shared with the Settings preview.
fn paint_coastal_tile(c: &mut Canvas, name: &str, at: (f32, f32), side: f32, opacity: f32) {
    if side <= 1.0 { return; }
    let r = R::new(at.0 - side / 2.0, at.1 - side / 2.0, side, side);
    let radius = side * 0.24;
    let (from, to, ink, symbol) = match name {
        "explorer" => (0xFF91D8FA, 0xFF267BBD, 0xFFF1FCFF, Some("folder")),
        "notepad" => (0xFFFBF4DF, 0xFFE0B874, 0xFF2F2A33, Some("description")),
        "calc" | "calculatorapp" => (0xFF576583, 0xFF20293B, 0xFFE4EDFF, Some("calculate")),
        "systemsettings" => (0xFFCED5E1, 0xFF7A899E, 0xFF202E47, Some("settings")),
        _ => (0xFF819EBE, 0xFF3C597B, 0xFFFFFFFF, None),
    };
    c.rect(R::new(r.x, r.y + 2.0, side, side), radius, alpha(0xFF10192A, opacity * 0.42));
    c.gradient_rect(r, radius, alpha(from, opacity), alpha(to, opacity), false);
    c.outline(r, radius, 0.8, alpha(0xFFFFFFFF, opacity * 0.34));
    if let Some(symbol) = symbol {
        c.icon(symbol, r, crate::gfx::ico(side * 0.59, true), alpha(ink, opacity));
    } else {
        let letter: String = label(name).chars().next().into_iter().collect();
        c.text(&letter, r, txt(side * 0.46, 650), alpha(ink, opacity), Align::Center);
    }
}

fn coastal_running_dot(c: &mut Canvas, at: (f32, f32), night: bool, opacity: f32) {
    c.circle(at.0, at.1, 2.0, alpha(if night { 0xD9FFFFFF } else { 0xBF000000 }, opacity));
}

fn paint_coastal_blur(c: &mut Canvas, cfg: &Config, shelf: R, radius: f32, image: &Pixmap, at: R) {
    c.clip_round(shelf, radius, |c| c.image(image, at, coastal_opacity(cfg)));
}

pub fn enabled(cx: &Ctx) -> bool {
    cx.native("dock") && match cx.cfg.str("dock.visibility") {
        "on" => true,
        "off" => false,
        _ if cx.cfg.bool("desktop.coastal") => crate::desk::coastal::on(&cx.cfg, "dock"),
        _ => cx.cfg.bool("dock.enabled"),
    }
}

pub fn on_right(cx: &Ctx) -> bool {
    let position = cx.cfg.str("dock.position");
    if matches!(position, "bottom" | "right") { return position == "right"; }
    let side = if cx.cfg.bool("desktop.coastal") {
        crate::desk::coastal::string(&cx.cfg, "dockEdge")
    } else {
        cx.cfg.str("dock.side")
    };
    side == "right"
}

const PINS: &str = "dock.pinned";

pub(crate) fn coastal_style(cx: &Ctx) -> bool {
    crate::desk::coastal::selected(&cx.cfg, "dockStyle")
}

pub(crate) fn pin_list(cfg: &Config) -> &Value {
    let shared = cfg.get(PINS);
    if shared.is_array() { return shared; }
    let legacy = cfg.get("desktop.coastalPins");
    if legacy.is_array() { return legacy; }
    static STARTERS: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
        let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        json!([
            {"name": "explorer", "path": format!(r"{windows}\explorer.exe")},
            {"name": "notepad", "path": format!(r"{windows}\System32\notepad.exe")},
            {"name": "calc", "path": format!(r"{windows}\System32\calc.exe")},
            {"name": "SystemSettings", "path": "ms-settings:"}
        ])
    });
    &STARTERS
}
/// The pinned apps as this dock shows them.
fn pins(cx: &Ctx) -> Value { if coastal_style(cx) { mac::pins(pin_list(&cx.cfg)) } else { pin_list(&cx.cfg).clone() } }

/// Room kept free at each end of the edge when the dock is full.
const EDGE_ROOM: f32 = 16.0;
/// The smallest a slot gets when many apps share the dock.
const MIN_ITEM: f32 = 26.0;
/// The show-desktop strip at the dock's far end, as on the taskbar.
const DESK_W: f32 = 10.0;
/// The tray button and the clock, shown on the dock when there is no native bar to hold them.
const TRAY_W: f32 = 26.0;
const CLOCK_W: f32 = 54.0;
/// The clock's length on a side dock, where it is two short lines.
const CLOCK_W_SIDE: f32 = 40.0;
/// Gap between the icons and each edge item.
const EXTRA_GAP: f32 = 4.0;
/// Hit ids of the edge items, past any slot.
const DESK_ID: u32 = 900;
const TRAY_ID: u32 = 901;
const CLOCK_ID: u32 = 902;
/// How long a dragged file (or anything dragged) rests on an app before its window comes forward.
const DRAG_RAISE: Duration = Duration::from_millis(700);

/// The edge items' length along the dock: the show-desktop strip, plus the tray and clock when `clock`.
pub fn extras_len(clock: bool, side: bool) -> f32 {
    EXTRA_GAP + DESK_W + if clock { TRAY_W + EXTRA_GAP + if side { CLOCK_W_SIDE } else { CLOCK_W } + EXTRA_GAP } else { 0.0 }
}

/// Shrinks the slots so `n` of them (with the separator and `extra`) fit in `avail`, as the taskbar does once it is
/// full; never below MIN_ITEM.
pub fn fit(k: Look, n: usize, sep: bool, extra: f32, avail: f32) -> Look {
    let fixed = (n.max(1) - 1) as f32 * 4.0 + if sep { 9.0 } else { 0.0 } + 14.0 + extra;
    if n == 0 || n as f32 * k.item + fixed <= avail { return k; }
    let item = ((avail - fixed) / n as f32).clamp(MIN_ITEM, k.item);
    Look { item, icon: k.icon * item / k.item, ..k }
}

/// The docks' (window handle, monitor rect) so a config change can close them.
static CUR: Mutex<Vec<(isize, [i32; 7])>> = Mutex::new(Vec::new());

/// One dock button: an app and its windows.
#[derive(Debug, PartialEq)]
pub struct Group { pub name: String, pub pinned: bool, pub wins: Vec<(String, bool)> }

/// apps() in dock.js: pinned apps first (in pinned order), then the other apps with a window.
pub fn groups(pinned: &[String], wins: &[GWin]) -> Vec<Group> {
    let mut v: Vec<Group> = pinned.iter().map(|n| Group { name: n.clone(), pinned: true, wins: vec![] }).collect();
    for w in wins.iter().filter(|w| !w.process.is_empty()) {
        let key = group_of(w);
        let i = v.iter().position(|g| g.name == key).unwrap_or_else(|| { v.push(Group { name: key, pinned: false, wins: vec![] }); v.len() - 1 });
        v[i].wins.push((w.id.clone(), w.focus));
    }
    v
}

/// The dock slot a window goes in: its process, or "app:<AUMID>" for a window the taskbar shows as an app of its
/// own (an installed web app, a browser profile, a Store app hosted by ApplicationFrameHost).
pub fn group_of(w: &GWin) -> String {
    match shellapp::window_aumid(w.hwnd) {
        Some(a) if shellapp::splits(&w.process, &a) => format!("app:{a}"),
        _ => w.process.clone(),
    }
}

/// A slot's name for people: an app's Start-menu name, or the process's pretty name.
pub fn label(name: &str) -> String {
    match name.strip_prefix("app:") {
        Some(a) => shellapp::aumid_name(a).unwrap_or_else(|| a.rsplit(['!', '.']).next().unwrap_or(a).to_string()),
        None => bar::pretty_app(name),
    }
}

/// A slot's icon at `px` × `px`: an app's Start-menu icon, or the PNG `app-icons` wrote for the process.
pub fn app_icon(g: &Gfx, name: &str, px: u32) -> Option<Pixmap> {
    match name.strip_prefix("app:") {
        Some(a) => shellapp::aumid_icon(a, px),
        None => g.load_image(&conf::pack_dir().join("icons").join(format!("{name}.png")), px, px),
    }
}

/// Puts the docks back on top of the other always-on-top windows as one slides in, as the taskbar does: a window that
/// turned topmost later (or one Windows raised) would otherwise cover it.
fn raise_docks() {
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE};
    // `sync` holds this lock while a new dock paints for the first time, and a new dock is on top already
    let Ok(docks) = CUR.try_lock() else { return };
    for &(h, _) in docks.iter() {
        unsafe { let _ = SetWindowPos(HWND(h as _), HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    }
}

fn task_manager() {
    // ShellExecute, not Command: Task Manager asks for admin in its manifest, and only the shell shows that prompt
    let r = unsafe { ShellExecuteW(HWND::default(), w!("open"), w!("taskmgr.exe"), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) }.0 as isize;
    log::line(&if r > 32 { "dock: opened Task Manager".to_string() } else { format!("dock: could not open Task Manager (ShellExecute returned {r})") });
}

/// Ends the processes behind `hwnds` (End task): no chance to save, as on the taskbar. zorui itself is never ended.
fn end_task(name: &str, hwnds: &[isize]) {
    use windows::Win32::{Foundation::CloseHandle, System::Threading::{GetCurrentProcessId, OpenProcess, TerminateProcess, PROCESS_TERMINATE}, UI::WindowsAndMessaging::GetWindowThreadProcessId};
    let mut pids: Vec<u32> = hwnds.iter().map(|&h| { let mut p = 0; unsafe { GetWindowThreadProcessId(HWND(h as _), Some(&mut p)) }; p }).filter(|&p| p != 0).collect();
    pids.sort_unstable();
    pids.dedup();
    if pids.is_empty() { return log::line(&format!("dock: End task on {name}: no process found for its windows")); }
    for pid in pids {
        if pid == unsafe { GetCurrentProcessId() } { log::line("dock: End task skipped zorui itself"); continue; }
        let ok = unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) }.is_ok_and(|h| { let ok = unsafe { TerminateProcess(h, 1) }.is_ok(); unsafe { let _ = CloseHandle(h); } ok });
        log::line(&format!("dock: End task on {name}: process {pid} {}", if ok { "ended" } else { "could not be ended (elevated or protected)" }));
    }
}

/// The window a click focuses: the one after the focused one (clicking again cycles).
pub fn next_window(wins: &[(String, bool)]) -> Option<&str> {
    let at = wins.iter().position(|w| w.1).map_or(0, |i| i + 1);
    wins.get(at % wins.len().max(1)).map(|w| w.0.as_str())
}

/// What a left click (or the slot's hotkey) does to an app.
#[derive(Debug, PartialEq)]
pub enum Click { Focus(String), Minimize(String), Launch }

/// One window that already has focus: minimize it, as the taskbar does. Several: cycle them. None: start the app.
pub fn click(wins: &[(String, bool)]) -> Click {
    match wins {
        [(id, true)] => Click::Minimize(id.clone()),
        _ => next_window(wins).map_or(Click::Launch, |w| Click::Focus(w.to_string())),
    }
}

/// Apps started from the dock that have no new window yet: name, when, and its window count then.
/// Shared by every monitor's dock and the slot hotkeys, so each dock pulses the icon.
static LAUNCHING: Mutex<Vec<(String, Instant, usize)>> = Mutex::new(Vec::new());
/// How long the icon pulses before the launch counts as failed.
const LAUNCH_WAIT: Duration = Duration::from_secs(10);

/// Drops the launches whose app has a new window, or that waited too long (logged). `now_wins`: an app's window count now.
fn settle_launches(now_wins: impl Fn(&str) -> usize) {
    let Ok(mut l) = LAUNCHING.lock() else { return };
    l.retain(|(name, at, before)| {
        let n = now_wins(name);
        if n > *before { log::line(&format!("dock: {name} opened a window {} ms after launch", at.elapsed().as_millis())); return false; }
        if at.elapsed() < LAUNCH_WAIT { return true; }
        log::line(&format!("dock: {name} was launched but showed no new window within {} s", LAUNCH_WAIT.as_secs()));
        false
    });
}

/// The exe that starts `name`: its pinned path, else the path its running process came from (`app-icons`).
fn exe_for(cx: &Ctx, name: &str, seen: Option<String>) -> Option<String> {
    let list = pins(cx);
    let pinned = list.as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).and_then(|p| p["path"].as_str()).map(crate::bridge::sys::current_exe_path);
    pinned.or(seen).filter(|p| !p.is_empty())
}

/// Starts `name` (another window when it already runs) and pulses its icon until a new window shows.
fn launch(name: &str, exe: Option<String>, wins_now: usize, why: &str) { launch_as(name, exe, wins_now, why, false) }

/// `launch`, as administrator when `admin` (Ctrl+Shift+click, as on the taskbar: Windows asks first).
fn launch_as(name: &str, exe: Option<String>, wins_now: usize, why: &str, admin: bool) {
    if name == mac::FINDER {
        log::line(&format!("dock: a new Finder window ({why})"));
        return crate::macos::finder::open_later(None, None, true); // File Explorer when the Finder is off
    }
    let Some(exe) = exe else { return log::line(&format!("dock: can't start {name} ({why}), no exe path known (elevated app?)")) };
    log::line(&format!("dock: starting {name} ({why}){}: {exe}", if admin { " as administrator" } else { "" }));
    if let Ok(mut l) = LAUNCHING.lock() { l.retain(|x| x.0 != name); l.push((name.to_string(), Instant::now(), wins_now)); }
    let name = name.to_string();
    std::thread::spawn(move || {
        let ok = if admin {
            let f: Vec<u16> = exe.encode_utf16().chain(Some(0)).collect();
            unsafe { ShellExecuteW(HWND::default(), w!("runas"), PCWSTR(f.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) }.0 as isize > 32
        } else { crate::bridge::sys::shell_open(&exe) };
        if !ok { log::line(&format!("dock: Windows didn't start {name} from {exe}{}", if admin { " (the admin prompt was refused, or it failed)" } else { "" })) }
    });
}

/// A left click on an app, or its slot hotkey: focus / cycle, minimize, or start it.
fn activate(cx: &Ctx, g: &Group, seen_exe: Option<String>) {
    match click(&g.wins) {
        Click::Focus(w) => {
            let min = cx.wm.windows.iter().any(|x| x.id == w && x.minimized);
            log::line(&format!("dock: focusing {} window {w}{} ({} windows)", g.name, if min { ", restoring it" } else { "" }, g.wins.len()));
            glaze::focus(&w, min);
        }
        Click::Minimize(w) => { log::line(&format!("dock: minimizing {} (its only window had focus)", g.name)); glaze::command_on(&w, "toggle-minimized"); }
        Click::Launch => launch(&g.name, exe_for(cx, &g.name, seen_exe), 0, "click"),
    }
}

/// The slot hotkeys (keybinds dock-1 … dock-9): app `n` (from 1) on the dock, as if clicked.
pub fn activate_slot(cx: &Ctx, n: usize) {
    let list = groups(&Dock::pinned(cx), &crate::dock_windows::windows(&cx.wm.windows));
    match n.checked_sub(1).and_then(|i| list.get(i)) {
        Some(g) => { log::line(&format!("dock: hotkey {n} -> {}", g.name)); activate(cx, g, None); }
        None => log::line(&format!("dock: hotkey {n} ignored, the dock has {} apps", list.len())),
    }
}

/// The new-window hotkeys (keybinds dock-new-1 … dock-new-9): another window of app `n`, as Shift+click does.
pub fn launch_slot(cx: &Ctx, n: usize) {
    let list = groups(&Dock::pinned(cx), &crate::dock_windows::windows(&cx.wm.windows));
    match n.checked_sub(1).and_then(|i| list.get(i)) {
        Some(g) => launch(&g.name, exe_for(cx, &g.name, None), g.wins.len(), &format!("hotkey Shift+{n}")),
        None => log::line(&format!("dock: new-window hotkey {n} ignored, the dock has {} apps", list.len())),
    }
}

/// Windows asking for attention (FlashWindow), and since when, from the shell hook. A window drops out when it
/// gets focus or closes.
static FLASH: Mutex<Vec<(isize, Instant)>> = Mutex::new(Vec::new());
/// The shell hook's message id (RegisterWindowMessage "SHELLHOOK"), 0 until a dock registers.
static SHELL_MSG: AtomicU32 = AtomicU32::new(0);
/// How long a flashing icon pulses before it stays lit (as on the taskbar).
const FLASH_PULSE: Duration = Duration::from_secs(3);

pub fn is_shell_msg(msg: u32) -> bool { let m = SHELL_MSG.load(Ordering::Relaxed); m != 0 && msg == m }

/// A shell hook message: a window flashing for attention (HSHELL_FLASH), or one taking focus or closing.
pub fn shell_event(code: usize, hwnd: isize) {
    const FLASHED: usize = 0x8006; // HSHELL_FLASH
    const ACTIVATED: [usize; 2] = [4, 0x8004]; // HSHELL_WINDOWACTIVATED, HSHELL_RUDEAPPACTIVATED
    const DESTROYED: usize = 2; // HSHELL_WINDOWDESTROYED
    let Ok(mut f) = FLASH.lock() else { return };
    if code == FLASHED {
        if f.iter().any(|x| x.0 == hwnd) { return; }
        log::line(&format!("dock: window {hwnd:#x} asks for attention, its dock icon flashes"));
        f.push((hwnd, Instant::now()));
        app::post(Box::new(|_| {}));
    } else if ACTIVATED.contains(&code) || code == DESTROYED {
        let Some(i) = f.iter().position(|x| x.0 == hwnd) else { return };
        f.remove(i);
        log::line(&format!("dock: window {hwnd:#x} {}, its icon stops flashing", if code == DESTROYED { "closed" } else { "got focus" }));
    }
}

/// The flashing windows, minus any that has focus now (dropped for good).
fn flashing(wins: &[GWin]) -> Vec<(isize, Instant)> {
    let Ok(mut f) = FLASH.lock() else { return vec![] };
    f.retain(|x| !wins.iter().any(|w| w.focus && w.hwnd == x.0));
    f.clone()
}

/// A flashing icon's highlight `secs` after the flash began: 1.5 pulses a second for FLASH_PULSE, then steady.
pub fn flash_alpha(secs: f32) -> f32 {
    if secs >= FLASH_PULSE.as_secs_f32() { return 0.45; }
    0.2 + 0.4 * (1.0 - (secs * std::f32::consts::TAU * 1.5).cos()) / 2.0
}

/// Per-icon motion, eased toward its target every frame: its offset along the dock (CSS px), and 0..1 for how
/// grown (pop-in), lifted (hover), pressed and focused it is; `bar` is the indicator's length.
#[derive(Clone, Copy)]
struct Mo { at: f32, grow: f32, lift: f32, press: f32, bar: f32, focus: f32, prog: f32, badge: f32 }

/// Gap between the ends of an icon's tile and its progress bar.
const PROG_INSET: f32 = 8.0;
/// A badge's size (an app's unread count, from ITaskbarList3::SetOverlayIcon).
const BADGE: f32 = 16.0;
/// Width of the moving piece of a busy progress bar, as a share of the bar.
const BUSY_PART: f32 = 0.35;

/// How fast the dock's motion settles, as a rate (1/s): about a quarter of the way left per 16 ms frame.
const EASE_RATE: f32 = 16.0;
/// How long the pointer rests on a running app before its window previews open.
const PEEK_DWELL: Duration = Duration::from_millis(400);

/// Moves `x` toward `to` by share `k`; true while it still has more than `eps` to go.
fn ease(x: &mut f32, to: f32, k: f32, eps: f32) -> bool {
    if (to - *x).abs() <= eps { *x = to; return false; }
    *x += (to - *x) * k;
    true
}

/// Each icon's offset along the dock from the first (CSS px): `item` and a 4 px gap each, and the 9 px
/// separator before index `sep`.
pub fn offsets(n: usize, sep: Option<usize>, item: f32) -> Vec<f32> {
    (0..n).map(|j| j as f32 * (item + 4.0) + if sep.is_some_and(|s| j >= s) { 9.0 } else { 0.0 }).collect()
}

/// The order the icons show in while icon `held` is dragged to pinned slot `to` (counted before the move):
/// lifted out and put back there. Not over the pinned slots: unchanged.
pub fn shown_order(n: usize, held: Option<usize>, to: Option<usize>) -> Vec<usize> {
    let mut v: Vec<usize> = (0..n).collect();
    if let (Some(h), Some(to)) = (held, to) {
        if h < n { v.remove(h); v.insert(if h < to { to - 1 } else { to }.min(v.len()), h); }
    }
    v
}

/// A window title for the right-click menu: at most `max` characters, the app's name when the title is empty.
pub fn menu_title(title: &str, app: &str, max: usize) -> String {
    let t = title.trim();
    if t.is_empty() { return label(app); }
    if t.chars().count() <= max { return t.to_string(); }
    format!("{}…", t.chars().take(max - 1).collect::<String>())
}

/// Most windows the right-click menu lists one by one.
/// shortcut: the rest are left out of the list (Close all still closes them), add a "more" row if someone has more.
const MENU_WINDOWS: usize = 10;
/// Longest window title in the right-click menu, in characters.
const MENU_TITLE: usize = 44;

/// config dock.pinned after pinning / unpinning `name` (None: can't pin, no exe path known).
pub fn repinned(pinned: &Value, name: &str, exe: Option<&str>) -> Option<Value> {
    let list: Vec<Value> = pinned.as_array().cloned().unwrap_or_default();
    let kept: Vec<Value> = list.iter().filter(|p| p["name"] != name).cloned().collect();
    if kept.len() != list.len() { return Some(Value::Array(kept)); }
    let mut kept = kept;
    kept.push(json!({ "name": name, "path": exe? }));
    Some(Value::Array(kept))
}

/// config dock.pinned after dragging `name` to pinned slot `to` (counted in the list before the move).
/// An unpinned app gets pinned there. None: nothing changes, or it can't be pinned (no exe path known).
pub fn reordered(pinned: &Value, name: &str, to: usize, exe: Option<&str>) -> Option<Value> {
    let mut list: Vec<Value> = pinned.as_array().cloned().unwrap_or_default();
    let to = to.min(list.len());
    match list.iter().position(|p| p["name"] == name) {
        Some(from) => {
            let to = if from < to { to - 1 } else { to }; // its own slot is gone once it's lifted out
            if to == from { return None; }
            let p = list.remove(from);
            list.insert(to, p);
        }
        None => list.insert(to, json!({ "name": name, "path": exe? })),
    }
    Some(Value::Array(list))
}

/// Where a drop at `pos` (along the dock) lands among the pinned slots, from their (start, end) spans.
/// None: past the pinned slots, among the running apps, whose order config doesn't keep.
pub fn drop_slot(pinned: &[(f32, f32)], pos: f32) -> Option<usize> {
    let &(_, end) = pinned.last()?;
    if pos > end + 4.0 { return None; } // the 4 px gap after the last pinned slot still counts
    Some(pinned.iter().filter(|s| (s.0 + s.1) / 2.0 < pos).count())
}

/// A press on a dock icon that may become a drag: the app, the press point and the pointer now.
struct Held { name: String, at: (f32, f32), now: (f32, f32), moved: bool }

/// How far the pointer moves before a press becomes a drag, in px.
const DRAG_START: f32 = 5.0;

/// Where "Dock settings" lands: the Bar page, Desktop section, the Dock switch.
const SETTINGS_GOTO: &str = "bar|Desktop|Dock";

#[derive(Default)]
struct Shared {
    /// app -> exe path (from app-icons), for pinning.
    exes: HashMap<String, String>,
    asked: HashSet<String>,
    /// Bumped when new icon files may exist.
    stamp: u64,
}

enum WallpaperSource {
    Coastal(Weak<Pixmap>),
    Desktop(std::path::PathBuf, std::time::SystemTime),
}

impl WallpaperSource {
    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Coastal(a), Self::Coastal(b)) => a.ptr_eq(b),
            (Self::Desktop(a, a_stamp), Self::Desktop(b, b_stamp)) => a == b && a_stamp == b_stamp,
            _ => false,
        }
    }
}

struct ShelfWallpaper {
    source: WallpaperSource,
    rect: tiny_skia::IntRect,
    radius: usize,
    blurred: Option<Pixmap>,
}

pub struct Dock {
    /// The monitor's left, top, right, bottom in physical px.
    mon: [i32; 4],
    /// Docked to the right edge instead of the bottom (config dock.side).
    right: bool,
    sh: Arc<Mutex<Shared>>,
    icons: HashMap<String, (u64, u32, Option<Pixmap>)>,
    /// Badge icons drawn to pixmaps, by icon handle and size.
    badges: HashMap<(isize, u32), Option<Pixmap>>,
    /// Group names by hit id (filled by paint).
    slots: Vec<String>,
    wins: Vec<GWin>,
    /// The hovered spot id (1 + slot), from `Input::Hover`.
    hover: u32,
    /// Each slot's rect and tooltip text (filled by paint).
    tips: Vec<(R, String)>,
    /// Auto-hide: the dock is drawn only while the pointer is at the bottom edge (or on the dock, plus a short grace).
    up: Cell<bool>,
    last_hit: Cell<Option<Instant>>,
    /// Foreground changes can put another topmost window above a hovered dock.
    foreground: Cell<isize>,
    /// The icon being pressed or dragged.
    held: Option<Held>,
    /// A drag just ended: the click that follows the release isn't a click.
    dropped: bool,
    /// The pinned slots' spans along the dock (filled by paint), for `drop_slot`.
    pinned_spans: Vec<(f32, f32)>,
    /// Motion: each icon's, how far the dock has slid in (0..1), the pill's length now, the last frame, and
    /// whether anything still moves (`SMOOTH` frames until it settles).
    mo: HashMap<String, Mo>,
    show: f32,
    span: f32,
    last: Option<Instant>,
    moving: Cell<bool>,
    /// When this dock opened its right-click menu: it stays up while the menu is open.
    menu_at: Cell<Option<Instant>>,
    /// The spot the pointer rests on, and since when (window previews wait PEEK_DWELL).
    hover_at: Option<(u32, Instant)>,
    /// Something dragged from elsewhere rests on slot `.0` since `.1`; `.2`: its window was brought forward.
    drag_over: Option<(usize, Instant, bool)>,
    /// The tray button's rect and the canvas scale (filled by paint), to hang the tray flyout from it.
    tray_rect: Cell<R>,
    scale: Cell<f32>,
    wallpaper: Option<ShelfWallpaper>,
    desktop_wallpaper: Option<(u64, Option<std::path::PathBuf>)>,
    /// The macOS dock: the pointer's place along the shelf, how far icons have swelled for it (0..1), and whether
    /// this dock is one (its idle frames are free, since `key` watches the pointer).
    pointer: f32,
    swell: f32,
    mac: Cell<bool>,
}

/// When the dock shows by itself: with the pointer at its edge only, also over the desktop, or always.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reveal { Edge, Desktop, Always }
impl Reveal {
    fn parse(s: &str) -> Reveal { match s { "always" => Reveal::Always, "desktop" => Reveal::Desktop, _ => Reveal::Edge } }
}

/// The macOS dock that is always up keeps its strip of the screen: maximized and tiled windows end above it.
fn reserves(cx: &Ctx) -> bool {
    let show = Some(cx.cfg.str("dock.show")).filter(|s| !s.is_empty()).unwrap_or(if cx.cfg.bool("desktop.coastal") { crate::desk::coastal::string(&cx.cfg, "dockMode") } else { "" });
    coastal_style(cx) && Reveal::parse(show) == Reveal::Always
}

/// The macOS dock takes the place of the Windows taskbar.
pub fn replaces_taskbar(cx: &Ctx) -> bool { enabled(cx) && coastal_style(cx) }

/// Physical monitor bounds and this dock's DPI define both reveal and hover.
fn pointer_in_zone(mon: [i32; 4], right: bool, up: bool, h: f32, scale: f32, x: i32, y: i32) -> bool {
    let [l, t, r, b] = mon;
    let zone = if up { (h * scale).ceil() as i32 + 4 } else { 2 };
    x >= l && x < r && y >= t && y < b
        && if right { x >= r - zone } else { y >= b - zone }
}

fn desktop_foreground(hwnd: HWND) -> bool {
    if hwnd == unsafe { GetShellWindow() } { return true; }
    let mut name = [0u16; 32];
    let n = unsafe { GetClassNameW(hwnd, &mut name) }.max(0) as usize;
    matches!(String::from_utf16_lossy(&name[..n]).as_str(), "Progman" | "WorkerW")
}

fn covers_shelf(hwnd: HWND, origin: (i32, i32), shelf: R, scale: f32) -> bool {
    let mut window = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut window) }.is_err() { return false; }
    let left = origin.0 as f32 + shelf.x * scale;
    let top = origin.1 as f32 + shelf.y * scale;
    left < window.right as f32 && left + shelf.w * scale > window.left as f32
        && top < window.bottom as f32 && top + shelf.h * scale > window.top as f32
}

impl Dock {
    pub fn new(mon: [i32; 4], right: bool) -> Dock {
        Dock { mon, right, sh: Default::default(), icons: HashMap::new(), slots: vec![], wins: vec![], hover: 0, tips: vec![], up: Cell::new(false), last_hit: Cell::new(None), foreground: Cell::new(0), held: None, dropped: false, pinned_spans: vec![],
            mo: HashMap::new(), show: 0.0, span: 0.0, last: None, moving: Cell::new(false), menu_at: Cell::new(None), hover_at: None, badges: HashMap::new(), drag_over: None, tray_rect: Cell::new(R::default()), scale: Cell::new(1.0), wallpaper: None, desktop_wallpaper: None, pointer: 0.0, swell: 0.0, mac: Cell::new(false) }
    }

    pub fn for_render(mon: [i32; 4], right: bool) -> Dock {
        let dock = Self::new(mon, right);
        dock.up.set(true);
        dock
    }

    /// The exe path `app-icons` found for a running app.
    fn seen_exe(&self, name: &str) -> Option<String> {
        if let Some(a) = name.strip_prefix("app:") { return Some(format!(r"shell:AppsFolder\{a}")); } // starts, and pins, like a Start-menu tile
        self.sh.lock().ok().and_then(|s| s.exes.get(name).cloned())
    }

    /// The dock window's top-left on screen (physical px), as `sync` places it.
    fn origin(&self, h: f32, scale: f32) -> (i32, i32) {
        let e = (h * scale).round() as i32;
        let [l, t, r, b] = self.mon;
        if self.right { (r - e, t) } else { (l, b - e) }
    }

    fn paint_wallpaper_blur(&mut self, c: &mut Canvas, cx: &Ctx, shelf: R, look: &Look) {
        let radius = coastal_blur_radius(&cx.cfg, c.scale);
        if radius == 0 || coastal_opacity(&cx.cfg) == 0.0 {
            self.wallpaper = None;
            return;
        }
        let [l, t, r, b] = self.mon;
        let center = (l + (r - l) / 2, t + (b - t) / 2);
        let (x, y) = self.origin(look.h, c.scale);
        let w = (c.w * c.scale).round() as u32;
        let h = (c.h * c.scale).round() as u32;
        // An app covering the shelf should keep showing through the glass.
        let foreground = HWND(self.foreground.get() as _);
        if !foreground.is_invalid() && !desktop_foreground(foreground) && covers_shelf(foreground, (x, y), shelf, c.scale) { return; }
        let coastal = crate::desk::coastal::wallpaper_frame(center.0, center.1);
        let source = if let Some((_, image)) = &coastal {
            WallpaperSource::Coastal(Rc::downgrade(image))
        } else {
            if self.desktop_wallpaper.as_ref().is_none_or(|(version, _)| *version != cx.ver) {
                let path = cx.theme.monitor_wallpaper().or_else(|| cx.state.v["image"].as_str())
                    .filter(|path| !path.is_empty()).map(String::from)
                    .or_else(crate::agent::readback::wallpaper_now).map(std::path::PathBuf::from);
                self.desktop_wallpaper = Some((cx.ver, path));
            }
            let desktop = self.desktop_wallpaper.as_ref().and_then(|(_, path)| path.as_ref())
                .and_then(|path| std::fs::metadata(path).ok()?.modified().ok().map(|stamp| (path, stamp)));
            let Some((path, stamp)) = desktop else {
                if self.wallpaper.take().is_some() { log::line("dock: wallpaper unavailable, using translucent shelf"); }
                return;
            };
            WallpaperSource::Desktop(path.clone(), stamp)
        };
        let Some(rect) = tiny_skia::IntRect::from_xywh(x, y, w, h) else { return };
        if self.wallpaper.as_ref().is_none_or(|old| !old.source.matches(&source) || old.rect != rect || old.radius != radius) {
            let blurred = if let Some((bounds, image)) = coastal {
                tiny_skia::IntRect::from_xywh(x - bounds.left, y - bounds.top, w, h)
                    .and_then(|area| crate::glass::blur_region(&image, area, radius))
            } else if let WallpaperSource::Desktop(path, _) = &source {
                let (monitors, _) = crate::util::monitors();
                let monitor = monitors.into_iter().find(|m| (m.left..m.right).contains(&center.0) && (m.top..m.bottom).contains(&center.1))
                    .map_or((l, t, r, b), |m| (m.left, m.top, m.right, m.bottom));
                crate::glass::backdrop(c.g, path, monitor, (x, y, w, h)).and_then(|band| {
                    let area = tiny_skia::IntRect::from_xywh(0, 0, w, h)?;
                    crate::glass::blur_region(&band, area, radius)
                })
            } else { None };
            if blurred.is_some() { log::line(&format!("dock: blurred wallpaper ({radius}px, {w}x{h} band)")); }
            else { log::line("dock: could not sample wallpaper, using translucent shelf"); }
            self.wallpaper = Some(ShelfWallpaper { source, rect, radius, blurred });
        }
        if let Some(blurred) = self.wallpaper.as_ref().and_then(|cache| cache.blurred.as_ref()) {
            paint_coastal_blur(c, &cx.cfg, shelf, look.radius, blurred, R::default());
        }
    }

    /// The position along the dock: x on the bottom edge, y on the right edge.
    fn along(&self, (x, y): (f32, f32)) -> f32 { if self.right { y } else { x } }

    /// The pinned slot a drag would land on now. None: no drag, or over the running apps.
    fn drag_target(&self) -> Option<usize> {
        let h = self.held.as_ref().filter(|h| h.moved)?;
        drop_slot(&self.pinned_spans, self.along(h.now))
    }

    /// Ends a drag: writes the new dock.pinned order, or logs why the drop changed nothing.
    fn drop_held(&mut self, cx: &Ctx) {
        let mac = coastal_style(cx);
        let to = self.drag_target().map(|t| if mac { t.max(1) } else { t }); // the Finder stays first
        let Some(h) = self.held.take().filter(|h| h.moved) else { return };
        self.dropped = true;
        let Some(to) = to else { return log::line(&format!("dock: drop of {} ignored, it landed among the running apps", h.name)) };
        let exe = self.sh.lock().ok().and_then(|s| s.exes.get(&h.name).cloned());
        let Some(list) = reordered(&pins(cx), &h.name, to, exe.as_deref()) else {
            return log::line(&format!("dock: drop of {} at slot {to} changed nothing (same place, or no exe path to pin it)", h.name));
        };
        log::line(&format!("dock: moved {} to slot {to}, pinned order now {}", h.name, list.as_array().map_or(0, |a| a.len())));
        let cfg = Config(cx.cfg.0.clone());
        std::thread::spawn(move || { proc::bridge(&cfg, "config-set", &[PINS, &list.to_string()]); }); // reloads config.json
    }

    /// Updates `up` from the pointer: reveal at the monitor's bottom (or right) 2 px, stay up while over the dock.
    fn track(&self, h: f32, reveal: Reveal) -> bool {
        let mut p = POINT::default();
        let on = unsafe { GetCursorPos(&mut p) }.is_ok()
            && pointer_in_zone(self.mon, self.right, self.up.get(), h, self.scale.get(), p.x, p.y);
        // its own menu (a moment to open, then while its window exists) and its window previews keep it up too
        let menu = self.menu_at.get().is_some_and(|t| t.elapsed() < Duration::from_millis(500) || unsafe { FindWindowW(crate::win::CLASS, w!("Zor UI / menu")) }.is_ok_and(|h| !h.is_invalid()));
        if !menu && self.menu_at.get().is_some() { self.menu_at.set(None); log::line("dock: its menu closed, the dock may hide again"); }
        let hit = on || self.held.is_some() || menu || peek::showing(self.mon).is_some(); // a drag keeps the dock up
        if hit { self.last_hit.set(Some(Instant::now())); }
        let foreground = unsafe { GetForegroundWindow() };
        let desktop = match reveal {
            Reveal::Edge => false,
            Reveal::Desktop => desktop_foreground(foreground),
            // a full-screen app has the display to itself, as on macOS
            Reveal::Always => crate::buddy::fullscreen_monitor().is_none_or(|m| (m.left, m.top) != (self.mon[0], self.mon[1])),
        };
        let up = desktop || hit || self.last_hit.get().is_some_and(|t| t.elapsed() < Duration::from_millis(400));
        let changed = self.foreground.replace(foreground.0 as isize) != foreground.0 as isize;
        // Restore z-order after launch/restore/minimize without taking focus, or
        // raising over our own menus and previews. Cursor presence, not focus,
        // decides whether the dock remains visible.
        if up && !self.up.get() { raise_docks(); }
        else if on && changed && !menu && peek::showing(self.mon).is_none() {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(foreground, Some(&mut pid)); }
            if pid != 0 && pid != std::process::id() {
                log::line("dock: app focus changed under the pointer; keeping dock above it");
                raise_docks();
            }
        }
        self.up.set(up);
        up
    }

    fn pinned(cx: &Ctx) -> Vec<String> {
        pins(cx).as_array().map(|a| a.iter().filter_map(|p| p["name"].as_str().map(String::from)).collect()).unwrap_or_default()
    }

    /// Asks the bridge for icons of apps not asked about yet (one call for the batch).
    fn want_icons(&self, cx: &Ctx, names: &[String]) {
        let Ok(mut s) = self.sh.lock() else { return };
        let missing: Vec<String> = names.iter().filter(|n| !n.starts_with("app:") && s.asked.insert((*n).clone())).cloned().collect();
        if missing.is_empty() { return; }
        let (cfg, sh) = (Config(cx.cfg.0.clone()), self.sh.clone());
        std::thread::spawn(move || {
            let args: Vec<&str> = missing.iter().map(String::as_str).collect();
            let r = proc::bridge(&cfg, "app-icons", &args);
            if let (Ok(mut s), Some(e)) = (sh.lock(), r["exes"].as_object()) {
                for (k, v) in e { if let Some(p) = v.as_str() { s.exes.insert(k.clone(), p.to_string()); } }
                s.stamp += 1;
            }
            app::post(Box::new(|_| {}));
        });
    }

    fn icon(&mut self, g: &Gfx, name: &str, px: u32) -> Option<Pixmap> {
        let stamp = self.sh.lock().map_or(0, |s| s.stamp);
        if self.icons.get(name).is_none_or(|e| e.0 != stamp || e.1 != px) {
            self.icons.insert(name.to_string(), (stamp, px, app_icon(g, name, px)));
        }
        self.icons.get(name).and_then(|e| e.2.clone())
    }

    /// An app's icon (or its first letter) centred on `at`, `icon` px at `size` times, at `opacity`.
    #[allow(clippy::too_many_arguments)]
    fn draw_icon(&mut self, c: &mut Canvas, cx: &Ctx, name: &str, at: (f32, f32), icon: f32, size: f32, opacity: f32) {
        let t = &cx.theme;
        match self.icon(c.g, name, (icon * c.scale).round() as u32) {
            Some(p) => c.image_centered(&p, at.0, at.1, size, opacity),
            None => {
                let r = icon / 2.0 * size;
                c.circle(at.0, at.1, r, alpha(t.c("tertiaryContainer"), opacity));
                let letter: String = label(name).chars().next().into_iter().collect();
                c.text(&letter, R::new(at.0 - r, at.1 - r, 2.0 * r, 2.0 * r), txt(14.0 * size, 600), alpha(t.c("onTertiaryContainer"), opacity), Align::Center);
            }
        }
    }

    /// While something dragged from another window (a file, text) rests on an app for DRAG_RAISE, that app's window
    /// comes forward, as on the taskbar, so the drop can land in it. A press on the dock itself is a dock drag instead.
    fn drag_hover(&mut self, list: &[Group], cx: &Ctx, scale: f32, h: f32) {
        let dragging = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0 && self.held.is_none();
        let mut p = POINT::default();
        if !dragging || unsafe { GetCursorPos(&mut p) }.is_err() { self.drag_over = None; return; }
        let (ox, oy) = self.origin(h, scale);
        let (x, y) = ((p.x - ox) as f32 / scale, (p.y - oy) as f32 / scale);
        // off the icons the drag keeps its state: coming back to the same app doesn't raise it again
        let Some(i) = self.tips.iter().position(|(r, _)| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h) else { return };
        match self.drag_over {
            Some((j, _, _)) if j != i => self.drag_over = Some((i, Instant::now(), false)),
            None => self.drag_over = Some((i, Instant::now(), false)),
            Some((_, since, false)) if since.elapsed() >= DRAG_RAISE => {
                self.drag_over = Some((i, since, true));
                let Some(g) = list.get(i) else { return };
                let Some((w, _)) = g.wins.first() else { return log::line(&format!("dock: a drag rests on {} but it has no window to bring forward", g.name)) };
                let min = cx.wm.windows.iter().any(|x| &x.id == w && x.minimized);
                log::line(&format!("dock: a drag rests on {}, bringing its window forward", g.name));
                glaze::focus(w, min);
            }
            _ => {}
        }
        self.moving.set(true); // keep polling the pointer at 16 ms while the drag lasts
    }

    /// The AppID an app's jump list is kept under (its own AUMID, a window's, or the one Windows derives from its
    /// exe), and its exe for the tasks.
    fn jump_key(&self, cx: &Ctx, name: &str) -> Option<(String, Option<String>)> {
        let exe = exe_for(cx, name, self.seen_exe(name)).filter(|e| !e.starts_with("shell:"));
        let all: &[GWin] = if self.wins.is_empty() { &crate::dock_windows::windows(&cx.wm.windows) } else { &self.wins };
        let aumid = name.strip_prefix("app:").map(String::from)
            .or_else(|| all.iter().filter(|w| group_of(w) == name).find_map(|w| shellapp::window_aumid(w.hwnd)))
            .or_else(|| exe.as_deref().map(shellapp::implicit_appid))?;
        Some((aumid, exe))
    }

    /// Files dropped on an app open in it (its exe gets them as arguments, as the taskbar does).
    fn drop_files(&mut self, id: u32, paths: &[std::path::PathBuf], cx: &Ctx) {
        if id == mac::TRASH_ID { return mac::throw_away(paths); }
        let Some(name) = self.slots.get((id as usize).wrapping_sub(1)).cloned() else {
            return log::line(&format!("dock: {} file(s) dropped beside the apps, ignored", paths.len()));
        };
        let Some(exe) = exe_for(cx, &name, self.seen_exe(&name)).filter(|e| !e.starts_with("shell:")) else {
            return log::line(&format!("dock: {} file(s) dropped on {name}, but its program path is unknown, so they can't open in it", paths.len()));
        };
        for f in paths {
            let r = unsafe { ShellExecuteW(HWND::default(), w!("open"), &windows::core::HSTRING::from(exe.as_str()), &windows::core::HSTRING::from(format!("\"{}\"", f.display())), PCWSTR::null(), SW_SHOWNORMAL) }.0 as isize;
            log::line(&format!("dock: dropped {} on {name}: {}", f.display(), if r > 32 { "opening it there".to_string() } else { format!("Windows refused ({r})") }));
        }
    }

    /// The edge items: show desktop (Win+D, as the taskbar's corner), the tray flyout, the notifications.
    fn edge_click(&mut self, id: u32, cx: &mut Ctx) {
        match id {
            mac::TRASH_ID => { log::line("dock: opening the Trash"); mac::open_trash(); }
            DESK_ID => {
                log::line("dock: show desktop (Win+D)");
                unsafe { // injected keys: zorui's own key hook lets them pass to Windows
                    keybd_event(VK_LWIN.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
                    keybd_event(VK_D.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
                    keybd_event(VK_D.0 as u8, 0, KEYEVENTF_KEYUP, 0);
                    keybd_event(VK_LWIN.0 as u8, 0, KEYEVENTF_KEYUP, 0);
                }
            }
            TRAY_ID => {
                let r = self.tray_rect.get();
                let (ox, oy) = self.origin(desktop_look(cx).h, self.scale.get());
                let s = self.scale.get();
                let at = if self.right { (ox + (r.x * s) as i32, oy + ((r.y + r.h / 2.0) * s) as i32) } else { (ox + ((r.x + r.w / 2.0) * s) as i32, oy + (r.y * s) as i32 - 4) };
                log::line("dock: opening the tray flyout");
                cx.actions.push(Action::Open { name: "tray-flyout".into(), mon: Some((self.mon[0], self.mon[1])), at: Some(at), pill: None });
            }
            _ => { log::line("dock: clock -> notifications"); cx.actions.push(Action::open("sidebar-right")); }
        }
    }

    fn items(&self, cx: &Ctx) -> Vec<Group> {
        let wins: &[GWin] = if self.wins.is_empty() { &crate::dock_windows::windows(&cx.wm.windows) } else { &self.wins };
        groups(&Self::pinned(cx), wins)
    }
}

/// Tooltip of a dock slot: the app name, plus the window count when it has several.
fn tip(g: &Group) -> String {
    let name = label(&g.name);
    if g.wins.len() > 1 { format!("{name} ({} windows)", g.wins.len()) } else { name }
}

/// The dock pill inside a window of `cw` x `ch`: centred along the edge, 4 px in from it.
/// Returns the pill and the length of the icons inside it (a plain strip is longer than its icons).
fn pill_rect(right: bool, cw: f32, ch: f32, n: usize, sep: bool, k: &Look, extra: f32) -> (R, f32) {
    let len = n as f32 * k.item + (n as f32 - 1.0) * 4.0 + if sep { 5.0 + 4.0 } else { 0.0 } + 12.0 + 2.0 + extra;
    let thick = k.item + 14.0;
    let r = if right {
        let (y, l) = if k.plain { (0.0, ch) } else { (((ch - len) / 2.0).round(), len) };
        R::new(cw - k.gap - thick, y, thick, l)
    } else {
        let (x, l) = if k.plain { (0.0, cw) } else { (((cw - len) / 2.0).round(), len) };
        R::new(x, k.h - k.gap - thick, l, thick)
    };
    (r, len)
}

impl View for Dock {
    fn size(&self, _: &Gfx, cx: &Ctx, scale: f32) -> (f32, f32) {
        let [l, t, r, b] = self.mon;
        let h = desktop_look(cx).h;
        if self.right { (h, (b - t) as f32 / scale) } else { ((r - l) as f32 / scale, h) }
    }

    fn key(&self, cx: &Ctx) -> String {
        let mac = coastal_style(cx);
        self.mac.set(mac);
        let preset = cx.cfg.bool("desktop.coastal").then(|| crate::desk::coastal::string(&cx.cfg, "dockMode")).unwrap_or("edge");
        let show = Some(cx.cfg.str("dock.show")).filter(|s| !s.is_empty()).unwrap_or(preset);
        let look = desktop_look(cx);
        // the room above a macOS shelf is for swelled icons: the pointer there doesn't call the dock
        let h = if mac { look.item + 14.0 + look.gap } else { look.h };
        let up = self.track(h, Reveal::parse(show));
        if !mac { return format!("{up}:false"); }
        // a pointer moving over the shelf starts the frames
        let mut p = POINT::default();
        let over = up && unsafe { GetCursorPos(&mut p) }.is_ok() && pointer_in_zone(self.mon, self.right, true, look.h, self.scale.get(), p.x, p.y);
        format!("{up}:{}:{}:{:?}", crate::desk::coastal::night(cx), mac::trash_full(), over.then_some(if self.right { p.y } else { p.x }))
    }

    /// `SMOOTH` frames while something moves, 50 ms while up (hover dwell, clock). Hidden and still: no paints, only `poll_ms`.
    fn frame_ms(&self) -> u32 { if self.moving.get() { crate::win::SMOOTH } else if self.mac.get() { 0 } else if self.up.get() || self.show > 0.0 { 50 } else { 0 } }

    /// The hidden dock checks the pointer for the reveal; `key` (track) changes when it arrives, and that repaints.
    fn poll_ms(&self) -> u32 { 50 }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        #[cfg(debug_assertions)]
        if std::env::var_os("ZORUI_SAMPLE").is_some() { self.up.set(true); // `--render` has no GlazeWM: made-up windows
            let w = |id: &str, p: &str, f: bool| GWin { id: id.into(), process: p.into(), focus: f, ..Default::default() };
            self.wins = vec![w("1", "msedge", false), w("2", "Code", true), w("3", "Code", false), w("4", "WindowsTerminal", false)];
        }
        if coastal_style(cx) { return self.paint_mac(c, cx); }
        let t = &cx.theme;
        let list = self.items(cx);
        let all: Vec<GWin> = if self.wins.is_empty() { crate::dock_windows::windows(&cx.wm.windows) } else { self.wins.clone() };
        self.want_icons(cx, &list.iter().map(|g| g.name.clone()).collect::<Vec<_>>());
        self.slots = list.iter().map(|g| g.name.clone()).collect();
        settle_launches(|n| list.iter().find(|g| g.name == n).map_or(0, |g| g.wins.len()));
        let starting: Vec<String> = LAUNCHING.lock().map(|l| l.iter().map(|x| x.0.clone()).collect()).unwrap_or_default();
        let now_s = hub::now_ms() / 1000.0;
        let pulse = (0.65 + 0.35 * (now_s * std::f64::consts::TAU * 1.2).cos()) as f32; // 1.2 pulses a second, 30% to 100%
        let flashing = flashing(&all);
        self.tips.clear();
        self.pinned_spans.clear();
        let now = Instant::now();
        let dt = self.last.replace(now).map_or(0.0, |l| now.duration_since(l).as_secs_f32()).min(0.05);
        let kk = if cx.motion { 1.0 - (-dt * EASE_RATE).exp() } else { 1.0 }; // reduced motion: everything jumps to its place
        let mut moving = !starting.is_empty() || flashing.iter().any(|f| f.1.elapsed() < FLASH_PULSE);
        moving |= ease(&mut self.show, if self.up.get() && !list.is_empty() { 1.0 } else { 0.0 }, kk, 0.004);
        if list.is_empty() || self.show <= 0.0 { // #dock:empty { display: none }, and hidden until the pointer reaches the edge
            self.mo.clear();
            self.moving.set(moving);
            return;
        }
        let ver = self.right;
        let clock = !cx.native("bar"); // no bar to hold the tray and clock: the dock does, as the taskbar does
        let extra = extras_len(clock, ver);
        let sep0 = list.iter().position(|g| !g.pinned).filter(|&i| i > 0);
        let k = fit(desktop_look(cx), list.len(), sep0.is_some(), extra, if ver { c.h } else { c.w } - 2.0 * EDGE_ROOM);
        let (item, icon, n) = (k.item, k.icon, list.len());
        let along = |r: R| if ver { r.y } else { r.x };
        let length = |r: R| if ver { r.h } else { r.w };
        // where everything sits with nothing moving: drags land by these
        let sep = list.iter().position(|g| !g.pinned).filter(|&i| i > 0);
        let (pill_s, len_s) = pill_rect(ver, c.w, c.h, n, sep.is_some(), &k, extra);
        let center = along(pill_s) + length(pill_s) / 2.0;
        let still = offsets(n, sep, item);
        for (i, g) in list.iter().enumerate() {
            let a = center - len_s / 2.0 + 7.0 + still[i];
            if g.pinned { self.pinned_spans.push((a, a + item)); }
        }
        // a dragged icon leaves a gap where it would land, and the others slide aside
        let held = self.held.as_ref().filter(|h| h.moved).and_then(|h| list.iter().position(|g| g.name == h.name));
        let to = self.drag_target();
        let order = shown_order(n, held, to);
        let pinned_n = list.iter().filter(|g| g.pinned).count() + held.is_some_and(|h| !list[h].pinned && to.is_some()) as usize;
        let sep_d = Some(pinned_n).filter(|&p| p > 0 && p < n);
        let (pill_d, len_d) = pill_rect(ver, c.w, c.h, n, sep_d.is_some(), &k, extra);
        let offs = offsets(n, sep_d, item);
        let first = self.mo.is_empty(); // just revealed: everything is already in place
        if first { self.span = len_d; }
        moving |= ease(&mut self.span, len_d, kk, 0.2);
        let hide = (1.0 - self.show) * (item + 14.0 + k.gap + 8.0); // slides in from past the edge
        let mut pill = pill_d;
        if !k.plain { if ver { pill.y = center - self.span / 2.0; pill.h = self.span; } else { pill.x = center - self.span / 2.0; pill.w = self.span; } }
        if ver { pill.x += hide } else { pill.y += hide }
        ui::panel(c, cx, pill, k.radius);
        let base = center - self.span / 2.0 + 7.0;
        let across = if ver { pill.x } else { pill.y } + 7.0;
        let rect_at = |a: f32, across: f32| if ver { R::new(across, a, item, item) } else { R::new(a, across, item, item) };
        if let Some(s) = sep_d {
            let a = base + offs[s] - 9.0 + 2.0;
            c.rect(if ver { R::new(across + 6.0, a, item - 12.0, 1.0) } else { R::new(a, across + 6.0, 1.0, item - 12.0) }, 0.0, t.c("outlineVariant"));
        }
        self.mo.retain(|name, _| list.iter().any(|g| &g.name == name));
        self.tips = vec![(R::default(), String::new()); n];
        let (ox, oy) = self.origin(k.h, c.scale);
        let mut peek_req = None;
        for (j, &i) in order.iter().enumerate() {
            let g = &list[i];
            let id = 1 + i as u32;
            let focused = g.wins.iter().any(|w| w.1);
            let hovered = self.hover == id && held.is_none();
            let pressed = self.held.as_ref().is_some_and(|h| !h.moved && h.name == g.name);
            let bar_to = if g.wins.is_empty() { 0.0 } else if focused { 14.0 } else { 6.0 };
            // what the app told the taskbar: a progress bar, a badge
            let mark = g.wins.iter().filter_map(|w| all.iter().find(|x| x.id == w.0)).find_map(|w| taskband::mark(w.hwnd));
            let prog = mark.as_ref().filter(|k| k.state != 0);
            let prog_to = prog.map_or(0.0, |k| k.value);
            let badge = mark.as_ref().map_or(0, |k| k.badge);
            let m = self.mo.entry(g.name.clone()).or_insert(Mo { at: offs[j], grow: if first { 1.0 } else { 0.0 }, lift: 0.0, press: 0.0, bar: bar_to, focus: focused as u8 as f32, prog: prog_to, badge: 0.0 });
            let lift = hovered as u8 as f32;
            moving |= ease(&mut m.at, offs[j], kk, 0.2) | ease(&mut m.grow, 1.0, kk, 0.004) | ease(&mut m.lift, lift, kk, 0.004)
                | ease(&mut m.press, pressed as u8 as f32, kk, 0.004) | ease(&mut m.bar, bar_to, kk, 0.1) | ease(&mut m.focus, focused as u8 as f32, kk, 0.004)
                | ease(&mut m.prog, prog_to, kk, 0.002) | ease(&mut m.badge, (badge != 0) as u8 as f32, kk, 0.004);
            let m = *m;
            let b = rect_at(base + m.at, across);
            self.tips[i] = (b, if g.wins.is_empty() { tip(g) } else { String::new() }); // a running app shows its previews instead
            if held == Some(i) { continue; } // drawn under the pointer, after the rest
            c.hit(b, id);
            if m.focus > 0.01 { c.rect(b, 17.0, alpha(t.c("secondaryContainer"), m.focus)); }
            let lit = g.wins.iter().filter_map(|w| all.iter().find(|x| x.id == w.0)).find_map(|w| flashing.iter().find(|f| f.0 == w.hwnd).map(|f| f.1));
            if let Some(since) = lit { c.rect(b, 17.0, alpha(t.c("tertiary"), flash_alpha(since.elapsed().as_secs_f32()))); }
            if m.lift > 0.01 && !focused { c.rect(b, 17.0, alpha(t.c("onSurface"), 0.08 * m.lift)); }
            let launching = starting.contains(&g.name);
            let hop = m.lift * 2.0 + if launching { ((now_s * std::f64::consts::PI * 2.4).sin().abs() * 5.0) as f32 } else { 0.0 };
            let at = (b.x + item / 2.0 - if ver { hop } else { 0.0 }, b.y + item / 2.0 - if ver { 0.0 } else { hop });
            let size = m.grow * (1.0 + 0.06 * m.lift) * (1.0 - 0.1 * m.press);
            self.draw_icon(c, cx, &g.name, at, icon, size, if launching { pulse } else { 1.0 } * m.grow.min(1.0));
            if badge != 0 && m.badge > 0.01 { // top right of the icon, popping in
                let px = (BADGE * c.scale).round() as u32;
                if self.badges.len() > 64 { self.badges.clear(); }
                if let Some(p) = self.badges.entry((badge, px)).or_insert_with(|| taskband::icon_pixmap(badge, px)).clone() {
                    let (x, y) = (at.0 + icon * 0.4, at.1 - icon * 0.4);
                    c.circle(x, y, (BADGE / 2.0 + 1.5) * m.badge, t.c("surfaceContainer"));
                    c.image_centered(&p, x, y, m.badge, 1.0);
                }
            }
            if let Some(k) = prog { // the app's progress, where the running indicator goes, as the taskbar shows it
                let col = if k.state & taskband::ERROR != 0 { t.c("error") } else if k.state & taskband::PAUSED != 0 { alpha(t.c("onSurface"), 0.55) } /* dim, not a hue: tertiary can sit next to error */ else { t.c("primary") };
                let len = item - 2.0 * PROG_INSET;
                let track = if ver { R::new(b.x + item - 5.0, b.y + PROG_INSET, 3.0, len) } else { R::new(b.x + PROG_INSET, b.y + item - 5.0, len, 3.0) };
                c.rect(track, 1.5, alpha(t.c("onSurface"), 0.18));
                let (a, e) = if k.state & taskband::BUSY != 0 && k.state & (taskband::ERROR | taskband::PAUSED) == 0 {
                    moving = true;
                    let from = (now_s * 0.9).fract() as f32 * (1.0 + BUSY_PART) - BUSY_PART; // slides across and off the end
                    (from.max(0.0), (from + BUSY_PART).min(1.0))
                } else { (0.0, m.prog) };
                if e > a { c.rect(if ver { R::new(track.x, track.y + a * len, 3.0, (e - a) * len) } else { R::new(track.x + a * len, track.y, (e - a) * len, 3.0) }, 1.5, col); }
            } else if m.bar > 0.5 { // .running / .focused indicator
                let col = if focused { t.c("primary") } else { t.c("outline") };
                {
                    c.rect(if ver { R::new(b.x + item - 5.0, b.y + (item - m.bar) / 2.0, 3.0, m.bar) } else { R::new(b.x + (item - m.bar) / 2.0, b.y + item - 5.0, m.bar, 3.0) }, 1.5, col);
                }
            }
            // the window previews, once the pointer rests on a running app (at once while another app's are up)
            let rested = self.hover_at.is_some_and(|(h, at)| h == id && (at.elapsed() >= PEEK_DWELL || peek::showing(self.mon).is_some()));
            if hovered && rested && !g.wins.is_empty() && self.menu_at.get().is_none() {
                let s = rect_at(center - len_d / 2.0 + 7.0 + offs[j], if ver { pill_d.x } else { pill_d.y } + 7.0); // where it settles, not mid-slide
                let px = |v: f32| (v * c.scale).round() as i32;
                peek_req = Some(peek::Req {
                    app: g.name.clone(), anchor: [ox + px(s.x), oy + px(s.y), ox + px(s.x + s.w), oy + px(s.y + s.h)], mon: self.mon, right: ver,
                    wins: g.wins.iter().filter_map(|w| all.iter().find(|x| x.id == w.0))
                        .map(|w| peek::Shot { id: w.id.clone(), hwnd: w.hwnd, title: w.title.clone(), focus: w.focus, minimized: w.minimized }).collect(),
                });
            }
        }
        // the edge items after the icons: tray and clock (no bar), then the show-desktop strip at the far end
        let mut a = base + offs.last().map_or(0.0, |o| o + item) + EXTRA_GAP;
        let along_r = |a: f32, l: f32| if ver { R::new(across, a, item, l) } else { R::new(a, across, l, item) };
        if clock {
            let r = along_r(a, TRAY_W);
            self.tray_rect.set(r);
            if c.hit(r, TRAY_ID) { c.rect(r, 10.0, alpha(t.c("onSurface"), 0.08)); }
            c.icon(if ver { "chevron_left" } else { "expand_less" }, r, crate::gfx::ico(18.0, false), t.c("onSurfaceVariant"));
            a += TRAY_W + EXTRA_GAP;
            let cl = if ver { CLOCK_W_SIDE } else { CLOCK_W };
            let r = along_r(a, cl);
            if c.hit(r, CLOCK_ID) { c.rect(r, 10.0, alpha(t.c("onSurface"), 0.08)); }
            let st = crate::util::now();
            let (h, m) = (st.wHour, st.wMinute);
            let time = if cx.cfg.bool("use24h") { format!("{h:02}:{m:02}") } else { format!("{}:{m:02}", if h % 12 == 0 { 12 } else { h % 12 }) };
            let mid = r.y + r.h / 2.0;
            c.text(&time, R::new(r.x, mid - 16.0, r.w, 16.0), txt(12.5, 600), t.c("onSurface"), Align::Center);
            c.text(&crate::util::date_fmt(&st, "dd/MM"), R::new(r.x, mid + 1.0, r.w, 14.0), txt(10.5, 400), t.c("onSurfaceVariant"), Align::Center);
            a += cl + EXTRA_GAP;
        }
        let r = along_r(a, DESK_W);
        let on = c.hit(r, DESK_ID);
        if on { c.rect(r, 6.0, alpha(t.c("onSurface"), 0.1)); }
        {
            c.rect(if ver { R::new(r.x + 6.0, r.y, r.w - 12.0, 1.0) } else { R::new(r.x, r.y + 6.0, 1.0, r.h - 12.0) }, 0.0, t.c("outlineVariant"));
        }
        self.scale.set(c.scale);
        self.drag_hover(&list, cx, c.scale, k.h);
        match peek_req {
            Some(r) => peek::want(Some(r)),
            // over an app with no window: its tooltip, not another app's previews
            None => if (self.hover as usize).checked_sub(1).and_then(|i| list.get(i)).is_some_and(|g| g.wins.is_empty()) && peek::showing(self.mon).is_some() { peek::want(None) },
        }
        if let (Some(i), Some(h)) = (held, self.held.as_ref()) {
            let a = (self.along(h.now) - item / 2.0).clamp(base - 7.0, (base - 7.0 + self.span - item).max(base - 7.0));
            let b = rect_at(a, across);
            let name = list[i].name.clone();
            self.draw_icon(c, cx, &name, (b.x + item / 2.0 - if ver { 4.0 } else { 0.0 }, b.y + item / 2.0 - if ver { 0.0 } else { 4.0 }), icon, 1.1, 0.9);
        }
        self.moving.set(moving);
    }

    fn hover_popup(&self) -> Option<(u32, R, String)> {
        if !self.up.get() || self.held.as_ref().is_some_and(|h| h.moved) { return None; }
        let (r, tip) = self.tips.get((self.hover as usize).checked_sub(1)?)?;
        if tip.is_empty() { return None; } // a running app: its window previews instead
        Some((self.hover, *r, tip.clone()))
    }

    fn popup_edge(&self) -> Option<bar::Edge> { Some(if self.right { bar::Edge::Right } else { bar::Edge::Bottom }) }

    fn accepts_files(&self) -> bool { true }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        match ev {
            Input::Hover(id) => {
                if id != self.hover { self.hover_at = (id != 0).then(|| (id, Instant::now())); }
                // read the jump list now, so a right-click finds it ready
                if id != self.hover {
                    if let Some(name) = self.slots.get((id as usize).wrapping_sub(1)).cloned() {
                        if let Some((appid, exe)) = self.jump_key(cx, &name) { shellapp::prefetch(&appid, exe.as_deref()); }
                    }
                }
                return self.hover = id;
            }
            Input::Drag(id, x, y, Phase::Start) => {
                peek::want(None); // a press closes the previews, as on the taskbar, until the pointer comes back
                self.hover_at = None;
                self.dropped = false; // a drag released off its icon never got its click
                self.held = self.slots.get((id as usize).wrapping_sub(1)).map(|n| Held { name: n.clone(), at: (x, y), now: (x, y), moved: false });
                return;
            }
            Input::Drag(_, x, y, Phase::Move) => {
                if let Some(h) = &mut self.held {
                    h.now = (x, y);
                    if !h.moved && (x - h.at.0).hypot(y - h.at.1) >= DRAG_START { h.moved = true; log::line(&format!("dock: dragging {}", h.name)); }
                }
                return;
            }
            Input::Drag(_, _, _, Phase::End) => return self.drop_held(cx),
            _ => {}
        }
        if let Input::Files(id, paths) = &ev { return self.drop_files(*id, paths, cx); }
        let Input::Click(id, btn) = ev else { return };
        if btn == Btn::Left && std::mem::take(&mut self.dropped) { return; } // the release that ended a drag back on its own icon
        if btn == Btn::Left && matches!(id, DESK_ID | TRAY_ID | CLOCK_ID | mac::TRASH_ID) { return self.edge_click(id, cx); }
        let Some(name) = self.slots.get((id as usize).wrapping_sub(1)).cloned() else { return };
        let list = self.items(cx);
        let Some(g) = list.iter().find(|g| g.name == name) else { return };
        let seen = self.seen_exe(&name);
        let (shift, ctrl) = unsafe { (GetKeyState(VK_SHIFT.0 as i32) < 0, GetKeyState(VK_CONTROL.0 as i32) < 0) };
        match btn {
            Btn::Left if shift && ctrl => launch_as(&name, exe_for(cx, &name, seen), g.wins.len(), "Ctrl+Shift+click", true),
            Btn::Left if shift => launch(&name, exe_for(cx, &name, seen), g.wins.len(), "Shift+click"),
            Btn::Left => activate(cx, g, seen),
            Btn::Middle => launch(&name, exe_for(cx, &name, seen), g.wins.len(), "middle-click"),
            Btn::Right | Btn::Double => {} // right-click: the menu from `context`
        }
    }

    /// Right-click on an app: its windows (click one to go there), New window, Close, Pin / Unpin.
    /// Anywhere on the dock: Dock settings.
    fn context(&mut self, id: u32, cx: &Ctx) -> Vec<Item> {
        self.menu_at.set(Some(Instant::now()));
        peek::want(None);
        self.hover_at = None;
        if crate::macos::on(&cx.cfg) && coastal_style(cx) { return self.mac_menu(id, cx); }
        let mut items = if id == mac::TRASH_ID { mac::trash_menu() } else { vec![] };
        if let Some(name) = self.slots.get((id as usize).wrapping_sub(1)).cloned() {
            let list = self.items(cx);
            let wins: Vec<GWin> = list.iter().find(|g| g.name == name).map_or(vec![], |g| {
                let all: &[GWin] = if self.wins.is_empty() { &crate::dock_windows::windows(&cx.wm.windows) } else { &self.wins };
                g.wins.iter().filter_map(|(id, _)| all.iter().find(|w| &w.id == id).cloned()).collect()
            });
            for w in wins.iter().take(MENU_WINDOWS) {
                let (wid, min, title) = (w.id.clone(), w.minimized, menu_title(&w.title, &name, MENU_TITLE));
                let icon = if w.focus { "check" } else if min { "minimize" } else { "web_asset" };
                let label = title.clone();
                items.push(Item::new(icon, &label, move |_| { log::line(&format!("dock: menu -> window \"{title}\"")); glaze::focus(&wid, min); }));
            }
            let seen = self.seen_exe(&name);
            // the jump list, as on the taskbar: recent files, then the app's tasks
            let exe_path = exe_for(cx, &name, seen.clone()).filter(|e| !e.starts_with("shell:"));
            if let Some((id, _)) = self.jump_key(cx, &name) {
                for j in shellapp::jump_list_now(&id, exe_path.as_deref()) {
                    let (title, exe) = (menu_title(&j.title, &name, MENU_TITLE), exe_path.clone());
                    items.push(Item::new(if j.task { "bolt" } else { "description" }, &title, move |_| {
                        let ok = shellapp::run_jump(&j, exe.as_deref());
                        log::line(&format!("dock: jump list -> {} \"{}\"{}", if j.task { "task" } else { "recent file" }, j.title, if ok { "" } else { ", Windows refused it" }));
                    }));
                }
            }
            if let Some(exe) = exe_for(cx, &name, seen) {
                let (n, count) = (name.clone(), wins.len());
                // the app's name, as on the taskbar: another window if the app makes one, else it just comes forward
                items.push(Item::new("add", &label(&name), move |_| launch(&n, Some(exe), count, "menu")));
            }
            if !wins.is_empty() {
                let (n, ids): (String, Vec<String>) = (name.clone(), wins.iter().map(|w| w.id.clone()).collect());
                items.push(Item::new("close", if ids.len() == 1 { "Close window" } else { "Close all windows" }, move |_| {
                    log::line(&format!("dock: closing {} window(s) of {n}", ids.len()));
                    for id in &ids { glaze::command_on(id, "close"); }
                }));
                // End task, as on the Windows 11 taskbar; never for Explorer, whose process is the desktop too
                if !name.eq_ignore_ascii_case("explorer") {
                    let (n, hwnds): (String, Vec<isize>) = (name.clone(), wins.iter().map(|w| w.hwnd).collect());
                    items.push(Item::new("dangerous", "End task", move |_| end_task(&n, &hwnds)));
                }
            }
            let pinned = Self::pinned(cx).contains(&name);
            let exe = self.seen_exe(&name); // None: e.g. an elevated app, can't be relaunched
            match repinned(&pins(cx), &name, exe.as_deref()) {
                Some(_) if coastal_style(cx) && name == mac::FINDER => {} // the Finder can't leave the Dock
                Some(list) => {
                    let cfg = Config(cx.cfg.0.clone());
                    items.push(Item::new("push_pin", if pinned { "Unpin from dock" } else { "Pin to dock" }, move |_| {
                        log::line(&format!("dock: {} {name}", if pinned { "unpinned" } else { "pinned" }));
                        std::thread::spawn(move || { proc::bridge(&cfg, "config-set", &[PINS, &list.to_string()]); }); // reloads config.json
                    }));
                }
                None => log::line(&format!("dock: no Pin item for {name}, its exe path is unknown (elevated app?)")),
            }
        }
        log::line(&format!("dock: right-click on {}, menu with {} items", self.slots.get((id as usize).wrapping_sub(1)).map_or("the dock", |s| s.as_str()), items.len() + 2));
        items.push(Item::new("monitoring", "Task Manager", |_| task_manager())); // as on the Windows taskbar's menu
        let (settings_label, route) = if coastal_style(cx) {
            ("Dock Settings…", "coastal|Dock")
        } else {
            ("Dock settings", SETTINGS_GOTO)
        };
        items.push(Item::new("settings", settings_label, move |cx| {
            log::line(&format!("dock: opening Settings at {route}"));
            hub::set(crate::settings::GOTO, Some(route.into()));
            cx.actions.push(Action::open("settings"));
        }));
        items
    }
}

/// Room (CSS px) the bottom macOS dock keeps for itself. It ends where macOS ends a zoomed window: just above the shelf,
/// not above the swelled icons.
pub fn room(cx: &Ctx) -> f32 {
    if on_right(cx) || !enabled(cx) || !coastal_style(cx) { return 0.0; }
    let k = desktop_look(cx);
    k.item + 14.0 + 2.0 * k.gap
}

/// Opens / closes the docks to match config.json (called where `desk::sync` is).
/// shortcut: they need a native bar's GlazeWM feed to list windows.
pub fn sync(app: &mut App) {
    let coastal = coastal_style(&app.cx);
    let want = enabled(&app.cx);
    let (mons, _) = crate::util::monitors();
    let side = on_right(&app.cx) as i32;
    let k = desktop_look(&app.cx);
    // the strip ends where macOS ends a zoomed window: just above the shelf, not above the swelled icons
    let reserve = if reserves(&app.cx) { (k.item + 14.0 + 2.0 * k.gap) as i32 } else { 0 };
    // the window's thickness depends on the look, so a change of icon size or style rebuilds it
    let spec: Vec<[i32; 7]> = if want { mons.iter().map(|m| {
        [m.left, m.top, m.right, m.bottom, side, k.h as i32, reserve]
    }).collect() } else { vec![] };
    let mut cur = CUR.lock().unwrap_or_else(|e| e.into_inner());
    if !cur.is_empty() && cur.iter().map(|c| c.1).collect::<Vec<_>>() == spec { return; }
    // only the room above the shelf changed (magnification): the same windows, resized
    let fixed = |m: &[i32; 7]| (m[0], m[1], m[2], m[3], m[4], m[6]);
    if !cur.is_empty() && cur.iter().map(|c| fixed(&c.1)).eq(spec.iter().map(fixed)) && spec[0][6] > 0 {
        for ((h, was), m) in cur.iter_mut().zip(spec) {
            let Some(w) = app.wins.iter_mut().find(|w| w.hwnd.0 as isize == *h) else { continue };
            *was = m;
            w.update(&app.g, &app.cx, true);
            let edge = (k.h * w.scale()).round() as i32;
            if m[4] == 1 { w.move_to(m[2] - edge, m[1]) } else { w.move_to(m[0], m[3] - edge) }
        }
        return;
    }
    // the tray's stand-in taskbar swallows app bar messages once it runs, so a strip can only change in a new process
    if app.sources_started() && cur.iter().map(|c| c.1[6]).chain(spec.iter().map(|m| m[6])).any(|strip| strip > 0) {
        drop(cur);
        log::line("dock: its reserved strip changes, restarting to move it");
        return app::restart();
    }
    for (h, _) in cur.drain(..) {
        app.wins.retain(|w| w.hwnd.0 as isize != h);
    }
    if SHELL_MSG.load(Ordering::Relaxed) == 0 { SHELL_MSG.store(unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) }, Ordering::Relaxed); }
    if want && coastal {
        log::line(&format!("dock: macOS dock at the {}, {:.0}px icons, {:.0}% magnification{}",
            if side == 1 { "right" } else { "bottom" }, k.icon, coastal_magnification(&app.cx.cfg) * 100.0, if reserve > 0 { ", always shown on its own strip of the screen" } else { "" }));
    }
    let mut hooked = false;
    for m in spec {
        let right = m[4] == 1;
        let (x0, y0) = if right { (m[2] - 1, m[1]) } else { (m[0], m[3] - 1) };
        let Ok(mut w) = Win::new(Box::new(Dock::new([m[0], m[1], m[2], m[3]], right)), "Zor UI / dock", x0, y0, Z::Top, false) else { continue };
        w.update(&app.g, &app.cx, true);
        let edge = (k.h * w.scale()).round() as i32;
        if right { w.move_to(m[2] - edge, m[1]) } else { w.move_to(m[0], m[3] - edge) }
        w.show();
        if m[6] > 0 {
            let edge_side = if right { bar::Edge::Right } else { bar::Edge::Bottom };
            w.dock(RECT { left: m[0], top: m[1], right: m[2], bottom: m[3] }, edge_side, (m[6] as f32 * w.scale()).round() as i32);
            if right { w.move_to(m[2] - edge, m[1]) } else { w.move_to(m[0], m[3] - edge) }
        }
        w.pin(); // without a reserved strip it floats over the windows
        shellapp::keep_in_peek(w.hwnd.0 as isize); // stays up during Aero Peek, as the taskbar does
        if !hooked { // one dock hears the shell's attention flashes for all of them
            hooked = true;
            let ok = unsafe { RegisterShellHookWindow(w.hwnd) }.as_bool();
            log::line(&format!("dock: attention flashes {}", if ok { "on (shell hook registered)" } else { "off, the shell hook was refused" }));
        }
        cur.push((w.hwnd.0 as isize, m));
        app.wins.push(w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dock_appearance_and_pins_are_independent_of_the_preset() {
        let mut cx = Ctx::new(false);
        cx.cfg = Config::parse(r#"{"desktop":{"coastalOptions":{"dockStyle":"coastal"},"coastalPins":[{"name":"legacy"}]},"dock":{"visibility":"on","position":"right"}}"#);
        assert!(enabled(&cx) && coastal_style(&cx) && on_right(&cx));
        assert_eq!(pin_list(&cx.cfg)[0]["name"], "legacy");
        cx.cfg.0["desktop"]["coastal"] = json!(true);
        cx.cfg.0["desktop"]["coastalOptions"]["dockStyle"] = json!("standard");
        assert!(enabled(&cx) && !coastal_style(&cx) && on_right(&cx));
        assert_eq!(pin_list(&cx.cfg)[0]["name"], "legacy");
        cx.cfg.0["dock"]["pinned"] = json!([]);
        assert_eq!(pin_list(&cx.cfg), &json!([]));
    }

    #[test]
    fn dock_hover_uses_its_own_dpi_and_stays_inside_its_monitor() {
        let mon = [0, 0, 1920, 1080];
        assert!(pointer_in_zone(mon, false, true, 80.0, 1.5, 960, 970));
        assert!(!pointer_in_zone(mon, false, true, 80.0, 1.0, 960, 970));
        assert!(!pointer_in_zone(mon, false, false, 80.0, 1.5, 960, 970));
        assert!(pointer_in_zone(mon, false, false, 80.0, 1.5, 960, 1079));
        assert!(!pointer_in_zone(mon, false, true, 80.0, 1.5, 960, 1080));
        assert!(pointer_in_zone(mon, true, true, 80.0, 1.5, 1810, 540));
        assert!(!pointer_in_zone(mon, true, true, 80.0, 1.5, 1920, 540));
        assert!(pointer_in_zone([-1920, -1080, 0, 0], false, true, 80.0, 1.5, -960, -110));
    }

    fn win(id: &str, p: &str, focus: bool) -> GWin { GWin { id: id.into(), process: p.into(), focus, ..Default::default() } }

    #[test]
    fn a_full_dock_shrinks_its_icons_to_fit() {
        let k = look(&Config(json!({})));
        assert_eq!(fit(k, 3, false, 0.0, 1900.0), k, "room to spare: unchanged");
        // 60 slots cannot fit at MIN_ITEM; test shrinking with a feasible count.
        let f = fit(k, 56, true, extras_len(true, false), 1900.0 - 2.0 * EDGE_ROOM);
        let len = 56.0 * f.item + 55.0 * 4.0 + 9.0 + 14.0 + extras_len(true, false);
        assert!(len <= 1900.0 - 2.0 * EDGE_ROOM + 0.01 && f.item < k.item, "fits: {len}");
        assert!((f.icon / f.item - k.icon / k.item).abs() < 0.001, "icons keep their share of the slot");
        assert_eq!(fit(k, 500, false, 0.0, 1900.0).item, MIN_ITEM, "never below the smallest slot");
    }

    #[test]
    fn pinned_first_then_running_grouped() {
        let g = groups(&["Code".into(), "Spotify".into()], &[win("1", "msedge", false), win("2", "Code", true), win("3", "msedge", false), win("4", "", false)]);
        let names: Vec<_> = g.iter().map(|g| (g.name.as_str(), g.pinned, g.wins.len())).collect();
        assert_eq!(names, vec![("Code", true, 1), ("Spotify", true, 0), ("msedge", false, 2)]);
    }
    #[test]
    fn clicking_cycles_windows() {
        let w = vec![("1".to_string(), false), ("2".to_string(), true), ("3".to_string(), false)];
        assert_eq!(next_window(&w), Some("3"));
        assert_eq!(next_window(&[("1".to_string(), false), ("2".to_string(), false)]), Some("1")); // none focused: first
        assert_eq!(next_window(&[("1".to_string(), true)]), Some("1"));
        assert_eq!(next_window(&[]), None);
    }
    #[test]
    fn look_follows_config() {
        let cfg = |j: &str| Config::parse(j);
        let hug = look(&cfg("{}"));
        assert_eq!((hug.icon, hug.item, hug.gap, hug.radius, hug.plain), (30.0, 44.0, 4.0, 30.0, false));
        assert_eq!(hug.h, 64.0); // the old fixed height: 44 + 14 + 4 + 2
        let f = look(&cfg(r#"{"dock":{"style":"float","iconSize":40,"radius":12}}"#));
        assert_eq!((f.icon, f.gap, f.radius, f.h), (40.0, 12.0, 12.0, 82.0));
        let p = look(&cfg(r#"{"dock":{"style":"plain","radius":20}}"#));
        assert!(p.plain && p.radius == 0.0 && p.gap == 0.0);
        assert_eq!(look(&cfg(r#"{"dock":{"iconSize":500}}"#)).icon, 56.0);
    }
    #[test]
    fn a_dock_that_slides_in_while_docks_are_being_made_does_not_deadlock() {
        let _making = CUR.lock().unwrap_or_else(|e| e.into_inner());
        raise_docks();
    }

    #[test]
    fn coastal_dock_uses_its_own_edge_and_dimensions() {
        let mut cx = Ctx::new(false);
        cx.cfg = Config::parse(r#"{"desktop":{"coastal":true,"coastalOptions":{"dockEdge":"right","dockSize":52,"dockGap":18,"dockRadius":24}},"dock":{"side":"bottom","iconSize":20}}"#);
        let look = desktop_look(&cx);
        assert!(on_right(&cx));
        assert_eq!((look.icon, look.gap, look.radius), (52.0, 18.0, 24.0));
        cx.cfg.0["desktop"]["coastal"] = false.into();
        assert!(!on_right(&cx));
        assert_eq!(desktop_look(&cx).icon, 20.0);
    }
    #[test]
    fn pill_sits_on_the_chosen_edge() {
        let k = look(&Config::parse("{}"));
        let (b, len) = pill_rect(false, 1920.0, k.h, 3, false, &k, 0.0);
        assert_eq!((b.h, b.x + b.w / 2.0, b.w), (k.item + 14.0, 960.0, len));
        assert!(b.y + b.h <= k.h - k.gap); // the gap to the edge is kept
        let (r, rlen) = pill_rect(true, k.h, 1080.0, 3, true, &k, 0.0);
        assert_eq!((r.w, r.x + r.w + k.gap), (k.item + 14.0, k.h));
        assert!((r.y + r.h / 2.0 - 540.0).abs() <= 0.5 && rlen > len); // y is rounded; the separator adds length
        let p = look(&Config::parse(r#"{"dock":{"style":"plain"}}"#));
        let (strip, inner) = pill_rect(false, 1920.0, p.h, 3, false, &p, 0.0);
        assert_eq!((strip.x, strip.w), (0.0, 1920.0));
        assert!(inner < strip.w);
    }
    #[test]
    fn tooltip_names_the_app_and_counts_windows() {
        let g = |n: &str, k: usize| Group { name: n.into(), pinned: true, wins: (0..k).map(|i| (i.to_string(), false)).collect() };
        assert_eq!(tip(&g("Code", 0)), bar::pretty_app("Code"));
        assert_eq!(tip(&g("Code", 1)), bar::pretty_app("Code"));
        assert_eq!(tip(&g("Code", 3)), format!("{} (3 windows)", bar::pretty_app("Code")));
    }
    #[test]
    fn hover_shows_a_tooltip_only_while_the_dock_is_up() {
        let mut d = Dock::new([0, 0, 1920, 1080], false);
        d.tips = vec![(R::new(10.0, 0.0, 44.0, 44.0), "Code".into()), (R::new(58.0, 0.0, 44.0, 44.0), "Edge".into())];
        d.hover = 2;
        assert!(d.hover_popup().is_none(), "hidden dock");
        d.up.set(true);
        let (id, r, t) = d.hover_popup().unwrap();
        assert_eq!((id, r.x, t.as_str()), (2, 58.0, "Edge"));
        d.hover = 0;
        assert!(d.hover_popup().is_none(), "pointer off the icons");
        d.hover = 9;
        assert!(d.hover_popup().is_none(), "unknown spot");
        assert_eq!(d.popup_edge(), Some(bar::Edge::Bottom));
        assert_eq!(Dock::new([0, 0, 1, 1], true).popup_edge(), Some(bar::Edge::Right));
    }
    #[test]
    fn pin_and_unpin() {
        let p = json!([{ "name": "Code", "path": "c.exe" }]);
        assert_eq!(repinned(&p, "Code", None), Some(json!([])));
        assert_eq!(repinned(&p, "Orca", Some("o.exe")), Some(json!([{ "name": "Code", "path": "c.exe" }, { "name": "Orca", "path": "o.exe" }])));
        assert_eq!(repinned(&p, "Orca", None), None);
    }
    #[test]
    fn dragging_reorders_the_pinned_apps() {
        let p = json!([{ "name": "A", "path": "a" }, { "name": "B", "path": "b" }, { "name": "C", "path": "c" }]);
        let names = |v: Option<Value>| v.unwrap().as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(reordered(&p, "A", 3, None)), ["B", "C", "A"], "to the end");
        assert_eq!(names(reordered(&p, "A", 2, None)), ["B", "A", "C"], "right, between B and C");
        assert_eq!(names(reordered(&p, "C", 0, None)), ["C", "A", "B"], "left, to the front");
        assert_eq!(reordered(&p, "B", 1, None), None, "dropped before itself");
        assert_eq!(reordered(&p, "B", 2, None), None, "dropped after itself");
        assert_eq!(names(reordered(&p, "D", 1, Some("d"))), ["A", "D", "B", "C"], "a running app gets pinned where it's dropped");
        assert_eq!(reordered(&p, "D", 1, None), None, "no exe path, can't pin");
        assert_eq!(names(reordered(&p, "A", 99, None)), ["B", "C", "A"], "past the end clamps");
    }
    #[test]
    fn drop_slot_counts_the_slots_before_the_pointer() {
        let s = [(0.0, 44.0), (48.0, 92.0)];
        assert_eq!(drop_slot(&s, 10.0), Some(0));
        assert_eq!(drop_slot(&s, 30.0), Some(1));
        assert_eq!(drop_slot(&s, 95.0), Some(2), "in the gap after the last pinned slot");
        assert_eq!(drop_slot(&s, 120.0), None, "among the running apps");
        assert_eq!(drop_slot(&[], 10.0), None, "nothing pinned");
    }
    #[test]
    fn click_minimizes_a_lone_focused_window_and_cycles_several() {
        let w = |id: &str, f: bool| (id.to_string(), f);
        assert_eq!(click(&[w("1", true)]), Click::Minimize("1".into()), "the taskbar's click-to-minimize");
        assert_eq!(click(&[w("1", false)]), Click::Focus("1".into()));
        assert_eq!(click(&[w("1", true), w("2", false)]), Click::Focus("2".into()), "several windows still cycle");
        assert_eq!(click(&[]), Click::Launch);
    }
    #[test]
    fn menu_titles_are_short_and_never_empty() {
        assert_eq!(menu_title("  notes.txt - Notepad ", "notepad", 44), "notes.txt - Notepad");
        assert_eq!(menu_title("", "msedge", 44), bar::pretty_app("msedge"));
        let long = menu_title(&"é".repeat(60), "x", 10);
        assert_eq!((long.chars().count(), long.ends_with('…')), (10, true), "counted in characters, not bytes");
    }
    #[test]
    fn a_launch_ends_when_a_window_shows_or_it_times_out() {
        LAUNCHING.lock().unwrap().retain(|x| !x.0.starts_with("t-")); // the list is shared; these names are the test's own
        LAUNCHING.lock().unwrap().extend([("t-new".to_string(), Instant::now(), 1), ("t-wait".to_string(), Instant::now(), 0), ("t-old".to_string(), Instant::now() - LAUNCH_WAIT, 0)]);
        settle_launches(|n| if n == "t-new" { 2 } else { 0 });
        let left: Vec<String> = LAUNCHING.lock().unwrap().iter().map(|x| x.0.clone()).filter(|n| n.starts_with("t-")).collect();
        assert_eq!(left, ["t-wait"]);
    }
    #[test]
    fn settings_jump_finds_the_dock_switch() {
        let (page, sect, label) = crate::settings::parse_goto(SETTINGS_GOTO).unwrap();
        assert_eq!((page.as_str(), sect.as_str(), label.as_str()), ("bar", "Desktop", "Dock"));
    }

    #[test]
    fn a_dragged_icon_leaves_its_gap_where_it_will_land() {
        assert_eq!(shown_order(4, None, None), vec![0, 1, 2, 3]);
        assert_eq!(shown_order(4, Some(0), Some(3)), vec![1, 2, 0, 3], "pinned slot 3 counted before the move");
        assert_eq!(shown_order(4, Some(3), Some(1)), vec![0, 3, 1, 2], "a running app dragged in among the pinned ones");
        assert_eq!(shown_order(4, Some(2), None), vec![0, 1, 2, 3], "over the running apps: nothing moves");
        assert_eq!(shown_order(3, Some(0), Some(9)), vec![1, 2, 0], "past the end stays in the list");
    }

    #[test]
    fn icons_step_by_their_size_and_the_separator_adds_its_gap() {
        assert_eq!(offsets(3, None, 44.0), vec![0.0, 48.0, 96.0]);
        assert_eq!(offsets(3, Some(1), 44.0), vec![0.0, 57.0, 105.0]);
    }

    #[test]
    fn motion_settles_on_its_target() {
        let mut x = 0.0;
        let mut frames = 0;
        while ease(&mut x, 100.0, 1.0 - (-0.016f32 * EASE_RATE).exp(), 0.2) { frames += 1; assert!(frames < 60, "settles within a second"); }
        assert_eq!(x, 100.0);
        assert!(!ease(&mut x, 100.0, 0.5, 0.2), "at rest it doesn't ask for frames");
    }

    #[test]
    fn a_flashing_icon_pulses_then_stays_lit() {
        assert!((0..60).map(|i| i as f32 * 0.05).all(|s| (0.2..=0.6).contains(&flash_alpha(s))));
        assert_eq!(flash_alpha(5.0), 0.45);
    }
}
