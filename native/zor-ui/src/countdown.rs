//! A one-shot timer shared by both island panels and the bar.

use std::{
    sync::mpsc::{self, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};

use crate::{
    app::Ctx,
    gfx::{alpha, ico, txt, Align, Canvas, Font, Gfx, R},
    tokens as tk, ui,
    win::{Btn, Input, Phase},
};

const DEFAULT_SECONDS: u64 = 5 * 60;
const MAX_SECONDS: u64 = 99 * 3600 + 59 * 60 + 59;
pub const FIELD: u32 = 42;
const PRIMARY: u32 = 43;
const RESET: u32 = 44;
/// The one-click durations under a timer that is ready, in minutes. Hit ids PRESET + index.
const PRESETS: [(u64, &str); 6] = [(1, "1 min"), (5, "5 min"), (10, "10 min"), (15, "15 min"), (30, "30 min"), (60, "1 hr")];
const PRESET: u32 = 50;
/// A preset is never narrower than this (fewer show in a narrow panel) or wider than PRESET_MAX_W.
const PRESET_MIN_W: f32 = 56.0;
const PRESET_MAX_W: f32 = 80.0;
/// The widest the duration field gets: room for "99:59:59". It is otherwise as wide as its text.
const FIELD_W: f32 = 176.0;
/// Room after the last digit for the caret.
const CARET_ROOM: f32 = 4.0;

// ---- the row every timer of the island is drawn as: ring, title, time and note, round buttons ----
pub const FACE_H: f32 = TITLE_H + TIME_H + NOTE_H + 2.0 * tk::SP_XS;
const RING: f32 = 76.0;
const RING_W: f32 = 5.0;
/// Below this width the ring gives its place to the time.
const RING_MIN_W: f32 = 320.0;
const TITLE_H: f32 = 18.0;
const TIME_H: f32 = 42.0;
const TIME_FONT: f32 = 32.0;
const NOTE_H: f32 = 20.0;

pub fn height(active: bool) -> f32 { FACE_H + if active { 0.0 } else { tk::SP_M + tk::CHIP_H } }

/// One timer as the island shows it. `left` is the part of the ring that is lit, 0-1.
pub struct Face<'a> { pub icon: &'a str, pub title: &'a str, pub time: &'a str, pub note: &'a str, pub left: f32, pub live: bool }

/// "Ends at 14:05": the time of day `left` seconds from now.
pub fn ends_at(cx: &Ctx, left: f64) -> String {
    let end = crate::island::add_secs(&crate::util::now(), left.ceil() as i64);
    format!("Ends at {}", crate::util::clock(end.wHour, end.wMinute, cx.cfg.get("use24h").as_bool() != Some(false)))
}

/// The time's font: smaller when the full size does not fit `w`.
fn time_font(g: &Gfx, text: &str, w: f32) -> Font {
    let full = txt(TIME_FONT, 500);
    let need = g.measure(&digits_as_zero(text), full).0;
    if need <= w { full } else { txt((TIME_FONT * w / need).floor().max(18.0), 500) }
}

/// Draws `f` across `r` (FACE_H tall). `buttons`: hit id and icon, the last one filled. Returns where the time goes, empty
/// when `f.time` is empty (the duration field takes its place).
pub fn face(c: &mut Canvas, cx: &Ctx, r: R, f: &Face, buttons: &[(u32, &str)], focus: Option<u32>) -> R {
    let t = &cx.theme;
    let mut x = r.x;
    if r.w >= RING_MIN_W {
        let (mx, my, rad) = (x + RING / 2.0, r.y + r.h / 2.0, (RING - RING_W) / 2.0);
        c.arc(mx, my, rad, 1.0, RING_W, alpha(t.c("onSurface"), 0.14));
        let ink = if f.live { ui::accent(cx) } else { t.c("onSurfaceVariant") };
        c.arc(mx, my, rad, f.left, RING_W, ink);
        c.icon(f.icon, R::new(x, r.y, RING, r.h), ico(28.0, true), ink);
        x += RING + tk::SP_L;
    }
    let side = tk::TRANSPORT_BTN;
    let mut bx = r.x + r.w - side;
    for (i, &(id, icon)) in buttons.iter().rev().enumerate() {
        let b = R::new(bx, r.y + (r.h - side) / 2.0, side, side);
        if i > 0 { c.rect(b, side / 2.0, t.c(tk::CONTROL_SURFACE)); }
        ui::icon_btn(c, cx, b, id, icon, if i == 0 { ui::IconKind::Filled } else { ui::IconKind::Plain }, 24.0, true);
        if focus == Some(id) { c.outline(R::new(b.x - 2.0, b.y - 2.0, b.w + 4.0, b.h + 4.0), side / 2.0 + 2.0, 1.5, t.c("primary")); }
        bx -= side + tk::SP_S;
    }
    let w = (bx + side - tk::SP_XS - x).max(1.0);
    let muted = t.c("onSurfaceVariant");
    // with no note, the title and the time sit in the middle of the row
    let top = r.y + if f.note.is_empty() && !f.time.is_empty() { (NOTE_H + tk::SP_XS) / 2.0 } else { 0.0 };
    c.text(f.title, R::new(x, top, w, TITLE_H), txt(13.0, 600), muted, Align::Left);
    let time = R::new(x, top + TITLE_H + tk::SP_XS, w, TIME_H);
    if !f.time.is_empty() {
        let font = time_font(c.g, f.time, w);
        c.text(f.time, time, font, t.c("onSurface"), Align::Left);
    }
    c.text(f.note, R::new(x, time.y + time.h + tk::SP_XS, w, NOTE_H), txt(12.0, 400), muted, Align::Left);
    time
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ready,
    Running(Instant),
    Paused(Duration),
    Finished,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Countdown {
    duration: Duration,
    state: State,
}

impl Default for Countdown {
    fn default() -> Self {
        Self { duration: Duration::from_secs(DEFAULT_SECONDS), state: State::Ready }
    }
}

impl Countdown {
    pub fn active(&self) -> bool { self.state != State::Ready }

    pub fn deadline(&self) -> Option<Instant> {
        match self.state { State::Running(deadline) => Some(deadline), _ => None }
    }

    fn start(&mut self, duration: Duration, now: Instant) {
        self.duration = duration;
        self.state = State::Running(now + duration);
        crate::log::line(&format!("island timer: started for {} s", duration.as_secs()));
    }

    fn toggle(&mut self, now: Instant) {
        match self.state {
            State::Running(deadline) if now < deadline => {
                let left = deadline - now;
                self.state = State::Paused(left);
                crate::log::line(&format!("island timer: paused with {} ms left", left.as_millis()));
            }
            State::Paused(left) => {
                self.state = State::Running(now + left);
                crate::log::line(&format!("island timer: resumed with {} ms left", left.as_millis()));
            }
            State::Running(_) => crate::log::line("island timer: deadline reached before pause"),
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.state = State::Ready;
        crate::log::line("island timer: reset");
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        if !matches!(self.state, State::Running(deadline) if now >= deadline) { return false; }
        self.state = State::Finished;
        crate::log::line("island timer: finished");
        true
    }

    fn left(&self, now: Instant) -> Duration {
        match self.state {
            State::Ready => self.duration,
            State::Running(deadline) => deadline.saturating_duration_since(now),
            State::Paused(left) => left,
            State::Finished => Duration::ZERO,
        }
    }

    fn display(&self, now: Instant) -> String { crate::hub::clock(self.left(now).as_secs_f64().ceil()) }

    pub fn chip(&self, now: Instant) -> Option<(bool, &'static str, String)> {
        match self.state {
            State::Ready => None,
            State::Running(_) => Some((false, "timer", self.display(now))),
            State::Paused(_) => Some((false, "pause", format!("{} paused", self.display(now)))),
            State::Finished => Some((true, "alarm", "Timer done".into())),
        }
    }
}

/// Wakes the app at the current deadline even when Windows defers its periodic UI timer.
/// One worker handles replacements and pauses without keeping older countdowns alive.
pub fn alarm(mut elapsed: impl FnMut() + Send + 'static) -> std::io::Result<Sender<Option<Instant>>> {
    let (tx, rx) = mpsc::channel::<Option<Instant>>();
    std::thread::Builder::new().name("countdown-alarm".into()).spawn(move || {
        let mut deadline: Option<Instant> = None;
        loop {
            deadline = match deadline {
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(next) => next,
                    Err(RecvTimeoutError::Timeout) => { elapsed(); None }
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() { Ok(next) => next, Err(_) => break },
            };
        }
    })?;
    Ok(tx)
}

/// `text` with every digit as 0: its width doesn't change as the time counts down, so the buttons beside it stay put.
fn digits_as_zero(text: &str) -> String { text.chars().map(|ch| if ch.is_ascii_digit() { '0' } else { ch }).collect() }

/// The duration field's width for text `text_w` wide: the text, its insets and the caret, at most FIELD_W and the room there is.
fn field_w(text_w: f32, room: f32) -> f32 { (text_w + 2.0 * tk::CARD_INSET + CARET_ROOM).min(FIELD_W).min(room) }

/// How many presets fit `width`, and how wide each is.
fn presets(width: f32) -> (usize, f32) {
    let n = (((width + tk::SP_S) / (PRESET_MIN_W + tk::SP_S)) as usize).clamp(1, PRESETS.len());
    (n, ((width - tk::SP_S * (n - 1) as f32) / n as f32).min(PRESET_MAX_W))
}

fn parse_duration(text: &str) -> Option<Duration> {
    let parts: Vec<u64> = text.trim().split(':').map(|part| {
        if !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    }).collect::<Option<_>>()?;
    let seconds = match parts.as_slice() {
        [minutes] if *minutes <= MAX_SECONDS / 60 => minutes * 60,
        [minutes, seconds] if *minutes <= MAX_SECONDS / 60 && *seconds < 60 => minutes * 60 + seconds,
        [hours, minutes, seconds] if *hours <= 99 && *minutes < 60 && *seconds < 60 => hours * 3600 + minutes * 60 + seconds,
        _ => return None,
    };
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

#[derive(Default)]
pub struct Controls {
    duration: Option<ui::TextBox>,
    focus: Option<u32>,
    invalid: bool,
}

impl Controls {
    fn field(&mut self, timer: &Countdown) -> &mut ui::TextBox {
        self.duration.get_or_insert_with(|| {
            let mut field = ui::TextBox::new(false);
            field.set(&timer.display(Instant::now()));
            field
        })
    }

    pub fn blur(&mut self) { self.focus = None; }

    pub fn editing(&self) -> bool { self.focus == Some(FIELD) }

    pub fn paint(&mut self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, width: f32) {
        let (timer, theme, now) = (&cx.countdown, &cx.theme, Instant::now());
        let r = R::new(x, y, width, FACE_H);
        let left = timer.left(now).as_secs_f64();
        if timer.active() {
            let whole = crate::hub::clock(timer.duration.as_secs_f64());
            let (title, note, play) = match timer.state {
                State::Paused(_) => ("Timer paused", format!("of {whole}"), "play_arrow"),
                State::Finished => ("Timer done", format!("{whole} timer"), "replay"),
                _ => ("Timer", ends_at(cx, left), "pause"),
            };
            let done = timer.state == State::Finished;
            let part = if done { 1.0 } else { (left / timer.duration.as_secs_f64().max(1.0)) as f32 };
            let f = Face { icon: if done { "alarm" } else { "timer" }, title, time: &timer.display(now), note: &note, left: part, live: !matches!(timer.state, State::Paused(_)) };
            face(c, cx, r, &f, &[(RESET, if done { "check" } else { "close" }), (PRIMARY, play)], self.focus);
            return;
        }
        let note = if self.invalid { "" } else { "Minutes, m:ss or h:mm:ss" };
        let f = Face { icon: "timer", title: "Timer", time: "", note, left: 0.0, live: true };
        let time = face(c, cx, r, &f, &[(PRIMARY, "play_arrow")], self.focus);
        if self.invalid {
            c.text("Use 0:01 to 99:59:59", R::new(time.x, time.y + time.h + tk::SP_XS, time.w, NOTE_H), txt(12.0, 400), theme.c("error"), Align::Left);
        }
        let shown = self.field(timer).text.clone();
        let font = time_font(c.g, &shown, time.w.min(FIELD_W) - 2.0 * tk::CARD_INSET - CARET_ROOM);
        let text_w = c.g.measure(&digits_as_zero(&shown), font).0.max(c.g.measure("0:00", font).0).ceil();
        let field = R { w: field_w(text_w, time.w), ..time };
        let editing = self.editing();
        c.rect(field, tk::CARD_R, theme.c("surfaceContainer"));
        c.hit(field, FIELD);
        if editing || self.invalid { c.outline(field, tk::CARD_R, 1.0, theme.c(if self.invalid { "error" } else { "primary" })); }
        self.field(timer).draw(c, cx, R::new(field.x + tk::CARD_INSET, field.y, field.w - 2.0 * tk::CARD_INSET, field.h), font, "0:00", editing);

        let (shown, w) = presets(width);
        for (i, (_, label)) in PRESETS.iter().take(shown).enumerate() {
            let b = R::new(x + i as f32 * (w + tk::SP_S), y + FACE_H + tk::SP_M, w, tk::CHIP_H);
            c.rect(b, tk::CHIP_R, theme.c(tk::CONTROL_SURFACE));
            if c.hit(b, PRESET + i as u32) { c.rect(b, tk::CHIP_R, alpha(theme.c("onSurface"), tk::HOVER_A)); }
            c.text(label, b, txt(13.0, 500), theme.c("onSurface"), Align::Center);
        }
    }

    fn activate(&mut self, id: u32, timer: &mut Countdown) {
        let now = Instant::now();
        if id == RESET && timer.active() {
            timer.reset();
            self.duration = None;
            self.focus = Some(FIELD);
            return;
        }
        match timer.state {
            State::Ready => {
                let value = &self.field(timer).text;
                let Some(duration) = parse_duration(value) else {
                    self.invalid = true;
                    self.focus = Some(FIELD);
                    crate::log::line("island timer: invalid duration, timer did not start");
                    return;
                };
                timer.start(duration, now);
            }
            State::Finished => timer.start(timer.duration, now),
            _ => timer.toggle(now),
        }
        self.invalid = false;
        self.focus = Some(PRIMARY);
    }

    pub fn input(&mut self, ev: &Input, cx: &mut Ctx, tab_focus: bool) -> bool {
        let timer = &mut cx.countdown;
        match *ev {
            Input::Drag(FIELD, x, y, Phase::Start) if !timer.active() => {
                self.field(timer).press(x, y);
                self.focus = Some(FIELD);
            }
            Input::Click(FIELD, Btn::Left) => {}
            Input::Click(id @ (PRIMARY | RESET), Btn::Left) => {
                self.activate(id, timer);
                if !self.editing() { self.focus = None; } // the focus ring is for the keyboard
            }
            Input::Click(id, Btn::Left) if !timer.active() && (PRESET..PRESET + PRESETS.len() as u32).contains(&id) => {
                timer.start(Duration::from_secs(PRESETS[(id - PRESET) as usize].0 * 60), Instant::now());
                self.invalid = false;
                self.focus = None;
            }
            Input::Key { vk: 9, shift, ctrl: false, alt: false } if tab_focus => {
                let order = if timer.active() { [PRIMARY, RESET] } else { [FIELD, PRIMARY] };
                self.focus = Some(if self.focus == Some(order[0]) || (self.focus.is_none() && shift) { order[1] } else { order[0] });
            }
            Input::Key { vk, ctrl, shift, alt } if self.editing() && !timer.active() => {
                match self.field(timer).key(vk, ctrl, shift, alt) {
                    ui::Edit::Submit => self.activate(PRIMARY, timer),
                    ui::Edit::Changed => self.invalid = false,
                    _ => {}
                }
            }
            Input::Key { vk: 13 | 32, ctrl: false, alt: false, .. } if self.focus.is_some() => {
                if let Some(id @ (PRIMARY | RESET)) = self.focus { self.activate(id, timer); }
            }
            Input::Char(ch) if self.editing() && !timer.active() => {
                if ch.is_ascii_digit() || ch == ':' {
                    self.field(timer).ch(ch);
                    self.invalid = false;
                }
            }
            Input::Focus(false) | Input::Click(_, _) | Input::Drag(_, _, _, Phase::Start) => {
                self.blur();
                return false;
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preset_starts_its_duration_at_once() {
        let mut cx = Ctx::new(false);
        let mut controls = Controls::default();
        assert!(controls.input(&Input::Click(PRESET + 2, Btn::Left), &mut cx, true));
        assert!(cx.countdown.active() && cx.countdown.duration == Duration::from_secs(600));
        controls.input(&Input::Click(PRESET, Btn::Left), &mut cx, true);
        assert_eq!(cx.countdown.duration, Duration::from_secs(600), "a preset never replaces a running timer");
        assert_eq!(presets(390.0).0, PRESETS.len(), "all of them fit the island");
        assert!(presets(240.0).0 < PRESETS.len() && presets(240.0).1 >= PRESET_MIN_W);
    }

    #[test]
    fn the_field_fits_its_text_up_to_its_cap() {
        assert_eq!(digits_as_zero("12:59"), "00:00");
        assert_eq!(digits_as_zero("1:05:09"), "0:00:00");
        let short = field_w(56.0, 400.0);
        assert_eq!(short, 56.0 + 2.0 * tk::CARD_INSET + CARET_ROOM, "\"5:00\" gets a field its own size");
        assert!(short < FIELD_W, "no empty space after a short time");
        assert_eq!(field_w(500.0, 400.0), FIELD_W, "a long time stops at the cap");
        assert_eq!(field_w(56.0, 60.0), 60.0, "a narrow panel caps it too");
    }

    #[test]
    fn duration_accepts_minutes_and_clock_formats() {
        for (text, seconds) in [("5", 300), ("0:03", 3), ("01:02:03", 3723), ("99:59:59", MAX_SECONDS)] {
            assert_eq!(parse_duration(text), Some(Duration::from_secs(seconds)));
        }
        for text in ["", "0", "0:00", "1:60", "1:60:00", "100:00:00", "6000", "-1", "+2", "4:", "1.5", "1:2:3:4"] {
            assert_eq!(parse_duration(text), None, "{text}");
        }
    }

    #[test]
    fn countdown_preserves_remaining_time_and_completes_once() {
        let now = Instant::now();
        let mut timer = Countdown::default();
        assert!(timer.chip(now).is_none());
        timer.start(Duration::from_secs(3), now);
        timer.toggle(now + Duration::from_millis(1100));
        assert_eq!(timer.chip(now).unwrap().2, "0:02 paused");
        let later = now + Duration::from_secs(10);
        assert!(!timer.tick(later));
        timer.toggle(later);
        assert!(!timer.tick(later + Duration::from_millis(1899)));
        timer.toggle(later + Duration::from_millis(1900)); // a pause at the deadline cannot swallow completion
        assert!(timer.tick(later + Duration::from_millis(1900)));
        assert!(!timer.tick(later + Duration::from_secs(5)));
        assert_eq!(timer.chip(later).unwrap().2, "Timer done");
        timer.reset();
        assert!(!timer.active());
        assert_eq!(timer.display(later), "0:03");
    }

    #[test]
    fn alarm_waits_for_the_replacement_deadline_and_fires_once() {
        let (fired, wakes) = mpsc::channel();
        let updates = alarm(move || { fired.send(Instant::now()).unwrap(); }).unwrap();
        let later = Instant::now() + Duration::from_secs(30);
        updates.send(Some(later)).unwrap();
        updates.send(None).unwrap();
        let deadline = Instant::now() + Duration::from_millis(15);
        updates.send(Some(deadline)).unwrap();
        assert!(wakes.recv_timeout(Duration::from_secs(2)).unwrap() >= deadline);
        assert_eq!(wakes.recv_timeout(Duration::from_millis(30)), Err(RecvTimeoutError::Timeout));
    }

    #[test]
    fn controls_edit_with_keyboard_and_reject_zero() {
        let mut cx = Ctx::new(false);
        let mut controls = Controls::default();
        let key = |vk| Input::Key { vk, ctrl: false, shift: false, alt: false };
        assert!(controls.input(&key(9), &mut cx, true));
        controls.input(&Input::Key { vk: 65, ctrl: true, shift: false, alt: false }, &mut cx, true);
        controls.input(&Input::Char('0'), &mut cx, true);
        controls.input(&key(13), &mut cx, true);
        assert!(controls.invalid && !cx.countdown.active());
        controls.input(&Input::Char(':'), &mut cx, true);
        controls.input(&Input::Char('3'), &mut cx, true);
        controls.input(&key(13), &mut cx, true);
        assert_eq!(cx.countdown.duration, Duration::from_secs(3));
        controls.input(&key(9), &mut cx, true);
        controls.input(&key(32), &mut cx, true);
        assert!(!cx.countdown.active());
    }

    #[test]
    fn timer_controls_fit_at_every_width() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let g = crate::gfx::Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut cx = Ctx::new(false);
        let mut controls = Controls::default();
        let now = Instant::now();
        for width in [240.0, RING_MIN_W, 390.0, 610.0] {
            for state in [State::Ready, State::Paused(Duration::from_secs(MAX_SECONDS)), State::Finished] {
                cx.countdown.state = state;
                let h = height(cx.countdown.active());
                let mut pixels = vec![0; width as usize * h as usize * 4];
                let mut c = Canvas::new(&g, &mut pixels, width as u32, h as u32, 1.0, 0).unwrap();
                controls.paint(&mut c, &cx, 0.0, 0.0, width);
                assert_eq!(c.hits.len(), if cx.countdown.active() { 2 } else { 2 + presets(width).0 });
                for (r, _) in &c.hits {
                    assert!(r.x >= 0.0 && r.x + r.w <= width);
                    assert!(r.y >= 0.0 && r.y + r.h <= h);
                }
                for t in &c.texts {
                    assert!(t.rect.x >= 0.0 && t.rect.x + t.rect.w <= width + 0.5, "{:?} runs past the right edge at {width}", t.text);
                    assert!(t.rect.y >= 0.0 && t.rect.y + t.rect.h <= h + 0.5, "{:?} runs past the bottom at {width}", t.text);
                }
                let apart = |a: R, b: R| a.x + a.w + tk::SP_S <= b.x + 0.01 || a.y + a.h + tk::SP_S <= b.y + 0.01;
                for (i, (a, _)) in c.hits.iter().enumerate() {
                    for (b, _) in &c.hits[..i] { assert!(apart(*a, *b) || apart(*b, *a), "{a:?} touches {b:?} at {width}"); }
                }
            }
        }
        assert_eq!(cx.countdown.display(now), "0:00");
    }
}
