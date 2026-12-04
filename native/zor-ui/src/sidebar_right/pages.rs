//! The bottom card of the right sidebar: tab row plus the notifications, calendar, to-do and timer pages.

use super::{data::*, SidebarRight, ID_TAB};
use crate::{
    app::Ctx,
    gfx::{alpha, ico, txt, Align, Canvas, Font, Gfx, R},
    hub, menu::Item, proc, ui,
    win::{Input, Phase},
};
use serde_json::{json, Value};

const ID_CLEAR: u32 = 211;
const ID_CENTER: u32 = 210;
const ID_CAL: u32 = 220; // prev, next
const ID_ADD: u32 = 231;
const ID_TODO_CHK: u32 = 400;
const ID_TODO_DEL: u32 = 500;
const ID_DISMISS: u32 = 600;
const ID_GROUP: u32 = 700; // a notification card's body, for its right-click menu
const ID_MODE: u32 = 240; // pomodoro, stopwatch
const ID_T: u32 = 242; // reset, toggle, skip / lap
const ID_POMO_EDIT: u32 = 245;
const ID_POMO_FIELD: u32 = 246; // four consecutive ids
const ID_POMO_CANCEL: u32 = 250;
const ID_POMO_SAVE: u32 = 251;

const POMO_FIELDS: [(&str, &str, u16); 4] = [
    ("focus", "Focus minutes", 180),
    ("short", "Short break minutes", 60),
    ("long", "Long break minutes", 120),
    ("cycles", "Sessions until long break", 12),
];
const POMO_ROW_H: f32 = 32.0;
const POMO_ROW_GAP: f32 = crate::tokens::SP_S;

pub(super) struct PomoEdit {
    initial: [String; POMO_FIELDS.len()],
    fields: [ui::TextBox; POMO_FIELDS.len()],
    focus: usize,
    error: String,
}

impl PomoEdit {
    fn new(cfg: &crate::conf::Config) -> Self {
        let initial = POMO_FIELDS.map(|(key, _, _)| cfg.get(&format!("timer.{key}")).to_string());
        let mut fields = std::array::from_fn(|i| {
            let mut field = ui::TextBox::new(false);
            field.set(&initial[i]);
            field
        });
        fields[0].select_all();
        Self { initial, fields, focus: 0, error: String::new() }
    }

    fn changes(&self) -> Result<serde_json::Map<String, Value>, usize> {
        let mut changes = serde_json::Map::new();
        for (i, (key, _, max)) in POMO_FIELDS.iter().enumerate() {
            let text = self.fields[i].text.trim();
            if text == self.initial[i] { continue; }
            let value = text.parse::<u16>().ok().filter(|n| (1..=*max).contains(n)).ok_or(i)?;
            changes.insert((*key).into(), json!(value));
        }
        Ok(changes)
    }

    fn select(&mut self, i: usize) {
        self.focus = i;
        self.fields[i].select_all();
    }

    fn paint(&mut self, c: &mut Canvas, cx: &Ctx, r: R) {
        let t = &cx.theme;
        let field_w = 68.0;
        let font = txt(13.0, 400);
        for (i, (_, label, _)) in POMO_FIELDS.iter().enumerate() {
            let y = r.y + i as f32 * (POMO_ROW_H + POMO_ROW_GAP);
            let field = R::new(r.x + r.w - field_w, y, field_w, POMO_ROW_H);
            let focused = self.focus == i;
            c.text(label, R::new(r.x, y, r.w - field_w - POMO_ROW_GAP, POMO_ROW_H), font, t.c("onSurface"), Align::Left);
            c.rect(field, 12.0, t.c(if focused { "primary" } else { "outlineVariant" }));
            c.rect(R::new(field.x + 1.0, y + 1.0, field.w - 2.0, field.h - 2.0), 11.0, t.c("surfaceContainer"));
            c.hit(field, ID_POMO_FIELD + i as u32);
            self.fields[i].draw(c, cx, R::new(field.x + 12.0, y, field.w - 24.0, field.h), font, "", focused);
        }
        let y = r.y + POMO_FIELDS.len() as f32 * (POMO_ROW_H + POMO_ROW_GAP) + 4.0;
        let save_w = chip_w(c.g, "Save") - 24.0;
        let cancel_w = chip_w(c.g, "Cancel") - 24.0;
        let save_x = r.x + r.w - save_w;
        ui::chip(c, cx, save_x - POMO_ROW_GAP - cancel_w, y, ID_POMO_CANCEL, None, "Cancel", false);
        ui::chip(c, cx, save_x, y, ID_POMO_SAVE, None, "Save", true);
        c.text(&self.error, R::new(r.x, y + 38.0, r.w, 20.0), font, t.c("error"), Align::Left);
    }
}

fn apply_pomo_changes(cfg: &mut Value, changes: &serde_json::Map<String, Value>) {
    if !cfg["timer"].is_object() { cfg["timer"] = json!({}); }
    for (key, value) in changes { cfg["timer"][key] = value.clone(); }
}

/// hub key: "<ms>:<id>", the notification the island asked the sidebar to scroll to and when.
const FOCUS: &str = "zor-ui.notifFocus";

