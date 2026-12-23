//! The desktop cards as macOS widgets: small, medium and large tiles. Clicks, typing and drops are the plain card's own.

use super::{converter, coastal::{self, number, tint, Widget, CARD_RADIUS, GAP, PAD, WINDOW_MARGIN}, np, small, Card, IMAGE_CONVERTER, PORTED};
use crate::{
    app::{Action, Ctx},
    conf::Config,
    gfx::{alpha, ico, Align, Canvas, Color, Pixmap, Shape, R},
    hub, macos::{self, font, Look},
    media::{Audio, Media},
    menu::Item,
    proc, ui,
    util::{self, add_days, date_fmt},
    weather::{self, Weather},
};
use serde_json::json;
use windows::Win32::Foundation::SYSTEMTIME;

/// Start of a macOS widget's window and position key. The plain cards keep their own places under their bare ids.
pub const KEY: &str = "coastal-";
const SMALL: f32 = 164.0;
const LARGE: f32 = 2.0 * SMALL + GAP;
/// The smallest space the arranger accepts next to a widget the user placed (snapping leaves 12 to 16).
const NEAR: f32 = 8.0;
const WHITE: Color = 0xFFFFFFFF;
const SOFT: Color = 0xB3FFFFFF;
const ORANGE: Color = 0xFFFF9500;
const GREEN: Color = 0xFF30D158;
const YELLOW: Color = 0xFFFFCC00;
const RED: Color = 0xFFFF453A;
const BLUE: Color = 0xFF0A84FF;
/// A Reminders row, and its add field.
const TASK_H: f32 = 26.0;
/// The Notes widget's yellow band.
const BAND_H: f32 = 34.0;

/// The card a macOS widget key stands for.
pub fn card_of(key: &str) -> Option<&str> { key.strip_prefix(KEY).filter(|id| PORTED.contains(id)) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size { Small, Medium, Large }

impl Size {
    pub const NAMES: [(Size, &'static str, &'static str); 3] = [(Size::Small, "small", "Small"), (Size::Medium, "medium", "Medium"), (Size::Large, "large", "Large")];

    fn tile(self) -> (f32, f32) { match self { Size::Small => (SMALL, SMALL), Size::Medium => (LARGE, SMALL), Size::Large => (LARGE, LARGE) } }
}

/// The sizes a widget comes in, its default first.
pub fn sizes(id: &str) -> &'static [Size] {
    use Size::*;
    match id {
        "weather" | "text" => &[Small, Medium],
        "greet" | "media" | "resources" | "worldclock" => &[Medium, Small],
        "todo" | "notes" => &[Medium, Large],
        "week" => &[Medium],
        "cover" | "lyrics" | IMAGE_CONVERTER => &[Large],
        id if photo(id) => &[Small, Medium, Large],
        _ => &[Small],
    }
}

fn photo(id: &str) -> bool { id == "sticker" || (id != IMAGE_CONVERTER && id.starts_with("image")) }

pub fn size_path(id: &str) -> String { format!("desktop.coastalOptions.sizes.{id}") }

pub fn size_of(cfg: &Config, id: &str) -> Size {
    let (name, all) = (cfg.str(&size_path(id)), sizes(id));
    Size::NAMES.iter().find(|s| s.1 == name && all.contains(&s.0)).map_or(all[0], |s| s.0)
}

fn zoom(cfg: &Config) -> f32 { number(cfg, "widgetSize", 1.0, 0.8, 1.5) }

/// A widget's tile on screen (logical px), without its window's margin.
pub fn tile_size(cfg: &Config, id: &str) -> (f32, f32) {
    let ((w, h), k) = (size_of(cfg, id).tile(), zoom(cfg));
    (w * k, h * k)
}

/// Places for widgets that were never dragged: in list order, each at the first free spot of two-wide columns from the
/// top left of `area`, clear of the ones in `taken`. One the user put near that corner sets where the grid starts.
pub fn arrange(cards: &[(f32, f32)], taken: &[R], area: R, zoom: f32) -> Vec<(f32, f32)> {
    let (cell, gap) = (SMALL * zoom, GAP * zoom);
    let first = taken.iter().filter(|t| (0.0..cell).contains(&(t.x - area.x)) && (0.0..cell).contains(&(t.y - area.y))).min_by(|a, b| a.x.total_cmp(&b.x));
    let (dx, dy) = first.map_or((0.0, 0.0), |t| (t.x - area.x, t.y - area.y));
    let area = R::new(area.x + dx, area.y + dy, area.w - dx, area.h - dy);
    let mut taken = taken.to_vec();
    cards.iter().map(|&(w, h)| {
        let mut rows: Vec<f32> = std::iter::once(area.y).chain(taken.iter().map(|t| t.y + t.h + gap).filter(|y| *y > area.y)).collect();
        rows.sort_by(f32::total_cmp);
        let free = |x: f32, y: f32| x + w <= area.x + area.w && y + h <= area.y + area.h
            && !taken.iter().any(|t| x < t.x + t.w + NEAR && t.x < x + w + NEAR && y < t.y + t.h + NEAR && t.y < y + h + NEAR);
        let columns = (area.w / (2.0 * (cell + gap))).ceil().max(1.0) as usize;
        let spot = (0..columns).find_map(|block| {
            let x = area.x + block as f32 * 2.0 * (cell + gap);
            rows.iter().find_map(|&y| [x, x + cell + gap].into_iter().take(if w > cell + 1.0 { 1 } else { 2 }).find(|&x| free(x, y)).map(|x| (x, y)))
        });
        if spot.is_none() { crate::log::line("desktop widgets: no free place left, a widget opens at the top left"); }
        let (x, y) = spot.unwrap_or((area.x, area.y));
        taken.push(R::new(x, y, w, h));
        (x, y)
    }).collect()
}

/// What the widgets show, so Settings can draw them with made-up data.
pub struct Face<'a> {
    pub cfg: &'a Config,
    pub weather: Option<&'a Weather>,
    pub now: SYSTEMTIME,
    pub night: bool,
    media: Option<Media>,
    /// Used part (0..1) of the processor, memory and disk, and the battery's charge.
    usage: [f32; 3],
    battery: Option<f32>,
    sample: bool,
}

