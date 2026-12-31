//! Pieces every popup uses: panel background, chips, icon buttons, toggle, slider, wave progress,
//! tabs (all sized like base.css), a scroll region and a text box. Draw helpers register their own
//! hit spot with the id you pass, so the view only has to match on `Input::Click(id, ..)`.

use crate::{
    app::Ctx,
    gfx::{alpha, ico, txt, Align, Canvas, Color, Font, R},
    hub, tokens as tk, util,
};

/// Google Sans Flex line height per px of font size.
pub const LH: f32 = 1.252;

/// `--layer0`: the background colour with the configured transparency.
pub fn layer0(cx: &Ctx) -> Color {
    let manual = (1.0 - cx.cfg.get("transparency").as_f64().unwrap_or(0.0) as f32).clamp(0.0, 1.0);
    let opacity = if cx.cfg.get("wallpaperTheme.adaptiveGlass") == &serde_json::json!(false) { manual } else { cx.theme.surface_opacity(manual) };
    alpha(cx.theme.c("background"), opacity)
}

/// The popup background (bar hover popups, sidebars): shadow, 1px border, `--layer0` fill. `r` is the
/// card; leave ~12 px around it in the window for the shadow.
pub fn panel(c: &mut Canvas, cx: &Ctx, r: R, radius: f32) {
    let (outline, fill) = (alpha(cx.theme.c("outlineVariant"), tk::PANEL_EDGE_A), layer0(cx));
    let key = [c.w as u32, c.h as u32, (c.scale * 100.0) as u32, (radius * 100.0) as u32, r.x as u32, r.y as u32, r.w as u32, r.h as u32, outline, fill];
    c.backdrop(&key, |c| {
        c.shadow(tk::SHADOW_DY, tk::SHADOW_BLUR, tk::SHADOW_A, |c, col| if let Some(col) = col { c.rect(r, radius, col) });
        panel_surface(c, cx, r, radius);
    });
}

/// The panel material alone, for embedding on a canvas that already has content.
pub fn panel_surface(c: &mut Canvas, cx: &Ctx, r: R, radius: f32) {
    c.rect(r, radius, alpha(cx.theme.c("outlineVariant"), tk::PANEL_EDGE_A));
    c.rect(R::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0), (radius - 1.0).max(0.0), layer0(cx));
}

/// `primary` pushed toward a brighter, more saturated accent (`tk::ACCENT_*`). Greys stay grey and the hue is kept.
pub fn boost_accent(c: Color, dark: bool) -> Color {
    let (h, s, v) = crate::settings::picker::argb_hsv(c);
    let v = if dark { v * tk::ACCENT_VAL } else { v };
    crate::settings::picker::hsv_argb(h, s * tk::ACCENT_SAT, v)
}

/// Fill and ink of a quiet control beside an accent one. The macOS palette has the accent as its secondary container,
/// which would hide a ring's value on its track, so grey takes its place there.
pub fn tonal(cx: &Ctx) -> (Color, Color) {
    let t = &cx.theme;
    if t.c("secondaryContainer") == t.c("primary") { (t.c("surfaceContainerHighest"), t.c("onSurface")) } else { (t.c("secondaryContainer"), t.c("onSecondaryContainer")) }
}

/// The accent colour for switches, slider fills and filled icon buttons.
pub fn accent(cx: &Ctx) -> Color { boost_accent(cx.theme.c("primary"), cx.theme.dark) }

/// `.card`: `--layer1` (surfaceContainerLow) fill, radius 23 by default (--round-lg).
pub fn card(c: &mut Canvas, cx: &Ctx, r: R, radius: f32) { c.rect(r, radius, cx.theme.c("surfaceContainerLow")); }

fn hover_bg(c: &mut Canvas, cx: &Ctx, r: R, radius: f32, over: bool) { if over { c.rect(r, radius, alpha(cx.theme.c("onSurface"), tk::HOVER_A)); } }

/// `.chip` (height 32, 13 px text, optional icon); `sel` is `.chips .chip.sel`. Returns its rect (x, y is the top-left).
#[allow(clippy::too_many_arguments)] // the args mirror the callers; a signature refactor is out of scope
pub fn chip(c: &mut Canvas, cx: &Ctx, x: f32, y: f32, id: u32, icon: Option<&str>, label: &str, sel: bool) -> R {
    let t = &cx.theme;
    let iw = if icon.is_some() { tk::CHIP_ICON + tk::CHIP_ICON_GAP } else { 0.0 };
    let r = R::new(x, y, tk::CHIP_PAD + iw + c.g.measure(label, txt(13.0, 400)).0.ceil() + tk::CHIP_PAD, tk::CHIP_H);
    let (bg, fg) = if sel { (t.c("secondaryContainer"), t.c("onSecondaryContainer")) } else { (t.c(tk::CONTROL_SURFACE), t.c("onSurface")) };
    c.rect(r, tk::CHIP_R, bg);
    let over = c.hit(r, id);
    hover_bg(c, cx, r, tk::CHIP_R, over);
    let mut tx = r.x + tk::CHIP_PAD;
    if let Some(i) = icon { c.icon(i, R::new(tx, r.y, tk::CHIP_ICON, tk::CHIP_H), ico(tk::CHIP_ICON, false), fg); tx += iw; }
    c.text(label, R::new(tx, r.y, r.w - tk::CHIP_PAD - (tx - r.x), tk::CHIP_H), txt(13.0, 400), fg, Align::Left);
    r
}

