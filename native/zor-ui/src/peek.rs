//! Live window previews over a dock icon, as the taskbar shows them: one card per window with its title, a
//! close button and a DWM thumbnail of the window. A click on a card goes to that window.
//!
//! DWM doesn't draw thumbnails into layered windows (every `Win` is one), so each thumbnail gets a small plain
//! window of its own laid over its card. Those pass the mouse to the card underneath (HTTRANSPARENT).

use crate::{
    app::{self, Action, App, Ctx},
    dock,
    gfx::{alpha, ico, txt, Align, Canvas, Gfx, Pixmap, R},
    glaze, log, ui,
    win::{Btn, Input, View, Win, Z},
};
use std::{
    cell::Cell,
    sync::{atomic::{AtomicIsize, Ordering}, Mutex, Once},
    time::{Duration, Instant},
};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

/// One window in a preview.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot { pub id: String, pub hwnd: isize, pub title: String, pub focus: bool, pub minimized: bool }

/// A preview to show: the app, its windows, the icon it hangs from and the monitor (screen px: left, top,
/// right, bottom), and whether the dock is on the right edge.
#[derive(Clone, Debug, PartialEq)]
pub struct Req { pub app: String, pub wins: Vec<Shot>, pub anchor: [i32; 4], pub mon: [i32; 4], pub right: bool }

/// The preview asked for (shown, or about to be).
static WANT: Mutex<Option<Req>> = Mutex::new(None);
/// The preview window, 0 when none.
static OPEN: AtomicIsize = AtomicIsize::new(0);

/// Room around the panel for its shadow, CSS px.
const ROOM: f32 = 12.0;
/// The panel's inside padding around the cards.
const PAD: f32 = 12.0;
/// Between two cards.
const GAP: f32 = 8.0;
/// A card's width, its title row, and the thumbnail box under the title.
const CARD_W: f32 = 216.0;
const TITLE_H: f32 = 30.0;
const THUMB_H: f32 = 120.0;
/// A card's inside padding: left of the title, around the thumbnail.
const CARD_PAD: f32 = 8.0;
/// The close button in a card's title row.
const CLOSE_W: f32 = 28.0;
/// Between the icon and the panel.
const OFFSET: f32 = 6.0;
/// Most cards in one preview.
/// shortcut: windows past this are left out (the right-click menu lists 10), scroll them if someone has more.
const MAX_CARDS: usize = 6;
/// How long the pointer may be off the icon and the preview before it closes.
const LINGER: Duration = Duration::from_millis(300);
/// Open animation: the cards rise this far (CSS px) while the thumbnails fade in, over FADE seconds.
const RISE: f32 = 8.0;
const FADE: f32 = 0.18;
/// Hit ids of the close buttons: CLOSE_ID + card.
const CLOSE_ID: u32 = 1000;

/// The app whose preview is up (or asked for) on monitor `mon`.
pub fn showing(mon: [i32; 4]) -> Option<String> { WANT.lock().ok()?.as_ref().filter(|r| r.mon == mon).map(|r| r.app.clone()) }

/// Shows `req`, or closes the preview (None). Cheap to call every frame: only a change does anything.
pub fn want(req: Option<Req>) {
    let Ok(mut w) = WANT.lock() else { return };
    if *w == req { return; }
    *w = req.clone();
    drop(w);
    app::post(Box::new(move |cx| cx.actions.push(Action::Peek(req))));
}

/// Replaces the preview window with one for `req` (Action::Peek).
pub fn apply(app: &mut App, req: Option<Req>) {
    let old = OPEN.swap(0, Ordering::Relaxed);
    if old != 0 { app.wins.retain(|w| w.hwnd.0 as isize != old); }
    let Some(req) = req else { if old != 0 { log::line("peek: closed"); } return };
    let Ok(mut w) = Win::new(Box::new(Peek::new(req.clone())), "Zor UI / peek", -32000, -32000, Z::Top, false) else {
        return log::line(&format!("peek: could not create the preview window for {}", req.app));
    };
    OPEN.store(w.hwnd.0 as isize, Ordering::Relaxed);
    crate::shellapp::keep_in_peek(w.hwnd.0 as isize);
    w.update(&app.g, &app.cx, true);
    let (x, y) = spot(&req, w.size_px(), w.scale());
    w.move_to(x, y);
    w.show();
    w.raise();
    w.update(&app.g, &app.cx, true); // now it knows where it is, so the thumbnails go over their cards
    app.wins.push(w);
}

