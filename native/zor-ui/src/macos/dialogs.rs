//! About This Mac, and the question macOS asks before Restart, Shut Down and Log Out.

use super::{font, look, menus, with_font, Glass, Look, SHADOW};
use crate::{
    app::{Action, Ctx},
    gfx::{ico, Align, Canvas, Gfx, Pixmap, R},
    log, proc, util,
    win::{Btn, Input, View},
};
use std::{cell::Cell, sync::{Arc, Mutex}};

const RADIUS: f32 = 26.0;
const PAD: f32 = 20.0;
const BTN_H: f32 = 28.0;
const GAP: f32 = 10.0;
const CANCEL: u32 = 1;
const GO: u32 = 2;
const MORE: u32 = 3;
const CLOSE: u32 = 4;

fn button(c: &mut Canvas, r: R, id: u32, label: &str, main: bool, look: Look) {
    let over = c.hit(r, id);
    c.rect(r, r.h / 2.0, if main { look.accent } else { look.tile });
    if over { c.rect(r, r.h / 2.0, super::wash(look, 0.06)); }
    let f = font(c.g, 13.0, 500);
    c.text(label, r, f, if main { 0xFFFFFFFF } else { look.ink }, Align::Center);
}

// ------------------------------------------------------------------ restart, shut down, log out

