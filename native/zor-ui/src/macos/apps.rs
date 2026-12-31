//! Apps: every installed app on one glass panel, opened by the Windows key. It stands in for the Start menu.

use super::{font, look, menus, pics::{self, Pics, Want}, spotlight::score, with_font, Glass, Look, SHADOW};
use crate::{
    app::{Action, Ctx},
    gfx::{alpha, ico, Align, Canvas, Gfx, Pixmap, R},
    hub, log, shellapp, ui,
    menu::Item,
    win::{Btn, Input, Phase, View},
};
use std::{ops::Range, sync::Mutex};

const W: f32 = 744.0;
const H: f32 = 620.0;
const FIELD_H: f32 = 60.0;
/// The category row: its chips and the space around them.
const CHIP_H: f32 = 28.0;
const CHIPS_H: f32 = 44.0;
const CHIP_GAP: f32 = 8.0;
/// Both sides of a chip's text together. All nine chips fit in one row with it.
const CHIP_PAD: f32 = 21.0;
/// The panel's edge to what is on it.
const SIDE: f32 = 22.0;
const COLS: usize = 7;
const CELL_H: f32 = 104.0;
const ICON: f32 = 60.0;
const ROW_H: f32 = 40.0;
const HEAD_H: f32 = 34.0;
/// Space under the last row, so it clears the rounded corners.
const FOOT: f32 = 16.0;

const FIELD: u32 = 1;
const MORE: u32 = 2;
const BACK: u32 = 3;
const CHIP: u32 = 10; // + category
const APP: u32 = 1000; // + place in `rows`

const USE: &str = "zor-ui.appUse";
const VIEW: &str = "zor-ui.appsView";
const CATEGORIES: [&str; 9] = ["All", "Productivity", "Creativity", "Social", "Entertainment", "Games", "Developer", "Utilities", "Other"];

#[derive(Clone, Debug, PartialEq)]
pub struct App { pub name: String, pub id: String, pub group: &'static str }

/// Windows apps carry no category, so a name or an id that holds one of these words decides.
fn category(name: &str, id: &str) -> &'static str {
    const WORDS: [(&str, &[&str]); 7] = [
        ("Developer", &["visual studio", "code", "git", "docker", "python", "idle (", "node.js", "android studio", "postman", "terminal", "powershell", "wsl", "ubuntu", "debian", "sql", "jetbrains", "intellij", "pycharm", "cursor", "developer", "orca"]),
        ("Social", &["discord", "whatsapp", "telegram", "slack", "teams", "zoom", "skype", "messenger", "signal", "instagram", "facebook", "twitter", "phone link", "yourphone", "outlook", "mail", "thunderbird", "linkedin"]),
        ("Creativity", &["photoshop", "illustrator", "premiere", "after effects", "lightroom", "figma", "blender", "gimp", "inkscape", "krita", "paint", "photos", "canva", "obs studio", "davinci", "capcut", "clipchamp", "audacity", "snipping", "screensketch", "camera"]),
        ("Entertainment", &["spotify", "netflix", "youtube", "vlc", "music", "media player", "movies", "zunevideo", "zunemusic", "tv", "podcast", "twitch", "itunes", "disney", "prime video"]),
        ("Games", &["steam", "epic games", "xbox", "riot", "valorant", "minecraft", "roblox", "ubisoft", "battle.net", "gog galaxy", "ea app", "game", "solitaire", "rockstar", "geforce"]),
        ("Productivity", &["word", "excel", "powerpoint", "onenote", "office", "notion", "obsidian", "calendar", "to do", "todos", "sticky notes", "notepad", "edge", "chrome", "firefox", "brave", "opera", "libreoffice", "acrobat", "reader", "onedrive", "drive", "dropbox", "copilot", "claude", "chatgpt", "calculator"]),
        ("Utilities", &["settings", "control", "task manager", "registry", "explorer", "command prompt", "disk", "defrag", "cleanup", "event viewer", "services", "system", "monitor", "administrative", "magnifier", "narrator", "keyboard", "7-zip", "winrar", "clock", "recorder", "security", "store", "tools", "nvidia", "realtek", "remote", "backup", "driver", "wizard", "charmap", "character map", "tips", "get help", "feedback"]),
    ];
    let t = format!("{} {}", name.to_lowercase(), id.to_lowercase().split('!').next().unwrap_or(""));
    // short words count only as whole words: "tv" is not in "atvise"
    let holds = |w: &str| if w.len() <= 4 { t.split(|c: char| !c.is_alphanumeric()).any(|p| p == w) } else { t.contains(w) };
    WORDS.iter().find(|(_, words)| words.iter().any(|w| holds(w))).map_or("Other", |(g, _)| g)
}

