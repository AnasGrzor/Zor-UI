//! How the Finder looks: the inset sidebar, the toolbar with its glass buttons, and the four views.

use super::*;
use crate::{
    gfx::{alpha, ico, Align, Color},
    macos::{font, look, on_accent, wash, with_font, Look, SHADOW},
    util,
};
use std::time::SystemTime;
use windows::Win32::UI::Shell::*;

/// The toolbar's height. Dragging it moves the window.
pub(super) const BAR: f32 = 52.0;
const RADIUS: f32 = 26.0;
/// The sidebar panel, and the space around it.
const SIDE_W: f32 = 196.0;
const INSET: f32 = 8.0;
const SIDE_ROW: f32 = 30.0;
const SIDE_HEAD: f32 = 28.0;
/// A glass toolbar button's height, one icon's width in it, and the space between buttons.
const BTN: f32 = 36.0;
const BTN_W: f32 = 34.0;
const BTN_GAP: f32 = 8.0;
const TABS_H: f32 = 34.0;
const HEAD_H: f32 = 28.0;
const ROW_H: f32 = 26.0;
const COL_W: f32 = 236.0;
const FOOT_H: f32 = 28.0;
/// The content's edge to its items.
const EDGE: f32 = 14.0;
/// Under an icon: two lines of name.
const LABEL_H: f32 = 36.0;
const STRIP_H: f32 = 96.0;

/// "Today at 3:41 PM", "Yesterday at ...", else the date.
pub(super) fn when(t: Option<SystemTime>, h24: bool) -> String {
    use windows::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}};
    let Some(since) = t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()) else { return "--".into() };
    let ticks = since.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
    let (ft, mut utc, mut st) = (FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 }, SYSTEMTIME::default(), SYSTEMTIME::default());
    if unsafe { FileTimeToSystemTime(&ft, &mut utc).and_then(|()| SystemTimeToTzSpecificLocalTime(None, &utc, &mut st)) }.is_err() { return "--".into(); }
    let now = util::now();
    let same = |a: &SYSTEMTIME| (a.wYear, a.wMonth, a.wDay) == (st.wYear, st.wMonth, st.wDay);
    let day = if same(&now) { "Today".into() } else if same(&util::add_days(&now, -1)) { "Yesterday".into() } else { util::date_fmt(&st, "MMM d, yyyy") };
    format!("{day} at {}", util::clock(st.wHour, st.wMinute, h24))
}

pub(super) fn h24(cx: &Ctx) -> bool { cx.cfg.get("use24h").as_bool() != Some(false) }

/// A Tahoe folder: a tab behind, a lighter front, and a symbol pressed into it.
fn folder(c: &mut Canvas, r: R, symbol: Option<&str>) {
    let k = r.w;
    let (x, y) = (r.x + k * 0.04, r.y + k * 0.12);
    let (w, h) = (k * 0.92, k * 0.76);
    c.rect(R::new(x, y + h * 0.05, w, h), k * 0.10, 0x26000000);
    c.gradient_rect(R::new(x, y, w * 0.46, h * 0.40), k * 0.08, 0xFF3FA6E8, 0xFF2F93DB, false);
    c.gradient_rect(R::new(x, y + h * 0.12, w, h * 0.80), k * 0.09, 0xFF3FA6E8, 0xFF2B8BD4, false);
    let front = R::new(x, y + h * 0.24, w, h * 0.76);
    c.gradient_rect(front, k * 0.09, 0xFF8AD2FB, 0xFF4FB2F1, false);
    c.rect(R::new(front.x + k * 0.06, front.y, front.w - k * 0.12, (k * 0.012).max(0.6)), 0.0, 0x80FFFFFF);
    if let Some(s) = symbol { c.icon(s, R::new(front.x, front.y, front.w, front.h), ico(k * 0.36, true), 0xB02A84C6); }
}

/// A sheet of paper with a folded corner and the file's extension.
fn sheet(c: &mut Canvas, r: R, ext: &str) {
    let k = r.h;
    let (w, h) = (k * 0.72, k * 0.92);
    let (x, y) = (r.x + (r.w - w) / 2.0, r.y + (k - h) / 2.0);
    let (fold, rad) = (w * 0.27, k * 0.045);
    c.rect(R::new(x, y + h * 0.5, w, h * 0.5 + (k * 0.012).clamp(0.6, 2.0)), rad, 0x33000000);
    let page = crate::gfx::polygon(&[(x, y), (x + w - fold, y), (x + w, y + fold), (x + w, y + h), (x, y + h)]);
    c.clip_round(R::new(x, y, w, h), rad, |c| { if let Some(p) = page { c.fill_path(&p, 0xFFFFFFFF); } });
    // a hairline round the page itself, so the folded corner stays cut off
    for q in [R::new(x, y, w - fold, 0.7), R::new(x, y, 0.7, h), R::new(x + w - 0.7, y + fold, 0.7, h - fold)] { c.rect(q, 0.0, 0x1F000000); }
    if let Some(p) = crate::gfx::polygon(&[(x + w - fold, y), (x + w, y + fold), (x + w - fold, y + fold)]) { c.fill_path(&p, 0xFFDDE1E6); }
    if k < 26.0 { for i in 0..3 { c.rect(R::new(x + w * 0.18, y + h * (0.48 + 0.14 * i as f32), w * 0.64, 0.9), 0.0, 0x40000000); } return; }
    if ext.is_empty() { return; }
    let e: String = ext.to_uppercase().chars().take(5).collect();
    let size = (k * 0.15).min(w * 0.9 / e.len() as f32 * 1.45);
    c.text(&e, R::new(x, y + h * 0.66, w, h * 0.24), crate::gfx::txt(size, 700), 0xFF8A9099, Align::Center);
}

fn drive(c: &mut Canvas, r: R) {
    let k = r.w;
    let b = R::new(r.x + k * 0.08, r.y + k * 0.24, k * 0.84, k * 0.52);
    c.rect(R::new(b.x, b.y + k * 0.03, b.w, b.h), k * 0.08, 0x40000000);
    c.gradient_rect(b, k * 0.08, 0xFFF2F3F5, 0xFFB4B8BF, false);
    c.gradient_rect(R::new(b.x, b.y + b.h * 0.72, b.w, b.h * 0.28), k * 0.06, 0xFFA2A7AF, 0xFF8A8F98, false);
    c.circle(b.x + b.w * 0.88, b.y + b.h * 0.86, k * 0.022, 0xFF62D26F);
}

