//! A one-shot timer shared by both island panels and the bar.

use std::{
    sync::mpsc::{self, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};

use crate::{
    app::Ctx,
    gfx::{ico, txt, Align, Canvas, R},
    tokens as tk, ui,
    win::{Btn, Input, Phase},
};

const DEFAULT_SECONDS: u64 = 5 * 60;
const MAX_SECONDS: u64 = 99 * 3600 + 59 * 60 + 59;
pub const FIELD: u32 = 42;
const PRIMARY: u32 = 43;
const RESET: u32 = 44;
const ROW_H: f32 = tk::CHIP_H + 2.0 * tk::CHIP_EDGE_PAD;
const FOOT_H: f32 = 20.0;
/// The widest the duration field gets: room for "99:59:59". It is otherwise as wide as its text.
const FIELD_W: f32 = 144.0;
/// Room after the last digit for the caret.
const CARET_ROOM: f32 = 4.0;
/// From this width the ready timer's hint sits in the empty space right of Start, instead of on a line of its own: the
/// widest field (FIELD_W), Start, their gaps and about 150 px of hint.
const HINT_INLINE_MIN_W: f32 = 360.0;
const HINT_FONT: f32 = 12.0;
const INLINE_MIN_W: f32 = 320.0;

pub fn height(width: f32, active: bool) -> f32 {
    tk::ISLAND_HEAD_H + ROW_H
        + if width < INLINE_MIN_W { ROW_H } else { 0.0 }
        + if active || width >= HINT_INLINE_MIN_W { 0.0 } else { tk::SP_S + FOOT_H }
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

    fn display(&self, now: Instant) -> String {
        let left = match self.state {
            State::Ready => self.duration,
            State::Running(deadline) => deadline.saturating_duration_since(now),
            State::Paused(left) => left,
            State::Finished => Duration::ZERO,
        };
        crate::hub::clock(left.as_secs_f64().ceil())
    }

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
        let timer = &cx.countdown;
        let theme = &cx.theme;
        let title = match timer.state {
            State::Paused(_) => "Timer paused",
            State::Finished => "Timer done",
            _ => "Timer",
        };
        c.icon("timer", R::new(x, y, 16.0, 16.0), ico(16.0, false), theme.c("onSurfaceVariant"));
        c.text(title, R::new(x + tk::ISLAND_TITLE_X, y, width - tk::ISLAND_TITLE_X, 20.0), txt(13.0, 500), theme.c("onSurfaceVariant"), Align::Left);

        let y = y + tk::ISLAND_HEAD_H;
        let stacked = width < INLINE_MIN_W;
        let font = txt(26.0, 500);
        let ready = !timer.active();
        // the field and the running time are as wide as their text, so the buttons sit next to it, not after empty space
        let shown = if ready { self.field(timer).text.clone() } else { timer.display(Instant::now()) };
        let text_w = c.g.measure(&digits_as_zero(&shown), font).0.max(c.g.measure("0:00", font).0).ceil();
        let box_rect = R::new(x, y, if ready { field_w(text_w, width) } else { text_w }, ROW_H);
        if ready {
            let editing = self.editing();
            c.rect(box_rect, tk::CARD_R, theme.c("surfaceContainer"));
            c.hit(box_rect, FIELD);
            if editing || self.invalid {
                c.outline(box_rect, tk::CARD_R, 1.0, theme.c(if self.invalid { "error" } else { "primary" }));
            }
            let text_rect = R::new(x + tk::CARD_INSET, y, box_rect.w - 2.0 * tk::CARD_INSET, ROW_H);
            self.field(timer).draw(c, cx, text_rect, font, "0:00", editing);
        } else {
            c.text(&timer.display(Instant::now()), box_rect, font, theme.c("onSurface"), Align::Left);
        }

        let primary = match timer.state {
            State::Ready => "Start",
            State::Running(_) => "Pause",
            State::Paused(_) => "Resume",
            State::Finished => "Restart",
        };
        let action_row = y + if stacked { ROW_H } else { 0.0 };
        let button_y = action_row + tk::CHIP_EDGE_PAD;
        let mut bx = if stacked { x } else { box_rect.x + box_rect.w + tk::ITEM_GAP };
        for (id, label) in [(PRIMARY, primary), (RESET, if timer.state == State::Finished { "Done" } else { "Reset" })] {
            if id == RESET && ready { break; }
            let r = ui::chip(c, cx, bx, button_y, id, None, label, id == PRIMARY);
            if self.focus == Some(id) { c.outline(r, tk::CHIP_R, 1.0, theme.c("primary")); }
            bx += r.w + tk::ITEM_GAP;
        }
        if ready {
            let (hint, color) = if self.invalid { ("Enter a duration from 0:01 to 99:59:59", "error") }
                else { ("Minutes, m:ss or h:mm:ss", "onSurfaceVariant") };
            let font = txt(HINT_FONT, 400);
            if width >= HINT_INLINE_MIN_W {
                // beside Start, centered on the row, wrapping to a second line when the field is wide
                let w = x + width - bx;
                let h = c.g.measure_wrapped(hint, font, w).min(ROW_H);
                c.para(hint, R::new(bx, action_row + (ROW_H - h) / 2.0, w, h), font, theme.c(color), Align::Left);
            } else {
                c.text(hint, R::new(x, action_row + ROW_H + tk::SP_S, width, FOOT_H), font, theme.c(color), Align::Left);
            }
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
            Input::Click(id @ (PRIMARY | RESET), Btn::Left) => self.activate(id, timer),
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
    fn a_wide_ready_timer_puts_its_hint_beside_start_not_below() {
        let base = tk::ISLAND_HEAD_H + ROW_H;
        assert_eq!(height(390.0, false), base, "no hint line of its own");
        assert_eq!(height(340.0, false), base + tk::SP_S + FOOT_H, "too narrow: the hint goes below");
        assert_eq!(height(390.0, true), base, "a running timer has no hint");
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
    fn timer_controls_fit_inside_inline_and_stacked_sections() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let g = crate::gfx::Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut cx = Ctx::new(false);
        let mut controls = Controls::default();
        let now = Instant::now();
        for width in [240.0, INLINE_MIN_W, HINT_INLINE_MIN_W, 390.0] {
            for state in [State::Ready, State::Paused(Duration::from_secs(MAX_SECONDS)), State::Finished] {
                cx.countdown.state = state;
                let h = height(width, cx.countdown.active());
                let mut pixels = vec![0; width as usize * h as usize * 4];
                let mut c = Canvas::new(&g, &mut pixels, width as u32, h as u32, 1.0, 0).unwrap();
                controls.paint(&mut c, &cx, 0.0, 0.0, width);
                assert_eq!(c.hits.len(), 2);
                for (r, _) in &c.hits {
                    assert!(r.x >= 0.0 && r.x + r.w <= width);
                    assert!(r.y >= 0.0 && r.y + r.h <= h);
                }
                for t in &c.texts {
                    assert!(t.rect.x >= 0.0 && t.rect.x + t.rect.w <= width + 0.5, "{:?} runs past the right edge at {width}", t.text);
                    assert!(t.rect.y >= 0.0 && t.rect.y + t.rect.h <= h + 0.5, "{:?} runs past the bottom at {width}", t.text);
                }
                let a = c.hits[0].0;
                let b = c.hits[1].0;
                assert!(a.x + a.w + tk::SP_S <= b.x || a.y + a.h + tk::SP_S <= b.y);
            }
        }
        assert_eq!(cx.countdown.display(now), "0:00");
    }
}