/// Uninstallers, web links and manuals that installers leave in the Start menu.
pub(super) fn junk(name: &str, id: &str) -> bool {
    let (n, i) = (name.to_lowercase(), id.to_lowercase());
    n.is_empty() || n.starts_with("uninstall") || n.starts_with("ms-resource:") || i.starts_with("http") || [".url", ".chm", ".txt", ".html", ".htm", ".pdf", ".rtf"].iter().any(|e| i.ends_with(e))
        || ["release notes", "documentation", "readme", "read me", "website", "user guide", "user manual"].iter().any(|w| n.contains(w))
}

fn sorted(all: Vec<(String, String)>) -> Vec<App> {
    let mut v: Vec<App> = all.into_iter().filter(|(n, i)| !junk(n, i)).map(|(name, id)| {
        // the Finder is what opens here
        let name = if is_explorer(&id) { "Finder".into() } else { name };
        App { group: category(&name, &id), name, id }
    }).collect();
    v.sort_by(|a, b| super::finder::files::compare(&a.name, &b.name));
    v.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    v
}

fn is_explorer(id: &str) -> bool { id.eq_ignore_ascii_case("Microsoft.Windows.Explorer") }

static LIST: Mutex<Vec<App>> = Mutex::new(vec![]);

/// The installed apps, read from Windows now. Slow the first time (~100 ms): not for the UI thread.
pub fn list() -> Vec<App> {
    let v = sorted(shellapp::installed());
    if let Ok(mut l) = LIST.lock() { if !v.is_empty() { *l = v.clone(); } }
    v
}

/// Opens an app by its AUMID and counts it for the suggestions.
pub fn launch(cx: &mut Ctx, name: &str, id: &str, admin: bool) {
    log::line(&format!("apps: opening {name}{}", if admin { " as administrator" } else { "" }));
    let mut used = hub::get_json(USE);
    if !used.is_object() { used = serde_json::json!({}); }
    used[id] = (used[id].as_u64().unwrap_or(0) + 1).into();
    hub::set(USE, Some(used.to_string()));
    if is_explorer(id) && super::finder::on(&cx.cfg) { return super::finder::open(cx, None, None, false); }
    let target = format!(r"{}{id}", super::finder::files::APP_PREFIX);
    if !admin { return menus::start(target); }
    std::thread::spawn(move || {
        use windows::{core::{w, HSTRING, PCWSTR}, Win32::{Foundation::HWND, UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL}}};
        let r = unsafe { ShellExecuteW(HWND::default(), w!("runas"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) }.0 as isize;
        if r <= 32 { log::line(&format!("apps: Windows did not start it as administrator ({r})")); }
    });
}

#[derive(Clone, PartialEq, Debug)]
enum Part { Head(String), Apps(Range<usize>) }

/// What the panel lists: rows into `rows`, in the order they show.
fn arrange(apps: &[App], q: &str, group: usize, by_group: bool, used: &serde_json::Value) -> (Vec<App>, Vec<Part>) {
    let q = q.trim().to_lowercase();
    if !q.is_empty() {
        let mut hit: Vec<(usize, &App)> = apps.iter().filter_map(|a| Some((score(&a.name, &q)?, a))).collect();
        hit.sort_by_key(|h| h.0);
        let v: Vec<App> = hit.into_iter().map(|h| h.1.clone()).collect();
        return (v.clone(), vec![Part::Apps(0..v.len())]);
    }
    if group > 0 {
        let v: Vec<App> = apps.iter().filter(|a| a.group == CATEGORIES[group]).cloned().collect();
        let n = v.len();
        return (v, vec![Part::Apps(0..n)]);
    }
    let count = |a: &App| used[&a.id].as_u64().unwrap_or(0);
    let mut top: Vec<&App> = apps.iter().filter(|a| count(a) > 0).collect();
    top.sort_by_key(|a| std::cmp::Reverse(count(a)));
    let (mut rows, mut parts): (Vec<App>, Vec<Part>) = (vec![], vec![]);
    let mut add = |head: &str, v: Vec<App>| {
        if v.is_empty() { return; }
        parts.push(Part::Head(head.into()));
        parts.push(Part::Apps(rows.len()..rows.len() + v.len()));
        rows.extend(v);
    };
    add("Suggestions", top.into_iter().take(COLS).cloned().collect());
    if by_group { for g in &CATEGORIES[1..] { add(g, apps.iter().filter(|a| a.group == *g).cloned().collect()); } } else { add("All Apps", apps.to_vec()); }
    (rows, parts)
}