/// The symbol on a known folder.
fn symbol(p: &Path) -> Option<&'static str> {
    thread_local! { static KNOWN: Vec<(PathBuf, &'static str)> = [
        (&FOLDERID_Desktop, "desktop_mac"), (&FOLDERID_Documents, "description"), (&FOLDERID_Downloads, "download"), (&FOLDERID_Pictures, "image"), (&FOLDERID_Music, "music_note"), (&FOLDERID_Videos, "movie"), (&FOLDERID_Profile, "home"),
    ].into_iter().filter_map(|(id, s)| Some((files::known(id)?, s))).collect(); }
    KNOWN.with(|k| k.iter().find(|(d, _)| d == p).map(|(_, s)| *s))
}

/// What the picture of a file is made from.
pub(super) fn has_preview(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" | "tif" | "tiff" | "ico" | "avif" | "mp4" | "mov" | "mkv" | "avi" | "webm" | "wmv" | "m4v" | "pdf" | "psd" | "docx" | "pptx" | "xlsx" | "mp3" | "m4a" | "flac")
}
fn has_icon(ext: &str) -> bool { matches!(ext, "exe" | "lnk" | "url" | "msi" | "appref-ms") }

/// File pictures: loaded previews and icons, and the drawn folders, sheets and drives.
#[derive(Default)]
pub(in crate::macos) struct Art { pub pics: Pics, made: HashMap<(String, u32), Rc<Pixmap>> }

impl Art {
    /// An item's picture in the square `r`.
    pub(in crate::macos) fn picture(&mut self, c: &mut Canvas, i: &Item, r: R, faded: bool) {
        let px = (r.w * c.scale).round().max(1.0) as u32;
        let opacity = if faded { 0.45 } else { 1.0 };
        let path = i.path.to_string_lossy().into_owned();
        let ext = files::ext(i.from.as_deref().unwrap_or(&i.path));
        let want = if i.app() { Some(pics::Want::App(path[files::APP_PREFIX.len()..].into())) }
            else if i.dir { None }
            else if has_icon(&ext) { Some(pics::Want::Icon(path)) }
            else if has_preview(&ext) && i.from.is_none() { Some(pics::Want::Thumb(path)) } else { None };
        if let Some(w) = want {
            let thumb = matches!(w, pics::Want::Thumb(_));
            if let Some(Some(p)) = self.pics.get(w, px) {
                let (w, h) = (p.width() as f32 / c.scale, p.height() as f32 / c.scale);
                let at = R::new(r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0, w, h);
                if thumb && r.w >= 24.0 {
                    c.rect(R::new(at.x - 0.5, at.y + 1.0, w + 1.0, h + 0.5), 4.0, 0x33000000);
                    let rad = (r.w * 0.05).min(6.0);
                    c.clip_round(at, rad, |c| c.image(&p, at, opacity));
                    c.outline(R::new(at.x + 0.25, at.y + 0.25, w - 0.5, h - 0.5), rad, 0.5, 0x33000000);
                } else { c.image(&p, at, opacity); }
                return;
            }
        }
        let kind = if i.drive() { "drive".to_string() } else if i.dir { format!("folder:{}", symbol(&i.path).unwrap_or("")) } else { format!(".{ext}") };
        let img = self.made.entry((kind, px)).or_insert_with_key(|(kind, _)| {
            let mut out = Pixmap::new(px, px).expect("at least one pixel");
            if let Some(mut c) = Canvas::new(c.g, out.data_mut(), px, px, 1.0, 0) {
                let all = R::new(0.0, 0.0, px as f32, px as f32);
                match kind.split_once(':') { Some((_, s)) => folder(&mut c, all, Some(s).filter(|s| !s.is_empty())), None if kind == "drive" => drive(&mut c, all), None => sheet(&mut c, all, &kind[1..]) }
            }
            Rc::new(out)
        }).clone();
        c.image(&img, r, opacity);
    }
}

impl Finder {
    fn spot(&mut self, c: &mut Canvas, r: R, clip: R, item: &Item, col: usize, twist: bool) {
        // hit spots ignore the clip of a scrolled area
        let (x, y) = (r.x.max(clip.x), r.y.max(clip.y));
        let v = R::new(x, y, (r.x + r.w).min(clip.x + clip.w) - x, (r.y + r.h).min(clip.y + clip.h) - y);
        if v.w <= 0.0 || v.h <= 0.0 { return; }
        c.hit(v, SPOT + self.spots.len() as u32);
        if item.dir && !twist { self.targets.push((v, item.path.clone())); }
        self.spots.push(Spot { item: item.clone(), col, twist, r: v });
    }

    /// A name, or the field that changes it.
    fn label(&mut self, c: &mut Canvas, i: &Item, r: R, size: f32, ink: Color, align: Align, look: Look) {
        let f = font(c.g, size, 400);
        if let Some(n) = self.renaming.as_mut().filter(|n| n.path == i.path) {
            let b = R::new(r.x, r.y - 1.0, r.w, 22.0);
            c.rect(b, 5.0, if look.dark { 0xFF1C1C1E } else { 0xFFFFFFFF });
            c.outline(b, 5.0, 2.0, look.accent);
            c.hit(b, RENAME);
            return n.text.draw_in(c, [look.ink, look.dim, look.accent], R::new(b.x + 6.0, b.y + 2.0, b.w - 12.0, b.h - 4.0), f, "", true);
        }
        c.text(&i.name, r, f, ink, align);
    }

    fn glass(&self, c: &mut Canvas, r: R, look: Look) {
        let k = r.h / 2.0;
        if !look.dark { for (d, a) in [(3.0, 0x0A), (1.5, 0x0F)] { c.rect(R::new(r.x - d / 2.0, r.y, r.w + d, r.h + d), k, a << 24); } }
        c.rect(r, k, if look.dark { 0xFF38383B } else { 0xFFFFFFFF });
        c.outline(R::new(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0), k, 1.0, if look.dark { 0x1FFFFFFF } else { 0x14000000 });
    }

    /// One icon of a glass button.
    #[allow(clippy::too_many_arguments)] // one call per icon, each with its own state
    fn button(&self, c: &mut Canvas, x: f32, y: f32, id: u32, icon: &str, on: bool, live: bool, look: Look) {
        let r = R::new(x, y, BTN_W, BTN);
        let hot = live && c.hit(r, id);
        if on || hot { c.rect(R::new(r.x + 3.0, r.y + 4.0, r.w - 6.0, r.h - 8.0), (r.h - 8.0) / 2.0, wash(look, if on { 0.12 } else { 0.07 })); }
        c.icon(icon, r, ico(20.0, false), if live { look.ink } else { alpha(look.ink, 0.25) });
    }