/// Where the preview window goes (screen px): centred on the icon, OFFSET from it, inside the monitor.
pub fn spot(r: &Req, (w, h): (i32, i32), s: f32) -> (i32, i32) {
    let ([l, t, rt, b], [al, at, ar, ab]) = (r.mon, r.anchor);
    let off = ((OFFSET - ROOM) * s).round() as i32; // the shadow room is see-through
    if r.right { ((al - off - w).max(l), ((at + ab) / 2 - h / 2).clamp(t, (b - h).max(t))) }
    else { (((al + ar) / 2 - w / 2).clamp(l, (rt - w).max(l)), (at - off - h).max(t)) }
}

fn card_h() -> f32 { TITLE_H + THUMB_H + CARD_PAD }

/// Card `i` in the preview window (CSS px). Side by side over a bottom dock, stacked beside a right one.
pub fn card(i: usize, right: bool) -> R {
    let o = ROOM + PAD;
    if right { R::new(o, o + i as f32 * (card_h() + GAP), CARD_W, card_h()) } else { R::new(o + i as f32 * (CARD_W + GAP), o, CARD_W, card_h()) }
}

/// The preview window's size for `n` cards (CSS px).
pub fn size(n: usize, right: bool) -> (f32, f32) {
    let n = n.max(1) as f32;
    let o = 2.0 * (ROOM + PAD);
    if right { (o + CARD_W, o + n * card_h() + (n - 1.0) * GAP) } else { (o + n * CARD_W + (n - 1.0) * GAP, o + card_h()) }
}

/// The thumbnail inside box `b` for a `src`-sized window: as big as fits, its shape kept, centred.
pub fn fit(b: R, src: (i32, i32)) -> R {
    let (sw, sh) = (src.0.max(1) as f32, src.1.max(1) as f32);
    let k = (b.w / sw).min(b.h / sh);
    let (w, h) = ((sw * k).floor(), (sh * k).floor());
    R::new(b.x + ((b.w - w) / 2.0).round(), b.y + ((b.h - h) / 2.0).round(), w, h)
}

/// A live thumbnail: its host window, DWM's id for it, and the source window's size.
struct Thumb { host: HWND, id: isize, src: (i32, i32) }

struct Peek {
    req: Req,
    /// One per card; None when there's no picture (minimized, or DWM refused).
    thumbs: Vec<Option<Thumb>>,
    /// The app icon, small for the title rows and big for cards with no picture.
    icons: Option<(Option<Pixmap>, Option<Pixmap>)>,
    born: Instant,
    hover: u32,
    /// When the pointer left the icon and the preview.
    away: Cell<Option<Instant>>,
    /// The card the pointer rests on and since when; after PEEK_AFTER its window shows alone (Aero Peek).
    hover_at: Option<(u32, Instant)>,
    /// The window Aero Peek shows now (0: none).
    peeked: isize,
}

/// How long the pointer rests on a card before every other window fades out (Aero Peek), as on the taskbar.
const PEEK_AFTER: std::time::Duration = std::time::Duration::from_millis(500);

const HOST_CLASS: windows::core::PCWSTR = w!("zor-ui-thumb");

/// Thumbnail hosts: the mouse goes through to the card underneath, and the background (seen while the
/// thumbnail fades in) is the panel's colour, kept in GWLP_USERDATA.
unsafe extern "system" fn host_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => {
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            let brush = CreateSolidBrush(COLORREF(GetWindowLongPtrW(h, GWLP_USERDATA) as u32));
            FillRect(HDC(wp.0 as *mut _), &r, brush);
            let _ = DeleteObject(brush);
            LRESULT(1)
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

fn host(color: u32) -> Option<HWND> {
    static CLASS: Once = Once::new();
    unsafe {
        let inst = GetModuleHandleW(None).ok()?;
        CLASS.call_once(|| { RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(host_proc), hInstance: inst.into(), lpszClassName: HOST_CLASS, ..Default::default() }); });
        let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, HOST_CLASS, w!("Zor UI / peek-thumb"), WS_POPUP, -32000, -32000, 1, 1, None, None, inst, None).ok()?;
        SetWindowLongPtrW(h, GWLP_USERDATA, color as isize);
        crate::shellapp::keep_in_peek(h.0 as isize);
        Some(h)
    }
}