/// Each app's box and each heading's, from y 0, and the height of it all.
fn places(parts: &[Part], w: f32, grid: bool) -> (Vec<R>, Vec<(R, String)>, f32) {
    let (mut cells, mut heads, mut y) = (vec![], vec![], 0.0);
    for p in parts {
        match p {
            Part::Head(t) => { heads.push((R::new(0.0, y, w, HEAD_H), t.clone())); y += HEAD_H; }
            Part::Apps(r) if grid => {
                let cw = w / COLS as f32;
                for i in 0..r.len() { cells.push(R::new((i % COLS) as f32 * cw, y + (i / COLS) as f32 * CELL_H, cw, CELL_H)); }
                y += r.len().div_ceil(COLS) as f32 * CELL_H;
            }
            Part::Apps(r) => { for i in 0..r.len() { cells.push(R::new(0.0, y + i as f32 * ROW_H, w, ROW_H)); } y += r.len() as f32 * ROW_H; }
        }
    }
    (cells, heads, y + FOOT)
}

/// The box an arrow key goes to from `at`: the nearest one in that direction.
pub(super) fn step(cells: &[R], at: usize, vk: u32) -> usize {
    let Some(a) = cells.get(at) else { return 0 };
    match vk {
        0x25 => at.saturating_sub(1),
        0x27 => (at + 1).min(cells.len() - 1),
        _ => {
            let down = vk == 0x28;
            cells.iter().enumerate().filter(|(_, b)| if down { b.y > a.y + 1.0 } else { b.y < a.y - 1.0 })
                .min_by(|(_, p), (_, q)| ((p.y - a.y).abs() * 1000.0 + (p.x - a.x).abs()).total_cmp(&((q.y - a.y).abs() * 1000.0 + (q.x - a.x).abs()))).map_or(at, |(i, _)| i)
        }
    }
}

pub struct Apps {
    text: ui::TextBox, started: bool, apps: Vec<App>, rows: Vec<App>, parts: Vec<Part>, cells: Vec<R>, group: usize, view: String, grid: bool, by_group: bool,
    sel: Option<usize>, scroll: ui::Scroll, follow: bool, view_h: f32, content_h: f32, pics: Pics, glass: Glass,
}

impl Apps {
    pub fn new() -> Apps {
        let v = hub::get(VIEW).unwrap_or_default();
        let mut a = Apps { text: ui::TextBox::new(false), started: false, apps: LIST.lock().map(|l| l.clone()).unwrap_or_default(), rows: vec![], parts: vec![], cells: vec![], group: 0, grid: !v.contains("list"), by_group: v.contains("group"), view: v,
            sel: None, scroll: Default::default(), follow: false, view_h: 1.0, content_h: 0.0, pics: Pics::default(), glass: Glass::default() };
        a.refresh();
        a
    }

    fn refresh(&mut self) {
        (self.rows, self.parts) = arrange(&self.apps, &self.text.text, self.group, self.by_group, &hub::get_json(USE));
        (self.cells, _, self.content_h) = places(&self.parts, W - 2.0 * SIDE, self.grid);
        self.sel = (!self.text.text.trim().is_empty() && !self.rows.is_empty()).then_some(0);
        self.scroll = Default::default();
    }

    fn chips(&self) -> Vec<usize> { (0..CATEGORIES.len()).filter(|g| *g == 0 || self.apps.iter().any(|a| a.group == CATEGORIES[*g])).collect() }

    fn run(&self, cx: &mut Ctx) {
        let Some(a) = self.sel.and_then(|i| self.rows.get(i)) else { return };
        cx.actions.push(Action::Close(super::APPS.into()));
        launch(cx, &a.name, &a.id, false);
    }

    fn arrow(&mut self, vk: u32) {
        self.sel = Some(self.sel.map_or(0, |s| step(&self.cells, s, vk))).filter(|_| !self.rows.is_empty());
        self.follow = true;
    }