impl<'a> Face<'a> {
    pub fn live(cx: &'a Ctx) -> Face<'a> {
        Face { cfg: &cx.cfg, weather: cx.weather.as_ref(), now: util::now(), night: macos::look(cx).dark, media: np::session(cx).cloned().map(np::sampled),
            usage: [cx.cpu, cx.mem, cx.disk], battery: cx.battery.as_ref().map(|b| b.percent / 100.0), sample: false }
    }

    pub fn sample(cfg: &'a Config, weather: &'a Weather, night: bool) -> Face<'a> {
        Face { cfg, weather: Some(weather), now: coastal::clock_sample(), night, media: Some(sample_media()), usage: super::resource_sample(), battery: None, sample: true }
    }

    fn look(&self) -> Look { if self.night { macos::DARK } else { macos::LIGHT } }
    fn paper(&self) -> Color { if self.night { 0xFF1E1E1F } else { WHITE } }
}

pub fn sample_media() -> Media {
    Media { id: "Music".into(), title: "Sample Song".into(), artist: "Sample Artist".into(), album: String::new(), playing: false, can_prev: true, can_next: true,
        current: true, duration: 214.0, position: 73.0, at: 0.0, snap: (73.0, 0.0), art: None }
}

fn sample_tasks() -> Vec<(String, bool)> { [("Book the train", false), ("Call the bank", false), ("Water the plants", true)].map(|(s, done)| (s.to_string(), done)).into() }

const SAMPLE_NOTE: &str = "Groceries\nOlive oil, bread, tomatoes and a bag of coffee";

/// One line of text in the macOS font.
fn say(c: &mut Canvas, s: &str, r: R, size: f32, weight: u16, col: Color, al: Align) {
    let f = font(c.g, size, weight);
    c.text(s, r, f, col, al);
}

fn tile(c: &mut Canvas, cfg: &Config, card: R, top: Color, bottom: Color) {
    let (opacity, radius) = (number(cfg, "widgetOpacity", 1.0, 0.35, 1.0), number(cfg, "widgetRadius", CARD_RADIUS, 4.0, 32.0));
    c.rect(R::new(card.x, card.y + 1.0, card.w, card.h), radius, 0x26000000);
    let (top, bottom) = (tint(cfg, "widgetTint", top), tint(cfg, "widgetTint", bottom));
    if top == bottom { c.rect(card, radius, alpha(top, opacity)); } else { c.gradient_rect(card, radius, alpha(top, opacity), alpha(bottom, opacity), false); }
}

/// A round button: its glyph, and a wash while the pointer is on it.
fn button(c: &mut Canvas, mid: (f32, f32), size: f32, id: u32, icon: &str, glyph: f32, fill: Color, ink: Color) {
    let r = R::new(mid.0 - size / 2.0, mid.1 - size / 2.0, size, size);
    let over = c.hit(r, id);
    if fill != 0 { c.rect(r, size / 2.0, fill); }
    if over { c.rect(r, size / 2.0, alpha(ink, 0.16)); }
    c.icon(icon, r, ico(glyph, true), ink);
}

fn track(c: &mut Canvas, r: R, part: f32, back: Color, front: Color) {
    let line = R::new(r.x, r.y + (r.h - 5.0) / 2.0, r.w, 5.0);
    c.rect(line, 2.5, back);
    if part > 0.0 { c.rect(R::new(line.x, line.y, (line.w * part.clamp(0.0, 1.0)).max(5.0), line.h), 2.5, front); }
}

/// A clock face of radius `r`. Small faces leave out the minute marks, and the second hand when `second` is None.
fn dial(c: &mut Canvas, (x, y): (f32, f32), r: f32, (hour, minute, second): (f32, f32, Option<f32>), night: bool) {
    let (face, ink) = if night { (0xFF000000, WHITE) } else { (0xFFFFFFFF, 0xFF000000) };
    c.circle(x, y, r, face);
    let at = |turn: f32, len: f32| { let a = turn * std::f32::consts::TAU; (x + len * r * a.sin(), y - len * r * a.cos()) };
    if r > 50.0 {
        for i in 0..60 {
            let t = i as f32 / 60.0;
            c.line(at(t, 0.92), at(t, 0.965), if i % 5 == 0 { 1.6 } else { 0.9 }, alpha(ink, if i % 5 == 0 { 0.9 } else { 0.35 }));
        }
    }
    let size = r * 0.215;
    for n in 1..=12 {
        let (nx, ny) = at(n as f32 / 12.0, 0.76);
        say(c, &n.to_string(), R::new(nx - r * 0.3, ny - r * 0.2, r * 0.6, r * 0.4), size, 600, ink, Align::Center);
    }
    let mut hand = |turn: f32, len: f32| {
        c.line(at(turn, 0.0), at(turn, 0.18), r * 0.03, ink);
        c.line(at(turn, 0.18), at(turn, len), r * 0.07, ink);
    };
    hand((hour % 12.0 + minute / 60.0) / 12.0, 0.50);
    hand((minute + second.unwrap_or(0.0) / 60.0) / 60.0, 0.84);
    c.circle(x, y, r * 0.055, ink);
    if let Some(s) = second {
        c.line(at(s / 60.0 + 0.5, 0.15), at(s / 60.0, 0.88), r * 0.02, ORANGE);
        c.circle(x, y, r * 0.04, ORANGE);
    }
    c.circle(x, y, r * 0.017, face);
}

/// A city of the World Clock: name, hour, minute, the day there and the hours between it and here.
fn city(zone: &str, now: &SYSTEMTIME) -> Option<(String, u16, u16, &'static str, String)> {
    let (there, here) = (util::zone_offset(zone)?, util::local_offset());
    let at = now.wHour as i32 * 60 + now.wMinute as i32 + there - here;
    let day = match at.div_euclid(1440) { -1 => "Yesterday", 1 => "Tomorrow", _ => "Today" };
    let m = at.rem_euclid(1440);
    let diff = ((there - here) as f32 / 15.0).round() / 4.0;
    let diff = format!("{}{diff}{}", if diff < 0.0 { "" } else { "+" }, if diff.abs() == 1.0 { "HR" } else { "HRS" });
    Some((zone.rsplit('/').next().unwrap_or(zone).replace('_', " "), (m / 60) as u16, (m % 60) as u16, day, diff))
}