/// An ARGB colour as a GDI COLORREF (0x00BBGGRR), alpha dropped.
fn colorref(c: u32) -> u32 { (c >> 16 & 0xFF) | (c & 0xFF00) | (c & 0xFF) << 16 }

impl Peek {
    fn new(req: Req) -> Peek {
        let mut thumbs = vec![];
        let mut failed = vec![];
        for s in req.wins.iter().take(MAX_CARDS) {
            let t = if s.minimized || s.hwnd == 0 { None } else { Self::thumb(s.hwnd) };
            if t.is_none() { failed.push(if s.minimized { "minimized" } else if s.hwnd == 0 { "no handle" } else { "DWM gave no picture" }); }
            thumbs.push(t);
        }
        let more = req.wins.len().saturating_sub(MAX_CARDS);
        log::line(&format!("peek: {}: {} windows, {} live thumbnails{}{}", req.app, req.wins.len(), thumbs.iter().flatten().count(),
            if failed.is_empty() { String::new() } else { format!(", none for {} ({})", failed.len(), failed.join(", ")) },
            if more > 0 { format!(", {more} left out (most {MAX_CARDS})") } else { String::new() }));
        Peek { req, thumbs, icons: None, born: Instant::now(), hover: 0, away: Cell::new(None), hover_at: None, peeked: 0 }
    }

    fn thumb(src: isize) -> Option<Thumb> {
        let h = host(0)?;
        unsafe {
            let Ok(id) = DwmRegisterThumbnail(h, HWND(src as *mut _)) else { let _ = DestroyWindow(h); return None };
            match DwmQueryThumbnailSourceSize(id) {
                Ok(s) if s.cx > 0 && s.cy > 0 => Some(Thumb { host: h, id, src: (s.cx, s.cy) }),
                _ => { let _ = DwmUnregisterThumbnail(id); let _ = DestroyWindow(h); None }
            }
        }
    }

    /// Closes window `i` of the preview and shows the rest (or nothing).
    fn close_window(&self, i: usize) {
        let Some(s) = self.req.wins.get(i) else { return };
        log::line(&format!("peek: closing {} window \"{}\"", self.req.app, dock::menu_title(&s.title, &self.req.app, 44)));
        glaze::command_on(&s.id, "close");
        let mut r = self.req.clone();
        r.wins.remove(i);
        want((!r.wins.is_empty()).then_some(r));
    }
}

impl Drop for Peek {
    fn drop(&mut self) {
        if self.peeked != 0 { crate::shellapp::live_preview(false, 0, 0); log::line("peek: Aero Peek off (preview closed)"); }
        for t in self.thumbs.iter().flatten() { unsafe { let _ = DwmUnregisterThumbnail(t.id); let _ = DestroyWindow(t.host); } }
    }
}

impl View for Peek {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { size(self.thumbs.len(), self.req.right) }

    fn frame_ms(&self) -> u32 { if self.born.elapsed().as_secs_f32() < FADE + 0.05 { crate::win::SMOOTH } else { 50 } }