    fn app(&mut self, c: &mut Canvas, i: usize, r: R, look: Look) {
        let a = self.rows[i].clone();
        let (lit, hot) = (self.sel == Some(i), c.hover == APP + i as u32);
        let side = if self.grid { ICON } else { 28.0 };
        let img = self.pics.get(Want::App(a.id), (side * c.scale).round() as u32).flatten();
        let f = font(c.g, if self.grid { 12.0 } else { 13.0 }, 400);
        if self.grid {
            if lit || hot { c.rect(R::new(r.x + 4.0, r.y + 2.0, r.w - 8.0, r.h - 4.0), 16.0, super::wash(look, if lit { 0.14 } else { 0.07 })); }
            if let Some(p) = &img { c.image(p, R::new(r.x + (r.w - side) / 2.0, r.y + 10.0, side, side), 1.0); }
            c.text(&a.name, R::new(r.x + 8.0, r.y + 10.0 + side + 5.0, r.w - 16.0, 20.0), f, look.ink, Align::Center);
        } else {
            if lit { c.rect(r, 10.0, look.accent); } else if hot { c.rect(r, 10.0, super::wash(look, 0.07)); }
            if let Some(p) = &img { c.image(p, R::new(r.x + 10.0, r.y + (r.h - side) / 2.0, side, side), 1.0); }
            c.text(&a.name, R::new(r.x + 50.0, r.y, r.w - 200.0, r.h), f, super::on_accent(lit, look), Align::Left);
            c.text(a.group, R::new(r.x + r.w - 140.0, r.y, 128.0, r.h), font(c.g, 12.0, 400), if lit { 0xD9FFFFFF } else { look.dim }, Align::Right);
        }
    }

    fn draw(&mut self, c: &mut Canvas, cx: &Ctx, card: R, look: Look) {
        super::icons::search(c, card.x + 32.0, card.y + FIELD_H / 2.0, 20.0, look.dim);
        c.hit(R::new(card.x, card.y, W - 60.0, FIELD_H), FIELD);
        let field = R::new(card.x + 56.0, card.y + 12.0, W - 56.0 - 72.0, FIELD_H - 24.0);
        let f = font(c.g, 22.0, 400);
        self.text.draw_in(c, [look.ink, look.dim, look.accent], field, f, "Applications", true);
        let more = R::new(card.x + W - 52.0, card.y + (FIELD_H - 32.0) / 2.0, 32.0, 32.0);
        let hot = c.hit(more, MORE);
        c.circle(more.x + 16.0, more.y + 16.0, 16.0, super::wash(look, if hot { 0.14 } else { 0.07 }));
        c.icon("more_horiz", more, ico(20.0, false), look.ink);

        let (mut x, y) = (card.x + SIDE, card.y + FIELD_H + (CHIPS_H - CHIP_H) / 2.0);
        for g in self.chips() {
            let w = super::width(c.g, CATEGORIES[g], 13.0, 500).ceil() + CHIP_PAD;
            let r = R::new(x, y, w, CHIP_H);
            let (on, hot) = (g == self.group && self.text.text.trim().is_empty(), c.hit(r, CHIP + g as u32));
            c.rect(r, CHIP_H / 2.0, if on { look.accent } else { super::wash(look, if hot { 0.14 } else { 0.07 }) });
            let f = font(c.g, 13.0, 500);
            c.text(CATEGORIES[g], r, f, super::on_accent(on, look), Align::Center);
            x += w + CHIP_GAP;
        }
        c.rect(R::new(card.x + SIDE, card.y + FIELD_H + CHIPS_H, W - 2.0 * SIDE, 1.0), 0.0, alpha(look.line, 0.12));

        let area = R::new(card.x + SIDE, card.y + FIELD_H + CHIPS_H + 1.0, W - 2.0 * SIDE + 12.0, H - FIELD_H - CHIPS_H - 1.0);
        c.hit(area, BACK);
        self.view_h = area.h;
        if self.rows.is_empty() {
            let f = font(c.g, 17.0, 500);
            let text = if self.apps.is_empty() { "Loading\u{2026}" } else { "No Results" };
            return c.text(text, R::new(area.x, area.y, area.w - 12.0, area.h), f, look.dim, Align::Center);
        }
        if std::mem::take(&mut self.follow) {
            if let Some(r) = self.sel.and_then(|s| self.cells.get(s)) {
                let y = self.scroll.y;
                let to = if r.y < y { Some(r.y) } else if r.y + r.h + FOOT > y + area.h { Some(r.y + r.h + FOOT - area.h) } else { None };
                if let Some(to) = to { self.scroll.to(to, self.content_h, area.h); }
            }
        }
        let (cells, heads, h) = places(&self.parts, W - 2.0 * SIDE, self.grid);
        let mut scroll = std::mem::take(&mut self.scroll);
        scroll.region(c, cx, area, h, |c, top| {
            let seen = |r: &R| top + r.y + r.h > area.y && top + r.y < area.y + area.h;
            let f = font(c.g, 13.0, 600);
            for (r, t) in heads.iter().filter(|h| seen(&h.0)) { c.text(t, R::new(area.x + 8.0, top + r.y + 6.0, r.w - 16.0, r.h - 8.0), f, look.dim, Align::Left); }
            for (i, r) in cells.iter().enumerate().filter(|c| seen(c.1)) {
                let at = R::new(area.x + r.x, top + r.y, r.w, r.h);
                let from = at.y.max(area.y);
                c.hit(R::new(at.x, from, at.w, (at.y + at.h).min(area.y + area.h) - from), APP + i as u32);
                self.app(c, i, at, look);
            }
        });
        self.scroll = scroll;
        self.cells = cells;
    }
}

