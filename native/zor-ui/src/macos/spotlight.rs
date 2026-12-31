//! Spotlight: type to open an app or a file, work out a sum or search the web. Alt+Space opens it (keymap.rs).

use super::{font, look, menubar::{self, Lit}, menus, with_font, Glass, Look, SHADOW};
use crate::{
    app::{Action, Ctx},
    conf::Config,
    gfx::{alpha, ico, Align, Canvas, Gfx, Pixmap, R},
    log, shellapp, ui, util,
    win::{Btn, Input, Phase, View},
};
use std::{collections::HashMap, path::Path, sync::{atomic::{AtomicU32, Ordering}, Arc, Mutex}, time::{Duration, Instant}};

const W: f32 = 640.0;
const FIELD_H: f32 = 56.0;
const ROW: f32 = 44.0;
const ROWS: usize = 8;
/// Rows the apps leave free when files match too.
const FILE_ROWS: usize = 3;
/// How long typing rests before the folders are read.
const REST: Duration = Duration::from_millis(150);
const PAD: f32 = 10.0;
const FIELD: u32 = 1;
const HIT: u32 = 10; // + row

#[derive(Clone, PartialEq, Debug)]
enum Hit { App { name: String, path: String }, File(String), Sum(String), Web(String) }

impl Hit {
    fn title(&self) -> String {
        match self {
            Hit::App { name, .. } => name.clone(),
            Hit::File(path) => tail(Path::new(path)),
            Hit::Sum(v) => v.clone(),
            Hit::Web(q) => format!("Search the web for \u{201c}{q}\u{201d}"),
        }
    }
    fn kind(&self) -> String {
        match self {
            Hit::App { .. } => "Application".into(),
            Hit::File(path) => Path::new(path).parent().map(tail).unwrap_or_default(),
            Hit::Sum(_) => "Calculator, Return to copy".into(),
            Hit::Web(_) => "Web".into(),
        }
    }
}

fn tail(p: &Path) -> String { p.file_name().unwrap_or_default().to_string_lossy().into_owned() }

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

/// `apps` and the ones only `more` has. A shortcut's file name can lack the spaces of the real name ("RecoveryDrive").
fn merged(mut apps: Vec<(String, String)>, more: Vec<(String, String)>) -> Vec<(String, String)> {
    let key = |n: &str| n.to_lowercase().replace(' ', "");
    let known: std::collections::HashSet<String> = apps.iter().map(|a| key(&a.0)).collect();
    apps.extend(more.into_iter().filter(|(name, path)| !known.contains(&key(name)) && !super::apps::junk(name, path)));
    apps
}

fn search(apps: &[(String, String)], files: &[String], text: &str) -> Vec<Hit> {
    let q = text.trim().to_lowercase();
    if q.is_empty() { return vec![]; }
    let mut out: Vec<Hit> = sum(&q).map(|v| Hit::Sum(format!("{}", (v * 1e10).round() / 1e10))).into_iter().collect();
    let mut found: Vec<(usize, &(String, String))> = apps.iter().filter_map(|a| Some((score(&a.0, &q)?, a))).collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.0.cmp(&b.1.0)));
    // files found for the letters before this one stay while they still match
    let files: Vec<&String> = files.iter().filter(|f| { let n = tail(Path::new(f)).to_lowercase(); q.split_whitespace().all(|w| n.contains(w)) }).collect();
    let app_end = ROWS - 1 - files.len().min(FILE_ROWS);
    let mut seen: Vec<String> = vec![];
    for (_, (name, path)) in found {
        let key = name.to_lowercase();
        if seen.contains(&key) || key.starts_with("uninstall") { continue; }
        seen.push(key);
        out.push(Hit::App { name: name.clone(), path: path.clone() });
        if out.len() == app_end { break; }
    }
    out.extend(files.into_iter().take(ROWS - 1 - out.len()).map(|f| Hit::File(f.clone())));
    out.push(Hit::Web(text.trim().to_string()));
    out
}

