//! Spotlight: type to open an app, work out a sum or search the web.

use super::{font, look, menubar::{self, Lit}, menus, with_font, Glass, Look, SHADOW};
use crate::{
    app::{Action, Ctx},
    conf::Config,
    gfx::{alpha, ico, Align, Canvas, Gfx, Pixmap, R},
    log, shellapp, ui, util,
    win::{Btn, Input, Phase, View},
};
use std::{collections::HashMap, sync::{Arc, Mutex}};

const W: f32 = 640.0;
const FIELD_H: f32 = 56.0;
const ROW: f32 = 44.0;
const ROWS: usize = 8;
const PAD: f32 = 10.0;
const FIELD: u32 = 1;
const HIT: u32 = 10; // + row

#[derive(Clone, PartialEq, Debug)]
enum Hit { App { name: String, path: String }, Sum(String), Web(String) }

impl Hit {
    fn title(&self) -> String { match self { Hit::App { name, .. } => name.clone(), Hit::Sum(v) => v.clone(), Hit::Web(q) => format!("Search the web for \u{201c}{q}\u{201d}") } }
    fn kind(&self) -> &'static str { match self { Hit::App { .. } => "Application", Hit::Sum(_) => "Calculator, Return to copy", Hit::Web(_) => "Web" } }
}

/// A sum such as "12*(3+4)/2": its value, or None when `s` isn't one.
fn sum(s: &str) -> Option<f64> {
    struct P<'a> { s: &'a [u8], i: usize }
    impl P<'_> {
        fn peek(&mut self) -> Option<u8> { while self.s.get(self.i) == Some(&b' ') { self.i += 1; } self.s.get(self.i).copied() }
        fn eat(&mut self, b: u8) -> bool { let hit = self.peek() == Some(b); self.i += usize::from(hit); hit }
        fn add(&mut self, depth: u32) -> Option<f64> {
            let mut v = self.mul(depth)?;
            loop { if self.eat(b'+') { v += self.mul(depth)?; } else if self.eat(b'-') { v -= self.mul(depth)?; } else { return Some(v); } }
        }
        fn mul(&mut self, depth: u32) -> Option<f64> {
            let mut v = self.pow(depth)?;
            loop { if self.eat(b'*') { v *= self.pow(depth)?; } else if self.eat(b'/') { v /= self.pow(depth)?; } else { return Some(v); } }
        }
        fn pow(&mut self, depth: u32) -> Option<f64> {
            if depth == 0 { return None; }
            if self.eat(b'-') { return Some(-self.pow(depth - 1)?); }
            let v = self.atom(depth)?;
            if self.eat(b'^') { Some(v.powf(self.pow(depth - 1)?)) } else { Some(v) }
        }
        fn atom(&mut self, depth: u32) -> Option<f64> {
            let v = if self.eat(b'(') { let v = self.add(depth - 1)?; if !self.eat(b')') { return None; } v } else {
                self.peek()?;
                let from = self.i;
                while self.s.get(self.i).is_some_and(|b| b.is_ascii_digit() || *b == b'.') { self.i += 1; }
                std::str::from_utf8(&self.s[from..self.i]).ok()?.parse().ok()?
            };
            Some(if self.eat(b'%') { v / 100.0 } else { v })
        }
    }
    if !s.is_ascii() || !s.bytes().any(|b| b"+-*/^%".contains(&b)) { return None; }
    let mut p = P { s: s.as_bytes(), i: 0 };
    let v = p.add(64)?;
    (p.peek().is_none() && v.is_finite()).then_some(v)
}

/// Best first: the name starts with `q`, then a word in it does, then it holds `q` anywhere.
pub(super) fn score(name: &str, q: &str) -> Option<usize> {
    let n = name.to_lowercase();
    let rank = if n == q { 0 } else if n.starts_with(q) { 1 } else if n.split([' ', '-', '_']).any(|w| w.starts_with(q)) { 2 } else if n.contains(q) { 3 } else { return None };
    Some(rank * 1000 + n.len().min(999))
}