impl View for Apps {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { (W + 2.0 * SHADOW, H + 2.0 * SHADOW) }
    fn wants_behind(&self) -> bool { true }
    fn behind(&mut self, screen: Option<Pixmap>) { if let Some(p) = screen { self.glass.set(p); } }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        if !self.started {
            self.started = true;
            std::thread::spawn(|| { let n = list().len(); log::line(&format!("apps: {n} installed apps")); pics::changed(); });
        }
        let fresh = LIST.lock().ok().filter(|l| **l != self.apps).map(|l| l.clone());
        if let Some(l) = fresh { let sel = self.sel; self.apps = l; self.refresh(); self.sel = sel.filter(|s| *s < self.rows.len()).or(self.sel); }
        let v = hub::get(VIEW).unwrap_or_default();
        if v != self.view { (self.grid, self.by_group, self.view) = (!v.contains("list"), v.contains("group"), v); self.refresh(); }
        self.pics.drain(c.g);
        let look = look(cx);
        let card = R::new(SHADOW, SHADOW, W, H);
        self.glass.paint(c, look, &[(card, FIELD_H / 2.0)]);
        with_font(c, |c| self.draw(c, cx, card, look));
    }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        match ev {
            Input::Char(ch) => { if self.text.ch(ch) == ui::Edit::Changed { self.refresh(); } }
            Input::Key { vk: vk @ (0x26 | 0x28), .. } => self.arrow(vk),
            Input::Key { vk: vk @ (0x25 | 0x27), .. } if self.sel.is_some() => self.arrow(vk),
            Input::Key { vk: 0x09, shift, .. } => {
                let all = self.chips();
                let at = all.iter().position(|g| *g == self.group).unwrap_or(0);
                self.group = all[(at + if shift { all.len() - 1 } else { 1 }) % all.len()];
                self.text.set("");
                self.refresh();
            }
            Input::Key { vk, ctrl, shift, alt } => match self.text.key(vk, ctrl, shift, alt) { ui::Edit::Submit => self.run(cx), ui::Edit::Changed => self.refresh(), _ => {} },
            Input::Drag(FIELD, x, y, Phase::Start) => self.text.press(x, y),
            Input::Drag(FIELD, x, y, Phase::Move) => self.text.drag(x, y),
            Input::Wheel(_, d) => self.scroll.wheel(d, self.content_h, self.view_h),
            Input::Click(id, Btn::Left) if id >= APP => { self.sel = Some((id - APP) as usize); self.run(cx); }
            Input::Click(MORE, Btn::Left) => {
                let (grid, by) = (self.grid, self.by_group);
                let item = |on: bool, label: &str, v: &'static str| Item::new(if on { "check" } else { "" }, label, move |cx| { log::line(&format!("apps: view {v}")); hub::set(VIEW, Some(v.into())); cx.actions.push(Action::CloseMenu); });
                let mut p = windows::Win32::Foundation::POINT::default();
                unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p); }
                cx.actions.push(Action::Menu(vec![
                    item(grid && !by, "Grid by Name", "grid"), item(grid && by, "Grid by Category", "grid group"), Item::new("", "", |_| {}),
                    item(!grid && !by, "List by Name", "list"), item(!grid && by, "List by Category", "list group"),
                ], (p.x, p.y)));
            }
            Input::Click(id, Btn::Left) if (CHIP..CHIP + CATEGORIES.len() as u32).contains(&id) => { self.group = (id - CHIP) as usize; self.text.set(""); self.refresh(); }
            Input::Hover(_) => {}
            _ => return,
        }
        cx.ver += 1;
    }

    fn context(&mut self, id: u32, _: &Ctx) -> Vec<Item> {
        let Some(a) = id.checked_sub(APP).and_then(|i| self.rows.get(i as usize)).cloned() else { return vec![] };
        let (b, store) = (a.clone(), a.id.contains('!'));
        let close = |cx: &mut Ctx| cx.actions.push(Action::Close(super::APPS.into()));
        let mut v = vec![Item::new("", "Open", move |cx| { close(cx); launch(cx, &a.name, &a.id, false); })];
        if !store { v.push(Item::new("", "Run as Administrator", move |cx| { close(cx); launch(cx, &b.name, &b.id, true); })); }
        v.push(Item::new("", "", |_| {}));
        v.push(Item::new("", "Uninstall\u{2026}", move |cx| { close(cx); log::line("apps: opening Windows' list of apps to uninstall"); menus::start("ms-settings:appsfeatures".into()); }));
        v
    }

    /// A new choice in the "more" menu arrives here.
    fn key(&self, _: &Ctx) -> String { format!("{:?}{}", hub::get(VIEW), pics::CHANGES.load(std::sync::atomic::Ordering::Relaxed)) }
    fn poll_ms(&self) -> u32 { 250 }
    fn frame_ms(&self) -> u32 { if self.scroll.moving() { crate::win::SMOOTH } else { 500 } } // the caret blinks
    fn hand(&self, _: u32) -> bool { false }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, group: &'static str) -> App { App { name: name.into(), id: format!("id.{name}"), group } }

    #[test]
    fn links_manuals_and_uninstallers_are_left_out_and_explorer_is_the_finder() {
        let v = sorted([("Zed", "z"), ("Uninstall Zed", "u"), ("Zed Website", "w"), ("Docs", "https://x"), ("File Explorer", "Microsoft.Windows.Explorer"), ("App 10", "a"), ("App 9", "b"), ("app 9", "c")].map(|(n, i)| (n.to_string(), i.to_string())).to_vec());
        assert_eq!(v.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["App 9", "App 10", "Finder", "Zed"]);
    }

    #[test]
    fn categories_come_from_whole_words_for_short_names() {
        assert_eq!(category("Discord", "com.squirrel.Discord"), "Social");
        assert_eq!(category("Visual Studio Code", "x"), "Developer");
        assert_eq!(category("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), "Productivity");
        assert_eq!(category("Atvise", "atvise"), "Other");
    }

    #[test]
    fn suggestions_lead_the_full_list_and_a_search_hides_the_headings() {
        let apps = [app("Alpha", "Other"), app("Beta", "Games"), app("Betamax", "Other")];
        let used = serde_json::json!({ "id.Betamax": 3, "id.Beta": 1 });
        let (rows, parts) = arrange(&apps, "", 0, false, &used);
        assert_eq!(rows.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Betamax", "Beta", "Alpha", "Beta", "Betamax"]);
        assert_eq!(parts, [Part::Head("Suggestions".into()), Part::Apps(0..2), Part::Head("All Apps".into()), Part::Apps(2..5)]);
        assert_eq!(arrange(&apps, "beta", 0, false, &used).1, [Part::Apps(0..2)]);
        assert_eq!(arrange(&apps, "", 5, false, &used).0.len(), 1);
        assert!(arrange(&apps, "zzz", 0, true, &used).0.is_empty());
    }

    #[test]
    fn arrows_cross_headings_and_stop_at_the_ends() {
        let (cells, heads, h) = places(&[Part::Head("a".into()), Part::Apps(0..2), Part::Head("b".into()), Part::Apps(2..11)], 700.0, true);
        assert_eq!((cells.len(), heads.len()), (11, 2));
        assert_eq!(h, 2.0 * HEAD_H + 3.0 * CELL_H + FOOT);
        assert_eq!([step(&cells, 1, 0x28), step(&cells, 3, 0x26), step(&cells, 0, 0x26), step(&cells, 0, 0x25), step(&cells, 10, 0x27), step(&cells, 8, 0x28)], [3, 1, 0, 0, 10, 10]);
    }
}