    /// Closes the preview once the pointer has been off the icon and the preview for LINGER.
    fn key(&self, _: &Ctx) -> String {
        let mut p = POINT::default();
        let mut me = RECT::default();
        let inside = unsafe { GetCursorPos(&mut p).is_ok() && GetWindowRect(HWND(OPEN.load(Ordering::Relaxed) as *mut _), &mut me).is_ok() } && {
            let [al, at, ar, ab] = self.req.anchor;
            let within = |l: i32, t: i32, r: i32, b: i32| p.x >= l && p.x < r && p.y >= t && p.y < b;
            within(me.left, me.top, me.right, me.bottom) || within(al - 4, at - 4, ar + 4, ab + 4)
        };
        match (inside, self.away.get()) {
            (true, _) => self.away.set(None),
            (false, None) => self.away.set(Some(Instant::now())),
            (false, Some(t)) if t.elapsed() >= LINGER => want(None),
            _ => {}
        }
        String::new()
    }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        let t = &cx.theme;
        let e = if cx.motion { 1.0 - (1.0 - (self.born.elapsed().as_secs_f32() / FADE).min(1.0)).powi(3) } else { 1.0 }; // ease-out
        let rise = (1.0 - e) * RISE;
        let (dx, dy) = if self.req.right { (rise, 0.0) } else { (0.0, rise) };
        let (w, h) = size(self.thumbs.len(), self.req.right);
        ui::panel(c, cx, R::new(ROOM + dx, ROOM + dy, w - 2.0 * ROOM, h - 2.0 * ROOM), 16.0);
        let app = self.req.app.clone();
        if self.icons.is_none() {
            let px = |n: f32| (n * c.scale).round() as u32;
            self.icons = Some((dock::app_icon(c.g, &app, px(16.0)), dock::app_icon(c.g, &app, px(40.0))));
        }
        let mut origin = RECT::default();
        let placed = unsafe { GetWindowRect(HWND(OPEN.load(Ordering::Relaxed) as *mut _), &mut origin).is_ok() } && origin.left > -30000;
        let fill = colorref(ui::layer0(cx));
        // Aero Peek: the window of the card the pointer rests on shows alone, the rest fade (not for a minimized one)
        let want = self.hover_at.filter(|h| h.1.elapsed() >= PEEK_AFTER).and_then(|h| self.req.wins.get(h.0 as usize - 1)).filter(|s| !s.minimized && s.hwnd != 0);
        let to = want.map_or(0, |s| s.hwnd);
        if to != self.peeked {
            let ok = crate::shellapp::live_preview(to != 0, to, OPEN.load(Ordering::Relaxed));
            match want {
                Some(s) => log::line(&format!("peek: Aero Peek on {} window \"{}\"{}", app, dock::menu_title(&s.title, &app, 44), if ok { "" } else { " (refused)" })),
                None => log::line("peek: Aero Peek off"),
            }
            self.peeked = to;
        }
        for (i, s) in self.req.wins.iter().take(self.thumbs.len()).enumerate() {
            let k = card(i, self.req.right);
            let r = R::new(k.x + dx, k.y + dy, k.w, k.h);
            let on = c.hit(r, 1 + i as u32);
            let xr = R::new(r.x + r.w - 4.0 - CLOSE_W, r.y + 4.0, CLOSE_W, TITLE_H - 8.0);
            let on_x = c.hit(xr, CLOSE_ID + i as u32);
            if s.focus { c.rect(r, 10.0, alpha(t.c("secondaryContainer"), 0.7)); }
            if on || on_x { c.rect(r, 10.0, alpha(t.c("onSurface"), 0.08)); }
            if let Some(Some(p)) = self.icons.as_ref().map(|i| &i.0) { c.image(p, R::new(r.x + CARD_PAD, r.y + (TITLE_H - 16.0) / 2.0, 16.0, 16.0), 1.0); }
            let tx = r.x + CARD_PAD + 16.0 + 6.0;
            c.text(&dock::menu_title(&s.title, &app, 28), R::new(tx, r.y, xr.x - 4.0 - tx, TITLE_H), txt(12.0, 500), t.c("onSurface"), Align::Left);
            if on || on_x {
                if on_x { c.rect(xr, 6.0, t.c("error")); }
                c.icon("close", xr, ico(16.0, false), if on_x { t.c("onError") } else { t.c("onSurfaceVariant") });
            }
            let tb = R::new(r.x + CARD_PAD, r.y + TITLE_H, r.w - 2.0 * CARD_PAD, THUMB_H);
            match &self.thumbs[i] {
                Some(th) => {
                    let fr = fit(tb, th.src);
                    if !placed { continue; }
                    let sx = |v: f32| (v * c.scale).round() as i32;
                    let (x, y, pw, ph) = (origin.left + sx(fr.x), origin.top + sx(fr.y), sx(fr.w).max(1), sx(fr.h).max(1));
                    unsafe {
                        SetWindowLongPtrW(th.host, GWLP_USERDATA, fill as isize);
                        let _ = SetWindowPos(th.host, HWND_TOPMOST, x, y, pw, ph, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                        let props = DWM_THUMBNAIL_PROPERTIES {
                            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                            rcDestination: RECT { left: 0, top: 0, right: pw, bottom: ph }, opacity: (e * 255.0) as u8, fVisible: true.into(), fSourceClientAreaOnly: false.into(), ..Default::default()
                        };
                        let _ = DwmUpdateThumbnailProperties(th.id, &props);
                    }
                }
                None => {
                    c.rect(tb, 8.0, alpha(t.c("onSurface"), 0.05));
                    if let Some(Some(p)) = self.icons.as_ref().map(|i| &i.1) { c.image(p, R::new(tb.x + (tb.w - 40.0) / 2.0, tb.y + tb.h / 2.0 - 30.0, 40.0, 40.0), 1.0); }
                    c.text(if s.minimized { "Minimized" } else { "No preview" }, R::new(tb.x, tb.y + tb.h / 2.0 + 16.0, tb.w, 18.0), txt(11.0, 400), t.c("onSurfaceVariant"), Align::Center);
                }
            }
        }
    }