fn search(apps: &[(String, String)], text: &str) -> Vec<Hit> {
    let q = text.trim().to_lowercase();
    if q.is_empty() { return vec![]; }
    let mut out: Vec<Hit> = sum(&q).map(|v| Hit::Sum(format!("{}", (v * 1e10).round() / 1e10))).into_iter().collect();
    let mut found: Vec<(usize, &(String, String))> = apps.iter().filter_map(|a| Some((score(&a.0, &q)?, a))).collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.0.cmp(&b.1.0)));
    let mut seen: Vec<String> = vec![];
    for (_, (name, path)) in found {
        let key = name.to_lowercase();
        if seen.contains(&key) || key.starts_with("uninstall") { continue; }
        seen.push(key);
        out.push(Hit::App { name: name.clone(), path: path.clone() });
        if out.len() == ROWS - 1 { break; }
    }
    out.push(Hit::Web(text.trim().to_string()));
    out
}

type Apps = Arc<Mutex<Vec<(String, String)>>>;

pub struct Spotlight { text: ui::TextBox, apps: Apps, started: bool, hits: Vec<Hit>, sel: usize, icons: HashMap<String, Option<Pixmap>>, glass: Glass, _lit: Lit }

impl Spotlight {
    pub fn new() -> Spotlight {
        Spotlight { text: ui::TextBox::new(false), apps: Default::default(), started: false, hits: vec![], sel: 0, icons: HashMap::new(), glass: Glass::default(), _lit: Lit::new(menubar::SEARCH) }
    }

    fn refresh(&mut self) {
        self.hits = self.apps.lock().map(|a| search(&a, &self.text.text)).unwrap_or_default();
        self.sel = 0;
    }

    fn run(&self, cx: &mut Ctx) {
        let Some(h) = self.hits.get(self.sel) else { return };
        cx.actions.push(Action::Close(super::SPOTLIGHT.into()));
        match h {
            Hit::App { name, path } => { log::line(&format!("macos spotlight: opening {name}")); menus::start(path.clone()); }
            Hit::Sum(v) => { log::line("macos spotlight: copied a result"); util::clipboard_set(v); }
            Hit::Web(q) => { log::line("macos spotlight: searching the web"); menus::start(format!("https://www.google.com/search?q={}", util::url_encode(q))); }
        }
    }

    fn row(&mut self, c: &mut Canvas, i: usize, r: R, look: Look) {
        let h = self.hits[i].clone();
        let lit = i == self.sel;
        if lit { c.rect(r, 12.0, look.accent); }
        c.hit(r, HIT + i as u32);
        let ink = super::on_accent(lit, look);
        let slot = R::new(r.x + PAD, r.y + (r.h - 28.0) / 2.0, 28.0, 28.0);
        let img = if let Hit::App { path, .. } = &h {
            let px = (28.0 * c.scale).round() as u32;
            self.icons.entry(path.clone()).or_insert_with(|| shellapp::file_icon(path, px)).clone()
        } else { None };
        match img {
            Some(p) => c.image(&p, slot, 1.0),
            None => c.icon(match h { Hit::App { .. } => "apps", Hit::Sum(_) => "calculate", Hit::Web(_) => "public" }, slot, ico(24.0, true), ink),
        }
        let (a, b) = (font(c.g, 14.0, 500), font(c.g, 12.0, 400));
        let x = slot.x + 28.0 + PAD;
        c.text(&h.title(), R::new(x, r.y, r.w - 270.0, r.h), a, ink, Align::Left);
        c.text(h.kind(), R::new(r.x + r.w - 210.0 - PAD, r.y, 210.0, r.h), b, if lit { 0xD9FFFFFF } else { look.dim }, Align::Right);
    }
}

