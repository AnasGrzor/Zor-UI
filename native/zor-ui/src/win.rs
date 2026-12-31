//! One layered window per widget. A `View` paints into it; the window turns pixels into
//! UpdateLayeredWindow calls and mouse messages into hover / click / wheel / drag.

use crate::{app::{Action, Ctx}, gfx::{Canvas, Gfx, Pixmap, R}, menu::Item};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Btn { Left, Right, Middle, Double }

pub enum Input {
    /// The pointer moved onto spot `id` (0: nothing).
    Hover(u32),
    Click(u32, Btn),
    /// Wheel over spot `id`: >0 is away from the user (up).
    Wheel(u32, i32),
    /// A key went down in a focused window (popups). `vk` is a virtual-key code (0x1B Esc, 0x0D Enter...).
    Key { vk: u32, ctrl: bool, shift: bool, alt: bool },
    /// Typed text (already layout- and shift-aware); control characters never arrive.
    Char(char),
    /// The left button is held on spot `id`; x, y in CSS px of the window. Start on press, End on release
    /// (then the Click follows if it ended on the same spot). For sliders, seek bars, caret placement.
    Drag(u32, f32, f32, Phase),
    /// The window gained or lost keyboard focus.
    Focus(bool),
    /// Files dropped from Explorer, at the painted hit target.
    Files(u32, Vec<std::path::PathBuf>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase { Start, Move, End }

/// `View::frame_ms` for motion the eye follows (a scroll glide, a slide, the Dock's swell): one frame per screen refresh,
/// 144 a second at 144 Hz. 16 stays the rate for things that run for minutes, like the visualizer.
pub const SMOOTH: u32 = 7;

pub trait View {
    fn accepts_files(&self) -> bool { false }
    fn file_receiver(&self) -> Option<crate::filedrop::Receiver> { None }
    /// CSS rectangles that accept file drags. Popups exclude their transparent shadow.
    fn file_regions(&self, _hits: &[(R, u32)], w: f32, h: f32) -> Vec<R> {
        vec![R::new(12.0, 12.0, (w - 24.0).max(0.0), (h - 24.0).max(0.0))]
    }
    /// Size in CSS px.
    fn size(&self, g: &Gfx, cx: &Ctx, scale: f32) -> (f32, f32);
    /// Anything time-based the picture depends on; the window repaints when it changes.
    fn key(&self, _cx: &Ctx) -> String { String::new() }
    fn paint(&mut self, c: &mut Canvas, cx: &Ctx);
    fn input(&mut self, _ev: Input, _cx: &mut Ctx) {}
    /// Right-click menu for spot `id` (0: the window's background). Empty: no menu.
    fn context(&mut self, _id: u32, _cx: &Ctx) -> Vec<Item> { vec![] }
    /// Repaint interval while something moves (`SMOOTH` for the island spring, 100 for pulsing dots), 0 when still.
    fn frame_ms(&self) -> u32 { 0 }
    /// A view with a complete paint key can skip unrelated context updates.
    fn key_only(&self) -> bool { false }
    /// Interval at which `key` must be checked although nothing moves (the hidden dock watching the pointer), 0 if never.
    /// Unlike `frame_ms` it doesn't repaint: the window paints only when `key` changes.
    fn poll_ms(&self) -> u32 { 0 }
    /// The hovered spot that has a popup, and its rect (bar groups).
    fn hover_popup(&self) -> Option<(u32, R, String)> { None }
    /// The screen edge the window sits on, when it is not the bar's (the dock). The popup opens away from it.
    fn popup_edge(&self) -> Option<crate::bar::Edge> { None }
    /// Popups: height (CSS px) of a header strip that drags the window (settings). 0: not movable.
    fn movable(&self) -> f32 { 0.0 }
    /// Popups: the see-through margin around the window, where its shadow is. The resize band follows the window's edge.
    fn inset(&self) -> f32 { 0.0 }
    /// Popups: true if Esc is the view's (clear a search box); it then closes itself with Action::Close.
    fn captures_esc(&self) -> bool { false }
    /// Popups: (min, max) size in CSS px if dragging any edge or corner resizes the window (settings).
    fn limits(&self) -> Option<((f32, f32), (f32, f32))> { None }
    /// Sets the size in CSS px; only called when `limits` is Some.
    fn resize(&mut self, _w: f32, _h: f32) {}
    /// A resize drag ended (settings saves the size).
    fn resize_end(&mut self) {}
    /// Shows the hand over spot `id`. Views return false for background spots (wheel targets, backdrops) so the hand shows only on controls.
    fn hand(&self, id: u32) -> bool { id != 0 }
    /// The view draws glass: `behind` gets a picture of the screen under the window before it shows.
    fn wants_behind(&self) -> bool { false }
    fn behind(&mut self, _screen: Option<Pixmap>) {}
}

/// Width of the resize band along each edge, CSS px. Settings' panel starts 6 px in and the shadow
/// outside it is see-through (the mouse passes through), so the band reaches 6 px into the panel.
pub const EDGE: f32 = 12.0;

/// Which edges the point (x, y) touches on a (w, h) window: (-1 left, 1 right, 0 neither; -1 top, 1 bottom, 0 neither).
pub fn edge_at(x: f32, y: f32, w: f32, h: f32) -> (i32, i32) {
    let f = |v: f32, n: f32| if v < EDGE { -1 } else if v >= n - EDGE { 1 } else { 0 };
    (f(x, w), f(y, h))
}

/// `edge_at` for a window drawn `inset` px inside its bounds: the band goes from 6 px outside its edge to 6 px inside.
pub fn edge_in(x: f32, y: f32, w: f32, h: f32, inset: f32) -> (i32, i32) {
    if inset < EDGE { return edge_at(x, y, w, h); }
    let m = inset - EDGE / 2.0;
    if x < m || y < m || x > w - m || y > h - m { return (0, 0); }
    edge_at(x - m, y - m, w - 2.0 * m, h - 2.0 * m)
}

/// Window rect (left, top, w, h) after dragging `edge` by `d`, with each side held to [min, max].
/// Dragging a left or top edge moves the window so the opposite edge stays put.
pub fn drag_rect(r: (i32, i32, i32, i32), edge: (i32, i32), d: (i32, i32), min: (i32, i32), max: (i32, i32)) -> (i32, i32, i32, i32) {
    let side = |p: i32, len: i32, e: i32, d: i32, lo: i32, hi: i32| match e {
        1 => (p, (len + d).clamp(lo, hi)),
        -1 => { let n = (len - d).clamp(lo, hi); (p + len - n, n) }
        _ => (p, len),
    };
    let (x, w) = side(r.0, r.2, edge.0, d.0, min.0, max.0);
    let (y, h) = side(r.1, r.3, edge.1, d.1, min.1, max.1);
    (x, y, w, h)
}

thread_local! {
    /// The pointer is over a resizable window's edge (see `edge_at`): WM_SETCURSOR shows the matching arrow.
    static EDGE_HOT: std::cell::Cell<(i32, i32)> = const { std::cell::Cell::new((0, 0)) };
    /// The pointer is over a clickable element (a registered hit): WM_SETCURSOR shows the hand.
    static TEXT_HOT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HAND_HOT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Copied text from the selected runs: each run's separator (None = new line) goes before it, except the first.
/// Puts the window's selected text on the clipboard; `how` (Ctrl+C, the menu) goes in the log.
fn copy_selection(text: &str, how: &str) {
    crate::log::line(&format!("selection: copied {} chars with {how}", text.chars().count()));
    crate::util::clipboard_set(text);
}

pub fn join_runs(parts: &[(Option<&str>, &str)]) -> String {
    let mut out = String::new();
    for (i, (sep, text)) in parts.iter().enumerate() {
        if i > 0 { out.push_str(sep.unwrap_or("\n")); }
        out.push_str(text);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_words_keep_their_spaces() {
        // a reply's words, a code block (new line), then a label with no separator
        let parts = [(None, "It's"), (Some(" "), "6:18"), (Some(""), ","), (Some(" "), "Friday"), (None, "fn x() {}"), (None, "Buddy")];
        assert_eq!(join_runs(&parts), "It's 6:18, Friday\nfn x() {}\nBuddy");
        assert_eq!(join_runs(&[]), "");
    }

    #[test]
    fn edges_and_corners() {
        assert_eq!(edge_at(100.0, 100.0, 900.0, 700.0), (0, 0));
        assert_eq!(edge_at(2.0, 100.0, 900.0, 700.0), (-1, 0));
        assert_eq!(edge_at(890.0, 100.0, 900.0, 700.0), (1, 0));
        assert_eq!(edge_at(100.0, 3.0, 900.0, 700.0), (0, -1));
        assert_eq!(edge_at(100.0, 695.0, 900.0, 700.0), (0, 1));
        assert_eq!(edge_at(1.0, 1.0, 900.0, 700.0), (-1, -1));
        assert_eq!(edge_at(899.0, 699.0, 900.0, 700.0), (1, 1));
        assert_eq!(edge_in(899.0, 699.0, 900.0, 700.0, 0.0), (1, 1));
        assert_eq!([edge_in(22.0, 300.0, 900.0, 700.0, 24.0), edge_in(4.0, 300.0, 900.0, 700.0, 24.0), edge_in(40.0, 300.0, 900.0, 700.0, 24.0), edge_in(878.0, 678.0, 900.0, 700.0, 24.0)], [(-1, 0), (0, 0), (0, 0), (1, 1)], "the shadow does not resize");
    }

    #[test]
    fn right_and_bottom_grow_in_place() {
        let r = (100, 50, 800, 600);
        assert_eq!(drag_rect(r, (1, 1), (40, -30), (300, 300), (2000, 2000)), (100, 50, 840, 570));
        assert_eq!(drag_rect(r, (0, 1), (99, 10), (300, 300), (2000, 2000)), (100, 50, 800, 610));
    }

    #[test]
    fn left_and_top_move_the_window() {
        let r = (100, 50, 800, 600);
        // dragging the left edge 40 px left grows the window and keeps the right edge at 900
        assert_eq!(drag_rect(r, (-1, 0), (-40, 0), (300, 300), (2000, 2000)), (60, 50, 840, 600));
        assert_eq!(drag_rect(r, (0, -1), (0, 20), (300, 300), (2000, 2000)), (100, 70, 800, 580));
    }

    #[test]
    fn clamps_stop_the_window_moving() {
        let r = (100, 50, 800, 600);
        // shrinking past the minimum pins the width, and the left edge stops at 900 - 300
        assert_eq!(drag_rect(r, (-1, 0), (700, 0), (300, 300), (2000, 2000)), (600, 50, 300, 600));
        assert_eq!(drag_rect(r, (1, 0), (5000, 0), (300, 300), (2000, 2000)), (100, 50, 2000, 600));
        assert_eq!(drag_rect(r, (-1, 0), (-5000, 0), (300, 300), (2000, 2000)), (-1100, 50, 2000, 600));
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Z { Normal = 0, Bottom = 1, Top = 2, AboveWallpaper = 4 }

pub struct Win {
    pub hwnd: HWND,
    /// What Settings > Usage calls this window (see perf::group).
    part: String,
    pub view: Box<dyn View>,
    file_drop: Option<crate::filedrop::Registration>,
    /// Desk cards: drag anywhere that isn't a control, and remember the spot under this name.
    pub drag_key: Option<String>,
    appbar: bool,
    dc: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    px: (i32, i32),
    hits: Vec<(R, u32)>,
    texts: Vec<crate::gfx::TextRun>,
    selection: Option<((usize, usize), (usize, usize))>,
    text_press: Option<(f32, f32)>,
    selecting: bool,
    bars: Vec<crate::ui::Bar>,
    /// Scrollbar being dragged: (bar id, pointer offset inside the thumb).
    sdrag: Option<(u32, f32)>,
    hover: u32,
    press: u32,
    drag: Option<Drag>,
    /// Edge being dragged: which edge, pointer position and window rect (physical px) at the press.
    rsz: Option<((i32, i32), POINT, (i32, i32, i32, i32))>,
    /// The left button is down on a spot (Input::Drag is flowing).
    held: bool,
    last: (u64, String, u32, (i32, i32)),
    /// When this window last painted; the frame timer uses it to give each view its own rate.
    painted: std::time::Instant,
    /// The window needs a repaint on the next screen refresh: a scroll glide or its open or close animation runs, or
    /// `soon` was called.
    pub gliding: bool,
    /// The finished picture while the window opens or closes, so those frames move it instead of painting it again.
    still: Option<Vec<u8>>,
    /// The animation running now, for the log.
    run: Option<Run>,
    /// Zoom/fade for standard panels, retained at rest so close can reverse it.
    pub panel_motion: Option<crate::anim::PanelMotion>,
    /// The island panel's open animation and pill origin, retained for its close.
    pub grow: Option<(std::time::Instant, R)>,
    /// The island panel's close animation: the grow played backwards, from when it closed.
    pub shrink: Option<(std::time::Instant, R)>,
}

/// Frames of one animation: when it began, how many were drawn, the slowest one (ms), and what moved.
struct Run { t0: std::time::Instant, frames: u32, worst: f32, what: &'static str }

struct Drag { start: POINT, from: POINT, moved: bool, snap: Vec<(i32, i32, i32, i32)> }

pub const CLASS: windows::core::PCWSTR = w!("zor-ui-widget");
/// Not in the WindowsAndMessaging module of the windows crate.
pub const WM_MOUSELEAVE: u32 = 0x02A3;
/// Shell -> app bar notifications (ABN_POSCHANGED...).
pub const WM_APPBAR: u32 = WM_APP + 1;
/// GWLP_USERDATA marker for pinned windows (bars).
const PINNED: isize = 3;

pub fn register(proc_: WNDPROC) {
    unsafe {
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: proc_,
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    }
}

impl Win {
    /// `click_through`: mouse goes to whatever is underneath (hover popups).
    pub fn new(view: Box<dyn View>, title: &str, x: i32, y: i32, z: Z, click_through: bool) -> windows::core::Result<Win> {
        unsafe {
            let mut ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if z == Z::Top { ex |= WS_EX_TOPMOST; }
            if click_through { ex |= WS_EX_TRANSPARENT; }
            let hwnd = CreateWindowExW(ex, CLASS, &windows::core::HSTRING::from(title), WS_POPUP, x, y, 1, 1, None, None, GetModuleHandleW(None)?, None)?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, z as isize); // read by wndproc without borrowing the app
            if view.accepts_files() { DragAcceptFiles(hwnd, true); }
            let file_drop = if view.accepts_files() {
                match crate::filedrop::Registration::new(hwnd, view.file_receiver()) {
                    Ok(target) => Some(target),
                    Err(e) => { crate::log::line(&format!("file drag registration failed: {e}")); None }
                }
            } else { None };
            let dc = CreateCompatibleDC(None);
            Ok(Win { hwnd, part: crate::perf::group(title), view, file_drop, drag_key: None, appbar: false, dc, dib: HBITMAP::default(), old: HGDIOBJ::default(), bits: std::ptr::null_mut(), px: (0, 0),
                hits: vec![], texts: vec![], selection: None, text_press: None, selecting: false, bars: vec![], sdrag: None, hover: 0, press: 0, drag: None, rsz: None, held: false, last: (u64::MAX, String::new(), 0, (0, 0)), painted: std::time::Instant::now(), gliding: false, still: None, run: None, panel_motion: None, grow: None, shrink: None })
        }
    }

    /// Explorer may reject direct creation of a custom layered child. Attach the hidden popup before painting.
    pub fn desktop_child(view: Box<dyn View>, title: &str, at: (i32, i32), parent: HWND) -> windows::core::Result<Win> {
        let win = Self::new(view, title, 0, 0, Z::Normal, true)?;
        unsafe {
            let style = GetWindowLongPtrW(win.hwnd, GWL_STYLE);
            SetWindowLongPtrW(win.hwnd, GWL_STYLE, (style & !(WS_POPUP.0 as isize)) | WS_CHILD.0 as isize);
            let result = SetParent(win.hwnd, parent);
            // SetParent can return a null previous parent on success for a popup.
            if GetParent(win.hwnd).ok() != Some(parent) {
                result?;
                return Err(windows::core::Error::from_win32());
            }
        }
        win.move_to(at.0, at.1);
        Ok(win)
    }

    pub fn scale(&self) -> f32 { unsafe { GetDpiForWindow(self.hwnd) as f32 / 96.0 } }

    pub fn show(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let z = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            if z == Z::Bottom as isize || z == Z::AboveWallpaper as isize {
                let _ = SetWindowPos(self.hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    /// Keeps the window above every other window, or lets it go back among them (the buddy chat's pin).
    pub fn set_topmost(&self, on: bool) {
        unsafe { let _ = SetWindowPos(self.hwnd, if on { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    }

    /// Puts a topmost window above the other topmost ones (a tooltip over the popup it describes).
    pub fn raise(&self) {
        unsafe { let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    }

    /// Keeps the window where it is: the shell moves windows out of a new app bar strip,
    /// including the app bar itself.
    pub fn pin(&self) { unsafe { SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, PINNED); } }

    /// Lets the window take keyboard focus (popups, a notes card being typed in); off again for click-through widgets.
    pub fn set_focusable(&self, on: bool) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let flag = WS_EX_NOACTIVATE.0 as isize;
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, if on { ex & !flag } else { ex | flag });
        }
    }

    /// Takes the keyboard focus. Windows only lets the process that got the last input do that, and a
    /// shortcut's key went to GlazeWM, so a no-op key (F24) first makes this process eligible
    /// (cmd_focus_widget in end4_bridge.py does the same).
    pub fn focus(&self) {
        unsafe {
            keybd_event(0x87, 0, KEYBD_EVENT_FLAGS(0), 0);
            keybd_event(0x87, 0, KEYEVENTF_KEYUP, 0);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    /// Size of the last paint in physical px.
    pub fn size_px(&self) -> (i32, i32) { self.px }

    /// Window rect in physical px.
    pub fn rect(&self) -> RECT {
        let mut r = RECT::default();
        unsafe { let _ = GetWindowRect(self.hwnd, &mut r); }
        r
    }

    pub fn hide(&self) { unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); } }

    /// True once the close animation (`shrink`) has run its course: the window can be dropped.
    pub fn shrunk(&self) -> bool { self.shrink.is_some_and(|(t0, _)| t0.elapsed().as_secs_f32() >= crate::anim::GROW_SECS) || self.panel_motion.is_some_and(|m| m.closing() && m.done()) }

    /// Mouse input goes through the window: it is fading out and must not take clicks.
    pub fn pass_mouse(&self) { unsafe { let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE); SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | WS_EX_TRANSPARENT.0 as isize); } }
    pub fn visible(&self) -> bool { unsafe { IsWindowVisible(self.hwnd).as_bool() } }
    pub fn part_name(&self) -> &str { &self.part }

    pub fn pos(&self) -> (i32, i32) {
        let mut r = RECT::default();
        unsafe { let _ = GetWindowRect(self.hwnd, &mut r); }
        (r.left, r.top)
    }

    pub fn move_to(&self, x: i32, y: i32) {
        unsafe { let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
    }

    /// Reserves `h` physical px along `edge` of the monitor for this window (dockToEdge), so
    /// maximised windows and GlazeWM's tiling stay clear of it.
    pub fn dock(&mut self, mon: RECT, edge: crate::bar::Edge, h: i32) {
        unsafe {
            let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: self.hwnd, uCallbackMessage: WM_APPBAR, uEdge: edge.abe(),
                rc: crate::bar::strip(mon, edge, h), ..Default::default() };
            if !self.appbar {
                // Explorer leaves tool windows out when it lays out app bars; WS_EX_NOACTIVATE alone
                // keeps the bar off the taskbar and out of Alt+Tab.
                let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) & !(WS_EX_TOOLWINDOW.0 as isize);
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex);
                SHAppBarMessage(ABM_NEW, &mut d);
                self.appbar = true;
            }
            SHAppBarMessage(ABM_QUERYPOS, &mut d);
            d.rc = crate::bar::strip(d.rc, edge, h); // the shell may have moved the edge in, past other app bars
            SHAppBarMessage(ABM_SETPOS, &mut d);
        }
    }

    /// True when the view has been due for a frame (`View::frame_ms`) since it last painted. One
    /// animation mustn't drag every other window down to its rate.
    pub fn due(&self, now: std::time::Instant, ms: u32) -> bool {
        if ms <= SMOOTH { return true; } // FRAME comes once per screen refresh
        // Windows timers tick every ~15.6 ms, so a 33 ms timer fires at ~31 ms: without slack every
        // other tick is skipped and a 30 fps animation (Gojo's walk) runs at 15 fps.
        now.duration_since(self.painted) >= std::time::Duration::from_millis((ms - ms / 4) as u64)
    }

    pub fn animation_ms(&self) -> u32 {
        if self.gliding { SMOOTH } else { self.view.frame_ms() }
    }

    /// Static windows still update on input, data changes and the regular clock tick.
    pub fn update_frame(&mut self, g: &Gfx, cx: &Ctx, now: std::time::Instant) {
        let ms = self.animation_ms();
        if ms != 0 || self.view.poll_ms() != 0 || self.last.0 != cx.ver {
            self.draw(g, cx, ms != 0 && self.due(now, ms), true);
        }
    }

    /// Asks for a repaint on the next screen refresh, so a burst of mouse messages costs one paint.
    pub fn soon(&mut self) { self.gliding = true; }

    pub fn hovered(&self) -> u32 { self.hover }

    /// The pointer is dragging something inside the window: a slider, a scrollbar or a text selection.
    pub fn holding(&self) -> bool { self.held || self.sdrag.is_some() || self.text_press.is_some() }

    /// An edge is being dragged: the window moves at once, so its picture must follow at once too.
    pub fn resizing(&self) -> bool { self.rsz.is_some() }

    /// The window shows now: its opening starts here, so the paints and placing before it take none of its time.
    pub fn restart_motion(&mut self) {
        if self.panel_motion.is_some() { self.panel_motion = Some(crate::anim::PanelMotion::open()); }
        if let Some(g) = &mut self.grow { g.0 = std::time::Instant::now(); }
        self.run = None;
    }

    /// The window is about to close: what it shows now is the picture its close animation moves, painted no more.
    pub fn freeze(&mut self) {
        if self.still.is_none() && !self.bits.is_null() { self.still = Some(unsafe { std::slice::from_raw_parts(self.bits, (self.px.0.max(1) * self.px.1.max(1) * 4) as usize) }.to_vec()); }
        self.gliding = true; // a frame per refresh from the first one
    }

    fn closing(&self) -> bool { self.shrink.is_some() || self.panel_motion.is_some_and(|m| m.closing()) }

    /// The window is opening or closing, and has not arrived yet.
    fn in_motion(&self) -> bool {
        self.closing() || self.grow.is_some_and(|(t0, _)| t0.elapsed().as_secs_f32() < crate::anim::GROW_SECS) || self.panel_motion.is_some_and(|m| !m.done())
    }

    /// Counts a frame of the running animation, and logs the animation when it ends.
    fn count_frame(&mut self, began: std::time::Instant, moving: bool) {
        let ms = began.elapsed().as_secs_f32() * 1000.0;
        if self.gliding {
            let what = if !moving { "scroll" } else if self.closing() { "close" } else { "open" };
            if self.run.as_ref().is_some_and(|r| r.what != what) { self.log_run(); }
            let run = self.run.get_or_insert(Run { t0: began, frames: 0, worst: 0.0, what });
            run.frames += 1;
            run.worst = run.worst.max(ms);
        } else { self.log_run(); }
    }

    /// Ends the running animation and logs it; under 10 frames it is a single wheel notch or less, not worth a line.
    fn log_run(&mut self) {
        let Some(run) = self.run.take().filter(|r| r.frames >= 10) else { return };
        let secs = run.t0.elapsed().as_secs_f32();
        crate::log::line(&format!("motion: {} {}, {} frames in {:.0} ms ({:.0} fps), slowest frame {:.1} ms", self.part, run.what, run.frames, secs * 1000.0, run.frames as f32 / secs, run.worst));
    }

    /// Repaints if the view's picture could have changed (data version, time key, hover, DPI).
    pub fn update(&mut self, g: &Gfx, cx: &Ctx, force: bool) { self.draw(g, cx, force, false) }

    /// `frame`: only the clock moved (no input), so a window that is opening or closing may reuse its finished picture.
    pub fn draw(&mut self, g: &Gfx, cx: &Ctx, force: bool, frame: bool) {
        let began = std::time::Instant::now();
        let _preview = (self.part != "settings").then(crate::conf::hide_preview);
        let rect = self.rect();
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe { let _ = GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut info); }
        let mon = info.rcMonitor;
        let _surface = crate::conf::surface_scope([rect.left, rect.top, rect.right, rect.bottom], [mon.left, mon.top, mon.right, mon.bottom]);
        let grid_x = |x: i32| (x - mon.left) * 8 / (mon.right - mon.left).max(1);
        let grid_y = |y: i32| (y - mon.top) * 8 / (mon.bottom - mon.top).max(1);
        let key = format!("{}@{},{}:{},{},{},{}", self.view.key(cx), mon.left, mon.top, grid_x(rect.left), grid_y(rect.top), grid_x(rect.right), grid_y(rect.bottom));
        let s = self.scale();
        let (w, h) = self.view.size(g, cx, s);
        let frozen = frame && cx.motion && self.closing() && self.still.is_some();
        let px = if frozen { self.px } else { ((w * s).ceil() as i32, (h * s).ceil() as i32) };
        let now = (if self.view.key_only() { 0 } else { cx.ver }, key, self.hover, px);
        if !force && now == self.last { return; }
        let moving = cx.motion && self.in_motion();
        let reuse = frozen || frame && moving && now == self.last && self.still.is_some();
        self.last = now;
        unsafe {
            if px != self.px || self.bits.is_null() {
                if !self.dib.is_invalid() { SelectObject(self.dc, self.old); let _ = DeleteObject(HGDIOBJ::from(self.dib)); }
                let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: px.0.max(1), biHeight: -px.1.max(1), biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
                let mut bits = std::ptr::null_mut();
                let Ok(dib) = CreateDIBSection(self.dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                    // the old DIB is already deleted: forget it, so the next paint allocates again
                    self.dib = HBITMAP::default();
                    self.old = HGDIOBJ::default();
                    self.bits = std::ptr::null_mut();
                    self.px = (0, 0);
                    self.last = (u64::MAX, String::new(), 0, (0, 0));
                    return;
                };
                self.dib = dib;
                self.old = SelectObject(self.dc, HGDIOBJ::from(dib));
                self.bits = bits as *mut u8;
                self.px = px;
                crate::perf::buffer(self.hwnd.0 as isize, &self.part, (px.0.max(1) as u64) * (px.1.max(1) as u64) * 4);
            }
            let (pw, ph) = (px.0.max(1) as u32, px.1.max(1) as u32);
            let pixels = std::slice::from_raw_parts_mut(self.bits, (pw * ph * 4) as usize);
            if !reuse {
                let Some(mut c) = Canvas::new(g, pixels, pw, ph, s, self.hover) else { return };
                crate::ui::MOVING.with(|m| m.set(false));
                crate::ui::BARS.with(|b| b.borrow_mut().clear());
                let t0 = std::time::Instant::now();
                c.selection = self.selection;
                let ((), kept, _) = crate::perf::measure(|| self.view.paint(&mut c, cx));
                crate::perf::kept(&self.part, kept);
                let selection_changed = self.selection.is_some() && (self.texts.len() != c.texts.len() || self.texts.iter().zip(&c.texts).any(|(a, b)| a.text != b.text));
                self.texts = std::mem::take(&mut c.texts);
                crate::perf::paint(&self.part, t0.elapsed().as_nanos() as u64);
                self.gliding = crate::ui::MOVING.with(|m| m.get());
                self.hits = std::mem::take(&mut c.hits);
                if let Some(drop) = &self.file_drop { drop.update(self.view.file_regions(&self.hits, w, h)); }
                self.bars = crate::ui::BARS.with(|b| std::mem::take(&mut *b.borrow_mut()));
                drop(c);
                if selection_changed {
                    self.selection = None;
                    self.text_press = None;
                    self.selecting = false;
                    self.update(g, cx, true);
                    return;
                }
                self.still = moving.then(|| std::slice::from_raw_parts(self.bits, (pw * ph * 4) as usize).to_vec());
            }
            let size = SIZE { cx: pw as i32, cy: ph as i32 };
            let src = POINT::default();
            let mut alpha = 255u8;
            if !cx.motion { self.grow = None; self.shrink = None; self.panel_motion = None; } // reduced motion: the panel appears and goes at full size
            // the shrink is the open curve backwards: the card at the close, the pill at the end
            let morph = match (self.grow, self.shrink) {
                (_, Some((t0, from))) => Some(((crate::anim::GROW_SECS - t0.elapsed().as_secs_f32()).max(0.0), from, true)),
                (Some((t0, from)), None) => Some((t0.elapsed().as_secs_f32(), from, false)),
                _ => None,
            };
            if let Some((at, from, closing)) = morph {
                // the card sits ISLAND_SHADOW_ROOM inside the window (island.rs and island_legacy.rs both draw it there).
                // shortcut: the shadow outside the card is cut while it morphs and shows when it is done; drawing it per
                // frame needs the view to paint at the morph's size.
                let room = crate::tokens::ISLAND_SHADOW_ROOM * s;
                let to = R::new(room, room, pw as f32 - 2.0 * room, ph as f32 - 2.0 * room);
                let (shape, rad, a, done) = crate::anim::morph(at, from, to, crate::tokens::ISLAND_PANEL_R * s);
                if closing || !done {
                    self.gliding = true; // a frame per refresh until it has grown or shrunk
                    alpha = a;
                    let pixels = std::slice::from_raw_parts_mut(self.bits, (pw * ph * 4) as usize);
                    if let Some(still) = self.still.as_ref().filter(|_| reuse) { pixels.copy_from_slice(still); }
                    crate::anim::clip_round(pixels, pw as usize, shape, rad);
                }
            }
            if let Some(motion) = self.panel_motion {
                if !motion.done() || motion.closing() {
                    self.gliding = true;
                    let progress = motion.value();
                    let zoom = 0.94 + 0.06 * progress;
                    // Transform the finished premultiplied bitmap, including its shadow.
                    // Keep the HWND stable so layout and monitor placement do not move.
                    let pixels = std::slice::from_raw_parts_mut(self.bits, (pw * ph * 4) as usize);
                    if let Some(still) = &self.still { crate::anim::zoom_into(still, pixels, pw as usize, ph as usize, zoom); }
                    alpha = (255.0 * progress).round() as u8;
                }
            }
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let _ = UpdateLayeredWindow(self.hwnd, None, None, Some(&size), self.dc, Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        }
        self.painted = std::time::Instant::now();
        self.count_frame(began, moving);
    }

    fn text_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        self.texts.iter().enumerate().rev().find(|(_, t)| t.contains(x, y)).map(|(i, t)| (i, t.index(x, y)))
    }

    pub fn selection_key(&mut self, ev: &Input) -> bool {
        if let Input::Key { vk: 0x43, ctrl: true, .. } = ev {
            if let Some(text) = self.selected_text() { copy_selection(&text, "Ctrl+C"); return true; }
        }
        false
    }

    /// The text selected with the mouse across the window's text runs; None when nothing is selected.
    fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection?;
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        if a == b { return None; }
        let mut parts = Vec::new();
        for i in a.0..=b.0 {
            let t = self.texts.get(i)?;
            let start = if i == a.0 { a.1 } else { 0 };
            let end = if i == b.0 { b.1 } else { t.text.len() };
            if let Some(text) = t.text.get(start..end) { parts.push((t.sep, text)); }
        }
        Some(join_runs(&parts))
    }

    fn hit_at(&self, x: f32, y: f32) -> u32 {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map_or(0, |&(_, id)| id)
    }

    pub(crate) fn contains_screen_hit(&self, p: POINT, id: u32) -> bool {
        if !self.visible() { return false; }
        let bounds = self.rect();
        if p.x < bounds.left || p.x >= bounds.right || p.y < bounds.top || p.y >= bounds.bottom { return false; }
        let scale = self.scale();
        let (x, y) = ((p.x - bounds.left) as f32 / scale, (p.y - bounds.top) as f32 / scale);
        self.hits.iter().any(|(r, hit)| *hit == id && r.contains(x, y))
    }
    /// Moves the dragged scrollbar's thumb to pointer y (CSS px).
    fn sbar_to(&self, y: f32) {
        let Some((id, off)) = self.sdrag else { return };
        if let Some(b) = self.bars.iter().find(|b| b.id == id) {
            b.pend.set(Some(b.target(y, off)));
        }
    }
    fn xy(&self, lp: LPARAM) -> (f32, f32) {
        let s = self.scale();
        ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s)
    }
    fn hit_lp(&self, lp: LPARAM) -> u32 { let (x, y) = self.xy(lp); self.hit_at(x, y) }

    /// Mouse input -> view events. Returns true if a card drag just ended.
    pub fn mouse(&mut self, msg: u32, wp: WPARAM, lp: LPARAM, cx: &mut Ctx) -> bool {
        unsafe {
            match msg {
                WM_DROPFILES => {
                    let drop = HDROP(wp.0 as *mut _);
                    let mut point = POINT::default();
                    let client = DragQueryPoint(drop, &mut point).as_bool();
                    let mut paths = Vec::new();
                    if client {
                        for i in 0..DragQueryFileW(drop, u32::MAX, None) {
                            let n = DragQueryFileW(drop, i, None);
                            let mut buf = vec![0u16; n as usize + 1];
                            DragQueryFileW(drop, i, Some(&mut buf));
                            use std::os::windows::ffi::OsStringExt;
                            paths.push(std::path::PathBuf::from(std::ffi::OsString::from_wide(&buf[..n as usize])));
                        }
                    }
                    DragFinish(drop);
                    if !paths.is_empty() {
                        let scale = self.scale();
                        let hit = self.hit_at(point.x as f32 / scale, point.y as f32 / scale);
                        self.view.input(Input::Files(hit, paths), cx);
                    }
                }
                WM_MOUSEMOVE => {
                    if let Some((sx, sy)) = self.text_press {
                        let (x, y) = self.xy(lp);
                        if self.selecting || (x - sx).powi(2) + (y - sy).powi(2) >= 16.0 {
                            self.selecting = true;
                            if let Some(end) = self.text_at(x, y).or_else(|| self.texts.iter().enumerate().min_by(|(_, a), (_, b)| {
                                let dist = |r: R| (x - x.clamp(r.x, r.x + r.w)).powi(2) + (y - y.clamp(r.y, r.y + r.h)).powi(2);
                                dist(a.rect).total_cmp(&dist(b.rect))
                            }).map(|(i, t)| (i, t.index(x, y)))) {
                                if let Some((start, _)) = self.selection { self.selection = Some((start, end)); }
                            }
                            cx.ver += 1;
                        }
                        return false;
                    }
                    if let Some(d) = &mut self.drag {
                        let mut p = POINT::default();
                        let _ = GetCursorPos(&mut p);
                        let (dx, dy) = (p.x - d.start.x, p.y - d.start.y);
                        if !d.moved && dx * dx + dy * dy < 16 { return false; } // a move under 4px is still a click
                        d.moved = true;
                        let (mut nx, mut ny) = (d.from.x + dx, d.from.y + dy);
                        // Figma-style guides: cards line up with each other unless Alt is held or Settings turns it off
                        if !d.snap.is_empty() && GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000 == 0 {
                            let k = GetDpiForWindow(self.hwnd) as f32 / 96.0;
                            let mut r = RECT::default();
                            let _ = GetWindowRect(self.hwnd, &mut r);
                            let m = (4.0 * k).round() as i32;
                            (nx, ny) = crate::desk::snap_card((nx, ny), (r.right - r.left, r.bottom - r.top), m, &d.snap, (crate::desk::snap_gap(self.drag_key.as_deref()) * k).round() as i32, (8.0 * k).round() as i32);
                            if crate::guides::wanted(cx) { crate::guides::set(crate::guides::align_lines((nx + m, ny + m, nx + r.right - r.left - m, ny + r.bottom - r.top - m), &d.snap)); }
                        } else { crate::guides::clear(); }
                        let _ = SetWindowPos(self.hwnd, None, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                        return false;
                    }
                    if let (Some((edge, p0, r0)), Some((min, max))) = (self.rsz, self.view.limits()) {
                        let mut p = POINT::default();
                        let _ = GetCursorPos(&mut p);
                        let s = self.scale();
                        let px = |(w, h): (f32, f32)| ((w * s).round() as i32, (h * s).round() as i32);
                        let (x, y, w, h) = drag_rect(r0, edge, (p.x - p0.x, p.y - p0.y), px(min), px(max));
                        self.view.resize(w as f32 / s, h as f32 / s);
                        self.move_to(x, y);
                        cx.ver += 1;
                        return false;
                    }
                    if self.view.limits().is_some() {
                        let (x, y) = self.xy(lp);
                        let s = self.scale();
                        EDGE_HOT.with(|e| e.set(edge_in(x, y, self.px.0 as f32 / s, self.px.1 as f32 / s, self.view.inset())));
                    }
                    if self.sdrag.is_some() { let (_, y) = self.xy(lp); self.sbar_to(y); cx.ver += 1; return false; }
                    if self.held {
                        let (x, y) = self.xy(lp);
                        self.view.input(Input::Drag(self.press, x, y, Phase::Move), cx);
                    }
                    let id = self.hit_lp(lp);
                    let (x, y) = self.xy(lp);
                    TEXT_HOT.with(|h| h.set(self.text_at(x, y).is_some()));
                    HAND_HOT.with(|h| h.set(self.view.hand(id)));
                    if id != self.hover { self.hover = id; self.view.input(Input::Hover(id), cx); }
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                WM_MOUSELEAVE => {
                    TEXT_HOT.with(|h| h.set(false));
                    HAND_HOT.with(|h| h.set(false));
                    if EDGE_HOT.with(|e| e.replace((0, 0))) != (0, 0) || self.hover != 0 { self.hover = 0; self.view.input(Input::Hover(0), cx); }
                }
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                    let (x, y) = self.xy(lp);
                    if msg == WM_LBUTTONDOWN && self.view.limits().is_some() {
                        let s = self.scale();
                        let edge = edge_in(x, y, self.px.0 as f32 / s, self.px.1 as f32 / s, self.view.inset());
                        if edge != (0, 0) {
                            let mut p = POINT::default();
                            let _ = GetCursorPos(&mut p);
                            let r = self.rect();
                            self.rsz = Some((edge, p, (r.left, r.top, r.right - r.left, r.bottom - r.top)));
                            SetCapture(self.hwnd);
                            return false;
                        }
                    }
                    self.press = self.hit_lp(lp);
                    if msg == WM_LBUTTONDOWN && self.press >= crate::ui::SBAR {
                        if let Some(b) = self.bars.iter().find(|b| b.id == self.press) {
                            self.sdrag = Some((b.id, b.grab(y)));
                            self.sbar_to(y); cx.ver += 1;
                        }
                        self.press = 0;
                        SetCapture(self.hwnd);
                        return false;
                    }
                    if msg == WM_LBUTTONDOWN {
                        self.selection = None;
                        if let Some(at) = self.text_at(x, y) {
                            self.selection = Some((at, at));
                            self.text_press = Some((x, y));
                            self.selecting = false;
                            SetCapture(self.hwnd);
                            cx.ver += 1;
                            return false;
                        }
                        cx.ver += 1;
                    }
                    if msg == WM_LBUTTONDOWN && self.press != 0 {
                        self.held = true;
                        self.view.input(Input::Drag(self.press, x, y, Phase::Start), cx);
                    }
                    if msg == WM_LBUTTONDOWN && self.press == 0 && (self.drag_key.is_some() || y < self.view.movable()) {
                        let mut p = POINT::default();
                        let _ = GetCursorPos(&mut p);
                        let (x, y) = self.pos();
                        let k = GetDpiForWindow(self.hwnd) as f32 / 96.0;
                        let snap = if self.drag_key.is_some() && cx.cfg.get("desktop.snap").as_bool() != Some(false) { crate::desk::snap_targets(self.hwnd, (4.0 * k).round() as i32) } else { vec![] };
                        self.drag = Some(Drag { start: p, from: POINT { x, y }, moved: false, snap });
                    }
                    SetCapture(self.hwnd);
                }
                WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                    let _ = ReleaseCapture();
                    if msg == WM_LBUTTONUP && self.text_press.take().is_some() {
                        if self.selecting { self.selecting = false; self.press = 0; return false; }
                        self.selection = None;
                    }
                    if self.sdrag.take().is_some() { return false; }
                    if self.rsz.take().is_some() { self.view.resize_end(); return false; }
                    if self.held && msg == WM_LBUTTONUP {
                        self.held = false;
                        let (x, y) = self.xy(lp);
                        self.view.input(Input::Drag(self.press, x, y, Phase::End), cx);
                    }
                    if let Some(d) = self.drag.take() { crate::guides::clear(); if d.moved { return true; } }
                    // a right-click on selected text opens the menu with Copy first, instead of clicking what is under it
                    let sel = if msg == WM_RBUTTONUP { self.selected_text() } else { None };
                    let id = self.hit_lp(lp);
                    if sel.is_none() && id != 0 && id == self.press {
                        let b = match msg { WM_RBUTTONUP => Btn::Right, WM_MBUTTONUP => Btn::Middle, _ => Btn::Left };
                        self.view.input(Input::Click(id, b), cx);
                    }
                    if msg == WM_RBUTTONUP {
                        let mut items = self.view.context(id, cx);
                        if let Some(text) = sel { items.insert(0, Item::new("content_copy", "Copy", move |_| copy_selection(&text, "the right-click menu"))); }
                        if !items.is_empty() {
                            let m = GetMessagePos(); // where the click was, not where the pointer is by the time we get here
                            cx.actions.push(Action::Menu(items, (m as i16 as i32, (m >> 16) as i16 as i32)));
                        }
                    }
                    self.press = 0;
                }
                WM_LBUTTONDBLCLK => { let id = self.hit_lp(lp); if id != 0 { self.view.input(Input::Click(id, Btn::Double), cx); } }
                WM_MOUSEWHEEL => {
                    // wheel coordinates are screen px
                    let (mut r, s) = (RECT::default(), self.scale());
                    let _ = GetWindowRect(self.hwnd, &mut r);
                    let (x, y) = (((lp.0 & 0xFFFF) as i16 as i32 - r.left) as f32 / s, (((lp.0 >> 16) & 0xFFFF) as i16 as i32 - r.top) as f32 / s);
                    let d = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
                    let _id = self.hit_at(x, y);
                    let id = self.hits.iter().rev().find(|(r, i)| *i < crate::ui::SBAR && r.contains(x, y)).map_or(0, |&(_, i)| i);
                    if id != 0 { self.view.input(Input::Wheel(id, d), cx); }
                }
                _ => {}
            }
        }
        false
    }
}

impl Drop for Win {
    fn drop(&mut self) {
        self.log_run(); // a closing window goes with its last frame
        self.file_drop.take(); // Revoke OLE before destroying its window.
        crate::perf::forget(self.hwnd.0 as isize);
        unsafe {
            if self.appbar {
                let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: self.hwnd, ..Default::default() };
                SHAppBarMessage(ABM_REMOVE, &mut d);
            }
            if !self.dib.is_invalid() { SelectObject(self.dc, self.old); let _ = DeleteObject(HGDIOBJ::from(self.dib)); }
            let _ = DeleteDC(self.dc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Window messages that need no app state (so they work while the app is busy painting).
pub unsafe fn early(hwnd: HWND, msg: u32, _wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT && EDGE_HOT.with(|e| e.get()) != (0, 0) => {
            let (ex, ey) = EDGE_HOT.with(|e| e.get());
            let c = match (ex, ey) { (0, _) => IDC_SIZENS, (_, 0) => IDC_SIZEWE, _ if ex == ey => IDC_SIZENWSE, _ => IDC_SIZENESW };
            SetCursor(LoadCursorW(None, c).unwrap_or_default());
            Some(LRESULT(1))
        }
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT && TEXT_HOT.with(|h| h.get()) => {
            SetCursor(LoadCursorW(None, IDC_IBEAM).unwrap_or_default());
            return Some(LRESULT(1));
        }
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT && HAND_HOT.with(|h| h.get()) => {
            SetCursor(LoadCursorW(None, IDC_HAND).unwrap_or_default());
            Some(LRESULT(1))
        }
        WM_MOUSEACTIVATE => {
            let noact = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_NOACTIVATE.0 as isize != 0;
            Some(LRESULT(if noact { MA_NOACTIVATE } else { MA_ACTIVATE } as isize))
        }
        WM_WINDOWPOSCHANGING if [Z::Bottom as isize, Z::AboveWallpaper as isize].contains(&GetWindowLongPtrW(hwnd, GWLP_USERDATA)) => {
            let wp = &mut *(lp.0 as *mut WINDOWPOS);
            let z = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            // Place desktop cards immediately above the top-level wallpaper if it has one.
            let before = if z == Z::AboveWallpaper as isize {
                FindWindowW(CLASS, &windows::core::HSTRING::from(crate::desk::coastal::TITLE)).ok()
                    .and_then(|backdrop| GetWindow(backdrop, GW_HWNDPREV).ok())
                    .unwrap_or(HWND_BOTTOM)
            } else { HWND_BOTTOM };
            if before == hwnd {
                wp.flags |= SWP_NOZORDER;
            } else {
                wp.hwndInsertAfter = before;
                wp.flags &= !SWP_NOZORDER;
            }
            Some(LRESULT(0))
        }
        WM_WINDOWPOSCHANGING if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == PINNED => {
            (*(lp.0 as *mut WINDOWPOS)).flags |= SWP_NOMOVE;
            Some(LRESULT(0))
        }
        _ => None,
    }
}