/// The id in a FOCUS value, unless it is older than 3 s (the sidebar was never opened for it).
fn focus_id(v: &str, now_ms: f64) -> Option<&str> {
    let (at, id) = v.split_once(':')?;
    (now_ms - at.parse::<f64>().ok()? < 3000.0).then_some(id)
}

/// Scroll offset of group `gi` when the groups are `heights` tall with a 6 px gap.
fn group_top(heights: &[f32], gi: usize) -> f32 { heights[..gi].iter().map(|h| h + 6.0).sum() }

/// Wrapped text height snapped to whole CSS lines (`line` px each, at most `max` of them).
fn lines_h(g: &Gfx, s: &str, f: Font, w: f32, line: f32, max: usize) -> f32 {
    if s.is_empty() { return 0.0; }
    let n = (g.measure_wrapped(s, f, w) / (f.size * ui::LH)).round().max(1.0) as usize;
    n.min(max) as f32 * line
}

/// A filled round-rect button with an icon (the timer's 56 px play button).
fn big_btn(c: &mut Canvas, cx: &Ctx, r: R, id: u32, icon: &str) {
    c.rect(r, 23.0, cx.theme.c("primary"));
    if c.hit(r, id) { c.rect(r, 23.0, alpha(cx.theme.c("onPrimary"), 0.08)); }
    c.icon(icon, r, ico(28.0, true), cx.theme.c("onPrimary"));
}

fn empty(c: &mut Canvas, cx: &Ctx, r: R, icon: &str, text: &str) {
    let y = r.y + (r.h - 67.0) / 2.0;
    c.icon(icon, R::new(r.x, y, r.w, 44.0), ico(44.0, false), cx.theme.c("onSurfaceVariant"));
    c.text(text, R::new(r.x, y + 50.0, r.w, 17.0), txt(14.0, 400), cx.theme.c("onSurfaceVariant"), Align::Center);
}

fn chip_w(g: &Gfx, label: &str) -> f32 { 14.0 + 24.0 + g.measure(label, txt(13.0, 400)).0.ceil() + 14.0 }

struct Row { h: f32, th: f32, bh: f32, time: String, tw: f32 }

impl SidebarRight {
    pub(super) fn timer_ticking(&self) -> bool {
        if self.tab != 3 || self.pomo_edit.is_some() { return false; }
        let t = hub::timer();
        (if self.sw_mode { &t["sw"]["running"] } else { &t["running"] }).as_bool() == Some(true)
    }

    /// Scrolls the selected page; false when it has nothing to scroll (the panel takes the wheel).
    pub(super) fn wheel_tab(&mut self, d: i32) -> bool {
        let sc = match self.tab {
            0 => &mut self.sc_notif,
            1 => &mut self.sc_page,
            2 => &mut self.sc_todo,
            _ if self.sw_mode => &mut self.sc_laps,
            _ => return false,
        };
        if sc.scrolls() { sc.wheel(d); }
        sc.scrolls()
    }

    pub(super) fn cancel_pomo_edit(&mut self) {
        if self.pomo_edit.take().is_some() { crate::log::line("sidebar Pomodoro edit discarded"); }
    }

    fn save_pomo_edit(&mut self, cx: &mut Ctx) {
        let Some(edit) = self.pomo_edit.as_mut() else { return };
        let changes = match edit.changes() {
            Ok(changes) => changes,
            Err(i) => {
                let (key, _, max) = POMO_FIELDS[i];
                edit.select(i);
                edit.error = format!("Enter a whole number from 1 to {max}.");
                crate::log::line(&format!("sidebar Pomodoro rejected {key} outside 1..={max} or not a whole number"));
                return;
            }
        };
        if changes.is_empty() {
            crate::log::line("sidebar Pomodoro save skipped: no changes");
        } else {
            crate::log::line(&format!("sidebar Pomodoro saving {}", json!(&changes)));
            let result = crate::bridge::sys::update_config(&crate::conf::pack_dir().join("config.json"), |cfg| apply_pomo_changes(cfg, &changes));
            if result["ok"] != true {
                edit.error = "Could not save timer settings.".into();
                crate::log::line(&format!("sidebar Pomodoro save failed: {result}"));
                return;
            }
            apply_pomo_changes(&mut cx.cfg.0, &changes);
            crate::log::line("sidebar Pomodoro settings saved");
        }
        self.pomo_edit = None;
    }