    pub(super) fn draw(&mut self, c: &mut Canvas, cx: &Ctx) {
        self.art.pics.drain(c.g);
        self.lists.repaint();
        (self.spots, self.targets, self.cells) = (vec![], vec![], vec![]);
        let look = look(cx);
        let win = R::new(SHADOW, SHADOW, self.size.0, self.size.1);
        let key = [0xF1DE, self.size.0 as u32, self.size.1 as u32, look.dark as u32, self.focus as u32];
        let strong = if self.focus { 0.42 } else { 0.24 };
        c.backdrop(&key, |c| {
            c.shadow(8.0, 22.0, strong, |c, col| if let Some(col) = col { c.rect(win, RADIUS, col); });
            c.rect(win, RADIUS, if look.dark { 0xFF1E1E20 } else { 0xFFFFFFFF });
            c.outline(R::new(win.x + 0.5, win.y + 0.5, win.w - 1.0, win.h - 1.0), RADIUS, 1.0, if look.dark { 0x33FFFFFF } else { 0x26000000 });
            let side = R::new(win.x + INSET, win.y + INSET, SIDE_W, win.h - 2.0 * INSET);
            c.shadow(1.0, 5.0, 0.10, |c, col| if let Some(col) = col { c.rect(side, RADIUS - INSET, col); });
            c.rect(side, RADIUS - INSET, if look.dark { 0xFF2A2A2D } else { 0xFFF6F7F9 });
            c.outline(R::new(side.x + 0.5, side.y + 0.5, side.w - 1.0, side.h - 1.0), RADIUS - INSET, 1.0, if look.dark { 0x1FFFFFFF } else { 0x12000000 });
        });
        let listing = self.relist();
        if listing.ready { if let Some(p) = self.select_next.take() { if self.rows.iter().any(|r| r.item.path == p) { self.tab_mut().sel = vec![p]; self.follow = true; } } }
        with_font(c, |c| {
            self.sidebar(c, cx, win, look);
            self.toolbar(c, win, look);
            let x = win.x + INSET + SIDE_W;
            let mut top = win.y + BAR;
            if self.tabs.len() > 1 { self.tab_strip(c, R::new(x + INSET, top, win.x + win.w - x - 2.0 * INSET, TABS_H - 6.0), look); top += TABS_H; }
            let feet = self.pathbar as u32 as f32 * FOOT_H + self.statusbar as u32 as f32 * FOOT_H;
            // the last pixels under the content belong to the rounded corner
            let area = R::new(x, top, win.x + win.w - x - 2.0, win.y + win.h - top - feet - 2.0);
            self.content = area;
            c.hit(area, EMPTY);
            self.feet(c, R::new(x, win.y + win.h - feet, win.w - INSET - SIDE_W, feet), &listing, look);
            let searching = !self.q().is_empty();
            if let Some(e) = &listing.error {
                self.empty(c, area, "This folder can\u{2019}t be opened", e, look);
            } else if self.rows.is_empty() && (self.mode != Mode::Columns || searching) {
                if listing.ready { self.empty(c, area, if searching { "No Results" } else if files::is(&self.tab().place, files::TRASH) { "Trash is Empty" } else { "" }, "", look); }
            } else {
                match self.mode {
                    Mode::Columns if !searching => self.columns(c, cx, area, look),
                    Mode::Icons => self.icons(c, cx, area, look),
                    Mode::Gallery => self.gallery(c, cx, area, look),
                    _ => self.list(c, cx, area, look),
                }
            }
            self.follow = false;
            self.band(c, look);
            if let Some(t) = self.alert.clone() { self.alert_box(c, win, &t, look); }
        });
        // where a drag from another window would land
        if let Some((_, x, y)) = crate::filedrop::over().filter(|o| o.0 == self.hwnd()) {
            let r = self.targets.iter().rev().find(|t| t.0.contains(x, y)).map(|t| t.0).unwrap_or(self.content);
            c.outline(R::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0), 10.0, 2.0, look.accent);
        }
    }

    fn empty(&self, c: &mut Canvas, area: R, title: &str, more: &str, look: Look) {
        let (a, b) = (font(c.g, 17.0, 600), font(c.g, 13.0, 400));
        c.text(title, R::new(area.x + EDGE, area.y + area.h / 2.0 - 26.0, area.w - 2.0 * EDGE, 26.0), a, look.dim, Align::Center);
        c.text(more, R::new(area.x + EDGE, area.y + area.h / 2.0 + 2.0, area.w - 2.0 * EDGE, 22.0), b, look.dim, Align::Center);
    }

    fn band(&self, c: &mut Canvas, look: Look) {
        let Some(p) = self.press.as_ref().filter(|p| p.moved && p.item.is_none()) else { return };
        let a = self.content;
        let (x0, x1) = (p.at.0.min(p.now.0).max(a.x), p.at.0.max(p.now.0).min(a.x + a.w));
        let (y0, y1) = (p.at.1.min(p.now.1).max(a.y), p.at.1.max(p.now.1).min(a.y + a.h));
        let r = R::new(x0, y0, x1 - x0, y1 - y0);
        c.rect(r, 0.0, wash(look, 0.10));
        c.outline(r, 0.0, 1.0, wash(look, 0.28));
    }

    fn alert_box(&mut self, c: &mut Canvas, win: R, text: &str, look: Look) {
        c.rect(win, RADIUS, 0x33000000);
        c.hit(win, SHADE);
        let f = font(c.g, 13.0, 600);
        let h = c.g.measure_wrapped(text, f, 232.0) + 8.0;
        let r = R::new(win.x + (win.w - 280.0) / 2.0, win.y + (win.h - h - 156.0) / 2.0, 280.0, h + 156.0);
        c.shadow(6.0, 18.0, 0.35, |c, col| if let Some(col) = col { c.rect(r, 22.0, col); });
        c.rect(r, 22.0, look.solid);
        c.outline(R::new(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0), 22.0, 1.0, look.line);
        crate::macos::icons::finder(c, r.x + r.w / 2.0, r.y + 48.0, 56.0, 1.0);
        c.para(text, R::new(r.x + 24.0, r.y + 88.0, 232.0, h), f, look.ink, Align::Center);
        let b = R::new(r.x + 24.0, r.y + r.h - 50.0, 232.0, 32.0);
        let hot = c.hit(b, OK);
        c.rect(b, 16.0, if hot { alpha(look.accent, 0.88) } else { look.accent });
        c.text("OK", b, f, 0xFFFFFFFF, Align::Center);
    }

    // ---------------------------------------------------------------- sidebar

    fn places(&mut self) -> Vec<(Option<&'static str>, usize)> {
        let mut out = vec![];
        let mut sides: Vec<(String, &'static str, PathBuf)> = vec![];
        let mut head = Some("Favorites");
        let mut add = |head: &mut Option<&'static str>, label: String, icon, p: PathBuf| { out.push((head.take(), sides.len())); sides.push((label, icon, p)); };
        add(&mut head, "Recents".into(), "schedule", files::RECENTS.into());
        add(&mut head, "Applications".into(), "apps", files::APPS.into());
        for (id, icon, label) in [(&FOLDERID_Desktop, "desktop_mac", "Desktop"), (&FOLDERID_Documents, "description", "Documents"), (&FOLDERID_Downloads, "download", "Downloads"), (&FOLDERID_Pictures, "image", "Pictures"), (&FOLDERID_Music, "music_note", "Music"), (&FOLDERID_Videos, "movie", "Movies")] {
            if let Some(p) = files::known(id) { add(&mut head, label.into(), icon, p); }
        }
        let home = files::home();
        add(&mut head, place_name(&home), "home", home);
        head = Some("Locations");
        if let Some(p) = std::env::var_os("OneDrive").map(PathBuf::from) { add(&mut head, "OneDrive".into(), "cloud", p); }
        for d in self.lists.get(Path::new(files::COMPUTER)).items.iter().take(20) { add(&mut head, d.name.clone(), "hard_drive", d.path.clone()); }
        add(&mut head, "Trash".into(), "delete", files::TRASH.into());
        self.sides = sides;
        out
    }

    fn sidebar(&mut self, c: &mut Canvas, cx: &Ctx, win: R, look: Look) {
        let side = R::new(win.x + INSET, win.y + INSET, SIDE_W, win.h - 2.0 * INSET);
        for (i, (id, col)) in [(CLOSE, 0xFFFF5F57), (MINI, 0xFFFEBC2E), (ZOOM, 0xFF28C840)].into_iter().enumerate() {
            let (x, y) = (side.x + 20.0 + 22.0 * i as f32, side.y + 20.0);
            c.hit(R::new(x - 11.0, y - 11.0, 22.0, 22.0), id);
            let over = (CLOSE..=ZOOM).contains(&c.hover);
            c.circle(x, y, 7.0, if self.focus || over { col } else { wash(look, 0.16) });
            if over { c.icon(["close", "remove", "open_in_full"][i], R::new(x - 7.0, y - 7.0, 14.0, 14.0), ico(if i == 2 { 8.0 } else { 11.0 }, true), 0x99000000); }
        }
        let rows = self.places();
        let area = R::new(side.x + 4.0, side.y + 42.0, side.w - 8.0, side.h - 42.0 - 10.0);
        let h = rows.iter().map(|r| if r.0.is_some() { SIDE_HEAD + SIDE_ROW } else { SIDE_ROW }).sum();
        let here = self.tab().place.clone();
        let mut scroll = std::mem::take(&mut self.side_scroll);
        scroll.region(c, cx, area, h, |c, top| {
            let (f, small) = (font(c.g, 13.0, 400), font(c.g, 11.0, 600));
            let mut y = top;
            for (head, i) in rows {
                if let Some(t) = head { c.text(t, R::new(area.x + 12.0, y + 6.0, area.w - 24.0, SIDE_HEAD - 8.0), small, look.dim, Align::Left); y += SIDE_HEAD; }
                let r = R::new(area.x + 4.0, y, area.w - 8.0, SIDE_ROW);
                y += SIDE_ROW;
                let v = R::new(r.x, r.y.max(area.y), r.w, (r.y + r.h).min(area.y + area.h) - r.y.max(area.y));
                if v.h <= 0.0 { continue; }
                let (label, icon, p) = self.sides[i].clone();
                c.hit(v, SIDE + i as u32);
                self.targets.push((v, p.clone()));
                let on = p == here;
                if on { c.rect(R::new(r.x, r.y + 1.0, r.w, r.h - 2.0), 9.0, wash(look, 0.10)); }
                c.icon(icon, R::new(r.x + 8.0, r.y, 20.0, r.h), ico(18.0, false), look.accent);
                c.text(&label, R::new(r.x + 36.0, r.y, r.w - 44.0, r.h), f, if on { look.accent } else { look.ink }, Align::Left);
            }
        });
        self.side_scroll = scroll;
    }

    // ---------------------------------------------------------------- toolbar, tabs, path and status bars

    fn toolbar(&mut self, c: &mut Canvas, win: R, look: Look) {
        let y = win.y + (BAR - BTN) / 2.0;
        let mut x = win.x + INSET + SIDE_W + INSET;
        let t = self.tab();
        let (back, fwd) = (!t.back.is_empty(), !t.fwd.is_empty());
        self.glass(c, R::new(x, y, 2.0 * BTN_W, BTN), look);
        self.button(c, x, y, GO_BACK, "chevron_left", false, back, look);
        self.button(c, x + BTN_W, y, GO_FWD, "chevron_right", false, fwd, look);
        c.rect(R::new(x + BTN_W, y + 9.0, 1.0, BTN - 18.0), 0.0, look.line);
        x += 2.0 * BTN_W + 14.0;

        let mut right = win.x + win.w - INSET - 2.0;
        let open = self.searching || !self.query.text.is_empty();
        let narrow = win.w < 860.0;
        if open {
            let w = if narrow { 160.0 } else { 220.0 };
            let r = R::new(right - w, y, w, BTN);
            self.glass(c, r, look);
            c.hit(r, QUERY);
            crate::macos::icons::search(c, r.x + 19.0, r.y + BTN / 2.0, 16.0, look.dim);
            let clear = !self.query.text.is_empty();
            let field = R::new(r.x + 34.0, r.y + 7.0, r.w - 34.0 - if clear { 34.0 } else { 14.0 }, BTN - 14.0);
            let f = font(c.g, 13.0, 400);
            self.query.draw_in(c, [look.ink, look.dim, look.accent], field, f, "Search", self.searching && self.focus);
            if clear { let b = R::new(r.x + r.w - 32.0, r.y + 6.0, 24.0, 24.0); c.hit(b, CLEAR); c.icon("cancel", b, ico(17.0, true), look.dim); }
            right = r.x - BTN_GAP;
        } else {
            self.glass(c, R::new(right - BTN, y, BTN, BTN), look);
            self.button(c, right - BTN + 1.0, y, SEARCH, "search", false, true, look);
            right -= BTN + BTN_GAP;
        }
        self.glass(c, R::new(right - 2.0 * BTN_W, y, 2.0 * BTN_W, BTN), look);
        self.button(c, right - 2.0 * BTN_W, y, SORT, "swap_vert", false, true, look);
        self.button(c, right - BTN_W, y, MORE, "more_horiz", false, true, look);
        right -= 2.0 * BTN_W + BTN_GAP;
        if narrow {
            self.glass(c, R::new(right - BTN_W - 2.0, y, BTN_W + 2.0, BTN), look);
            self.button(c, right - BTN_W - 1.0, y, MODE_MENU, MODES[self.mode as usize].1, false, true, look);
            right -= BTN_W + 2.0 + BTN_GAP;
        } else {
            self.glass(c, R::new(right - 4.0 * BTN_W, y, 4.0 * BTN_W, BTN), look);
            for (i, (m, icon, _)) in MODES.iter().enumerate() { self.button(c, right - (4 - i) as f32 * BTN_W, y, MODE + i as u32, icon, *m == self.mode, true, look); }
            right -= 4.0 * BTN_W + BTN_GAP;
        }
        let f = font(c.g, 15.0, 700);
        let title = if self.q().is_empty() { place_name(&self.dir()) } else { format!("Searching \u{201c}{}\u{201d}", place_name(&self.tab().place)) };
        c.text(&title, R::new(x, y, (right - x).max(0.0), BTN), f, look.ink, Align::Left);
    }

    fn tab_strip(&mut self, c: &mut Canvas, r: R, look: Look) {
        c.rect(r, r.h / 2.0, wash(look, 0.06));
        let w = (r.w - r.h) / self.tabs.len() as f32;
        let f = font(c.g, 12.0, 500);
        for i in 0..self.tabs.len() {
            let b = R::new(r.x + i as f32 * w, r.y, w, r.h);
            let on = i == self.cur;
            let hot = c.hit(b, TAB + i as u32) || c.hover == TAB_X + i as u32;
            if on { self.glass(c, R::new(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0), look); }
            if hot { let x = R::new(b.x + 6.0, b.y + (b.h - 18.0) / 2.0, 18.0, 18.0); c.hit(x, TAB_X + i as u32); c.icon("close", x, ico(13.0, false), look.dim); }
            c.text(&place_name(&self.tabs[i].place), R::new(b.x + 28.0, b.y, (b.w - 56.0).max(0.0), b.h), f, if on { look.ink } else { look.dim }, Align::Center);
        }
        let plus = R::new(r.x + r.w - r.h, r.y, r.h, r.h);
        c.hit(plus, NEW_TAB);
        c.icon("add", plus, ico(17.0, false), look.dim);
    }

    fn feet(&mut self, c: &mut Canvas, r: R, l: &Listing, look: Look) {
        let f = font(c.g, 11.0, 400);
        let mut y = r.y;
        if self.pathbar {
            c.rect(R::new(r.x + EDGE, y, r.w - 2.0 * EDGE, 1.0), 0.0, look.line);
            let here = self.dir();
            let crumbs: Vec<(String, PathBuf)> = if files::special(&here) { vec![(place_name(&here), here)] } else { trail(&here).into_iter().map(|p| (place_name(&p), p)).collect() };
            // the last folders matter most when they do not all fit
            let widths: Vec<f32> = crumbs.iter().map(|(n, _)| crate::macos::width(c.g, n, 11.0, 400).min(140.0) + 38.0).collect();
            let mut from = 0;
            while from + 1 < crumbs.len() && widths[from..].iter().sum::<f32>() > r.w - 2.0 * EDGE { from += 1; }
            let mut x = r.x + EDGE;
            for (i, (name, p)) in crumbs.iter().enumerate().skip(from) {
                let b = R::new(x, y + 2.0, widths[i] - 10.0, FOOT_H - 4.0);
                if !files::special(p) && c.hit(b, CRUMB + i as u32) { c.rect(b, 6.0, wash(look, 0.07)); }
                if let Some(item) = (!files::special(p)).then(|| Item { path: p.clone(), dir: true, ..Default::default() }) { self.art.picture(c, &item, R::new(x + 4.0, y + 6.0, 16.0, 16.0), false); }
                c.text(name, R::new(x + 24.0, y, widths[i] - 36.0, FOOT_H), f, look.ink, Align::Left);
                if i + 1 < crumbs.len() { c.icon("chevron_right", R::new(x + widths[i] - 11.0, y, 12.0, FOOT_H), ico(13.0, false), look.dim); }
                x += widths[i];
            }
            y += FOOT_H;
        }
        if self.statusbar {
            c.rect(R::new(r.x + EDGE, y, r.w - 2.0 * EDGE, 1.0), 0.0, look.line);
            let n = if self.mode == Mode::Columns && self.q().is_empty() { self.shown(&self.lists.get(&self.dir())).len() } else { self.rows.len() };
            let sel = self.tab().sel.len();
            let count = if sel > 0 { format!("{sel} of {n} selected") } else if n == 1 { "1 item".into() } else { format!("{n} items") };
            let here = self.dir();
            let free = self.lists.get(Path::new(files::COMPUTER)).items.iter().find(|d| here.starts_with(&d.path)).map(|d| format!(", {} available", files::size_text(d.free))).unwrap_or_default();
            c.text(&if l.ready { format!("{count}{free}") } else { "Loading\u{2026}".into() }, R::new(r.x + EDGE, y, r.w - 2.0 * EDGE, FOOT_H), f, look.dim, Align::Center);
        }
    }

    // ---------------------------------------------------------------- the four views

    pub(super) fn wheel(&mut self, id: u32, d: i32) {
        if (SIDE..TAB).contains(&id) { return self.side_scroll.wheel(d, self.sides.len() as f32 * SIDE_ROW + 2.0 * SIDE_HEAD, self.size.1 - 2.0 * INSET - 52.0); }
        let columns = self.mode == Mode::Columns && self.q().is_empty();
        if columns {
            let col = id.checked_sub(SPOT).and_then(|i| self.spots.get(i as usize)).map_or(self.tab().cols.len() - 1, |s| s.col);
            let n = self.shown(&self.lists.get(&self.tab().cols[col])).len();
            let view = self.content.h;
            if let Some(s) = self.tab_mut().col_scroll.get_mut(col) { s.wheel(d, n as f32 * ROW_H + 2.0 * INSET, view); }
            return;
        }
        if self.mode == Mode::Gallery { let v = if d > 0 { 0x25 } else { 0x27 }; return self.arrow(v, false); }
        let (h, view) = (self.content_h, self.content.h - if self.mode == Mode::Icons { 0.0 } else { HEAD_H });
        self.tab_mut().scroll.wheel(d, h, view);
    }

    /// Scrolls so that `r` (in content coordinates) shows.
    fn show(&mut self, r: R, view: f32) {
        let (y, h) = (self.tab().scroll.y, self.content_h);
        let to = if r.y < y { r.y - 4.0 } else if r.y + r.h > y + view { r.y + r.h - view + 4.0 } else { return };
        self.tab_mut().scroll.to(to, h, view);
    }

    fn icons(&mut self, c: &mut Canvas, cx: &Ctx, area: R, look: Look) {
        let icon = self.icon;
        let want = (icon + 48.0).max(100.0);
        let cols = ((area.w - 2.0 * EDGE) / want).floor().max(1.0) as usize;
        let (cw, ch) = ((area.w - 2.0 * EDGE) / cols as f32, icon + 14.0 + LABEL_H + 8.0);
        let rows = self.rows.clone();
        self.cells = (0..rows.len()).map(|i| R::new(EDGE + (i % cols) as f32 * cw, 4.0 + (i / cols) as f32 * ch, cw, ch)).collect();
        self.content_h = rows.len().div_ceil(cols) as f32 * ch + 4.0 + EDGE;
        if self.follow { if let Some(r) = self.tab().sel.last().and_then(|p| rows.iter().position(|r| r.item.path == *p)).map(|i| self.cells[i]) { self.show(r, area.h); } }
        let mut scroll = std::mem::take(&mut self.tab_mut().scroll);
        let f = font(c.g, 12.0, 400);
        scroll.region(c, cx, area, self.content_h, |c, top| {
            for (i, row) in rows.iter().enumerate() {
                let r = self.cells[i];
                let r = R::new(area.x + r.x, top + r.y, r.w, r.h);
                if r.y + r.h < area.y || r.y > area.y + area.h { continue; }
                let on = self.tab().sel.contains(&row.item.path);
                let pic = R::new(r.x + (r.w - icon) / 2.0, r.y + 6.0, icon, icon);
                let plate = R::new(pic.x - 6.0, pic.y - 6.0, icon + 12.0, icon + 12.0);
                if on { c.rect(plate, 9.0, wash(look, 0.13)); }
                self.art.picture(c, &row.item, pic, row.item.hidden);
                let (w, _) = c.g.measure(&row.item.name, f);
                let room = r.w - 16.0;
                let two = w > room - 4.0;
                let name = R::new(r.x + 8.0, pic.y + icon + 9.0, room, if two { LABEL_H - 2.0 } else { 18.0 });
                let pill = if two { R::new(name.x - 2.0, name.y - 1.0, name.w + 4.0, name.h + 2.0) } else { let w = w + 12.0; R::new(r.x + (r.w - w) / 2.0, name.y - 1.0, w, 20.0) };
                self.spot(c, plate, area, &row.item, 0, false);
                self.spot(c, pill, area, &row.item, 0, false);
                if on && self.renaming.is_none() { c.rect(pill, 5.0, if self.focus { look.accent } else { wash(look, 0.18) }); }
                let ink = on_accent(on && self.focus, look);
                if self.renaming.as_ref().is_some_and(|n| n.path == row.item.path) || !two { self.label(c, &row.item, R::new(name.x, name.y, name.w, 18.0), 12.0, ink, Align::Center, look); }
                else {
                    let (a, b) = split(c.g, &row.item.name, f, room);
                    c.text(a, R::new(name.x, name.y, room, 17.0), f, ink, Align::Center);
                    let b = shorten(c.g, b, f, room);
                    c.text(&b, R::new(name.x, name.y + 16.0, room, 17.0), f, ink, Align::Center);
                }
            }
        });
        self.tab_mut().scroll = scroll;
    }

    fn list(&mut self, c: &mut Canvas, cx: &Ctx, area: R, look: Look) {
        let x = area.x + INSET;
        let w = area.w - 2.0 * INSET;
        // narrow windows drop Kind, then Size
        let cols = [178.0, if w > 480.0 { 84.0 } else { 0.0 }, if w > 610.0 { 150.0 } else { 0.0 }];
        let name_w = w - cols.iter().sum::<f32>();
        let (small, f) = (font(c.g, 11.0, 500), font(c.g, 12.0, 400));
        let mut at = x;
        let trash = files::is(&self.tab().place, files::TRASH);
        for (i, (t, cw, by)) in [("Name", name_w, By::Name), (if trash { "Date Deleted" } else { "Date Modified" }, cols[0], By::Modified), ("Size", cols[1], By::Size), ("Kind", cols[2], By::Kind)].into_iter().enumerate() {
            if cw == 0.0 { continue; }
            let r = R::new(at, area.y, cw, HEAD_H);
            c.hit(r, HEAD + i as u32);
            let inset = if i == 0 { 36.0 } else { 10.0 };
            let ink = if by == self.by { look.ink } else { look.dim };
            c.text(t, R::new(r.x + inset, r.y, r.w - inset - 18.0, r.h), small, ink, if i == 2 { Align::Right } else { Align::Left });
            if by == self.by { c.icon(if self.down { "keyboard_arrow_down" } else { "keyboard_arrow_up" }, R::new(r.x + r.w - 17.0, r.y, 14.0, r.h), ico(14.0, false), look.dim); }
            if i > 0 { c.rect(R::new(r.x, r.y + 7.0, 1.0, r.h - 14.0), 0.0, look.line); }
            at += cw;
        }
        c.rect(R::new(x, area.y + HEAD_H - 1.0, w, 1.0), 0.0, look.line);
        let body = R::new(area.x, area.y + HEAD_H, area.w, area.h - HEAD_H);
        let rows = self.rows.clone();
        self.content_h = rows.len() as f32 * ROW_H + 2.0 * INSET;
        if self.follow { if let Some(i) = self.tab().sel.last().and_then(|p| rows.iter().position(|r| r.item.path == *p)) { self.show(R::new(0.0, INSET + i as f32 * ROW_H, w, ROW_H), body.h); } }
        let h24 = h24(cx);
        let mut scroll = std::mem::take(&mut self.tab_mut().scroll);
        scroll.region(c, cx, body, self.content_h, |c, top| {
            let first = (((body.y - top - INSET) / ROW_H).floor().max(0.0)) as usize;
            for (i, row) in rows.iter().enumerate().skip(first).take((body.h / ROW_H) as usize + 2) {
                let r = R::new(x, top + INSET + i as f32 * ROW_H, w, ROW_H);
                let on = self.tab().sel.contains(&row.item.path);
                let lit = on && self.focus;
                if on { c.rect(r, 7.0, if self.focus { look.accent } else { wash(look, 0.16) }); } else if i % 2 == 1 { c.rect(r, 7.0, wash(look, 0.035)); }
                self.spot(c, r, body, &row.item, 0, false);
                let indent = 8.0 + row.depth as f32 * 18.0;
                let (ink, dim) = (on_accent(lit, look), if lit { 0xD9FFFFFF } else { look.dim });
                if row.item.dir && self.q().is_empty() && !row.item.drive() {
                    let t = R::new(r.x + indent - 2.0, r.y, 18.0, r.h);
                    self.spot(c, t, body, &row.item, 0, true);
                    c.icon(if self.tab().unfolded.contains(&row.item.path) { "keyboard_arrow_down" } else { "chevron_right" }, t, ico(16.0, false), dim);
                }
                self.art.picture(c, &row.item, R::new(r.x + indent + 18.0, r.y + 4.0, 18.0, 18.0), row.item.hidden);
                self.label(c, &row.item, R::new(r.x + indent + 42.0, r.y + 3.0, (name_w - indent - 50.0).max(40.0), 20.0), 12.0, ink, Align::Left, look);
                let mut at = r.x + name_w;
                c.text(&when(row.item.modified, h24), R::new(at + 10.0, r.y, cols[0] - 14.0, r.h), f, dim, Align::Left);
                at += cols[0];
                if cols[1] > 0.0 { let s = if (row.item.dir && !row.item.drive()) || row.item.app() { "--".into() } else { files::size_text(row.item.size) }; c.text(&s, R::new(at + 4.0, r.y, cols[1] - 22.0, r.h), f, dim, Align::Right); at += cols[1]; }
                if cols[2] > 0.0 { c.text(&row.item.kind(), R::new(at + 10.0, r.y, cols[2] - 18.0, r.h), f, dim, Align::Left); }
            }
        });
        self.tab_mut().scroll = scroll;
    }

    fn columns(&mut self, c: &mut Canvas, cx: &Ctx, area: R, look: Look) {
        let cols = self.tab().cols.clone();
        self.tab_mut().col_scroll.resize_with(cols.len(), Default::default);
        let picked = self.picked();
        let preview = if let [one] = &picked[..] { (!one.dir).then(|| one.clone()) } else { None };
        let total = cols.len() as f32 * COL_W + if preview.is_some() { 260.0 } else { 0.0 };
        // the deepest folders stay in sight
        let shift = (total - area.w).max(0.0);
        c.scissor(area, |c| {
            for (k, dir) in cols.iter().enumerate() {
                let col = R::new(area.x + k as f32 * COL_W - shift, area.y, COL_W, area.h);
                if col.x + col.w <= area.x || col.x >= area.x + area.w { continue; }
                let items = self.shown(&self.lists.get(dir));
                let next = cols.get(k + 1);
                let h = items.len() as f32 * ROW_H + 2.0 * INSET;
                let mut scroll = std::mem::take(&mut self.tab_mut().col_scroll[k]);
                if self.follow { if let Some(i) = self.tab().sel.last().and_then(|p| items.iter().position(|i| i.path == *p)) {
                    let y = INSET + i as f32 * ROW_H;
                    if y < scroll.y { scroll.to(y - 4.0, h, col.h); } else if y + ROW_H > scroll.y + col.h { scroll.to(y + ROW_H + 4.0 - col.h, h, col.h); }
                } }
                scroll.region(c, cx, col, h, |c, top| {
                    let first = (((col.y - top - INSET) / ROW_H).floor().max(0.0)) as usize;
                    for (i, item) in items.iter().enumerate().skip(first).take((col.h / ROW_H) as usize + 2) {
                        let r = R::new(col.x + 6.0, top + INSET + i as f32 * ROW_H, col.w - 14.0, ROW_H);
                        let (on, path) = (self.tab().sel.contains(&item.path), next == Some(&item.path));
                        let lit = on && self.focus;
                        if on || path { c.rect(r, 7.0, if lit { look.accent } else { wash(look, 0.13) }); }
                        self.spot(c, r, area, item, k, false);
                        self.art.picture(c, item, R::new(r.x + 8.0, r.y + 4.0, 18.0, 18.0), item.hidden);
                        self.label(c, item, R::new(r.x + 32.0, r.y + 3.0, r.w - 56.0, 20.0), 12.0, on_accent(lit, look), Align::Left, look);
                        if item.dir { c.icon("chevron_right", R::new(r.x + r.w - 20.0, r.y, 16.0, r.h), ico(15.0, false), if lit { 0xD9FFFFFF } else { look.dim }); }
                    }
                });
                self.tab_mut().col_scroll[k] = scroll;
                c.rect(R::new(col.x + col.w - 1.0, col.y, 1.0, col.h), 0.0, look.line);
            }
            if let Some(i) = preview {
                let x = area.x + cols.len() as f32 * COL_W - shift;
                self.facts(c, cx, R::new(x, area.y, (area.x + area.w - x).max(260.0), area.h), &i, look);
            }
        });
    }

    /// A file's large picture with its name and dates under it.
    fn facts(&mut self, c: &mut Canvas, cx: &Ctx, r: R, i: &Item, look: Look) {
        let side = (r.w - 2.0 * EDGE - 16.0).min(r.h - 170.0).clamp(64.0, 256.0);
        self.art.picture(c, i, R::new(r.x + (r.w - side) / 2.0, r.y + EDGE, side, side), false);
        let (a, b, d) = (font(c.g, 13.0, 600), font(c.g, 12.0, 400), font(c.g, 11.0, 600));
        let (x, w) = (r.x + EDGE, r.w - 2.0 * EDGE);
        let mut y = r.y + EDGE + side + 14.0;
        c.text(&i.name, R::new(x, y, w, 20.0), a, look.ink, Align::Left);
        c.text(&if i.app() { i.kind() } else { format!("{} - {}", i.kind(), files::size_text(i.size)) }, R::new(x, y + 20.0, w, 18.0), b, look.dim, Align::Left);
        y += 50.0;
        if i.app() { return; }
        c.text("Information", R::new(x, y, w, 18.0), d, look.ink, Align::Left);
        for (k, t) in [("Created", i.created), ("Modified", i.modified)] {
            y += 22.0;
            c.text(k, R::new(x, y, 64.0, 18.0), b, look.dim, Align::Left);
            c.text(&when(t, h24(cx)), R::new(x + 64.0, y, w - 64.0, 18.0), b, look.ink, Align::Right);
        }
    }

    fn gallery(&mut self, c: &mut Canvas, cx: &Ctx, area: R, look: Look) {
        let rows = self.rows.clone();
        let at = self.tab().sel.last().and_then(|p| rows.iter().position(|r| r.item.path == *p)).unwrap_or(0);
        let Some(row) = rows.get(at).cloned() else { return };
        if self.tab().sel.is_empty() { self.tab_mut().sel = vec![row.item.path.clone()]; }
        let info = if area.w > 620.0 { 250.0 } else { 0.0 };
        let big = R::new(area.x + EDGE, area.y + EDGE, area.w - info - 2.0 * EDGE, area.h - STRIP_H - 2.0 * EDGE);
        // one of a few sizes, so a resize drag does not load the picture again at every step
        let side = [512.0, 384.0, 256.0, 128.0].into_iter().find(|s| *s <= big.w.min(big.h)).unwrap_or(64.0);
        let r = R::new(big.x + (big.w - side) / 2.0, big.y + (big.h - side) / 2.0, side, side);
        self.art.picture(c, &row.item, r, false);
        self.spot(c, r, area, &row.item, 0, false);
        if info > 0.0 {
            let p = R::new(area.x + area.w - info, area.y, info, area.h - STRIP_H);
            c.rect(R::new(p.x, p.y + EDGE, 1.0, p.h - 2.0 * EDGE), 0.0, look.line);
            self.facts(c, cx, p, &row.item, look);
        }
        let strip = R::new(area.x, area.y + area.h - STRIP_H, area.w, STRIP_H);
        c.rect(R::new(strip.x + EDGE, strip.y, strip.w - 2.0 * EDGE, 1.0), 0.0, look.line);
        const STEP: f32 = 76.0;
        let start = (at as f32 * STEP + STEP / 2.0 - strip.w / 2.0).clamp(0.0, (rows.len() as f32 * STEP + 2.0 * EDGE - strip.w).max(0.0));
        c.scissor(strip, |c| for (i, row) in rows.iter().enumerate() {
            let r = R::new(strip.x + EDGE + i as f32 * STEP - start, strip.y + 14.0, STEP - 8.0, STEP - 8.0);
            if r.x + r.w < strip.x || r.x > strip.x + strip.w { continue; }
            if i == at { c.rect(r, 10.0, wash(look, 0.13)); c.outline(R::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0), 9.0, 2.0, if self.focus { look.accent } else { look.dim }); }
            self.art.picture(c, &row.item, R::new(r.x + 8.0, r.y + 8.0, r.w - 16.0, r.h - 16.0), row.item.hidden);
            self.spot(c, r, strip, &row.item, 0, false);
        });
    }
}