#[derive(Clone, Copy, PartialEq)]
pub enum IconKind { Plain, Tonal, Filled }

/// `.icon-btn` (36 px circle by default; `r` sets the size): hover tint, or `.tonal` / `.filled` fill.
/// Returns true while hovered.
#[allow(clippy::too_many_arguments)] // the args mirror the callers; a signature refactor is out of scope
pub fn icon_btn(c: &mut Canvas, cx: &Ctx, r: R, id: u32, icon: &str, kind: IconKind, isize: f32, fill: bool) -> bool {
    let t = &cx.theme;
    let (bg, fg) = match kind {
        IconKind::Plain => (None, t.c("onSurface")),
        IconKind::Tonal => (Some(t.c("secondaryContainer")), t.c("onSecondaryContainer")),
        IconKind::Filled => (Some(accent(cx)), t.c("onPrimary")),
    };
    if let Some(b) = bg { c.rect(r, r.h / 2.0, b); }
    let over = c.hit(r, id);
    hover_bg(c, cx, r, r.h / 2.0, over);
    c.icon(icon, r, ico(isize, fill), fg);
    over
}

/// The settings switch, 52x32 at (x, y). Returns its rect.
pub fn toggle(c: &mut Canvas, cx: &Ctx, x: f32, y: f32, id: u32, on: bool) -> R {
    let t = &cx.theme;
    let r = R::new(x, y, tk::SWITCH_W, tk::SWITCH_H);
    let (bg, edge, knob) = if on { (accent(cx), accent(cx), t.c("onPrimary")) } else { (t.c("surfaceContainerHighest"), t.c("outline"), t.c("outline")) };
    c.rect(r, tk::SWITCH_H / 2.0, edge);
    c.rect(R::new(x + tk::SWITCH_RING, y + tk::SWITCH_RING, r.w - 2.0 * tk::SWITCH_RING, r.h - 2.0 * tk::SWITCH_RING), tk::SWITCH_H / 2.0 - tk::SWITCH_RING, bg);
    c.circle(x + if on { 36.0 } else { 16.0 }, y + r.h / 2.0, if on { tk::KNOB_ON_R } else { tk::KNOB_OFF_R }, knob);
    c.hit(r, id);
    r
}

/// The M3 slider: 44 px track, `value` 0-1 filled, optional icon on the left and a label on the right.
/// Read the new value from `Input::Drag(id, x, ..)` with `slider_value`.
pub fn slider(c: &mut Canvas, cx: &Ctx, r: R, id: u32, icon: Option<&str>, value: f32, label: &str) {
    let t = &cx.theme;
    let value = value.clamp(0.0, 1.0);
    c.rect(r, tk::SLIDER_R, t.c("secondaryContainer"));
    c.clip_round(r, tk::SLIDER_R, |c| c.rect(R::new(r.x, r.y, (r.w * value).max(0.0), r.h), tk::SLIDER_FILL_R, accent(cx)));
    if let Some(i) = icon { c.icon(i, R::new(r.x + 12.0, r.y, 20.0, r.h), ico(20.0, false), t.c("onPrimary")); }
    let lw = c.g.measure(label, txt(13.0, 400)).0;
    let high = r.w * value > r.w - 14.0 - lw; // `.slider.high`: the fill reached the label
    c.text(label, R::new(r.x + r.w - 14.0 - lw - 2.0, r.y, lw + 4.0, r.h), txt(13.0, 400), if high { t.c("onPrimary") } else { t.c("onSecondaryContainer") }, Align::Right);
    c.hit(r, id);
}

/// 0-1 position of window x inside the slider / wave rect `r`.
pub fn slider_value(r: R, x: f32) -> f32 { ((x - r.x) / r.w).clamp(0.0, 1.0) }

/// The squiggle from (x0, mid) out to `len` px, one point per 2 px.
fn wave_points(x0: f32, mid: f32, len: f32, phase: f32) -> Vec<(f32, f32)> {
    let mut pts = vec![(x0, mid)];
    let mut i = 2.0;
    while i <= len { pts.push((x0 + i, mid + 3.0 * (i / 4.0 - phase).sin())); i += 2.0; }
    pts
}

/// Seek bar drag preview: `set` on every drag event, `get` overrides the playhead until the hold
/// expires, so the wave follows the pointer and doesn't snap back before the player reports the new time.
#[derive(Default)]
pub struct Scrub(Option<(f32, f64)>);

impl Scrub {
    /// `end`: the pointer was released, so hold the value only briefly while the seek lands.
    pub fn set(&mut self, v: f32, end: bool) { self.0 = Some((v, hub::now_ms() + if end { 1500.0 } else { 60_000.0 })); }
    pub fn get(&self) -> Option<f32> { self.0.filter(|s| s.1 > hub::now_ms()).map(|s| s.0) }
}