/// A cover's average color, dark enough for white text on it.
fn cover_color(art: &Pixmap) -> [f32; 3] {
    let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
    for p in art.data().as_chunks::<4>().0.iter().step_by(37) {
        for (s, v) in sum.iter_mut().zip([p[2], p[1], p[0]]) { *s += v as f32 / 255.0; }
        n += 1.0;
    }
    let rgb = sum.map(|s| s / n.max(1.0));
    let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    rgb.map(|v| v * (0.36 / luma.max(0.01)).min(1.0))
}

fn shade(rgb: [f32; 3], by: f32) -> Color { rgb.iter().fold(0xFF, |c, v| (c << 8) | (v * by * 255.0).round().clamp(0.0, 255.0) as u32) }

/// Green, then yellow and red as a part of the PC fills up. A battery warns when it is low instead.
fn level_color(v: f32, battery: bool) -> Color {
    let v = if battery { 1.0 - v } else { v };
    if v >= 0.9 { RED } else if v >= 0.8 { YELLOW } else { GREEN }
}

/// The largest size from 13 to 30 at which `s` fits `r`.
fn text_size(c: &Canvas, s: &str, r: R) -> f32 {
    (13..=30).rev().map(|n| n as f32).find(|&n| c.g.measure_wrapped(s, font(c.g, n, 600), r.w) <= r.h).unwrap_or(13.0)
}

impl Card {
    pub fn mac(id: &str) -> Card { Card { mac: true, ..Card::new(id) } }

    pub(super) fn mac_key(&self, cx: &Ctx) -> String {
        let st = util::now();
        let time = match self.id.as_str() {
            "clock" => st.wHour as u32 * 3600 + st.wMinute as u32 * 60 + st.wSecond as u32,
            "worldclock" => st.wHour as u32 * 60 + st.wMinute as u32,
            _ => st.wHour as u32,
        };
        format!("{}/{}/{time}/{}/{}", st.wMonth, st.wDay, macos::look(cx).dark, self.key_time(cx))
    }

    /// The right-click menu of a macOS widget. An item with no label is a separator.
    pub(super) fn mac_menu(&self, mut items: Vec<Item>, cx: &Ctx) -> Vec<Item> {
        if !items.is_empty() { items.push(Item::new("", "", |_| {})); }
        let (all, now) = (sizes(&self.id), size_of(&cx.cfg, &self.id));
        for (size, value, label) in Size::NAMES.into_iter().filter(|s| all.len() > 1 && all.contains(&s.0)) {
            let (cfg, id) = (Config(cx.cfg.0.clone()), self.id.clone());
            items.push(Item::new(if size == now { "check" } else { "" }, label, move |_| {
                crate::log::line(&format!("desktop card {KEY}{id}: size {value}"));
                std::thread::spawn(move || { proc::bridge(&cfg, "config-set", &[&size_path(&id), &json!(value).to_string()]); }); // reloads config.json
            }));
        }
        if all.len() > 1 { items.push(Item::new("", "", |_| {})); }
        items.push(Item::new("", "Edit Widgets…", |cx| {
            hub::set(crate::settings::GOTO, Some("widgets|Widgets".into()));
            cx.actions.push(Action::open("settings"));
        }));
        let (cfg, id) = (Config(cx.cfg.0.clone()), self.id.clone());
        let rest: Vec<String> = cx.cfg.strs("desktop.widgets").into_iter().filter(|w| *w != id).collect();
        items.push(Item::new("", "Remove Widget", move |_| {
            crate::log::line(&format!("desktop card {KEY}{id}: removed"));
            std::thread::spawn(move || { proc::bridge(&cfg, "config-set", &["desktop.widgets", &json!(rest).to_string()]); });
        }));
        items
    }

    /// Draws the widget in a canvas of its window's size. Everything is laid out at 100% and the canvas is zoomed, so
    /// click spots and scrollbars are scaled back to the window afterwards.
    pub(crate) fn paint_mac(&mut self, c: &mut Canvas, cx: &Ctx, f: &Face) {
        let k = zoom(f.cfg);
        let (hits, bars) = (c.hits.len(), ui::BARS.with(|b| b.borrow().len()));
        c.scale *= k; c.w /= k; c.h /= k;
        let ((w, h), margin) = (size_of(f.cfg, &self.id).tile(), WINDOW_MARGIN / k);
        macos::with_font(c, |c| self.widget(c, cx, f, R::new(margin, margin, w, h)));
        c.scale /= k; c.w *= k; c.h *= k;
        let grow = |r: &mut R| *r = R::new(r.x * k, r.y * k, r.w * k, r.h * k);
        for (r, _) in &mut c.hits[hits..] { grow(r); }
        ui::BARS.with(|b| for bar in &mut b.borrow_mut()[bars..] { grow(&mut bar.track); bar.th *= k; });
    }

