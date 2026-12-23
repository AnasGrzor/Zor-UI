//! Quick Look (Space) and Get Info for one item.

use super::{explorer, files::{self, Item}, paint::{h24, has_preview, when, Art}, Cmd};
use crate::{
    app::{Action, Ctx},
    gfx::{ico, Align, Canvas, Gfx, R},
    log,
    macos::{font, look, pics, wash, with_font, INFO, QUICK, SHADOW},
    win::{Btn, Input, View},
};
use std::{cell::RefCell, io::Read, path::Path, sync::{atomic::Ordering, Arc, Mutex}};

/// The window Quick Look was opened from. An arrow key moves the pick there.
#[derive(Clone)]
pub enum From { Finder(String), Explorer(isize), Desktop }

thread_local! {
    static ITEM: RefCell<Item> = RefCell::new(Item::default());
    static FROM: RefCell<Option<From>> = const { RefCell::new(None) };
}

/// Opens Quick Look. `at`: a point (physical px) on the monitor to use, else the focused one.
pub fn quick(cx: &mut Ctx, i: Item, from: From, at: Option<(i32, i32)>) {
    log::line(&format!("quick look: a {} from {}", i.kind(), match from { From::Finder(_) => "the Finder", From::Explorer(_) => "File Explorer", From::Desktop => "the desktop" }));
    ITEM.set(i);
    FROM.set(Some(from));
    cx.actions.push(Action::Open { name: QUICK.into(), mon: at, at: None, pill: None });
}

/// Puts another file in the open Quick Look.
pub(in crate::macos) fn show(cx: &mut Ctx, i: Item) {
    log::line(&format!("quick look: moved to a {}", i.kind()));
    ITEM.set(i);
    cx.actions.push(Action::Poke(QUICK.into()));
}
pub fn info(cx: &mut Ctx, i: Item) { log::line(&format!("finder: Get Info for a {}", i.kind())); ITEM.set(i); cx.actions.push(Action::open(INFO)); }