    pub(super) fn pomo_edit_input(&mut self, ev: &Input, cx: &mut Ctx) -> bool {
        let Some(edit) = self.pomo_edit.as_mut() else { return false };
        match *ev {
            Input::Drag(id, x, y, phase) if (ID_POMO_FIELD..ID_POMO_FIELD + POMO_FIELDS.len() as u32).contains(&id) => {
                let i = (id - ID_POMO_FIELD) as usize;
                if phase == Phase::Start {
                    edit.focus = i;
                    edit.fields[i].press(x, y);
                } else if phase == Phase::Move {
                    edit.fields[i].drag(x, y);
                }
            }
            Input::Char(ch) => {
                edit.fields[edit.focus].ch(ch);
                edit.error.clear();
            }
            Input::Key { vk: 0x1b, .. } => self.cancel_pomo_edit(),
            Input::Key { vk: 0x09, shift, .. } => {
                edit.select((edit.focus + if shift { POMO_FIELDS.len() - 1 } else { 1 }) % POMO_FIELDS.len());
            }
            Input::Key { vk, ctrl, shift, alt } => {
                match edit.fields[edit.focus].key(vk, ctrl, shift, alt) {
                    ui::Edit::Submit => self.save_pomo_edit(cx),
                    ui::Edit::Changed => edit.error.clear(),
                    _ => {}
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn add_todo(&mut self) {
        let text = self.todo.text.trim().to_string();
        if text.is_empty() { return; }
        let mut t = todos();
        t.push(json!({ "text": text, "done": false }));
        save_todos(&t);
        self.todo.set("");
    }

    /// Right-click menu of notification group `id - ID_GROUP` (or its close button).
    pub(super) fn notif_menu(&self, id: u32) -> Vec<Item> {
        let gi = match id { i if (ID_GROUP..ID_GROUP + 100).contains(&i) => i - ID_GROUP, i if (ID_DISMISS..ID_DISMISS + 100).contains(&i) => i - ID_DISMISS, _ => return vec![] };
        let s = lock(&self.sh);
        let Some(g) = group(&s.notifs).into_iter().nth(gi as usize) else { return vec![] };
        let text = g.items.iter().map(|n| if n.body.is_empty() { n.title.clone() } else { format!("{}
{}", n.title, n.body) }).collect::<Vec<_>>().join("

");
        let ids: Vec<String> = s.notifs.iter().filter(|n| n.app == g.app).map(|n| n.id.clone()).collect();
        let app = g.app.clone();
        let (sh, cfg) = (self.sh.clone(), self.cfg.clone());
        vec![
            Item::new("content_copy", "Copy text", move |_| crate::util::clipboard_set(&text)),
            Item::new("close", "Dismiss", move |_| {
                { let mut s = lock(&sh); s.notifs.retain(|n| n.app != app); s.gone.extend(ids.iter().cloned()); }
                if let Some(cfg) = cfg { std::thread::spawn(move || { let a: Vec<&str> = ids.iter().map(String::as_str).collect(); proc::bridge(&cfg, "notifications-dismiss", &a); }); }
            }),
            Item::new("clear_all", "Clear all", { let (sh, cfg) = (self.sh.clone(), self.cfg.clone()); move |_| clear_notifs(cfg.clone(), &sh) }),
        ]
    }

    pub(super) fn page_click(&mut self, id: u32, cx: &mut Ctx) {
        let cfg = &cx.cfg;
        let now = hub::now_ms();
        match id {
            ID_CENTER => proc::run_bg(cfg, "toggles", &["-Action", "actioncenter"]),
            ID_CLEAR => clear_notifs(self.cfg.clone(), &self.sh),
            // a click on a card opens what its newest notification points at
            i if (ID_GROUP..ID_GROUP + 100).contains(&i) => {
                let open = group(&lock(&self.sh).notifs).into_iter().nth((i - ID_GROUP) as usize).map(|g| g.items[0].open.clone()).unwrap_or_default();
                if !open.is_empty() { crate::bridge::sys::open_and_point(&open); }
            }
            i if (ID_DISMISS..ID_DISMISS + 100).contains(&i) => {
                let ids: Vec<String> = {
                    let mut s = lock(&self.sh);
                    let Some(app) = group(&s.notifs).get((i - ID_DISMISS) as usize).map(|g| g.app.clone()) else { return };
                    let ids: Vec<String> = s.notifs.iter().filter(|n| n.app == app).map(|n| n.id.clone()).collect();
                    s.notifs.retain(|n| n.app != app);
                    s.gone.extend(ids.iter().cloned());
                    ids
                };
                if let Some(cfg) = self.cfg.clone() {
                    std::thread::spawn(move || { let a: Vec<&str> = ids.iter().map(String::as_str).collect(); proc::bridge(&cfg, "notifications-dismiss", &a); });
                }
            }
            i if i == ID_CAL || i == ID_CAL + 1 => self.cal = shift_month(self.cal, if i == ID_CAL { -1 } else { 1 }),
            ID_ADD => self.add_todo(),
            i if (ID_TODO_CHK..ID_TODO_CHK + 100).contains(&i) => {
                let mut t = todos();
                if let Some(x) = t.get_mut((i - ID_TODO_CHK) as usize) { x["done"] = json!(x["done"].as_bool() != Some(true)); save_todos(&t); }
            }
            i if (ID_TODO_DEL..ID_TODO_DEL + 100).contains(&i) => {
                let mut t = todos();
                if ((i - ID_TODO_DEL) as usize) < t.len() { t.remove((i - ID_TODO_DEL) as usize); save_todos(&t); }
            }
            ID_POMO_EDIT if self.tab == 3 && !self.sw_mode => {
                self.pomo_edit = Some(PomoEdit::new(cfg));
                self.sc_main.show_bottom_card();
                crate::log::line("sidebar Pomodoro editor opened");
            }
            ID_POMO_CANCEL => self.cancel_pomo_edit(),
            ID_POMO_SAVE => self.save_pomo_edit(cx),
            i if i == ID_MODE || i == ID_MODE + 1 => {
                if i == ID_MODE + 1 { self.cancel_pomo_edit(); }
                self.sw_mode = i == ID_MODE + 1;
                cx.state.update(|v| v["timerMode"] = json!(if self.sw_mode { "sw" } else { "pomo" }));
            }
            i if (ID_T..ID_T + 3).contains(&i) => {
                let k = i - ID_T;
                let cfg = &cx.cfg;
                match (self.sw_mode, k) {
                    (false, 0) => edit_timer(pomo_reset),
                    (false, 1) => edit_timer(|t| pomo_toggle(t, cfg, now)),
                    (false, _) => edit_timer(|t| pomo_skip(t, cfg)),
                    (true, 0) => edit_timer(sw_reset),
                    (true, 1) => edit_timer(|t| sw_toggle(t, now)),
                    (true, _) => edit_timer(|t| sw_lap(t, now)),
                }
            }
            _ => {}
        }
    }

    /// The card (`.card` layer1, radius 23): tab row and the selected page.
    pub(super) fn paint_bottom(&mut self, c: &mut Canvas, cx: &Ctx, s: &Shared, r: R) {
        c.rect(r, 23.0, cx.theme.c("surfaceContainerLow"));
        c.clip_round(r, 23.0, |c| {
            self.paint_tabs(c, cx, s, r);
            let pr = R::new(r.x + 12.0, r.y + 44.0 + 12.0, r.w - 24.0, (r.h - 44.0 - 24.0).max(0.0));
            match self.tab {
                0 => self.paint_notifs(c, cx, s, pr),
                1 => self.paint_cal(c, cx, pr),
                2 => self.paint_todo(c, cx, pr),
                _ => self.paint_timer(c, cx, pr),
            }
        });
    }

    fn paint_tabs(&mut self, c: &mut Canvas, cx: &Ctx, s: &Shared, r: R) {
        let t = &cx.theme;
        let tabs = [("notifications", "Notifications"), ("calendar_month", "Calendar"), ("done_outline", "To Do"), ("timer", "Timer")];
        let badge = (!s.notifs.is_empty()).then(|| s.notifs.len().to_string());
        let bw = badge.as_ref().map_or(0.0, |b| (c.g.measure(b, txt(11.0, 400)).0.ceil() + 10.0).max(18.0));
        let text_w = tabs.map(|(_, label)| c.g.measure(label, txt(13.0, 400)).0.ceil());
        let badge_w = if bw > 0.0 { 6.0 + bw } else { 0.0 };
        let avail = r.w - 16.0 - 12.0;
        let labels_w = text_w.iter().sum::<f32>() + badge_w;
        let show_labels = avail >= labels_w + 4.0 * 12.0;
        let show_icons = !show_labels || avail >= labels_w + 4.0 * (24.0 + 12.0);
        let badge_w = if show_labels || avail >= 4.0 * 30.0 + badge_w { badge_w } else { 0.0 };
        let icon_w = if show_icons { if show_labels { 24.0 } else { 18.0 } } else { 0.0 };
        let content: [f32; 4] = std::array::from_fn(|i| {
            icon_w + if show_labels { text_w[i] } else { 0.0 } + if i == 0 { badge_w } else { 0.0 }
        });
        let free = (avail - content.iter().sum::<f32>()) / 4.0;
        let mut x = r.x + 8.0;
        for (i, (icon, label)) in tabs.iter().enumerate() {
            let w = content[i] + free;
            let b = R::new(x, r.y + 8.0, w.max(0.0), 36.0);
            x += b.w + 4.0;
            let on = i == self.tab;
            let fg = if on { t.c("onSecondaryContainer") } else { t.c("onSurfaceVariant") };
            if on { c.rect(b, 18.0, t.c("secondaryContainer")); }
            c.hit(b, ID_TAB + i as u32);
            let mut tx = b.x + (b.w - content[i]) / 2.0;
            if show_icons {
                c.icon(icon, R::new(tx, b.y, 18.0, 36.0), ico(18.0, false), fg);
                tx += icon_w;
            }
            if show_labels {
                c.text(label, R::new(tx, b.y, text_w[i] + 2.0, 36.0), txt(13.0, 400), fg, Align::Left);
                tx += text_w[i];
            }
            if let (0, Some(n), true) = (i, &badge, badge_w > 0.0) {
                let br = R::new(tx + 6.0, b.y + 9.0, bw, 18.0);
                c.rect(br, 9.0, t.c("primary"));
                c.text(n, br, txt(11.0, 400), t.c("onPrimary"), Align::Center);
            }
        }
    }

    // -------------------------------------------------------------- notifications

    fn paint_notifs(&mut self, c: &mut Canvas, cx: &Ctx, s: &Shared, pr: R) {
        let t = &cx.theme;
        let foot = pr.y + pr.h - 32.0;
        ui::chip(c, cx, pr.x, foot, ID_CENTER, Some("open_in_new"), "Notification center", false);
        let cw = chip_w(c.g, "Clear");
        ui::chip(c, cx, pr.x + pr.w - cw, foot, ID_CLEAR, Some("clear_all"), "Clear", false);
        let list = R::new(pr.x, pr.y, pr.w, (foot - 8.0 - pr.y).max(0.0));
        if !s.notif_err.is_empty() {
            let h = c.g.measure_wrapped(&s.notif_err, txt(13.0, 400), list.w - 24.0) + 20.0;
            c.rect(R::new(list.x, list.y, list.w, h), 17.0, alpha(t.c("error"), 0.18));
            c.para(&s.notif_err, R::new(list.x + 12.0, list.y + 10.0, list.w - 24.0, h - 20.0), txt(13.0, 400), t.c("onSurface"), Align::Left);
            return;
        }
        if s.notifs.is_empty() { return empty(c, cx, list, "notifications_off", "Nothing"); }
        let groups = group(&s.notifs);
        // layout: per group the row heights, so the scroll range is known before drawing
        let lh = 13.0 * 1.35;
        let lay = |cw: f32| {
            let layout: Vec<(f32, Vec<Row>)> = groups.iter().map(|g| {
                let rows: Vec<Row> = g.items.iter().take(5).enumerate().map(|(i, n)| {
                    let time = ago_text(n.time);
                    let tw = c.g.measure(&time, txt(11.0, 400)).0.ceil();
                    let w = cw - 20.0 - 4.0 - 8.0 - tw;
                    let th = lines_h(c.g, &n.title, txt(13.0, 500), w, lh, 4);
                    let bh = lines_h(c.g, &n.body, txt(13.0, 400), w, lh, 4);
                    Row { h: 12.0 + th + bh + if i > 0 { 1.0 } else { 0.0 }, th, bh, time, tw }
                }).collect();
                (8.0 + 24.0 + 4.0 + rows.iter().map(|r| r.h).sum::<f32>() + if g.items.len() > 5 { 4.0 + 14.4 } else { 0.0 } + 8.0, rows)
            }).collect::<Vec<_>>();
            let content = layout.iter().map(|l| l.0).sum::<f32>() + 6.0 * (layout.len() - 1) as f32;
            (layout, content)
        };
        // cards give the scrollbar room only once they overflow; narrower cards wrap taller, so they still do
        let (mut layout, mut content) = lay(list.w);
        if content > list.h { (layout, content) = lay(list.w - crate::tokens::BAR_ROOM); }
        let card_w = list.w - ui::bar_room(content, list.h);
        let mut sc = std::mem::take(&mut self.sc_notif);
        // the island sends the id of the notification that was clicked
        if let Some(v) = hub::get(FOCUS) {
            hub::set(FOCUS, None);
            let id = focus_id(&v, hub::now_ms()).unwrap_or_default();
            if let Some(gi) = groups.iter().position(|g| g.items.iter().any(|n| n.id == id)) {
                sc.s.to(group_top(&layout.iter().map(|l| l.0).collect::<Vec<_>>(), gi), content, list.h);
            }
        }
        sc.region(c, cx, list, content, |c, top| {
            let mut y = top;
            for (gi, (g, (gh, rows))) in groups.iter().zip(&layout).enumerate() {
                let (gy, next) = (y, y + gh + 6.0);
                y = next;
                if gy + gh < list.y || gy > list.y + list.h { continue; }
                let card = R::new(list.x, gy, card_w, *gh);
                c.rect(card, 17.0, t.c("surfaceContainer"));
                let letter = g.app.chars().next().map(|ch| ch.to_string()).unwrap_or_default();
                c.circle(card.x + 21.0, gy + 20.0, 11.0, t.c("secondaryContainer"));
                c.text(&letter, R::new(card.x + 10.0, gy + 9.0, 22.0, 22.0), txt(11.0, 600), t.c("onSecondaryContainer"), Align::Center);
                c.text(&g.app, R::new(card.x + 38.0, gy + 8.0, card.w - 38.0 - 40.0, 24.0), txt(12.0, 400), t.c("onSurfaceVariant"), Align::Left);
                let (top, bot) = (card.y.max(list.y), (card.y + card.h).min(list.y + list.h));
                c.hit(R::new(card.x, top, card.w, bot - top), ID_GROUP + gi as u32);
                let x = R::new(card.x + card.w - 34.0, gy + 8.0, 24.0, 24.0);
                if c.hit(x, ID_DISMISS + gi as u32) { c.circle(x.x + 12.0, x.y + 12.0, 12.0, alpha(t.c("onSurface"), 0.08)); }
                c.icon("close", x, ico(16.0, false), t.c("onSurfaceVariant"));
                let mut ry = gy + 36.0;
                for (n, row) in g.items.iter().zip(rows) {
                    if row.h > 0.0 && ry > gy + 36.0 { c.rect(R::new(card.x + 10.0, ry, card.w - 20.0, 1.0), 0.0, alpha(t.c("outlineVariant"), 0.35)); }
                    let top = ry + if ry > gy + 36.0 { 1.0 } else { 0.0 } + 6.0;
                    let w = card.w - 20.0 - 4.0 - 8.0 - row.tw;
                    c.para(&n.title, R::new(card.x + 12.0, top, w, row.th), txt(13.0, 500), t.c("onSurface"), Align::Left);
                    if row.bh > 0.0 { c.para(&n.body, R::new(card.x + 12.0, top + row.th, w, row.bh), txt(13.0, 400), t.c("onSurfaceVariant"), Align::Left); }
                    c.text(&row.time, R::new(card.x + card.w - 12.0 - row.tw, top, row.tw + 2.0, 14.0), txt(11.0, 400), t.c("onSurfaceVariant"), Align::Right);
                    ry += row.h;
                }
                if g.items.len() > 5 {
                    c.text(&format!("+{} more", g.items.len() - 5), R::new(card.x + 12.0, ry + 4.0, card.w - 24.0, 14.4), txt(11.5, 400), t.c("onSurfaceVariant"), Align::Left);
                }
            }
        });
        self.sc_notif = sc;
    }

    // -------------------------------------------------------------- calendar

    fn paint_cal(&mut self, c: &mut Canvas, cx: &Ctx, pr: R) {
        let t = &cx.theme;
        let today = crate::util::now();
        let cells = month_grid(self.cal.0, self.cal.1, (today.wYear as i32, today.wMonth as u32, today.wDay as u32));
        let rows = cells.len() / 7;
        let content = 36.0 + 6.0 + 26.4 + rows as f32 * 36.0;
        let first = windows::Win32::Foundation::SYSTEMTIME { wYear: self.cal.0 as u16, wMonth: self.cal.1 as u16, wDay: 1, ..Default::default() };
        let month = crate::util::date_fmt(&first, "MMMM yyyy");
        let mut sc = std::mem::take(&mut self.sc_page);
        let w = pr.w - ui::bar_room(content, pr.h);
        sc.region(c, cx, pr, content, |c, top| {
            let cr = R::new(pr.x, top + 2.0, 28.0 + c.g.measure(&month, txt(13.0, 500)).0.ceil(), 32.0);
            c.rect(cr, 16.0, t.c("secondaryContainer"));
            c.text(&month, R::new(cr.x + 14.0, cr.y, cr.w - 28.0, 32.0), txt(13.0, 500), t.c("onSecondaryContainer"), Align::Left);
            ui::icon_btn(c, cx, R::new(pr.x + w - 72.0, top, 36.0, 36.0), ID_CAL, "chevron_left", ui::IconKind::Plain, 20.0, false);
            ui::icon_btn(c, cx, R::new(pr.x + w - 36.0, top, 36.0, 36.0), ID_CAL + 1, "chevron_right", ui::IconKind::Plain, 20.0, false);
            let colw = (w - 12.0) / 7.0;
            let gy = top + 42.0;
            for (i, d) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
                c.text(d, R::new(pr.x + i as f32 * (colw + 2.0), gy, colw, 26.4), txt(11.5, 400), t.c("onSurfaceVariant"), Align::Center);
            }
            for (i, cell) in cells.iter().enumerate() {
                let (col, row) = ((i % 7) as f32, (i / 7) as f32);
                let (x, y) = (pr.x + col * (colw + 2.0), gy + 28.4 + row * 36.0);
                let r = R::new(x + (colw - 34.0) / 2.0, y, 34.0, 34.0);
                if cell.today { c.circle(r.x + 17.0, r.y + 17.0, 17.0, t.c("primary")); }
                let (col, wt) = if cell.today { (t.c("onPrimary"), 600) } else if cell.out { (alpha(t.c("outline"), 0.6), 400) } else { (t.c("onSurface"), 400) };
                c.text(&cell.d.to_string(), r, txt(13.0, wt), col, Align::Center);
            }
        });
        self.sc_page = sc;
    }

    // -------------------------------------------------------------- to-do

    fn paint_todo(&mut self, c: &mut Canvas, cx: &Ctx, pr: R) {
        let t = &cx.theme;
        let add = pr.y + pr.h - 40.0;
        let list = R::new(pr.x, pr.y, pr.w, (add - 8.0 - pr.y).max(0.0));
        let items = todos();
        if items.is_empty() { empty(c, cx, list, "checklist", "Nothing to do"); } else {
            let lay = |row_w: f32| {
                let hs: Vec<f32> = items.iter().map(|x| (c.g.measure_wrapped(x["text"].as_str().unwrap_or(""), txt(13.5, 400), row_w - 98.0) + 12.0).max(44.0)).collect();
                let content = hs.iter().sum::<f32>() + 6.0 * (hs.len() - 1) as f32;
                (hs, content)
            };
            // rows give the scrollbar room only once they overflow; narrower rows wrap taller, so they still do
            let (mut hs, mut content) = lay(list.w);
            if content > list.h { (hs, content) = lay(list.w - crate::tokens::BAR_ROOM); }
            let row_w = list.w - ui::bar_room(content, list.h);
            let tw = row_w - 98.0;
            let mut sc = std::mem::take(&mut self.sc_todo);
            sc.region(c, cx, list, content, |c, top| {
                let mut y = top;
                for (i, (x, h)) in items.iter().zip(&hs).enumerate().take(100) {
                    let ry = y;
                    y += h + 6.0;
                    if ry + h < list.y || ry > list.y + list.h { continue; }
                    let done = x["done"].as_bool() == Some(true);
                    let text = x["text"].as_str().unwrap_or("");
                    c.rect(R::new(list.x, ry, row_w, *h), 17.0, t.c("surfaceContainer"));
                    let ck = R::new(list.x + 12.0, ry + (h - 22.0) / 2.0, 22.0, 22.0);
                    if done {
                        c.circle(ck.x + 11.0, ck.y + 11.0, 11.0, t.c("primary"));
                        c.icon("check", ck, ico(15.0, false), t.c("onPrimary"));
                    } else {
                        c.circle(ck.x + 11.0, ck.y + 11.0, 11.0, t.c("outline"));
                        c.circle(ck.x + 11.0, ck.y + 11.0, 9.0, t.c("surfaceContainer"));
                    }
                    c.hit(R::new(ck.x - 4.0, ry, 30.0, *h), ID_TODO_CHK + i as u32);
                    let tr = R::new(list.x + 44.0, ry + 6.0, tw, h - 12.0);
                    let col = if done { t.c("onSurfaceVariant") } else { t.c("onSurface") };
                    c.para(text, tr, txt(13.5, 400), col, Align::Left);
                    // shortcut: the strike-through is drawn for one-line tasks only
                    if done && *h <= 44.0 { let w = c.g.measure(text, txt(13.5, 400)).0.min(tw); c.line((tr.x, ry + h / 2.0), (tr.x + w, ry + h / 2.0), 1.2, col); }
                    ui::icon_btn(c, cx, R::new(list.x + row_w - 44.0, ry + (h - 36.0) / 2.0, 36.0, 36.0), ID_TODO_DEL + i as u32, "delete", ui::IconKind::Plain, 20.0, false);
                }
            });
            self.sc_todo = sc;
        }
        let input = R::new(pr.x, add, pr.w - 42.0, 40.0);
        c.rect(input, 20.0, if self.todo_focus { t.c("primary") } else { t.c("outlineVariant") });
        c.rect(R::new(input.x + 1.0, input.y + 1.0, input.w - 2.0, 38.0), 19.0, t.c("surfaceContainer"));
        c.hit(input, 230);
        self.todo.draw(c, cx, R::new(input.x + 14.0, input.y, input.w - 28.0, 40.0), txt(14.0, 400), "Add a task", self.todo_focus);
        ui::icon_btn(c, cx, R::new(pr.x + pr.w - 36.0, add, 36.0, 36.0), ID_ADD, "add", ui::IconKind::Filled, 20.0, false);
    }

    // -------------------------------------------------------------- timer

    fn paint_timer(&mut self, c: &mut Canvas, cx: &Ctx, pr: R) {
        let t = &cx.theme;
        let st = hub::timer();
        let now = hub::now_ms();
        let mid = pr.x + pr.w / 2.0;
        let sw = self.sw_mode;
        let modes = |c: &mut Canvas, y: f32| {
            let (a, b) = (chip_w(c.g, "Pomodoro") - 24.0, chip_w(c.g, "Stopwatch") - 24.0);
            let x = mid - (a + b + POMO_ROW_GAP) / 2.0;
            ui::chip(c, cx, x, y, ID_MODE, None, "Pomodoro", !sw);
            ui::chip(c, cx, x + a + POMO_ROW_GAP, y, ID_MODE + 1, None, "Stopwatch", sw);
        };
        let ctl = |c: &mut Canvas, y: f32, run: bool, lap: bool| {
            let x = mid - 72.0;
            ui::icon_btn(c, cx, R::new(x, y + 10.0, 36.0, 36.0), ID_T, "replay", ui::IconKind::Tonal, 20.0, false);
            big_btn(c, cx, R::new(x + 44.0, y, 56.0, 56.0), ID_T + 1, if run { "pause" } else { "play_arrow" });
            let r = R::new(x + 108.0, y + 10.0, 36.0, 36.0);
            if sw && !lap { c.rect(r, 18.0, alpha(t.c("secondaryContainer"), 0.4)); c.icon("flag", r, ico(20.0, false), alpha(t.c("onSecondaryContainer"), 0.4)); }
            else { ui::icon_btn(c, cx, r, ID_T + 2, if sw { "flag" } else { "skip_next" }, ui::IconKind::Tonal, 20.0, false); }
        };
        if !sw {
            modes(c, pr.y + 6.0);
            if let Some(edit) = self.pomo_edit.as_mut() {
                edit.paint(c, cx, R::new(pr.x, pr.y + 46.0, pr.w, pr.h - 46.0));
                return;
            }
            let left = left_at(&st, &cx.cfg, now);
            let frac = (left / total(&st, &cx.cfg)).clamp(0.0, 1.0) as f32;
            let label = pomo_label(&st, &cx.cfg);
            // Fit the dial and controls in the shortest card without nesting another scroll area.
            let radius = ((pr.h - 132.0) / 2.0).clamp(70.0, 95.0);
            let cy = pr.y + 50.0 + radius;
            let edit_w = chip_w(c.g, "Edit timer") - 24.0;
            c.arc(mid, cy, radius, 1.0, 10.0, t.c("surfaceContainerHigh"));
            c.arc(mid, cy, radius, frac, 10.0, t.c("primary"));
            c.text(&hub::clock(left), R::new(mid - 90.0, cy - 48.0, 180.0, 50.0), txt(40.0, 500), t.c("onSurface"), Align::Center);
            c.text(&label, R::new(mid - 90.0, cy + 2.0, 180.0, 20.0), txt(13.0, 400), t.c("onSurfaceVariant"), Align::Center);
            ui::chip(c, cx, mid - edit_w / 2.0, cy + 24.0, ID_POMO_EDIT, None, "Edit timer", false);
            ctl(c, cy + radius + 17.0, st["running"].as_bool() == Some(true), true);
            return;
        }
        modes(c, pr.y);
        let e = sw_elapsed_at(&st, now);
        let running = st["sw"]["running"].as_bool() == Some(true);
        let big = pr.y + 32.0 + 12.0 + 28.0;
        c.text(&sw_text(e), R::new(pr.x, big, pr.w, 55.0), txt(44.0, 500), t.c("onSurface"), Align::Center);
        let cy = big + 55.0 + 8.0 + 12.0;
        ctl(c, cy, running, running);
        let laps: Vec<f64> = st["sw"]["laps"].as_array().map(|l| l.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        let list = R::new(pr.x, cy + 56.0 + 12.0, pr.w, (pr.y + pr.h - cy - 68.0).max(0.0));
        let content = if laps.is_empty() { 0.0 } else { laps.len() as f32 * 32.3 - 4.0 };
        let mut sc = std::mem::take(&mut self.sc_laps);
        let row_w = list.w - ui::bar_room(content, list.h);
        sc.region(c, cx, list, content, |c, top| {
            for (i, l) in laps.iter().enumerate() {
                let y = top + i as f32 * 32.3;
                if y + 28.3 < list.y || y > list.y + list.h { continue; }
                let r = R::new(list.x, y, row_w, 28.3);
                c.rect(r, 12.0, t.c("surfaceContainer"));
                c.text(&format!("Lap {}", laps.len() - i), R::new(r.x + 12.0, r.y, 200.0, r.h), txt(13.0, 400), t.c("onSurface"), Align::Left);
                c.text(&sw_text(*l), R::new(r.x + r.w - 212.0, r.y, 200.0, r.h), txt(13.0, 400), t.c("onSurface"), Align::Right);
            }
        });
        self.sc_laps = sc;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::{Btn, View};

    #[test]
    fn pomodoro_editor_accepts_keyboard_input_and_validates_before_saving() {
        let mut cx = Ctx::new(true);
        let mut sidebar = SidebarRight::new((480.0, 900.0));
        sidebar.tab = 3;
        sidebar.input(Input::Click(ID_POMO_EDIT, Btn::Left), &mut cx);
        let key = |vk, shift| Input::Key { vk, ctrl: false, shift, alt: false };
        for ch in "40".chars() { sidebar.input(Input::Char(ch), &mut cx); }
        sidebar.input(key(0x09, false), &mut cx);
        sidebar.input(Input::Char('0'), &mut cx);
        sidebar.input(key(0x0d, false), &mut cx);
        let edit = sidebar.pomo_edit.as_ref().unwrap();
        assert_eq!(edit.changes(), Err(1));
        assert_eq!(edit.focus, 1);
        assert!(edit.error.contains("60"));
        assert_eq!(cx.cfg.get("timer.focus"), &json!(25));

        sidebar.input(Input::Char('7'), &mut cx);
        sidebar.input(key(0x09, true), &mut cx);
        let edit = sidebar.pomo_edit.as_ref().unwrap();
        assert_eq!(edit.focus, 0);
        assert_eq!(edit.fields[0].selected(), "40");
        assert_eq!(json!(edit.changes().unwrap()), json!({ "focus": 40, "short": 7 }));
        assert!(sidebar.captures_esc());
        sidebar.input(key(0x1b, false), &mut cx);
        assert!(sidebar.pomo_edit.is_none());
        assert_eq!(cx.cfg.get("timer.short"), &json!(5));
    }

    #[test]
    fn pomodoro_changes_preserve_other_settings_and_elapsed_time() {
        use crate::conf::Config;
        let mut cfg = Config::parse(r#"{"timer":{"focus":25.5,"short":9,"extra":true},"userName":"Alex"}"#);
        let mut edit = PomoEdit::new(&cfg);
        edit.fields[1].set("60");
        edit.fields[2].set("120");
        edit.fields[3].set("12");
        let changes = edit.changes().unwrap();
        assert_eq!(json!(&changes), json!({ "short": 60, "long": 120, "cycles": 12 }));
        apply_pomo_changes(&mut cfg.0, &changes);
        assert_eq!(cfg.get("timer.focus"), &json!(25.5));
        assert_eq!(cfg.get("timer.extra"), &json!(true));
        assert_eq!(cfg.str("userName"), "Alex");
        assert_eq!(left_at(&json!({ "phase": "short" }), &cfg, 0.0), 3600.0);
        assert_eq!(left_at(&json!({ "phase": "short", "left": 12.0 }), &cfg, 0.0), 12.0);
        assert_eq!(left_at(&json!({ "phase": "short", "running": true, "endsAt": 5000.0 }), &cfg, 2000.0), 3.0);
    }

    #[test]
    fn focus_expires() {
        assert_eq!(super::focus_id("1000:42", 2000.0), Some("42"));
        assert_eq!(super::focus_id("1000:42", 4500.0), None);
        assert_eq!(super::focus_id("garbage", 0.0), None);
    }

    #[test]
    fn group_top_adds_heights_and_gaps() {
        let h = [50.0, 80.0, 40.0];
        assert_eq!((super::group_top(&h, 0), super::group_top(&h, 1), super::group_top(&h, 2)), (0.0, 56.0, 142.0));
    }
}