/// `s` cut where its first line is full, after a space, dash or dot when there is one near.
pub(in crate::macos) fn split<'a>(g: &Gfx, s: &'a str, f: crate::gfx::Font, w: f32) -> (&'a str, &'a str) {
    let (mut fit, mut soft) = (0, 0);
    for (i, ch) in s.char_indices() {
        let end = i + ch.len_utf8();
        if g.measure(&s[..end], f).0 > w - 4.0 { break; }
        fit = end;
        if matches!(ch, ' ' | '-' | '_' | '.') { soft = end; }
    }
    let at = if soft * 2 > fit { soft } else { fit };
    let at = if at == 0 { s.chars().next().map_or(0, char::len_utf8) } else { at };
    (s[..at].trim_end(), s[at..].trim_start())
}

/// `s` with its middle cut out until it fits, so the extension stays readable.
pub(in crate::macos) fn shorten(g: &Gfx, s: &str, f: crate::gfx::Font, w: f32) -> String {
    if g.measure(s, f).0 <= w - 4.0 { return s.into(); }
    let ch: Vec<char> = s.chars().collect();
    let (mut keep, tail) = (ch.len().saturating_sub(1), 6.min(ch.len() / 2));
    loop {
        let head = keep.saturating_sub(tail);
        let t: String = ch[..head].iter().chain(&['\u{2026}']).chain(&ch[ch.len() - tail..]).collect();
        if head == 0 || g.measure(&t, f).0 <= w - 4.0 { return t; }
        keep -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_say_today_and_yesterday() {
        let now = SystemTime::now();
        assert!(when(Some(now), false).starts_with("Today at "));
        assert!(when(Some(now - Duration::from_secs(86_400)), true).starts_with("Yesterday at "));
        assert!(when(Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)), true).contains("2001 at "));
        assert_eq!(when(None, true), "--");
    }

    #[test]
    fn long_names_wrap_once_and_keep_their_extension() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&dir, &std::env::temp_dir()).unwrap();
        let f = crate::gfx::txt(12.0, 400);
        let name = "Quarterly report for the whole company with every appendix attached.pdf";
        let (a, b) = split(&g, name, f, 110.0);
        assert!(a.len() > 5 && !b.is_empty() && !a.ends_with(' '), "{a:?} {b:?}");
        let t = shorten(&g, b, f, 110.0);
        assert!(t.ends_with(".pdf") && t.contains('\u{2026}') && g.measure(&t, f).0 <= 110.0, "{t}");
        assert_eq!(shorten(&g, "a.txt", f, 110.0), "a.txt");
        assert_eq!(split(&g, "\u{1F600}\u{1F600}", f, 2.0).0, "\u{1F600}", "at least one whole character");
    }
}