    fn widget(&mut self, c: &mut Canvas, cx: &Ctx, f: &Face, card: R) {
        let (look, small_) = (f.look(), card.w == SMALL);
        let id = self.id.clone();
        if let Some(w) = Widget::for_card(&id).filter(|_| small_) { return coastal::draw_widget(c, f.cfg, f.weather, &f.now, f.night, w, card); }
        match id.as_str() {
            "media" | "cover" | "lyrics" => return self.np.widget(c, cx, f, &id, card),
            "weather" => return weather_wide(c, f, card),
            "clock" => {
                tile(c, f.cfg, card, 0xFF1C1C1E, 0xFF1C1C1E);
                let s = &f.now;
                return dial(c, (card.x + card.w / 2.0, card.y + card.h / 2.0), 74.0, (s.wHour as f32, s.wMinute as f32, Some(s.wSecond as f32)), !(6..18).contains(&s.wHour));
            }
            "greet" => return self.contact(c, cx, f, card),
            "notes" => return self.note(c, cx, f, card),
            id if photo(id) => return self.photo(c, f, card),
            _ => tile(c, f.cfg, card, f.paper(), f.paper()),
        }
        let inner = R::new(card.x + PAD, card.y + PAD, card.w - 2.0 * PAD, card.h - 2.0 * PAD);
        match id.as_str() {
            "worldclock" => world_clock(c, f, inner, look),
            "week" => week(c, f, inner, look),
            "resources" => meters(c, f, inner, look),
            "text" => {
                let s = f.cfg.str("desktop.text");
                if s.is_empty() { return say(c, "Add text in Settings", inner, 13.0, 500, look.dim, Align::Center); }
                let size = text_size(c, s, inner);
                let ft = font(c.g, size, 600);
                let h = c.g.measure_wrapped(s, ft, inner.w).min(inner.h);
                c.scissor(inner, |c| c.para(s, R::new(inner.x, inner.y + (inner.h - h) / 2.0, inner.w, h), ft, look.ink, Align::Left));
            }
            "todo" => self.reminders(c, cx, f, inner, look),
            "timer" => timer(c, f, inner, look),
            IMAGE_CONVERTER => if let Some(v) = &self.converter {
                let fill = macos::wash(look, 0.07);
                v.draw(c, &converter::Colors { fg: look.ink, muted: look.dim, drop: fill, hover: macos::wash(look, 0.14), button: fill, on: look.accent, on_ink: WHITE, error: RED },
                    R::new(card.x + 4.0, card.y + 4.0, card.w - 8.0, card.h - 8.0));
            },
            _ => {}
        }
    }

    fn contact(&mut self, c: &mut Canvas, cx: &Ctx, f: &Face, card: R) {
        let look = f.look();
        tile(c, f.cfg, card, f.paper(), f.paper());
        let name = [f.cfg.str("userName").to_string(), cx.host.clone()].into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| "there".into());
        let (text, sub, show_date, file, shape) = super::greet_conf(f.cfg);
        let shape = if shape.is_empty() { Shape::Circle } else { Shape::parse(&shape) };
        let wide = card.w > SMALL;
        let side = if wide { 96.0 } else { 60.0 };
        let av = R::new(card.x + PAD, if wide { card.y + (card.h - side) / 2.0 } else { card.y + PAD }, side, side);
        let scale = c.scale;
        if file.is_empty() || !self.shaped_picture(c, &file, shape, av, scale) {
            if let Some(p) = shape.path(av) { c.fill_path(&p, 0xFF8E8E93); }
            say(c, &name.chars().next().map(|ch| ch.to_uppercase().collect::<String>()).unwrap_or_default(), av, side * 0.44, 500, WHITE, Align::Center);
        }
        let fill = |s: &str| s.replace("{name}", &name);
        let hello = fill(if text.is_empty() { "Hi, {name}!" } else { &text });
        let line = if sub.is_empty() { super::greeting(f.now.wHour).to_string() } else { fill(&sub) };
        let date = date_fmt(&f.now, "dddd, MMMM d");
        if wide {
            let x = av.x + side + PAD;
            let w = card.x + card.w - PAD - x;
            let mut y = card.y + (card.h - if show_date { 70.0 } else { 50.0 }) / 2.0;
            for (s, h, size, weight, col) in [(&hello, 28.0, 21.0, 700, look.ink), (&line, 22.0, 15.0, 500, look.ink), (&date, 20.0, 13.0, 400, look.dim)].into_iter().take(if show_date { 3 } else { 2 }) {
                say(c, s, R::new(x, y, w, h), size, weight, col, Align::Left);
                y += h;
            }
        } else {
            let (x, w, y) = (card.x + PAD, card.w - 2.0 * PAD, card.y + card.h - PAD);
            say(c, &hello, R::new(x, y - 54.0, w, 20.0), 15.0, 700, look.ink, Align::Left);
            say(c, &line, R::new(x, y - 34.0, w, 17.0), 12.0, 500, look.ink, Align::Left);
            if show_date { say(c, &date_fmt(&f.now, "ddd, MMM d"), R::new(x, y - 17.0, w, 17.0), 12.0, 400, look.dim, Align::Left); }
        }
    }

    fn photo(&mut self, c: &mut Canvas, f: &Face, card: R) {
        let file = super::image_conf(f.cfg, &self.id).2;
        let (pw, ph) = ((card.w * c.scale).round() as u32, (card.h * c.scale).round() as u32);
        let picture = if file.is_empty() { None } else { self.picture_wh(c.g, &file, pw, ph) };
        tile(c, f.cfg, card, f.paper(), f.paper());
        if let Some(p) = picture {
            let (radius, opacity) = (number(f.cfg, "widgetRadius", CARD_RADIUS, 4.0, 32.0), number(f.cfg, "widgetOpacity", 1.0, 0.35, 1.0));
            return c.clip_round(card, radius, |c| c.image(&p, card, opacity));
        }
        let look = f.look();
        let (mid, w) = (card.y + card.h / 2.0, card.w - 2.0 * PAD);
        c.icon("photo_library", R::new(card.x, mid - 38.0, card.w, 34.0), ico(30.0, true), look.dim);
        let hint = if file.is_empty() { "Choose a picture in Settings" } else { "The picture could not be opened" };
        let ft = font(c.g, 12.0, 500);
        c.para(hint, R::new(card.x + PAD, mid + 4.0, w, 34.0), ft, look.dim, Align::Center);
    }

    fn note(&mut self, c: &mut Canvas, cx: &Ctx, f: &Face, card: R) {
        let look = f.look();
        tile(c, f.cfg, card, f.paper(), f.paper());
        let radius = number(f.cfg, "widgetRadius", CARD_RADIUS, 4.0, 32.0);
        let band = R::new(card.x, card.y, card.w, BAND_H);
        c.clip_round(card, radius, |c| c.gradient_rect(band, 0.0, 0xFFFFD84D, 0xFFFFC61A, false));
        c.icon("folder", R::new(card.x + PAD, band.y, 18.0, BAND_H), ico(17.0, true), WHITE);
        say(c, "Notes", R::new(card.x + PAD + 24.0, band.y, card.w - 2.0 * PAD - 24.0, BAND_H), 14.0, 700, WHITE, Align::Left);
        let r = R::new(card.x + PAD, card.y + BAND_H + 10.0, card.w - 2.0 * PAD, card.h - BAND_H - 10.0 - 12.0);
        let ft = font(c.g, 13.0, 400);
        if f.sample { return c.para(SAMPLE_NOTE, r, ft, look.ink, Align::Left); }
        if let Some(n) = &mut self.notes { n.body(c, cx, r, ft, [look.ink, look.dim, 0xFFE0A800]); }
    }

    fn reminders(&mut self, c: &mut Canvas, cx: &Ctx, f: &Face, r: R, look: Look) {
        let list = if f.sample { sample_tasks() } else { small::todo_list() };
        let left = list.iter().filter(|t| !t.1).count().to_string();
        // medium: the count beside the list. Large: above it.
        let side = 84.0;
        let body = if r.h > SMALL { R::new(r.x, r.y + 44.0, r.w, r.h - 44.0) } else { R::new(r.x + side + PAD, r.y, r.w - side - PAD, r.h) };
        c.circle(r.x + 14.0, r.y + 14.0, 14.0, BLUE);
        c.icon("format_list_bulleted", R::new(r.x, r.y, 28.0, 28.0), ico(17.0, true), WHITE);
        if r.h > SMALL {
            say(c, "Reminders", R::new(r.x + 38.0, r.y, r.w - 90.0, 28.0), 17.0, 700, BLUE, Align::Left);
            say(c, &left, R::new(r.x + r.w - 50.0, r.y, 50.0, 28.0), 20.0, 700, look.ink, Align::Right);
        } else {
            say(c, &left, R::new(r.x, r.y + r.h - 56.0, side, 34.0), 28.0, 700, look.ink, Align::Left);
            say(c, "Reminders", R::new(r.x, r.y + r.h - 20.0, side + 8.0, 20.0), 14.0, 700, BLUE, Align::Left);
        }
        let rows = R::new(body.x, body.y, body.w, body.h - TASK_H - 4.0);
        self.todo.list(c, cx, rows, TASK_H, &list, [look.ink, look.dim, look.line, BLUE]);
        let ft = font(c.g, 13.0, 400);
        self.todo.field(c, R::new(body.x, body.y + body.h - TASK_H, body.w, TASK_H), ft, [look.ink, look.dim, BLUE]);
    }
}