/// Runs one of Windows' own commands for a file ("openas", "properties").
pub fn verb(p: &Path, name: &'static str) {
    use windows::{core::{HSTRING, PCWSTR}, Win32::UI::{Shell::{ShellExecuteExW, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW}, WindowsAndMessaging::SW_SHOWNORMAL}};
    let (p, verb) = (HSTRING::from(p.as_os_str()), HSTRING::from(name));
    std::thread::spawn(move || {
        crate::shellapp::com();
        let mut e = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_INVOKEIDLIST, lpVerb: PCWSTR(verb.as_ptr()), lpFile: PCWSTR(p.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
        let r = unsafe { ShellExecuteExW(&mut e) };
        log::line(&format!("finder: {name}: {}", r.map_or_else(|e| format!("refused: {}", e.message()), |()| "shown".into())));
    });
}

const CLOSE: u32 = 1;
const OPEN: u32 = 2;
const RADIUS: f32 = 20.0;
const BAR: f32 = 48.0;
const PAD: f32 = 16.0;

fn window(c: &mut Canvas, r: R, look: crate::macos::Look) {
    c.shadow(8.0, 22.0, 0.42, |c, col| if let Some(col) = col { c.rect(r, RADIUS, col); });
    c.rect(r, RADIUS, look.solid);
    c.outline(R::new(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0), RADIUS, 1.0, look.line);
}

fn close(c: &mut Canvas, r: R) {
    let (x, y) = (r.x + 22.0, r.y + 22.0);
    let over = c.hit(R::new(x - 11.0, y - 11.0, 22.0, 22.0), CLOSE);
    c.circle(x, y, 7.0, 0xFFFF5F57);
    if over { c.icon("close", R::new(x - 7.0, y - 7.0, 14.0, 14.0), ico(11.0, true), 0x99000000); }
}

// ------------------------------------------------------------------ Quick Look

/// The first lines of a text file. None: it is not text.
fn text_of(p: &Path) -> Option<String> {
    let mut b = vec![];
    std::fs::File::open(p).ok()?.take(16_384).read_to_end(&mut b).ok()?;
    if b.contains(&0) { return None; }
    let cut = match std::str::from_utf8(&b) { Ok(_) => b.len(), Err(e) if e.error_len().is_none() => e.valid_up_to(), Err(_) => return None }; // the end may split a letter
    Some(String::from_utf8_lossy(&b[..cut]).lines().take(60).collect::<Vec<_>>().join("\n"))
}

/// How much a picture shrinks to fit. A small one keeps its size.
fn fit(pic: (f32, f32), room: (f32, f32)) -> f32 { (room.0 / pic.0).min(room.1 / pic.1).min(1.0) }

pub struct Quick { item: Item, art: Art, text: Option<String>, size: (f32, f32) }

impl Quick {
    pub fn new(area: (f32, f32)) -> Quick {
        let mut q = Quick { item: Item::default(), art: Art::default(), text: None, size: area };
        q.load();
        q
    }

    fn load(&mut self) {
        let item = ITEM.with_borrow(Item::clone);
        self.text = if item.dir || item.app() || matches!(files::ext(&item.path).as_str(), "svg" | "url" | "lnk") { None } else { text_of(&item.path) };
        self.item = item;
    }
}

impl View for Quick {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { (self.size.0 + 2.0 * SHADOW, self.size.1 + 2.0 * SHADOW) }
    fn movable(&self) -> f32 { SHADOW + BAR }
    // it repaints for a new file, a picture that arrived or a theme change, not for every update of the shell
    fn key_only(&self) -> bool { true }
    fn key(&self, cx: &Ctx) -> String { format!("{}|{}|{}", self.item.path.display(), pics::CHANGES.load(Ordering::Relaxed), look(cx).dark) }
    fn hand(&self, _: u32) -> bool { false }
    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        self.art.pics.drain(c.g);
        let look = look(cx);
        let r = R::new(SHADOW, SHADOW, self.size.0, self.size.1);
        window(c, r, look);
        close(c, r);
        with_font(c, |c| {
            let (title, f) = (font(c.g, 14.0, 600), font(c.g, 13.0, 500));
            c.text(&self.item.name, R::new(r.x + 60.0, r.y, r.w - 180.0, BAR), title, look.ink, Align::Left);
            let b = R::new(r.x + r.w - 98.0, r.y + 9.0, 84.0, 30.0);
            let hot = c.hit(b, OPEN);
            c.rect(b, 15.0, wash(look, if hot { 0.14 } else { 0.08 }));
            c.text("Open", b, f, look.ink, Align::Center);
            let area = R::new(r.x + PAD, r.y + BAR, r.w - 2.0 * PAD, r.h - BAR - PAD);
            if let Some(t) = &self.text {
                c.rect(area, 10.0, if look.dark { 0xFF1C1C1E } else { 0xFFFFFFFF });
                let f = font(c.g, 12.0, 400);
                return c.scissor(area, |c| c.para(t, R::new(area.x + 14.0, area.y + 12.0, area.w - 28.0, 4000.0), f, look.ink, Align::Left));
            }
            if !self.item.dir && has_preview(&files::ext(&self.item.path)) {
                let want = pics::Want::Thumb(self.item.path.to_string_lossy().into_owned());
                match self.art.pics.get(want, (area.w.max(area.h) * c.scale) as u32) {
                    None => return, // still loading
                    Some(Some(p)) => {
                        let (w, h) = (p.width() as f32 / c.scale, p.height() as f32 / c.scale);
                        let k = fit((w, h), (area.w, area.h));
                        let (x, y) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
                        return c.clip_round(R::new(x - w * k / 2.0, y - h * k / 2.0, w * k, h * k), 6.0, |c| c.image_centered(&p, x, y, k, 1.0));
                    }
                    Some(None) => {} // Windows has no picture of it: its icon and details
                }
            }
            let side = 220.0;
            self.art.picture(c, &self.item, R::new(area.x + 40.0, area.y + (area.h - side) / 2.0, side, side), false);
            let (x, y, w) = (area.x + 290.0, area.y + area.h / 2.0 - 46.0, area.w - 310.0);
            let (big, small) = (font(c.g, 22.0, 700), font(c.g, 13.0, 400));
            c.text(&self.item.name, R::new(x, y, w, 32.0), big, look.ink, Align::Left);
            let kind = if self.item.dir || self.item.app() { self.item.kind() } else { format!("{} - {}", self.item.kind(), files::size_text(self.item.size)) };
            c.text(&kind, R::new(x, y + 36.0, w, 20.0), small, look.dim, Align::Left);
            if self.item.modified.is_some() { c.text(&format!("Last modified {}", when(self.item.modified, h24(cx))), R::new(x, y + 58.0, w, 20.0), small, look.dim, Align::Left); }
        });
    }
    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        if ITEM.with_borrow(|i| *i != self.item) { self.load(); }
        match ev {
            Input::Key { vk: vk @ 0x25..=0x28, .. } => match FROM.with_borrow(Clone::clone) {
                Some(From::Finder(name)) => { super::tell(&name, Cmd::Look(vk)); cx.actions.push(Action::Poke(name)); }
                Some(From::Explorer(view)) => explorer::arrow(view, vk),
                Some(From::Desktop) => crate::macos::stacks::arrow(cx, vk, true),
                None => {}
            },
            Input::Click(CLOSE, Btn::Left) | Input::Key { vk: 0x20, .. } => cx.actions.push(Action::Close(QUICK.into())),
            Input::Click(OPEN, Btn::Left) => { cx.actions.push(Action::Close(QUICK.into())); if self.item.dir { super::open(cx, Some(self.item.path.clone()), None, false) } else { crate::macos::menus::start(self.item.path.to_string_lossy().into_owned()) } }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ Get Info

pub struct Info { item: Item, art: Art, whole: Arc<Mutex<Option<(u64, u64)>>> }
const INFO_W: f32 = 300.0;
const INFO_H: f32 = 420.0;
const PROPS: u32 = 3;

impl Info {
    pub fn new() -> Info {
        let item = ITEM.with_borrow(Item::clone);
        let whole = Arc::new(Mutex::new(None));
        if item.dir && !item.drive() {
            let (to, p) = (Arc::downgrade(&whole), item.path.clone());
            std::thread::spawn(move || {
                let m = files::measure(&p);
                if let Some(t) = to.upgrade() { if let Ok(mut t) = t.lock() { *t = Some(m); } }
                crate::sidebar_right::data::repaint();
            });
        }
        Info { item, art: Art::default(), whole }
    }

    fn size_line(&self) -> String {
        if self.item.drive() { return format!("{} of {} available", files::size_text(self.item.free), files::size_text(self.item.size)); }
        if !self.item.dir { return files::size_text(self.item.size); }
        self.whole.lock().ok().and_then(|w| *w).map_or("Calculating\u{2026}".into(), |(b, n)| format!("{} for {n} item{}", files::size_text(b), if n == 1 { "" } else { "s" }))
    }
}

impl View for Info {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { (INFO_W + 2.0 * SHADOW, INFO_H + 2.0 * SHADOW) }
    fn movable(&self) -> f32 { SHADOW + BAR }
    fn hand(&self, _: u32) -> bool { false }
    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        self.art.pics.drain(c.g);
        let look = look(cx);
        let r = R::new(SHADOW, SHADOW, INFO_W, INFO_H);
        window(c, r, look);
        close(c, r);
        with_font(c, |c| {
            let (title, bold, f) = (font(c.g, 13.0, 600), font(c.g, 12.0, 600), font(c.g, 12.0, 400));
            let (x, w) = (r.x + PAD, r.w - 2.0 * PAD);
            c.text(&format!("{} Info", self.item.name), R::new(r.x + 44.0, r.y + 10.0, r.w - 60.0, 24.0), title, look.ink, Align::Center);
            self.art.picture(c, &self.item, R::new(x, r.y + 50.0, 48.0, 48.0), false);
            c.text(&self.item.name, R::new(x + 60.0, r.y + 52.0, w - 60.0, 20.0), title, look.ink, Align::Left);
            c.text(&format!("Modified: {}", when(self.item.modified, h24(cx))), R::new(x + 60.0, r.y + 74.0, w - 60.0, 20.0), f, look.dim, Align::Left);
            c.rect(R::new(x, r.y + 112.0, w, 1.0), 0.0, look.line);
            c.text("General:", R::new(x, r.y + 122.0, w, 20.0), bold, look.ink, Align::Left);
            let place = self.item.path.parent().map(|p| p.display().to_string()).unwrap_or_else(|| "This PC".into());
            let mut y = r.y + 148.0;
            for (k, v) in [("Kind:", self.item.kind()), ("Size:", self.size_line()), ("Created:", when(self.item.created, h24(cx))), ("Modified:", when(self.item.modified, h24(cx)))] {
                c.text(k, R::new(x, y, 68.0, 20.0), f, look.dim, Align::Right);
                c.text(&v, R::new(x + 76.0, y, w - 76.0, 20.0), f, look.ink, Align::Left);
                y += 26.0;
            }
            c.text("Where:", R::new(x, y, 68.0, 20.0), f, look.dim, Align::Right);
            c.scissor(R::new(x + 76.0, y, w - 76.0, 84.0), |c| c.para(&place, R::new(x + 76.0, y + 2.0, w - 76.0, 84.0), f, look.ink, Align::Left));
            let b = R::new(x, r.y + r.h - PAD - 32.0, w, 32.0);
            let hot = c.hit(b, PROPS);
            c.rect(b, 16.0, wash(look, if hot { 0.14 } else { 0.08 }));
            c.text("Sharing & Permissions\u{2026}", b, bold, look.ink, Align::Center);
        });
    }
    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        match ev {
            Input::Click(CLOSE, Btn::Left) => cx.actions.push(Action::Close(INFO.into())),
            Input::Click(PROPS, Btn::Left) => { verb(&self.item.path, "properties"); cx.actions.push(Action::Close(INFO.into())); } // Windows keeps permissions in its own window
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arrow_in_quick_look_moves_the_finder_and_shows_what_it_picked() {
        let file = |n: &str| Item { path: format!(r"C:\none\{n}").into(), name: n.into(), ..Default::default() };
        let mut cx = Ctx::new(false);
        quick(&mut cx, file("a.zip"), From::Finder("finder-7".into()), None);
        let mut q = Quick::new((600.0, 400.0));
        assert_eq!(q.item.name, "a.zip");
        cx.actions.clear();
        q.input(Input::Key { vk: 0x28, ctrl: false, shift: false, alt: false }, &mut cx);
        assert!(matches!(&cx.actions[..], [Action::Poke(n)] if n == "finder-7"));
        cx.actions.clear();
        show(&mut cx, file("b.zip"));
        assert!(matches!(&cx.actions[..], [Action::Poke(n)] if n == QUICK));
        q.input(Input::Hover(0), &mut cx); // what Poke sends
        assert_eq!(q.item.name, "b.zip");
    }

    #[test]
    fn pictures_shrink_to_fit_and_never_grow() {
        assert_eq!(fit((800.0, 400.0), (400.0, 400.0)), 0.5);
        assert_eq!(fit((400.0, 800.0), (400.0, 400.0)), 0.5);
        assert_eq!(fit((16.0, 16.0), (400.0, 400.0)), 1.0);
    }
    #[test]
    fn quick_look_reads_text_and_refuses_other_files() {
        let p = std::env::temp_dir().join(format!("zorui-quick-{}", std::process::id()));
        std::fs::write(&p, "é".repeat(9000)).unwrap(); // cut in the middle of a letter
        assert!(text_of(&p).unwrap().chars().all(|c| c == 'é'));
        std::fs::write(&p, b"MZ\0\0").unwrap();
        assert_eq!(text_of(&p), None);
        std::fs::write(&p, [0xFFu8, 0x41, 0x42]).unwrap();
        assert_eq!(text_of(&p), None);
        std::fs::remove_file(p).unwrap();
    }
}