impl View for Spotlight {
    /// Always the size of a full list, so the glass picture stays right as the list grows.
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { (W + 2.0 * SHADOW, FIELD_H + PAD + ROWS as f32 * ROW + 2.0 * PAD + 2.0 * SHADOW) }
    fn wants_behind(&self) -> bool { true }
    fn behind(&mut self, screen: Option<Pixmap>) { if let Some(p) = screen { self.glass.set(p); } }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        if !self.started {
            self.started = true;
            let (cfg, to) = (Config(cx.cfg.0.clone()), self.apps.clone());
            std::thread::spawn(move || {
                let apps = crate::assist::launchables(&cfg);
                log::line(&format!("macos spotlight: {} apps to search", apps.len()));
                if let Ok(mut t) = to.lock() { *t = apps; }
                crate::sidebar_right::data::repaint();
            });
        }
        // the app list arrived after the first letters
        if !self.text.text.trim().is_empty() && !self.hits.iter().any(|h| matches!(h, Hit::App { .. })) { let sel = self.sel; self.refresh(); self.sel = sel.min(self.hits.len().saturating_sub(1)); }
        let look = look(cx);
        let list = if self.hits.is_empty() { 0.0 } else { self.hits.len() as f32 * ROW + 2.0 * PAD };
        let card = R::new(SHADOW, SHADOW, W, FIELD_H + list);
        self.glass.paint(c, look, &[(card, FIELD_H / 2.0)]);
        c.hit(R::new(card.x, card.y, W, FIELD_H), FIELD);
        super::icons::search(c, card.x + 30.0, card.y + FIELD_H / 2.0, 20.0, look.dim);
        let field = R::new(card.x + 54.0, card.y + 10.0, W - 54.0 - 24.0, FIELD_H - 20.0);
        let f = font(c.g, 22.0, 400);
        let mut text = std::mem::replace(&mut self.text, ui::TextBox::new(false));
        with_font(c, |c| {
            text.draw_in(c, [look.ink, look.dim, look.accent], field, f, "Spotlight Search", true);
            if list > 0.0 { c.rect(R::new(card.x + 18.0, card.y + FIELD_H, W - 36.0, 1.0), 0.0, alpha(look.line, 0.12)); }
            for i in 0..self.hits.len() { self.row(c, i, R::new(card.x + PAD, card.y + FIELD_H + PAD + i as f32 * ROW, W - 2.0 * PAD, ROW), look); }
        });
        self.text = text;
    }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        match ev {
            Input::Char(ch) => { if self.text.ch(ch) == ui::Edit::Changed { self.refresh(); } }
            Input::Key { vk: 0x26, .. } => self.sel = self.sel.saturating_sub(1),
            Input::Key { vk: 0x28, .. } => self.sel = (self.sel + 1).min(self.hits.len().saturating_sub(1)),
            Input::Key { vk, ctrl, shift, alt } => match self.text.key(vk, ctrl, shift, alt) { ui::Edit::Submit => self.run(cx), ui::Edit::Changed => self.refresh(), _ => {} },
            Input::Drag(FIELD, x, y, Phase::Start) => self.text.press(x, y),
            Input::Drag(FIELD, x, y, Phase::Move) => self.text.drag(x, y),
            Input::Hover(id) if id >= HIT => self.sel = (id - HIT) as usize,
            Input::Click(id, Btn::Left) if id >= HIT => { self.sel = (id - HIT) as usize; self.run(cx); }
            _ => return,
        }
        cx.ver += 1;
    }
    /// The caret blinks.
    fn frame_ms(&self) -> u32 { 250 }
    fn hand(&self, _: u32) -> bool { false }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums_follow_the_usual_order_and_reject_words() {
        assert_eq!(sum("2+3*4"), Some(14.0));
        assert_eq!(sum("12*(3 + 4)/2"), Some(42.0));
        assert_eq!(sum("-2^2"), Some(-4.0));
        assert_eq!(sum("50%*8"), Some(4.0));
        for bad in ["12", "1/0", "2+", "(1+2", "c++", "1..2+1", "é+1"] { assert_eq!(sum(bad), None, "{bad}"); }
        assert_eq!(sum(&"(".repeat(9000)), None, "deep nesting stops instead of overflowing the stack");
    }
    #[test]
    fn apps_whose_name_starts_with_the_text_come_first() {
        let apps: Vec<(String, String)> = ["Visual Studio Code", "Codecs", "Uninstall Code", "Barcode", "Codecs"].iter().map(|n| (n.to_string(), format!("{n}.lnk"))).collect();
        let names: Vec<String> = search(&apps, "code").iter().map(Hit::title).collect();
        assert_eq!(names[..3], ["Codecs", "Visual Studio Code", "Barcode"]);
        assert_eq!(names.len(), 4, "one web search closes the list");
        assert!(search(&apps, "  ").is_empty());
    }
}