fn weather_wide(c: &mut Canvas, f: &Face, card: R) {
    let (top, bottom) = coastal::sky(f.night);
    tile(c, f.cfg, card, top, bottom);
    let (x, y, w) = (card.x + PAD, card.y + PAD, card.w - 2.0 * PAD);
    let Some(info) = f.weather else {
        say(c, "Weather", R::new(x, y - 2.0, w, 20.0), 15.0, 600, WHITE, Align::Left);
        return say(c, "Unavailable", R::new(x, y + 22.0, w, 20.0), 13.0, 400, SOFT, Align::Left);
    };
    let unit = f.cfg.str("tempUnit");
    let deg = |v: f64| format!("{}\u{b0}", weather::degrees(v, unit));
    say(c, if info.city.is_empty() { "Weather" } else { &info.city }, R::new(x, y - 2.0, w * 0.6, 20.0), 15.0, 600, WHITE, Align::Left);
    say(c, &deg(info.celsius), R::new(x, y + 16.0, w * 0.5, 46.0), 40.0, 300, WHITE, Align::Left);
    c.icon(weather::icon(info.status), R::new(x + w - 22.0, y - 3.0, 22.0, 22.0), ico(20.0, true), coastal::sun(info.status));
    say(c, coastal::condition(info.status), R::new(x + w * 0.5, y + 22.0, w * 0.5, 18.0), 13.0, 500, WHITE, Align::Right);
    if let Some((hi, lo)) = coastal::high_low(info, &coastal::iso_date(&f.now)) {
        say(c, &format!("H:{} L:{}", deg(hi), deg(lo)), R::new(x + w * 0.5, y + 41.0, w * 0.5, 18.0), 13.0, 500, SOFT, Align::Right);
    }
    let from = format!("{}T{:02}", coastal::iso_date(&f.now), f.now.wHour);
    let col = w / 6.0;
    let h24 = f.cfg.get("use24h").as_bool() != Some(false);
    for (i, h) in info.hourly.iter().filter(|h| h.time.as_str() >= from.as_str()).take(6).enumerate() {
        let hour: u16 = h.time.get(11..13).and_then(|s| s.parse().ok()).unwrap_or(0);
        let label = if i == 0 { "Now".to_string() } else if h24 { format!("{hour:02}") } else { format!("{}{}", if hour % 12 == 0 { 12 } else { hour % 12 }, if hour < 12 { "AM" } else { "PM" }) };
        let x = x + i as f32 * col;
        say(c, &label, R::new(x, y + 72.0, col, 16.0), 11.0, 600, SOFT, Align::Center);
        c.icon(weather::icon(h.status), R::new(x, y + 90.0, col, 22.0), ico(18.0, true), coastal::sun(h.status));
        say(c, &deg(h.celsius), R::new(x, y + 114.0, col, 18.0), 13.0, 600, WHITE, Align::Center);
    }
}