/// What the background threads found. `fresh`: the list on screen does not show it yet.
#[derive(Default)]
struct Found { apps: Vec<(String, String)>, files: Vec<String>, fresh: bool }

pub struct Spotlight { text: ui::TextBox, found: Arc<Mutex<Found>>, typed: Arc<AtomicU32>, started: bool, hits: Vec<Hit>, sel: usize, icons: HashMap<String, Option<Pixmap>>, glass: Glass, _lit: Lit }

impl Spotlight {
    pub fn new() -> Spotlight {
        Spotlight { text: ui::TextBox::new(false), found: Default::default(), typed: Default::default(), started: false, hits: vec![], sel: 0, icons: HashMap::new(), glass: Glass::default(), _lit: Lit::new(menubar::SEARCH) }
    }

    fn refresh(&mut self) {
        self.hits = self.found.lock().map(|mut f| { f.fresh = false; search(&f.apps, &f.files, &self.text.text) }).unwrap_or_default();
        self.sel = 0;
    }

    /// Apps or files arrived after the letters: the first row stays picked, any other pick keeps its row.
    fn take_fresh(&mut self) {
        if !self.found.lock().is_ok_and(|f| f.fresh) { return; }
        let picked = self.hits.get(self.sel).filter(|_| self.sel > 0).cloned();
        self.refresh();
        self.sel = picked.and_then(|p| self.hits.iter().position(|h| *h == p)).unwrap_or(0);
    }

    /// The text changed: new rows now, and the files once typing rests.
    fn changed(&mut self) {
        self.refresh();
        let mine = self.typed.fetch_add(1, Ordering::SeqCst) + 1;
        let q = self.text.text.trim().to_string();
        if q.chars().count() < 2 || sum(&q).is_some() { return; }
        let (typed, found) = (self.typed.clone(), self.found.clone());
        std::thread::spawn(move || {
            std::thread::sleep(REST);
            if typed.load(Ordering::SeqCst) != mine { return; }
            let t = Instant::now();
            // shortcut: reads up to 30,000 names in the user's folders per search, use the Windows Search index if that gets slow or misses files
            let files: Vec<String> = crate::agent::find_files(&crate::agent::user_dirs(), &q, 4, 30_000).into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
            let late = typed.load(Ordering::SeqCst) != mine;
            log::line(&format!("macos spotlight: {} files match, {} ms{}", files.len(), t.elapsed().as_millis(), if late { ", dropped because the text changed" } else { "" }));
            if late { return; }
            if let Ok(mut f) = found.lock() { f.files = files; f.fresh = true; }
            crate::sidebar_right::data::repaint();
        });
    }

