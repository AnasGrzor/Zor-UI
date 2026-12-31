//! Notification Center: the notifications and widgets that slide in under the clock.

use super::{font, look, menubar::{self, Lit}, width, with_font, Glass, EDGE_GAP, SHADOW};
use crate::{
    app::{Action, Ctx},
    conf::Config,
    desk::coastal::{self, Widget},
    gfx::{ico, Align, Canvas, Gfx, Pixmap, R},
    hub, log, proc,
    sidebar_right::data::{self, lock, Notif, Sh},
    util,
    win::{Btn, Input, View},
};
use std::{collections::HashMap, sync::{atomic::{AtomicBool, Ordering}, Arc}};

pub const W: f32 = 344.0;
const GAP: f32 = 10.0;
const CARD_H: f32 = 76.0;
const RADIUS: f32 = 22.0;
/// Text and icons keep this distance from a card's edge.
const PAD: f32 = 14.0;
const ICON: f32 = 36.0;
const HEAD_H: f32 = 30.0;
const EDIT_H: f32 = 28.0;

const CLEAR: u32 = 1;
const EDIT: u32 = 2;
const CARD: u32 = 100; // + row
const DISMISS: u32 = 1000; // + row

/// One card: a notification, and how many more from the same app are stacked behind it.
struct Row { n: Notif, more: usize }

/// Newest first; an app's notifications stack into one card unless the user opened that stack.
fn rows(all: &[Notif], open: &[String]) -> Vec<Row> {
    data::group(all).into_iter().flat_map(|g| {
        if open.contains(&g.app) { g.items.into_iter().map(|n| Row { n, more: 0 }).collect::<Vec<_>>() }
        else { let more = g.items.len() - 1; g.items.into_iter().take(1).map(|n| Row { n, more }).collect() }
    }).collect()
}

/// App icons by app name and pixel size; None when the app has none.
pub type Icons = HashMap<(String, u32), Option<Pixmap>>;

pub struct Center {
    area: (f32, f32),
    sh: Sh,
    alive: Option<Arc<AtomicBool>>,
    open: Vec<String>,
    /// The first card shown (the wheel moves it).
    first: usize,
    shown: Vec<Row>,
    icons: Icons,
    glass: Glass,
    _lit: Lit,
}

/// Made-up notifications for `--render`.
fn sample() -> Vec<Notif> {
    let n = |id: &str, app: &str, title: &str, body: &str, mins: f64| Notif { id: id.into(), app: app.into(), title: title.into(), body: body.into(), time: hub::now_ms() / 1000.0 - mins * 60.0, open: String::new() };
    vec![n("1", "Discord", "Design team", "The new build is ready to try whenever you are.", 2.0), n("2", "Discord", "Design team", "Uploading now", 6.0), n("3", "Calendar", "Standup", "Starts in 10 minutes", 11.0)]
}

/// The icon of the app that sent a notification, or its first letter on grey.
pub fn icon(c: &mut Canvas, icons: &mut Icons, app: &str, r: R) {
    let px = (r.w * c.scale).round() as u32;
    let g = c.g;
    match icons.entry((app.to_string(), px)).or_insert_with(|| crate::dock::app_icon(g, app, px)) {
        Some(p) => c.image(p, r, 1.0),
        None => {
            c.gradient_rect(r, r.w * 0.24, 0xFFA1A1A9, 0xFF6C6C74, false);
            let f = font(c.g, r.w * 0.5, 600);
            c.text(&app.chars().next().unwrap_or('?').to_uppercase().to_string(), r, f, 0xFFFFFFFF, Align::Center);
        }
    }
}

impl Center {
    pub fn new(area: (f32, f32)) -> Center {
        let c = Center { area, sh: Default::default(), alive: None, open: vec![], first: 0, shown: vec![], icons: HashMap::new(), glass: Glass::default(), _lit: Lit::new(menubar::CLOCK) };
        if std::env::var_os("ZORUI_SAMPLE").is_some() { let mut s = lock(&c.sh); s.notifs = sample(); s.loaded = true; }
        c
    }