/// waveSvg() in core.js: the squiggly progress bar, 22 px high at (r.x, r.y), width r.w. `color` is the line colour.
/// Animates while `playing`: ask for ~50 ms frames then.
pub fn wave(c: &mut Canvas, r: R, id: u32, p: f32, playing: bool, color: Color) {
    let mid = r.y + 11.0;
    let x = p.clamp(0.0, 1.0) * r.w;
    // reduce in f64 first: Unix ms / 160 is ~1e10, where f32 steps by ~1000 and would erase `i / 4`
    let phase = if playing { ((hub::now_ms() / 160.0) % std::f64::consts::TAU) as f32 } else { 0.0 };
    c.polyline(&wave_points(r.x, mid, x, phase), 3.0, color);
    if x + 8.0 < r.w { c.line((r.x + x + 8.0, mid), (r.x + r.w, mid), 3.0, alpha(color, 0.4)); }
    c.rect(R::new(r.x + (x - 1.5).max(0.0), r.y + 3.0, 3.0, 16.0), 1.5, color);
    c.hit(R::new(r.x, r.y, r.w, 22.0), id);
}

/// ring() in core.js: track + value arc centred at (cx_, cy_), `size` px wide.
pub fn ring(c: &mut Canvas, cx: &Ctx, cx_: f32, cy_: f32, size: f32, stroke: f32, value: f32) {
    let r = (size - stroke) / 2.0;
    c.arc(cx_, cy_, r, 1.0, stroke, tonal(cx).0);
    c.arc(cx_, cy_, r, value, stroke, cx.theme.c("primary"));
}

/// `.tabbar` in `r` (height 46): hit ids are `id0 + index`. items: (icon, label); either may be empty.
/// `segment`: the open tab's fill in the macOS look, None for the desktop's own.
pub fn tabs(c: &mut Canvas, cx: &Ctx, r: R, id0: u32, items: &[(&str, &str)], sel: usize, segment: Option<Color>) {
    let t = &cx.theme;
    c.rect(r, r.h / 2.0, t.c("surfaceContainerLow"));
    if items.is_empty() { return; }
    let avail = r.w - 8.0 - 2.0 * (items.len() - 1) as f32;
    let even = avail / items.len() as f32;
    // the selected tab grows to fit its label (plus padding); the others share what is left
    let sel_w = match items.get(sel) {
        Some((icon, label)) if !label.is_empty() => {
            let tw = c.g.measure(label, txt(12.5, 400)).0.ceil();
            (tw + if icon.is_empty() { 0.0 } else { 25.0 } + 32.0).max(even).min(avail * 0.6)
        }
        _ => even,
    };
    let other = if items.len() > 1 { (avail - sel_w) / (items.len() - 1) as f32 } else { sel_w };
    let mut bx = r.x + 4.0;
    for (i, (icon, label)) in items.iter().enumerate() {
        let w = if i == sel { sel_w } else { other };
        let b = R::new(bx, r.y + 4.0, w, r.h - 8.0);
        bx += w + 2.0;
        let on = i == sel;
        let fg = t.c(if !on { "onSurfaceVariant" } else if segment.is_some() { "onSurface" } else { "onSecondaryContainer" });
        if on { c.rect(b, b.h / 2.0, segment.unwrap_or(t.c("secondaryContainer"))); }
        let over = c.hit(b, id0 + i as u32);
        if !on { hover_bg(c, cx, b, b.h / 2.0, over); }
        let tw = if label.is_empty() { 0.0 } else { c.g.measure(label, txt(12.5, 400)).0.ceil() };
        let iw = if icon.is_empty() { 0.0 } else { 19.0 + if tw > 0.0 { 6.0 } else { 0.0 } };
        let mut x = b.x + (b.w - tw - iw) / 2.0;
        if !icon.is_empty() { c.icon(icon, R::new(x, b.y, 19.0, b.h), ico(19.0, false), fg); x += iw; }
        if tw > 0.0 { c.text(label, R::new(x, b.y, tw + 2.0, b.h), txt(12.5, 400), fg, Align::Left); }
    }
}

/// A caret that blinks (visible for 500 ms, hidden for 500 ms). Views using it need `frame_ms` 500.
pub fn blink() -> bool { ((hub::now_ms() / 500.0) as u64).is_multiple_of(2) }

// ------------------------------------------------------------------ scrolling