    fn run(&self, cx: &mut Ctx) {
        let Some(h) = self.hits.get(self.sel) else { return };
        cx.actions.push(Action::Close(super::SPOTLIGHT.into()));
        match h {
            Hit::App { name, path } => {
                log::line(&format!("macos spotlight: opening {name}"));
                match path.strip_prefix(super::finder::files::APP_PREFIX) { Some(id) => super::apps::launch(cx, name, id, false), None => menus::start(path.clone()) }
            }
            Hit::File(path) => { log::line(&format!("macos spotlight: opening the file {}", h.title())); menus::start(path.clone()); }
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
        let img = if let Hit::App { path, .. } | Hit::File(path) = &h {
            let px = (28.0 * c.scale).round() as u32;
            self.icons.entry(path.clone()).or_insert_with(|| shellapp::file_icon(path, px)).clone()
        } else { None };
        match img {
            Some(p) => c.image(&p, slot, 1.0),
            None => c.icon(match h { Hit::App { .. } => "apps", Hit::File(_) => "description", Hit::Sum(_) => "calculate", Hit::Web(_) => "public" }, slot, ico(24.0, true), ink),
        }
        let (a, b) = (font(c.g, 14.0, 500), font(c.g, 12.0, 400));
        let x = slot.x + 28.0 + PAD;
        c.text(&h.title(), R::new(x, r.y, r.w - 270.0, r.h), a, ink, Align::Left);
        c.text(&h.kind(), R::new(r.x + r.w - 210.0 - PAD, r.y, 210.0, r.h), b, if lit { 0xD9FFFFFF } else { look.dim }, Align::Right);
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
            let (cfg, to) = (Config(cx.cfg.0.clone()), self.found.clone());
            std::thread::spawn(move || {
                // what the Apps panel lists, Store apps too, then the Steam games and programs Windows leaves out of it
                let apps = super::apps::list().into_iter().map(|a| (a.name, format!("{}{}", super::finder::files::APP_PREFIX, a.id))).collect();
                let apps = merged(apps, crate::assist::launchables(&cfg));
                log::line(&format!("macos spotlight: {} apps to search", apps.len()));
                if let Ok(mut f) = to.lock() { f.apps = apps; f.fresh = true; }
                crate::sidebar_right::data::repaint();
            });
        }
        self.take_fresh();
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
            Input::Char(ch) => { if self.text.ch(ch) == ui::Edit::Changed { self.changed(); } }
            Input::Key { vk: 0x26, .. } => self.sel = self.sel.saturating_sub(1),
            Input::Key { vk: 0x28, .. } => self.sel = (self.sel + 1).min(self.hits.len().saturating_sub(1)),
            Input::Key { vk, ctrl, shift, alt } => match self.text.key(vk, ctrl, shift, alt) { ui::Edit::Submit => self.run(cx), ui::Edit::Changed => self.changed(), _ => {} },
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
        let names: Vec<String> = search(&apps, &[], "code").iter().map(Hit::title).collect();
        assert_eq!(names[..3], ["Codecs", "Visual Studio Code", "Barcode"]);
        assert_eq!(names.len(), 4, "one web search closes the list");
        assert!(search(&apps, &[], "  ").is_empty());
    }
    #[test]
    fn files_share_the_list_with_the_apps_and_the_web_stays_last() {
        let apps: Vec<(String, String)> = (0..9).map(|n| (format!("Report {n}"), format!("{n}.lnk"))).collect();
        let files: Vec<String> = ["Annual report.pdf", "report.txt", "notes.txt", "Report old.doc", "report b.doc"].iter().map(|n| format!(r"C:\Users\me\Downloads\{n}")).collect();
        let hits = search(&apps, &files, "report");
        assert_eq!(hits.len(), ROWS);
        assert_eq!(hits.iter().filter(|h| matches!(h, Hit::App { .. })).count(), ROWS - 1 - FILE_ROWS);
        assert_eq!((hits[4].title(), hits[4].kind()), ("Annual report.pdf".into(), "Downloads".into()));
        assert!(matches!(hits[ROWS - 1], Hit::Web(_)));
        // no app matches: the files take the rows, without the ones the new letters rule out
        let names: Vec<String> = search(&[], &files, "report an").iter().map(Hit::title).collect();
        assert_eq!(names[0], "Annual report.pdf", "every word is in the name");
        assert_eq!(names.len(), 2);
    }
    #[test]
    fn windows_own_app_names_win_and_manuals_are_left_out() {
        let list = |names: &[&str]| names.iter().map(|n| (n.to_string(), format!("{n}.lnk"))).collect::<Vec<_>>();
        let names: Vec<String> = merged(list(&["Recovery Drive"]), list(&["RecoveryDrive", "ReadMe", "Portal 2"])).into_iter().map(|a| a.0).collect();
        assert_eq!(names, ["Recovery Drive", "Portal 2"]);
    }
    #[test]
    fn late_results_keep_the_row_you_picked() {
        let mut s = Spotlight::new();
        for ch in "rep".chars() { s.text.ch(ch); }
        s.found.lock().unwrap().apps = vec![("Rep".into(), "a.lnk".into())];
        s.refresh();
        assert_eq!(s.hits.len(), 2);
        { let mut f = s.found.lock().unwrap(); f.files = vec![r"C:\x\rep.txt".into()]; f.fresh = true; }
        s.sel = 1; // the web row
        s.take_fresh();
        assert_eq!((s.hits.len(), s.sel), (3, 2));
        assert!(!s.found.lock().unwrap().fresh);
    }
}