    fn input(&mut self, ev: Input, _: &mut Ctx) {
        match ev {
            Input::Hover(id) => {
                let card = |id: u32| if id >= CLOSE_ID { id - CLOSE_ID + 1 } else { id }; // its X belongs to the card
                if card(id) != self.hover_at.map_or(0, |h| h.0) { self.hover_at = (id != 0).then(|| (card(id), Instant::now())); }
                self.hover = id;
            }
            Input::Click(id, Btn::Left) if id >= CLOSE_ID => self.close_window((id - CLOSE_ID) as usize),
            Input::Click(id, btn) if id >= 1 => {
                let i = id as usize - 1;
                let Some(s) = self.req.wins.get(i) else { return };
                match btn {
                    Btn::Left => {
                        log::line(&format!("peek: going to {} window \"{}\"{}", self.req.app, dock::menu_title(&s.title, &self.req.app, 44), if s.minimized { ", restoring it" } else { "" }));
                        glaze::focus(&s.id, s.minimized);
                        want(None);
                    }
                    Btn::Middle => self.close_window(i), // as on the taskbar
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_keep_their_shape_and_stay_in_the_box() {
        let b = R::new(10.0, 20.0, 200.0, 120.0);
        let wide = fit(b, (1920, 1080));
        assert_eq!((wide.w, wide.h), (200.0, 112.0));
        assert_eq!(wide.y, 24.0, "centred top to bottom");
        let tall = fit(b, (600, 1200));
        assert_eq!((tall.w, tall.h), (60.0, 120.0));
        assert_eq!(tall.x, 80.0, "centred side to side");
        assert!(fit(b, (0, 0)).w <= b.w, "a window with no size still fits");
    }

    #[test]
    fn cards_sit_side_by_side_over_a_bottom_dock_and_stack_beside_a_right_one() {
        assert_eq!(card(1, false).x - card(0, false).x, CARD_W + GAP);
        assert_eq!(card(1, true).y - card(0, true).y, card_h() + GAP);
        let (w, h) = size(2, false);
        assert_eq!(card(1, false).x + CARD_W + PAD + ROOM, w, "the last card ends PAD inside the panel");
        assert_eq!(h, 2.0 * (ROOM + PAD) + card_h());
    }

    #[test]
    fn the_preview_hangs_over_its_icon_inside_the_monitor() {
        let r = |anchor: [i32; 4], right: bool| Req { app: "a".into(), wins: vec![], anchor, mon: [0, 0, 1920, 1080], right };
        // bottom dock: centred on the icon, its panel OFFSET above the icon (the shadow room overlaps)
        let (x, y) = spot(&r([900, 1030, 944, 1074], false), (500, 200), 1.0);
        assert_eq!((x, y), (672, 1030 + 6 - 200));
        // an icon at the left edge: pushed back inside the monitor
        assert_eq!(spot(&r([0, 1030, 44, 1074], false), (500, 200), 1.0).0, 0);
        // right dock: left of the icon, centred on it
        let (x, y) = spot(&r([1870, 500, 1914, 544], true), (260, 400), 1.0);
        assert_eq!((x, y), (1870 + 6 - 260, 322));
    }
}