    fn dismiss(&mut self, row: usize, cx: &Ctx) {
        let Some(r) = self.shown.get(row) else { return };
        let mut s = lock(&self.sh);
        let ids: Vec<String> = if r.more > 0 { s.notifs.iter().filter(|n| n.app == r.n.app).map(|n| n.id.clone()).collect() } else { vec![r.n.id.clone()] };
        s.notifs.retain(|n| !ids.contains(&n.id));
        s.gone.extend(ids.iter().cloned());
        drop(s);
        log::line(&format!("macos notification center: dismissed {}", ids.len()));
        let cfg = Config(cx.cfg.0.clone());
        std::thread::spawn(move || { let a: Vec<&str> = ids.iter().map(String::as_str).collect(); proc::bridge(&cfg, "notifications-dismiss", &a); });
    }
}

impl Drop for Center {
    fn drop(&mut self) { if let Some(a) = &self.alive { a.store(false, Ordering::Relaxed); } }
}

impl View for Center {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { (SHADOW + W + EDGE_GAP, self.area.1) }
    fn wants_behind(&self) -> bool { true }
    fn behind(&mut self, screen: Option<Pixmap>) { if let Some(p) = screen { self.glass.set(p); } }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        if self.alive.is_none() {
            let alive = Arc::new(AtomicBool::new(true));
            self.alive = Some(alive.clone());
            if std::env::var_os("ZORUI_SAMPLE").is_none() { data::start(Arc::new(Config(cx.cfg.0.clone())), self.sh.clone(), alive); }
        }
        let look = look(cx);
        let (notifs, loaded, err) = { let s = lock(&self.sh); (s.notifs.clone(), s.loaded, s.notif_err.clone()) };
        let all = rows(&notifs, &self.open);
        let side = (W - 2.0 * GAP) / 2.0 + GAP / 2.0; // two square widgets with one gap between them
        let below = GAP + side + GAP + EDIT_H + SHADOW;
        // as many cards as fit above the widgets
        let room = ((c.h - EDGE_GAP - HEAD_H - below) / (CARD_H + GAP)).floor().max(1.0) as usize;
        self.first = self.first.min(all.len().saturating_sub(room));
        self.shown = all.into_iter().skip(self.first).take(room).collect();
        let x = SHADOW;
        let mut y = EDGE_GAP;
        let label = "Edit Widgets";
        let cards: Vec<R> = (0..self.shown.len().max(usize::from(loaded))).map(|i| R::new(x, y + HEAD_H + i as f32 * (CARD_H + GAP), W, CARD_H)).collect();
        let mut shapes = vec![];
        for (i, r) in cards.iter().enumerate() {
            shapes.push((*r, RADIUS));
            // the lower edge of the stack behind a grouped card
            if self.shown.get(i).is_some_and(|s| s.more > 0) { shapes.push((R::new(r.x + 16.0, r.y + r.h + 2.0, r.w - 32.0, 5.0), 2.5)); }
        }
        y = cards.last().map_or(y + HEAD_H, |r| r.y + r.h + GAP) + GAP;
        let edit_w = width(c.g, label, 12.0, 500) + 28.0;
        let edit = R::new(x + (W - edit_w) / 2.0, y + side + GAP, edit_w, EDIT_H);
        shapes.push((edit, EDIT_H / 2.0));
        self.glass.paint(c, look, &shapes);
        with_font(c, |c| {
            let head = font(c.g, 15.0, 700);
            c.text("Notification Center", R::new(x + 6.0, EDGE_GAP, W - 60.0, HEAD_H - 6.0), head, 0xFFFFFFFF, Align::Left);
            if !self.shown.is_empty() {
                let r = R::new(x + W - 28.0, EDGE_GAP, 24.0, 24.0);
                let over = c.hit(r, CLEAR);
                c.rect(r, 12.0, if over { look.accent } else { 0x59000000 });
                c.icon("close", r, ico(15.0, false), 0xFFFFFFFF);
            }
            if self.shown.is_empty() { if let Some(r) = cards.first() {
                let f = font(c.g, 13.0, 500);
                c.text(if err.is_empty() { "No New Notifications" } else { "Notifications Unavailable" }, *r, f, look.dim, Align::Center);
            } }
            for (i, r) in cards.iter().enumerate().take(self.shown.len()) {
                let over = c.hit(*r, CARD + i as u32) || c.hover == DISMISS + i as u32;
                let (n, more) = (self.shown[i].n.clone(), self.shown[i].more);
                icon(c, &mut self.icons, &n.app, R::new(r.x + PAD, r.y + (r.h - ICON) / 2.0, ICON, ICON));
                let tx = r.x + PAD + ICON + 10.0;
                let tw = r.x + r.w - PAD - tx;
                let (title, body, small) = (font(c.g, 13.0, 600), font(c.g, 12.0, 400), font(c.g, 11.0, 400));
                let when = data::ago_text(n.time);
                let ww = width(c.g, &when, 11.0, 400).ceil() + 8.0;
                c.text(if n.title.is_empty() { &n.app } else { &n.title }, R::new(tx, r.y + 11.0, tw - ww, 18.0), title, look.ink, Align::Left);
                c.text(&when, R::new(tx + tw - ww, r.y + 11.0, ww, 18.0), small, look.dim, Align::Right);
                if more > 0 {
                    c.text(&n.body, R::new(tx, r.y + 30.0, tw, 17.0), body, look.ink, Align::Left);
                    c.text(&format!("{more} more from {}", n.app), R::new(tx, r.y + 48.0, tw, 16.0), small, look.dim, Align::Left);
                } else { c.para(&n.body, R::new(tx, r.y + 30.0, tw, 34.0), body, look.ink, Align::Left); }
                if over {
                    let b = R::new(r.x - 6.0, r.y - 6.0, 22.0, 22.0);
                    c.rect(b, 11.0, look.solid);
                    c.outline(b, 11.0, 1.0, look.line);
                    c.icon("close", b, ico(13.0, false), look.ink);
                    c.hit(b, DISMISS + i as u32);
                }
            }
        });
        let now = util::now();
        for (i, w) in [Widget::Calendar, Widget::Weather].into_iter().enumerate() {
            coastal::draw_widget(c, &cx.cfg, cx.weather.as_ref(), &now, look.dark, w, R::new(x + i as f32 * (side + GAP), y, side, side));
        }
        c.hit(edit, EDIT);
        with_font(c, |c| { let f = font(c.g, 12.0, 500); c.text(label, edit, f, look.ink, Align::Center); });
    }

    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        match ev {
            Input::Wheel(_, d) => { if d > 0 { self.first = self.first.saturating_sub(1) } else { self.first += 1 } cx.ver += 1; }
            Input::Click(CLEAR, Btn::Left) => { log::line("macos notification center: cleared"); data::clear_notifs(Some(Arc::new(Config(cx.cfg.0.clone()))), &self.sh); }
            Input::Click(EDIT, Btn::Left) => {
                cx.actions.push(Action::Close(super::CENTER.into()));
                hub::set(crate::settings::GOTO, Some("widgets|Widgets".into()));
                cx.actions.push(Action::open("settings"));
            }
            Input::Click(id, Btn::Left) if id >= DISMISS => self.dismiss((id - DISMISS) as usize, cx),
            Input::Click(id, Btn::Left) if id >= CARD => {
                let Some(r) = self.shown.get((id - CARD) as usize) else { return };
                if r.more > 0 { self.open.push(r.n.app.clone()); return; }
                if r.n.open.is_empty() { return log::line("macos notification center: this notification has nothing to open"); }
                let open = r.n.open.clone();
                cx.actions.push(Action::Close(super::CENTER.into()));
                std::thread::spawn(move || crate::bridge::sys::open_and_point(&open));
            }
            _ => {}
        }
    }
    fn hand(&self, _: u32) -> bool { false }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_apps_notifications_stack_until_the_stack_is_opened() {
        let all = sample();
        let r = rows(&all, &[]);
        assert_eq!(r.iter().map(|r| (r.n.id.as_str(), r.more)).collect::<Vec<_>>(), [("1", 1), ("3", 0)]);
        let r = rows(&all, &["Discord".into()]);
        assert_eq!(r.iter().map(|r| r.n.id.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
    }
}