thread_local! {
    /// Set by `Scroll::region` while a glide is still running during the current paint.
    pub static MOVING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Vertical scroll offset of a clipped list. Keep one per scrollable area.
#[derive(Default)]
pub struct Scroll { pub y: f32, tgt: Option<f32>, at: Option<std::time::Instant>, pend: std::rc::Rc<std::cell::Cell<Option<f32>>> }

/// A scrollbar drawn this frame: hit id, track rect, thumb height, scrollable range, and where a drag writes its target.
pub struct Bar { pub id: u32, pub track: R, pub th: f32, pub range: f32, pub y: f32, pub pend: std::rc::Rc<std::cell::Cell<Option<f32>>> }
impl Bar {
    /// Top of the thumb (CSS px) at the scroll position `self.y`.
    pub fn thumb_top(&self) -> f32 { self.track.y + self.y / self.range.max(1.0) * (self.track.h - self.th) }
    /// Where a press at pointer y grabs the thumb: the offset inside it, or its middle when the press is on the track.
    pub fn grab(&self, y: f32) -> f32 { let top = self.thumb_top(); if y >= top && y <= top + self.th { y - top } else { self.th / 2.0 } }
    /// The scroll position that puts the grabbed thumb under pointer y.
    pub fn target(&self, y: f32, grab: f32) -> f32 { ((y - grab - self.track.y) / (self.track.h - self.th).max(1.0)).clamp(0.0, 1.0) * self.range }
}
/// Width a list's content gives up on its right so `Scroll::region`'s thumb never touches it: `BAR_ROOM` once it scrolls, else 0.
pub fn bar_room(content_h: f32, view_h: f32) -> f32 { if content_h > view_h { crate::tokens::BAR_ROOM } else { 0.0 } }
/// First hit id of the scrollbars; `Win` handles these itself and never passes them to the view.
pub const SBAR: u32 = 0xFFFF_0000;
thread_local! {
    /// Scrollbars registered during the current paint; `Win::update` takes them.
    pub static BARS: std::cell::RefCell<Vec<Bar>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl Scroll {
    /// Wheel step: three lines per notch (`d` is Input::Wheel's delta, >0 up).
    pub fn wheel(&mut self, d: i32, content_h: f32, view_h: f32) { self.glide(d, content_h, view_h) }
    pub fn clamp(&mut self, content_h: f32, view_h: f32) {
        let max = (content_h - view_h).max(0.0);
        self.y = self.y.clamp(0.0, max);
        if let Some(t) = &mut self.tgt { *t = t.clamp(0.0, max); }
    }
    /// Like `wheel`, but `y` eases to the new spot: call `ease` once per frame while `moving`.
    pub fn glide(&mut self, d: i32, content_h: f32, view_h: f32) {
        let step = -d as f32 / 120.0 * 48.0;
        let base = self.tgt.filter(|t| (*t - self.y) * step >= 0.0).unwrap_or(self.y);
        self.tgt = Some(base + step);
        self.clamp(content_h, view_h);
    }
    /// Glides to offset `y` (clamped to the content).
    pub fn to(&mut self, y: f32, content_h: f32, view_h: f32) { self.tgt = Some(y); self.clamp(content_h, view_h); }
    /// Takes the position a scrollbar drag asked for, if any.
    fn apply_drag(&mut self, content_h: f32, view_h: f32) {
        if let Some(v) = self.pend.take() { self.y = v; self.tgt = None; self.at = None; self.clamp(content_h, view_h); }
    }
    pub fn moving(&self) -> bool { self.tgt.is_some() }
    /// Moves `y` toward the target by elapsed time (about 35 ms time constant), so the glide takes
    /// the same time at any frame rate.
    pub fn ease(&mut self) {
        let Some(t) = self.tgt else { self.at = None; return };
        let now = std::time::Instant::now();
        let dt = self.at.replace(now).map_or(0.016, |a| (now - a).as_secs_f32().clamp(0.001, 0.05));
        if (t - self.y).abs() > 0.5 { self.y += (t - self.y) * (1.0 - (-dt / 0.035).exp()); } else { self.y = t; self.tgt = None; self.at = None; }
    }
    /// Draws `body(canvas, top)` clipped to `r`, where `top` is the y of the content's first pixel
    /// (r.y - scroll), plus a thin scrollbar. Skip items outside the view yourself: hit spots ignore the clip.
    pub fn region(&mut self, c: &mut Canvas, cx: &Ctx, r: R, content_h: f32, body: impl FnOnce(&mut Canvas, f32)) {
        self.clamp(content_h, r.h);
        self.apply_drag(content_h, r.h);
        self.ease();
        if self.moving() { MOVING.with(|m| m.set(true)); } // Win::update keeps frames coming until it settles
        let top = r.y - self.y;
        c.scissor(r, |c| body(c, top));
        if content_h > r.h {
            let th = (r.h * r.h / content_h).max(24.0);
            let ty = r.y + self.y / (content_h - r.h) * (r.h - th);
            let hot = c.hover >= SBAR && c.hover == BARS.with(|b| SBAR + b.borrow().len() as u32);
            c.rect(R::new(r.x + r.w - if hot { 6.0 } else { 4.0 }, ty, if hot { 5.0 } else { 3.0 }, th), 1.5, alpha(cx.theme.c("outline"), if hot { 0.9 } else { 0.6 }));
            let id = BARS.with(|b| { let mut b = b.borrow_mut(); let id = SBAR + b.len() as u32;
                b.push(Bar { id, track: R::new(r.x + r.w - 10.0, r.y, 10.0, r.h), th, range: content_h - r.h, y: self.y, pend: self.pend.clone() }); id });
            c.hit(R::new(r.x + r.w - 10.0, r.y, 10.0, r.h), id);
        }
    }
}

// ------------------------------------------------------------------ text box

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit { None, Changed, Submit }

/// An edit picked from a text box's right-click menu (`menu::edit_items`), run by `TextBox::apply`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditCmd { Copy, Cut, Paste, All }

/// A text field. Feed it `Input::Key` / `Input::Char`; position the caret from `Input::Drag(.., Start)`
/// with `click`. Selection is only "everything" (Ctrl+A): typing then replaces the text.
pub struct TextBox {
    pub text: String,
    /// Byte index of the caret.
    pub caret: usize,
    pub all_selected: bool,
    /// The fixed end of a range selection (mouse or Shift+arrows); the caret is the moving end.
    pub anchor: Option<usize>,
    pub multiline: bool,
    /// Multiline: Enter submits and Shift+Enter adds a line (a chat box); else Enter adds a line.
    pub enter_submits: bool,
    /// Single line: how far the text is scrolled left (set by `draw`).
    off: std::cell::Cell<f32>,
    /// A press not yet placed: it sets the caret and the anchor at the next `draw`, which knows the layout.
    pending: Option<(f32, f32)>,
    /// The latest pointer position of a drag, placed at the next `draw`.
    dragged: Option<(f32, f32)>,
}

const BACK: u32 = 0x08;
const ENTER: u32 = 0x0D;
const END: u32 = 0x23;
const HOME: u32 = 0x24;
const LEFT: u32 = 0x25;
const UP: u32 = 0x26;
const RIGHT: u32 = 0x27;
const DOWN: u32 = 0x28;
const DELETE: u32 = 0x2E;

impl TextBox {
    pub fn new(multiline: bool) -> TextBox { TextBox { text: String::new(), caret: 0, all_selected: false, anchor: None, multiline, enter_submits: false, off: Default::default(), pending: None, dragged: None } }

    pub fn set(&mut self, s: &str) { self.text = s.to_string(); self.caret = s.len(); self.all_selected = false; self.anchor = None; }

    /// The selected byte range (start, end), if any.
    pub fn range(&self) -> Option<(usize, usize)> {
        if self.all_selected { return (!self.text.is_empty()).then_some((0, self.text.len())); }
        let a = self.anchor?;
        (a != self.caret).then(|| (a.min(self.caret), a.max(self.caret)))
    }

    /// The selected text ("" when nothing is selected).
    pub fn selected(&self) -> &str { self.range().map_or("", |(s, e)| &self.text[s..e]) }

    /// Deletes the selection, leaving the caret where it was. True if something was deleted.
    fn take(&mut self) -> bool {
        let range = self.range();
        // A click can leave the anchor at the caret. Clear it before any edit moves the caret.
        self.anchor = None;
        self.all_selected = false;
        let Some((s, e)) = range else { return false };
        self.text.replace_range(s..e, "");
        self.caret = s;
        true
    }

    /// Ctrl+C: the selection to the clipboard.
    pub fn copy(&self) { if self.range().is_some() { util::clipboard_set(self.selected()); } }

    /// Ctrl+X: copy, then delete the selection.
    pub fn cut(&mut self) -> Edit { if self.range().is_none() { return Edit::None; } self.copy(); self.take(); Edit::Changed }

    /// Ctrl+V: the clipboard text replaces the selection.
    pub fn paste(&mut self) -> Edit {
        let Some(p) = util::clipboard_get() else { return Edit::None };
        let p = p.replace("\r\n", "\n").replace('\r', "\n");
        self.insert(&if self.multiline { p } else { p.replace('\n', " ") });
        Edit::Changed
    }

    /// Ctrl+A: everything selected; typing then replaces it.
    pub fn select_all(&mut self) { self.all_selected = !self.text.is_empty(); self.anchor = Some(0); self.caret = self.text.len(); }

    /// Runs an edit picked from the right-click menu, as its shortcut would.
    pub fn apply(&mut self, cmd: EditCmd) -> Edit {
        match cmd {
            EditCmd::Copy => { self.copy(); Edit::None }
            EditCmd::Cut => self.cut(),
            EditCmd::Paste => self.paste(),
            EditCmd::All => { self.select_all(); Edit::None }
        }
    }

    fn prev(&self) -> usize { self.text[..self.caret].char_indices().next_back().map_or(0, |c| c.0) }
    fn next(&self) -> usize { self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8()) }
    /// Start and end byte of the caret's line.
    fn line(&self) -> (usize, usize) {
        let s = self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1);
        (s, self.text[self.caret..].find('\n').map_or(self.text.len(), |i| self.caret + i))
    }

    fn insert(&mut self, s: &str) {
        self.take();
        self.text.insert_str(self.caret, s);
        self.caret += s.len();
    }

    pub fn ch(&mut self, c: char) -> Edit {
        if c.is_control() { return Edit::None; }
        self.insert(c.encode_utf8(&mut [0; 4]));
        Edit::Changed
    }

    /// Shortcut: Up/Down move by logical lines, not wrapped rows.
    pub fn key(&mut self, vk: u32, ctrl: bool, shift: bool, _alt: bool) -> Edit {
        if ctrl {
            match vk {
                0x41 => self.select_all(),
                0x43 => self.copy(),
                0x58 => return self.cut(),
                0x56 => return self.paste(),
                _ => {}
            }
            return Edit::None;
        }
        if matches!(vk, LEFT | RIGHT | HOME | END | UP | DOWN) {
            // Shift keeps the anchor and grows the selection; a plain move drops it. Left/Right with a
            // selection and no Shift collapse to the near edge, as in a text editor.
            let range = self.range();
            if shift { if self.anchor.is_none() { self.anchor = Some(self.caret); } } else { self.anchor = None; }
            self.all_selected = false;
            if let (false, Some((s, e)), LEFT | RIGHT) = (shift, range, vk) {
                self.caret = if vk == LEFT { s } else { e };
                return Edit::None;
            }
        }
        match vk {
            ENTER if !self.multiline || (self.enter_submits && !shift) => return Edit::Submit,
            ENTER => self.insert("\n"),
            BACK if self.take() => {}
            BACK if self.caret > 0 => { let p = self.prev(); self.text.replace_range(p..self.caret, ""); self.caret = p; }
            DELETE if self.take() => {}
            DELETE if self.caret < self.text.len() => { let n = self.next(); self.text.replace_range(self.caret..n, ""); }
            LEFT => { self.caret = self.prev(); return Edit::None; }
            RIGHT => { self.caret = self.next(); return Edit::None; }
            HOME => { self.caret = if self.multiline { self.line().0 } else { 0 }; return Edit::None; }
            END => { self.caret = if self.multiline { self.line().1 } else { self.text.len() }; return Edit::None; }
            UP | DOWN if self.multiline => {
                let (s, e) = self.line();
                let col = self.text[s..self.caret].chars().count();
                let target = if vk == UP { if s == 0 { return Edit::None } else { self.text[..s - 1].rfind('\n').map_or(0, |i| i + 1) } } else if e >= self.text.len() { return Edit::None } else { e + 1 };
                let end = self.text[target..].find('\n').map_or(self.text.len(), |i| target + i);
                self.caret = self.text[target..end].char_indices().nth(col).map_or(end, |c| target + c.0);
                return Edit::None;
            }
            _ => return Edit::None,
        }
        Edit::Changed
    }

    /// A press at (x, y) (window CSS px, from `Drag Start`) moves the caret there at the next `draw`, which knows the rect and font.
    pub fn press(&mut self, x: f32, y: f32) { self.all_selected = false; self.pending = Some((x, y)); self.dragged = None; }

    /// The pointer moved while held after `press`: the caret follows it, the anchor stays at the press.
    pub fn drag(&mut self, x: f32, y: f32) { self.dragged = Some((x, y)); }

    /// Byte index under window point (x, y) for text laid out in `r`.
    fn at(&self, c: &Canvas, f: Font, r: R, wrap: bool, x: f32, y: f32) -> usize {
        if wrap { c.g.hit_index(&self.text, f, r.w, true, x - r.x, y - r.y) }
        else { c.g.hit_index(&self.text, f, r.w, false, x - r.x + self.off.get(), 0.0) }
    }

    /// Text (or the muted `placeholder`), the "everything selected" tint and a blinking caret while `focus`.
    /// `r` is the text area; a single line is centred vertically and scrolls sideways to keep the caret in view.
    pub fn draw(&mut self, c: &mut Canvas, cx: &Ctx, r: R, f: Font, placeholder: &str, focus: bool) {
        let t = &cx.theme;
        self.draw_in(c, [t.c("onSurface"), alpha(t.c("onSurfaceVariant"), 0.8), t.c("primary")], r, f, placeholder, focus);
    }

    /// `draw` in given colors: the text, the placeholder, and the caret and selection.
    pub fn draw_in(&mut self, c: &mut Canvas, [fg, muted, accent]: [Color; 3], r: R, f: Font, placeholder: &str, focus: bool) {
        let wrap = self.multiline;
        if let Some((x, y)) = self.pending.take() {
            self.caret = self.at(c, f, r, wrap, x, y);
            self.anchor = Some(self.caret);
        }
        if let Some((x, y)) = self.dragged.take() {
            self.caret = self.at(c, f, r, wrap, x, y);
        }
        let (cxp, cyp, ch) = c.g.caret(&self.text, f, r.w, wrap, self.caret);
        if !wrap { self.off.set((cxp - (r.w - 2.0)).max(0.0)); }
        let off = self.off.get();
        let selectable = c.selectable;
        c.selectable = false;
        c.clip_round(r, 0.0, |c| {
            if self.text.is_empty() {
                if wrap { c.para(placeholder, r, f, muted, Align::Left) } else { c.text(placeholder, r, f, muted, Align::Left) }
            } else {
                if let Some((s, e)) = self.range() {
                    // one box per line the selection crosses: the first and last lines stop at the ends
                    let (x1, y1, h1) = c.g.caret(&self.text, f, r.w, wrap, s);
                    let (x2, y2, _) = c.g.caret(&self.text, f, r.w, wrap, e);
                    let col = alpha(accent, 0.3);
                    if wrap {
                        let mut y = y1;
                        while y < y2 + h1 * 0.5 {
                            let xa = if y == y1 { x1 } else { 0.0 };
                            let xb = if y == y2 { x2 } else { r.w };
                            c.rect(R::new(r.x + xa, r.y + y, (xb - xa).max(0.0), h1), 3.0, col);
                            y += h1;
                        }
                    } else {
                        c.rect(R::new(r.x + x1 - off, r.y + (r.h - h1) / 2.0, (x2 - x1).max(0.0), h1), 3.0, col);
                    }
                }
                if wrap { c.para(&self.text, r, f, fg, Align::Left) }
                else { c.text(&self.text, R::new(r.x - off, r.y, c.g.measure(&self.text, f).0.ceil() + 8.0, r.h), f, fg, Align::Left) }
            }
            if focus && blink() {
                let y = if wrap { r.y + cyp } else { r.y + (r.h - ch) / 2.0 };
                c.rect(R::new(r.x + cxp - off, y, 1.5, ch), 0.75, accent);
            }
        });
        c.selectable = selectable;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_edit_works_as_its_shortcut() {
        let mut tb = TextBox::new(false);
        tb.set("hello");
        assert_eq!(tb.apply(EditCmd::Cut), Edit::None, "nothing selected: Cut leaves the text");
        assert_eq!(tb.apply(EditCmd::All), Edit::None);
        assert_eq!(tb.selected(), "hello", "Select all selects everything");
    }

    #[test]
    fn accent_boost_keeps_hue_and_never_dulls() {
        use crate::settings::picker::argb_hsv;
        let p = 0xFF_80_50_C0;
        let (h0, s0, v0) = argb_hsv(p);
        let (h1, s1, v1) = argb_hsv(boost_accent(p, true));
        assert!((h0 - h1).abs() < 2.0 && s1 > s0 && v1 > v0);
        let (_, s2, v2) = argb_hsv(boost_accent(p, false));
        assert!(s2 > s0 && (v2 - v0).abs() < 0.01, "light theme: saturation only");
        assert_eq!(boost_accent(0xFF_80_80_80, false), 0xFF_80_80_80); // grey stays grey
        assert_eq!(boost_accent(0xFF_FF_FF_FF, true), 0xFF_FF_FF_FF); // clamped at white
    }

    #[test]
    fn scroll_to_clamps_to_the_content() {
        let mut s = Scroll::default();
        s.to(300.0, 500.0, 200.0);
        assert_eq!((s.moving(), s.tgt), (true, Some(300.0)));
        s.to(900.0, 500.0, 200.0);
        assert_eq!(s.tgt, Some(300.0));
        s.to(50.0, 100.0, 200.0); // content shorter than the view
        assert_eq!(s.tgt, Some(0.0));
    }

    #[test]
    fn wave_squiggles_and_scrub_expires() {
        let ys: Vec<i32> = wave_points(0.0, 11.0, 100.0, 1.0).iter().map(|p| (p.1 * 100.0) as i32).collect();
        assert!(ys.iter().any(|&y| y != ys[1]), "wave must not be flat");
        let phase = ((hub::now_ms() / 160.0) % std::f64::consts::TAU) as f32; // what wave() feeds in
        let (a, b) = (wave_points(0.0, 11.0, 100.0, phase), wave_points(0.0, 11.0, 100.0, phase));
        assert!(a.iter().any(|p| (p.1 - a[1].1).abs() > 0.5) && a == b);
        let mut s = Scrub::default();
        assert_eq!(s.get(), None);
        s.set(0.4, false);
        assert_eq!(s.get(), Some(0.4));
        s.0 = Some((0.4, 0.0)); // hold already over
        assert_eq!(s.get(), None);
    }

    fn typed(tb: &mut TextBox, s: &str) { for c in s.chars() { tb.ch(c); } }

    #[test]
    fn single_line_editing() {
        let mut tb = TextBox::new(false);
        typed(&mut tb, "héllo");
        assert_eq!((tb.text.as_str(), tb.caret), ("héllo", 6));
        tb.key(LEFT, false, false, false);
        tb.key(BACK, false, false, false); // removes the second l
        assert_eq!(tb.text, "hélo");
        tb.key(HOME, false, false, false);
        tb.key(DELETE, false, false, false);
        tb.key(DELETE, false, false, false); // deletes the two-byte é whole
        assert_eq!(tb.text, "lo");
        tb.key(END, false, false, false);
        assert_eq!(tb.caret, 2);
        assert_eq!(tb.key(ENTER, false, false, false), Edit::Submit);
        assert_eq!(tb.ch('\n'), Edit::None); // control chars never insert
    }

    #[test]
    fn select_all_replaces() {
        let mut tb = TextBox::new(false);
        typed(&mut tb, "abc");
        tb.key(0x41, true, false, false);
        assert!(tb.all_selected);
        typed(&mut tb, "x");
        assert_eq!((tb.text.as_str(), tb.caret), ("x", 1));
        tb.key(0x41, true, false, false);
        tb.key(BACK, false, false, false);
        assert_eq!(tb.text, "");
    }

    #[test]
    fn shift_arrows_select_and_typing_replaces() {
        let mut tb = TextBox::new(true);
        typed(&mut tb, "abcdef");
        tb.key(LEFT, false, true, false);
        tb.key(LEFT, false, true, false);
        assert_eq!((tb.range(), tb.selected()), (Some((4, 6)), "ef"));
        assert_eq!(tb.ch('X'), Edit::Changed);
        assert_eq!((tb.text.as_str(), tb.caret, tb.range()), ("abcdX", 5, None));
    }

    #[test]
    fn backspace_deletes_selection_and_plain_arrow_collapses_it() {
        let mut tb = TextBox::new(true);
        typed(&mut tb, "hello world");
        tb.key(HOME, false, false, false);
        for _ in 0..5 { tb.key(RIGHT, false, true, false); }
        assert_eq!(tb.selected(), "hello");
        assert_eq!(tb.key(BACK, false, false, false), Edit::Changed);
        assert_eq!((tb.text.as_str(), tb.caret), (" world", 0));
        tb.key(0x41, true, false, false); // Ctrl+A
        tb.key(RIGHT, false, false, false); // a plain move drops the selection, end of text
        assert_eq!((tb.range(), tb.caret), (None, 6));
    }

    #[test]
    fn selection_across_lines_and_cut() {
        let mut tb = TextBox::new(true);
        typed(&mut tb, "ab");
        tb.key(ENTER, false, false, false); // a newline comes from Enter, not a typed char
        typed(&mut tb, "cd");
        tb.key(HOME, false, false, false); // start of "cd"
        tb.key(UP, false, true, false); // shift+up: back into "ab"
        assert_eq!(tb.selected(), "ab\n");
        tb.key(BACK, false, false, false); // deletes the selected lines without touching the clipboard
        assert_eq!((tb.text.as_str(), tb.caret), ("cd", 0));
    }

    #[test]
    fn multiline_lines() {
        let mut tb = TextBox::new(true);
        typed(&mut tb, "ab");
        tb.key(ENTER, false, false, false);
        typed(&mut tb, "cdef");
        assert_eq!(tb.text, "ab\ncdef");
        tb.key(UP, false, false, false); // column 4 is past "ab": end of line 1
        assert_eq!(tb.caret, 2);
        tb.key(DOWN, false, false, false);
        assert_eq!(tb.caret, 5); // column 2 of line 2
        tb.key(HOME, false, false, false);
        assert_eq!(tb.caret, 3);
        tb.enter_submits = true;
        assert_eq!(tb.key(ENTER, false, true, false), Edit::Changed); // Shift+Enter: new line
        assert_eq!(tb.key(ENTER, false, false, false), Edit::Submit);
    }

    #[test]
    fn wheel_glides_instead_of_jumping() {
        let mut s = Scroll::default();
        s.wheel(-120, 500.0, 200.0);
        assert_eq!(s.y, 0.0); // nothing moves until a frame eases it
        assert!(s.moving());
        s.ease();
        assert!(s.y > 16.0 && s.y < 48.0); // respond visibly on the first frame
        while s.moving() { s.ease() }
        assert_eq!((s.y, s.moving()), (48.0, false));
        s.wheel(-120, 40.0, 200.0); // content shorter than the view: clamped to 0, settles at once
        while s.moving() { s.ease() }
        assert_eq!(s.y, 0.0);
    }

    #[test]
    fn reversing_wheel_discards_pending_travel() {
        let mut s = Scroll::default();
        s.y = 100.0;
        s.wheel(-120, 1000.0, 200.0);
        s.wheel(-120, 1000.0, 200.0);
        assert_eq!(s.tgt, Some(196.0));
        s.wheel(120, 1000.0, 200.0);
        s.ease();
        assert!(s.y < 100.0, "the first frame must follow the new direction");
        while s.moving() { s.ease() }
        assert_eq!(s.y, 52.0);
    }

    #[test]
    fn scrollbar_drag_jumps_and_clamps() {
        let mut s = Scroll::default();
        s.wheel(-120, 500.0, 200.0);
        s.pend.set(Some(250.0));
        s.apply_drag(500.0, 200.0);
        assert!(!s.moving() && s.y == 250.0);
        s.pend.set(Some(900.0));
        s.apply_drag(500.0, 200.0);
        assert_eq!(s.y, 300.0);
    }

    #[test]
    fn bar_room_only_while_scrolling() {
        assert_eq!(super::bar_room(100.0, 100.0), 0.0);
        assert_eq!(super::bar_room(101.0, 100.0), crate::tokens::BAR_ROOM);
    }

    #[test]
    fn scrollbar_thumb_grab_and_target() {
        let bar = |y| Bar { id: SBAR, track: R::new(0.0, 100.0, 10.0, 200.0), th: 50.0, range: 300.0, y, pend: Default::default() };
        let b = bar(0.0);
        assert_eq!(b.thumb_top(), 100.0);
        assert_eq!(bar(300.0).thumb_top(), 250.0); // thumb bottom meets the track bottom
        assert_eq!(b.grab(110.0), 10.0); // on the thumb: keep the offset
        assert_eq!(b.grab(200.0), 25.0); // on the track: centre the thumb
        assert_eq!(b.target(100.0 + 25.0, 25.0), 0.0);
        assert_eq!(b.target(175.0 + 25.0, 25.0), 150.0); // half way down the free track
        assert_eq!(b.target(9999.0, 25.0), 300.0);
        assert_eq!(b.target(-50.0, 25.0), 0.0);
        let flat = Bar { th: 200.0, ..bar(0.0) }; // thumb as tall as the track: no free space, no divide by zero
        assert_eq!(flat.target(150.0, 100.0), 0.0);
    }

    #[test]
    fn scroll_clamps() {
        let mut s = Scroll::default();
        let settle = |s: &mut Scroll| while s.moving() { s.ease() };
        s.wheel(-120, 500.0, 200.0);
        settle(&mut s);
        assert_eq!(s.y, 48.0);
        s.wheel(120, 500.0, 200.0);
        s.wheel(120, 500.0, 200.0);
        settle(&mut s);
        assert_eq!(s.y, 0.0);
        s.wheel(-1200, 500.0, 200.0);
        settle(&mut s);
        assert_eq!(s.y, 300.0);
        assert_eq!(slider_value(R::new(10.0, 0.0, 100.0, 44.0), 60.0), 0.5);
    }
}