struct Question { action: &'static str, title: &'static str, body: &'static str, go: &'static str }
const QUESTIONS: [Question; 3] = [
    Question { action: "restart", title: "Are you sure you want to restart your computer now?", body: "Apps with unsaved changes may ask you to save them.", go: "Restart" },
    Question { action: "shutdown", title: "Are you sure you want to shut down your computer now?", body: "Apps with unsaved changes may ask you to save them.", go: "Shut Down" },
    Question { action: "logout", title: "Are you sure you want to quit all apps and log out now?", body: "Apps with unsaved changes may ask you to save them.", go: "Log Out" },
];
thread_local! { static ASKED: Cell<&'static str> = const { Cell::new("restart") }; }
/// Sets what the next confirmation dialog asks about.
pub fn ask(what: &'static str) { ASKED.set(what); }

pub struct Confirm { q: &'static Question, glass: Glass }
const CONFIRM_W: f32 = 300.0;

impl Confirm {
    pub fn new() -> Confirm { Confirm { q: QUESTIONS.iter().find(|q| q.action == ASKED.get()).unwrap_or(&QUESTIONS[0]), glass: Glass::default() } }
    fn go(&self, cx: &mut Ctx) {
        log::line(&format!("macos dialog: {} confirmed", self.q.action));
        cx.actions.push(Action::Close(super::CONFIRM.into()));
        proc::run_bg(&cx.cfg, "toggles", &["-Action", self.q.action]);
    }
    fn cancel(&self, cx: &mut Ctx) {
        log::line(&format!("macos dialog: {} cancelled", self.q.action));
        cx.actions.push(Action::Close(super::CONFIRM.into()));
    }
}

impl View for Confirm {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { (CONFIRM_W + 2.0 * SHADOW, 186.0 + 2.0 * SHADOW) }
    fn wants_behind(&self) -> bool { true }
    fn behind(&mut self, screen: Option<Pixmap>) { if let Some(p) = screen { self.glass.set(p); } }
    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        let look = look(cx);
        let r = R::new(SHADOW, SHADOW, CONFIRM_W, 186.0);
        self.glass.paint(c, look, &[(r, RADIUS)]);
        with_font(c, |c| {
            let (x, w) = (r.x + PAD, r.w - 2.0 * PAD);
            c.icon("power_settings_new", R::new(x, r.y + 16.0, 30.0, 30.0), ico(28.0, false), look.ink);
            let (title, body) = (font(c.g, 13.0, 700), font(c.g, 12.0, 400));
            c.para(self.q.title, R::new(x, r.y + 54.0, w, 38.0), title, look.ink, Align::Left);
            c.para(self.q.body, R::new(x, r.y + 94.0, w, 34.0), body, look.dim, Align::Left);
            let bw = (w - GAP) / 2.0;
            let y = r.y + r.h - PAD - BTN_H;
            button(c, R::new(x, y, bw, BTN_H), CANCEL, "Cancel", false, look);
            button(c, R::new(x + bw + GAP, y, bw, BTN_H), GO, self.q.go, true, look);
        });
    }
    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        match ev {
            Input::Click(GO, Btn::Left) | Input::Key { vk: 0x0D, .. } => self.go(cx),
            Input::Click(CANCEL, Btn::Left) => self.cancel(cx),
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ about

#[derive(Clone, Default)]
struct Specs { chip: String, memory: String, board: String, windows: String }

/// The last word of each `reg query` value line that names `key`.
fn reg_value(out: &str, key: &str) -> String {
    out.lines().find_map(|l| l.trim().strip_prefix(key)?.trim_start().strip_prefix("REG_SZ")).unwrap_or("").trim().to_string()
}

fn specs() -> Specs {
    let reg = |path: &str| crate::bridge::common::hidden("reg").args(["query", path]).output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_else(|e| { log::line(&format!("macos about: reg query failed: {e}")); String::new() });
    let bios = reg(r"HKLM\HARDWARE\DESCRIPTION\System\BIOS");
    let mut m = windows::Win32::System::SystemInformation::MEMORYSTATUSEX { dwLength: size_of::<windows::Win32::System::SystemInformation::MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { windows::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut m) };
    let maker = reg_value(&bios, "SystemProductName");
    Specs {
        chip: reg_value(&reg(r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0"), "ProcessorNameString"),
        memory: format!("{:.0} GB", (m.ullTotalPhys as f64 / 1_073_741_824.0).ceil()),
        board: if maker.is_empty() || maker.contains("System Product") || maker.contains("O.E.M") { reg_value(&bios, "BaseBoardProduct") } else { maker },
        windows: crate::sidebar_right::data::os_name(&reg(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion")),
    }
}

pub struct About { specs: Arc<Mutex<Specs>>, glass: Glass }
const ABOUT_W: f32 = 280.0;
const ABOUT_H: f32 = 404.0;

impl About {
    pub fn new() -> About {
        let specs = Arc::new(Mutex::new(Specs::default()));
        let to = specs.clone();
        std::thread::spawn(move || { let s = self::specs(); if let Ok(mut t) = to.lock() { *t = s; } crate::sidebar_right::data::repaint(); });
        About { specs, glass: Glass::default() }
    }
}

impl View for About {
    fn size(&self, _: &Gfx, _: &Ctx, _: f32) -> (f32, f32) { (ABOUT_W + 2.0 * SHADOW, ABOUT_H + 2.0 * SHADOW) }
    fn wants_behind(&self) -> bool { true }
    fn behind(&mut self, screen: Option<Pixmap>) { if let Some(p) = screen { self.glass.set(p); } }
    fn paint(&mut self, c: &mut Canvas, cx: &Ctx) {
        let look = look(cx);
        let r = R::new(SHADOW, SHADOW, ABOUT_W, ABOUT_H);
        self.glass.paint(c, look, &[(r, RADIUS)]);
        let s = self.specs.lock().map(|s| s.clone()).unwrap_or_default();
        with_font(c, |c| {
            // the window's close button, with the two that are off in this window
            for (i, col) in [0xFFFF5F57, look.line, look.line].into_iter().enumerate() { c.circle(r.x + 22.0 + i as f32 * 20.0, r.y + 22.0, 6.0, col); }
            c.hit(R::new(r.x + 14.0, r.y + 14.0, 16.0, 16.0), CLOSE);
            // a display with the current wallpaper's colors stands in for the picture of the Mac
            let screen = R::new(r.x + 70.0, r.y + 46.0, 140.0, 88.0);
            c.rect(screen, 8.0, 0xFF101014);
            c.gradient_rect(R::new(screen.x + 4.0, screen.y + 4.0, screen.w - 8.0, screen.h - 8.0), 5.0, 0xFF5AA9E6, 0xFF20406F, false);
            c.rect(R::new(screen.x + 56.0, screen.y + screen.h, 28.0, 14.0), 0.0, 0xFF8E8E93);
            c.rect(R::new(screen.x + 42.0, screen.y + screen.h + 13.0, 56.0, 4.0), 2.0, 0xFFAEAEB2);
            let (name, small, bold) = (font(c.g, 20.0, 700), font(c.g, 11.0, 400), font(c.g, 11.0, 600));
            c.text(if s.board.is_empty() { &cx.host } else { &s.board }, R::new(r.x + PAD, r.y + 164.0, r.w - 2.0 * PAD, 28.0), name, look.ink, Align::Center);
            let mut y = r.y + 206.0;
            for (label, value) in [("Name", cx.host.as_str()), ("Chip", &s.chip), ("Memory", &s.memory), ("Windows", &s.windows)] {
                c.text(label, R::new(r.x + PAD, y, 66.0, 18.0), bold, look.ink, Align::Right);
                c.text(if value.is_empty() { "…" } else { value }, R::new(r.x + PAD + 76.0, y, r.w - 2.0 * PAD - 76.0, 18.0), small, look.dim, Align::Left);
                y += 24.0;
            }
            button(c, R::new(r.x + r.w / 2.0 - 56.0, r.y + 316.0, 112.0, BTN_H), MORE, "More Info…", false, look);
            c.text(&util::date_fmt(&util::now(), "dddd, MMMM d"), R::new(r.x + PAD, r.y + r.h - PAD - 18.0, r.w - 2.0 * PAD, 18.0), small, look.dim, Align::Center);
        });
    }
    fn input(&mut self, ev: Input, cx: &mut Ctx) {
        let Input::Click(id @ (MORE | CLOSE), Btn::Left) = ev else { return };
        cx.actions.push(Action::Close(super::ABOUT.into()));
        if id == MORE { menus::start("ms-settings:about".into()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_text_gives_the_value_with_its_spaces() {
        let out = "HKEY_LOCAL_MACHINE\\X\r\n    ProcessorNameString    REG_SZ    AMD Ryzen 7 5800X  \r\n    Other    REG_DWORD    0x1\r\n";
        assert_eq!(reg_value(out, "ProcessorNameString"), "AMD Ryzen 7 5800X");
        assert_eq!(reg_value(out, "Other"), "");
    }
    #[test]
    fn cancel_never_runs_the_power_action() {
        ask("shutdown");
        let mut d = Confirm::new();
        assert_eq!(d.q.go, "Shut Down");
        let mut cx = Ctx::new(false);
        d.input(Input::Click(CANCEL, Btn::Left), &mut cx);
        d.input(Input::Hover(GO), &mut cx);
        assert!(matches!(&cx.actions[..], [Action::Close(n)] if n == super::super::CONFIRM));
    }
}