fn world_clock(c: &mut Canvas, f: &Face, r: R, look: Look) {
    let zones = f.cfg.strs("desktop.worldClocks");
    let cities: Vec<_> = zones.iter().filter_map(|z| city(z, &f.now)).take(if r.w < SMALL { 1 } else { 4 }).collect();
    if cities.is_empty() { return say(c, "Add a city in Settings", r, 13.0, 500, look.dim, Align::Center); }
    let col = r.w / cities.len() as f32;
    for (i, (name, h, m, day, diff)) in cities.into_iter().enumerate() {
        let (x, night) = (r.x + i as f32 * col, !(6..18).contains(&h));
        let mid = (x + col / 2.0, r.y + 35.0);
        if night == f.night { c.circle(mid.0, mid.1, 36.0, look.tile); } // black on dark, or white on white: a rim keeps the face visible
        dial(c, mid, 34.0, (h as f32, m as f32, None), night);
        say(c, &name, R::new(x, r.y + 80.0, col, 18.0), 13.0, 600, look.ink, Align::Center);
        say(c, day, R::new(x, r.y + 98.0, col, 16.0), 11.0, 400, look.dim, Align::Center);
        say(c, &diff, R::new(x, r.y + 114.0, col, 16.0), 11.0, 400, look.dim, Align::Center);
    }
}

fn week(c: &mut Canvas, f: &Face, r: R, look: Look) {
    let red = if f.night { RED } else { 0xFFFF3B30 };
    say(c, &date_fmt(&f.now, "dddd").to_uppercase(), R::new(r.x, r.y - 2.0, r.w * 0.6, 16.0), 11.0, 700, red, Align::Left);
    say(c, &date_fmt(&f.now, "MMMM yyyy"), R::new(r.x + r.w * 0.4, r.y - 2.0, r.w * 0.6, 16.0), 11.0, 600, look.dim, Align::Right);
    say(c, &f.now.wDay.to_string(), R::new(r.x, r.y + 14.0, r.w, 44.0), 36.0, 400, look.ink, Align::Left);
    let (col, first) = (r.w / 7.0, add_days(&f.now, -(f.now.wDayOfWeek as i64)));
    for (i, name) in ["S", "M", "T", "W", "T", "F", "S"].into_iter().enumerate() {
        let (x, day) = (r.x + i as f32 * col, add_days(&first, i as i64));
        let (today, off) = (day.wDay == f.now.wDay, matches!(i, 0 | 6));
        say(c, name, R::new(x, r.y + 72.0, col, 18.0), 11.0, 600, if off { look.dim } else { look.ink }, Align::Center);
        if today { c.circle(x + col / 2.0, r.y + 108.0, 15.0, red); }
        say(c, &day.wDay.to_string(), R::new(x, r.y + 95.0, col, 26.0), 16.0, if today { 700 } else { 500 }, if today { WHITE } else if off { look.dim } else { look.ink }, Align::Center);
    }
}

/// The Batteries widget, showing the PC: rings for processor, memory, disk and a laptop's battery.
fn meters(c: &mut Canvas, f: &Face, r: R, look: Look) {
    let parts = [("memory", "CPU", Some(f.usage[0]), false), ("memory_alt", "Memory", Some(f.usage[1]), false), ("hard_drive", "Disk", Some(f.usage[2]), false), ("battery_full", "Battery", f.battery, true)];
    let small_ = r.w < SMALL;
    let shown = if small_ || f.battery.is_some() { 4 } else { 3 };
    for (i, (icon, name, value, battery)) in parts.into_iter().take(shown).enumerate() {
        let (cell, ring) = if small_ { (R::new(r.x + (i % 2) as f32 * r.w / 2.0, r.y + (i / 2) as f32 * r.h / 2.0, r.w / 2.0, r.h / 2.0), 26.0) }
            else { (R::new(r.x + i as f32 * r.w / shown as f32, r.y, r.w / shown as f32, r.h), 33.0) };
        let mid = (cell.x + cell.w / 2.0, if small_ { cell.y + cell.h / 2.0 } else { cell.y + 36.0 });
        c.arc(mid.0, mid.1, ring, 1.0, 6.0, look.tile);
        let Some(v) = value else { continue }; // macOS leaves the ring of a missing device empty
        if v > 0.0 { c.arc(mid.0, mid.1, ring, v.clamp(0.01, 1.0), 6.0, level_color(v, battery)); }
        let percent = format!("{:.0}%", v * 100.0);
        if small_ {
            c.icon(icon, R::new(cell.x, mid.1 - 17.0, cell.w, 18.0), ico(16.0, true), look.ink);
            say(c, &percent, R::new(cell.x, mid.1 + 1.0, cell.w, 15.0), 11.0, 600, look.ink, Align::Center);
        } else {
            c.icon(icon, R::new(cell.x, mid.1 - 16.0, cell.w, 32.0), ico(26.0, true), look.ink);
            say(c, &percent, R::new(cell.x, r.y + 82.0, cell.w, 28.0), 20.0, 500, look.ink, Align::Center);
            say(c, name, R::new(cell.x, r.y + 112.0, cell.w, 17.0), 12.0, 500, look.dim, Align::Center);
        }
    }
}

fn timer(c: &mut Canvas, f: &Face, r: R, look: Look) {
    let s = if f.sample { json!({ "phase": "focus" }) } else { hub::timer() };
    let running = s["running"].as_bool() == Some(true);
    let watch = !running && s["sw"]["running"].as_bool() == Some(true);
    let time = hub::clock(if watch { hub::sw_elapsed(&s) } else { hub::left(&s, f.cfg) });
    let name = if watch { "Stopwatch" } else { small::phase_name(s["phase"].as_str().unwrap_or("focus")) };
    c.icon("timer", R::new(r.x - 2.0, r.y - 1.0, 20.0, 20.0), ico(18.0, true), ORANGE);
    say(c, name, R::new(r.x + 22.0, r.y - 1.0, r.w - 22.0, 20.0), 13.0, 600, ORANGE, Align::Left);
    say(c, &time, R::new(r.x, r.y + 28.0, r.w, 48.0), if time.len() > 5 { 30.0 } else { 42.0 }, 300, look.ink, Align::Left);
    let going = watch || running;
    let col = if going { ORANGE } else { GREEN };
    button(c, (r.x + 20.0, r.y + r.h - 20.0), 40.0, small::GO, if going { "pause" } else { "play_arrow" }, 24.0, alpha(col, 0.22), col);
}

impl np::Np {
    fn widget(&mut self, c: &mut Canvas, cx: &Ctx, f: &Face, id: &str, card: R) {
        use np::{MUTE, NEXT, PP, PREV, SEEK, VOL};
        self.anim = 0;
        let look = f.look();
        let side = match id { "cover" => 156.0, "lyrics" => 44.0, _ if card.w > SMALL => 132.0, _ => 68.0 };
        let art = R::new(if id == "cover" { card.x + (card.w - side) / 2.0 } else { card.x + PAD }, card.y + PAD, side, side);
        let picture = f.media.as_ref().and_then(|m| self.art_for(c.g, m, (side * c.scale).round() as u32).cloned());
        let color = picture.as_ref().map_or([0.62, 0.13, 0.22], cover_color);
        let (ink, soft) = if f.media.is_some() { (WHITE, SOFT) } else { (look.ink, look.dim) };
        if f.media.is_some() { tile(c, f.cfg, card, shade(color, 1.15), shade(color, 0.7)); } else { tile(c, f.cfg, card, f.paper(), f.paper()); }
        let radius = if side > 100.0 { 9.0 } else { 7.0 };
        match &picture {
            Some(p) => { c.shadow(3.0, 10.0, 0.3, |c, col| if let Some(col) = col { c.rect(art, radius, col) }); c.clip_round(art, radius, |c| c.image(p, art, 1.0)); }
            None => { c.rect(art, radius, alpha(ink, 0.14)); c.icon("music_note", art, ico(side * 0.5, true), alpha(ink, 0.6)); }
        }
        let (right, bottom) = (card.x + card.w - PAD, card.y + card.h - PAD);
        let Some(m) = &f.media else {
            let r = match id {
                "cover" => R::new(card.x + PAD, art.y + side + 10.0, card.w - 2.0 * PAD, 22.0),
                _ if side == 68.0 => R::new(art.x, bottom - 20.0, right - art.x, 20.0),
                _ => R::new(art.x + side + PAD, art.y + (side - 22.0) / 2.0, right - art.x - side - PAD, 22.0),
            };
            return say(c, "Not Playing", r, 14.0, 600, soft, if id == "cover" { Align::Center } else { Align::Left });
        };
        let pos = if f.sample { m.position } else { m.now() };
        let play = if m.playing { "pause" } else { "play_arrow" };
        let progress = self.scrub.get().unwrap_or_else(|| if m.duration > 0.0 { (pos / m.duration) as f32 } else { 0.0 });
        if m.playing && id != "lyrics" && card.w > SMALL { self.anim = 1000; } // the time counts in seconds
        // title and artist, the seek bar with its times, and the three buttons
        let mut player = |c: &mut Canvas, x: f32, y: f32, w: f32, al: Align, [seek, times, keys]: [f32; 3]| {
            say(c, &m.title, R::new(x, y, w, 20.0), 15.0, 600, ink, al);
            say(c, &m.artist, R::new(x, y + 20.0, w, 18.0), 13.0, 400, soft, al);
            self.seek = R::new(x, y + seek, w, 14.0);
            track(c, self.seek, progress, alpha(ink, 0.25), alpha(ink, 0.9));
            c.hit(self.seek, SEEK);
            say(c, &np::fmt_time(pos), R::new(x, y + times, w / 2.0, 14.0), 10.0, 500, soft, Align::Left);
            say(c, &np::fmt_time(m.duration), R::new(x + w / 2.0, y + times, w / 2.0, 14.0), 10.0, 500, soft, Align::Right);
            let mid = x + w / 2.0;
            button(c, (mid - 50.0, y + keys), 34.0, PREV, "fast_rewind", 26.0, 0, ink);
            button(c, (mid, y + keys), 40.0, PP, play, 34.0, 0, ink);
            button(c, (mid + 50.0, y + keys), 34.0, NEXT, "fast_forward", 26.0, 0, ink);
        };
        match id {
            "media" if card.w == SMALL => {
                button(c, (right - 18.0, art.y + 18.0), 36.0, PP, play, 24.0, alpha(ink, 0.18), ink);
                say(c, &m.title, R::new(art.x, bottom - 40.0, right - art.x, 20.0), 14.0, 600, ink, Align::Left);
                say(c, &m.artist, R::new(art.x, bottom - 20.0, right - art.x, 18.0), 12.0, 400, soft, Align::Left);
            }
            "media" => { let x = art.x + side + PAD; player(c, x, art.y, right - x, Align::Left, [52.0, 68.0, 110.0]); }
            "cover" => {
                player(c, card.x + PAD, art.y + side + 8.0, card.w - 2.0 * PAD, Align::Center, [42.0, 56.0, 92.0]);
                if !f.sample { self.poll_mixer(cx); }
                let (level, muted, _) = if f.sample { (62.0, false, false) } else { self.volume(cx).unwrap_or((0.0, true, false)) };
                let v = self.drag_v.unwrap_or(if muted { 0.0 } else { level.round() });
                let y = bottom - 24.0;
                let audio = Audio { volume: v, muted: muted && self.drag_v.is_none(), mic_muted: None, mic_volume: None };
                button(c, (card.x + PAD + 12.0, y + 12.0), 24.0, MUTE, crate::bar::volume_icon(Some(&audio)), 17.0, 0, ink);
                c.icon("volume_up", R::new(right - 24.0, y, 24.0, 24.0), ico(17.0, true), soft);
                self.vol = R::new(card.x + PAD + 32.0, y, card.w - 2.0 * PAD - 64.0, 24.0);
                track(c, self.vol, v / 100.0, alpha(ink, 0.25), alpha(ink, 0.9));
                c.hit(self.vol, VOL);
            }
            _ => {
                let x = art.x + side + 12.0;
                say(c, &m.title, R::new(x, art.y + 2.0, right - x - 46.0, 20.0), 15.0, 600, ink, Align::Left);
                say(c, &m.artist, R::new(x, art.y + 22.0, right - x - 46.0, 18.0), 13.0, 400, soft, Align::Left);
                button(c, (right - 18.0, art.y + side / 2.0), 36.0, PP, play, 24.0, alpha(ink, 0.18), ink);
                let r = R::new(art.x, art.y + side + 14.0, right - art.x, bottom - art.y - side - 14.0);
                let words = if f.sample { Some(np::sample_lyrics()) } else { self.lyr_state(cx, m) };
                match words {
                    Some(words) => self.paint_lyr(c, cx, r, Some(&words), pos, m.playing, ink, false, 17.0),
                    None => say(c, "Lyrics are off in Settings", r, 13.0, 500, soft, Align::Center),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: R = R { x: 16.0, y: 47.0, w: 1888.0, h: 940.0 };

    #[test]
    fn every_card_has_a_macos_widget_with_a_saved_key_of_its_own() {
        for id in PORTED {
            assert_eq!(card_of(&format!("{KEY}{id}")), Some(*id));
            assert!(card_of(id).is_none(), "{id}");
            assert!(!sizes(id).is_empty());
        }
        assert!(card_of("coastal-wallpaper").is_none());
        assert_eq!(sizes(IMAGE_CONVERTER), [Size::Large], "the converter is not a photo");
    }

    #[test]
    fn saved_sizes_start_at_each_widgets_default() {
        let cfg = Config::parse("");
        for id in PORTED.iter().filter(|id| sizes(id).len() > 1) {
            let name = Size::NAMES.iter().find(|s| s.0 == sizes(id)[0]).unwrap().1;
            assert_eq!(cfg.str(&size_path(id)), name, "{id}"); // the Settings control shows what the desktop draws
        }
    }

    #[test]
    fn a_widget_only_takes_sizes_it_comes_in() {
        let cfg = Config::parse(r#"{"desktop":{"coastalOptions":{"widgetSize":1.5,"sizes":{"greet":"small","week":"small","image1":"large","text":"big"}}}}"#);
        assert_eq!(size_of(&cfg, "greet"), Size::Small);
        assert_eq!(size_of(&cfg, "week"), Size::Medium);
        assert_eq!(size_of(&cfg, "text"), Size::Small);
        assert_eq!(size_of(&cfg, "media"), Size::Medium);
        assert_eq!(tile_size(&cfg, "image1"), (516.0, 516.0));
        assert_eq!(LARGE, 344.0);
    }

    #[test]
    fn widgets_fill_two_wide_columns_in_order() {
        let (s, m) = ((164.0, 164.0), (344.0, 164.0));
        assert_eq!(arrange(&[s, m, s], &[], AREA, 1.0), [(16.0, 47.0), (16.0, 227.0), (196.0, 47.0)], "a small one fills the hole beside the first");
        // five rows fit, the sixth starts the next pair of columns
        let spots = arrange(&[m; 6], &[], AREA, 1.0);
        assert_eq!((spots[4], spots[5]), ((16.0, 767.0), (376.0, 47.0)));
    }

    #[test]
    fn widgets_never_cover_one_the_user_placed() {
        let taken = [R::new(20.0, 114.0, 164.0, 164.0), R::new(196.0, 114.0, 164.0, 164.0)];
        let cards = [(164.0, 164.0), (344.0, 164.0), (344.0, 164.0), (344.0, 164.0), (164.0, 164.0)];
        let spots = arrange(&cards, &taken, AREA, 1.0);
        assert_eq!(spots[0], (20.0, 294.0), "in line with the one near the corner");
        assert_eq!(spots[3], (380.0, 114.0), "the next columns start at its height");
        let all: Vec<R> = spots.iter().zip(cards).map(|(p, s)| R::new(p.0, p.1, s.0, s.1)).chain(taken).collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] { assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y, "overlap"); }
        }
        assert_eq!(arrange(&[(3000.0, 10.0)], &[], AREA, 1.0), [(16.0, 47.0)], "one that fits nowhere still opens");
    }

    #[test]
    fn rings_warn_when_the_pc_is_full_or_the_battery_is_empty() {
        assert_eq!([0.5, 0.85, 0.95].map(|v| level_color(v, false)), [GREEN, YELLOW, RED]);
        assert_eq!([0.5, 0.05].map(|v| level_color(v, true)), [GREEN, RED]);
    }

    #[test]
    fn a_bright_cover_is_darkened_for_white_text() {
        let mut art = Pixmap::new(40, 40).unwrap();
        art.fill(tiny_skia::Color::WHITE);
        assert!(cover_color(&art)[1] < 0.4);
        art.fill(tiny_skia::Color::from_rgba8(20, 10, 60, 255)); // stored as BGR
        assert!((cover_color(&art)[0] - 60.0 / 255.0).abs() < 0.01, "a dark one stays as it is");
        assert_eq!(shade([1.0, 0.5, 0.0], 1.0), 0xFFFF8000);
    }

    #[test]
    fn a_city_can_already_be_in_tomorrow() {
        let here = util::local_offset();
        let late = SYSTEMTIME { wHour: 23, wMinute: 50, ..coastal::clock_sample() };
        let (name, _, _, day, diff) = city("Pacific/Kiritimati", &late).unwrap(); // UTC+14
        assert_eq!(name, "Kiritimati");
        if here < 14 * 60 { assert_eq!(day, "Tomorrow"); assert!(diff.starts_with('+')); }
        assert!(city("Nowhere/None", &late).is_none());
    }

    #[test]
    fn the_right_click_menu_ticks_the_current_size() {
        let mut cx = Ctx::new(false);
        cx.cfg = Config::parse(r#"{"desktop":{"coastal":true,"coastalOptions":{"sizes":{"media":"small"}}}}"#);
        let labels = |id: &str, cx: &Ctx| Card::mac(id).mac_menu(vec![], cx).iter().map(|i| format!("{}{}", if i.icon == "check" { "*" } else { "" }, i.label)).collect::<Vec<_>>();
        assert_eq!(labels("media", &cx), ["*Small", "Medium", "", "Edit Widgets…", "Remove Widget"]);
        assert_eq!(labels("clock", &cx), ["Edit Widgets…", "Remove Widget"], "one size needs no choice");
    }
}
