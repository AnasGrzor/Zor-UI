//! The to-do list with its add field, as the right sidebar and the island panel both show it.
//! The desk card (`desk::small`) edits the same tasks.

use super::{pages::empty, Sc};
use crate::{
    app::Ctx,
    desk::small::{appended, remove_at, toggled},
    gfx::{ico, txt, Align, Canvas, Gfx, R},
    hub, log, ui,
    win::{Btn, Input, Phase},
};
use serde_json::Value;

const KEY: &str = "zor-ui.todo";

/// Hit ids: CHECK + row, DELETE + row, then the add field, its button and the list behind the rows (it takes the wheel).
pub const CHECK: u32 = 1000;
const DELETE: u32 = 1100;
const FIELD: u32 = 1200;
const ADD: u32 = 1201;
pub const LIST: u32 = 1202;
/// Rows drawn at most: their hit ids allow no more.
const ROWS: usize = 100;
const ROW_GAP: f32 = 6.0;
const FIELD_H: f32 = 40.0;
/// Space between the list and the add field.
const FIELD_GAP: f32 = crate::tokens::SP_S;
/// The "Nothing to do" note with room above and below it.
const EMPTY_H: f32 = 67.0 + 2.0 * crate::tokens::SP_S;

pub struct Todo { field: ui::TextBox, pub focus: bool, sc: Sc }

/// Each row's height and the height of the whole list, for rows `row_w` wide.
fn layout(g: &Gfx, items: &[Value], row_w: f32) -> (Vec<f32>, f32) {
    let hs: Vec<f32> = items.iter().take(ROWS).map(|x| (g.measure_wrapped(x["text"].as_str().unwrap_or(""), txt(13.5, 400), row_w - 98.0) + 12.0).max(44.0)).collect();
    let content = hs.iter().sum::<f32>() + ROW_GAP * hs.len().saturating_sub(1) as f32;
    (hs, content)
}

fn todos() -> Vec<Value> { hub::get_json(KEY).as_array().cloned().unwrap_or_default() }

/// Height the tasks get: all of them, up to `max`. Rounded up, so the list never scrolls by a fraction of a pixel.
fn list_h(g: &Gfx, items: &[Value], w: f32, max: f32) -> f32 {
    if items.is_empty() { EMPTY_H } else { layout(g, items, w).1.ceil().min(max) }
}

impl Todo {
    pub fn new() -> Todo { Todo { field: ui::TextBox::new(false), focus: false, sc: Sc::default() } }

    /// Height that shows every task, or `max_list` of them before the list scrolls.
    pub fn height(&self, g: &Gfx, w: f32, max_list: f32) -> f32 {
        list_h(g, &todos(), w, max_list) + FIELD_GAP + FIELD_H
    }

    pub fn paint(&mut self, c: &mut Canvas, cx: &Ctx, pr: R) {
        let t = &cx.theme;
        let add = pr.y + pr.h - FIELD_H;
        let list = R::new(pr.x, pr.y, pr.w, (add - FIELD_GAP - pr.y).max(0.0));
        let items = todos();
        if items.is_empty() { empty(c, cx, list, "checklist", "Nothing to do"); } else {
            c.hit(list, LIST);
            // rows give the scrollbar room only once they overflow; narrower rows wrap taller, so they still do
            let (mut hs, mut content) = layout(c.g, &items, list.w);
            if content > list.h { (hs, content) = layout(c.g, &items, list.w - crate::tokens::BAR_ROOM); }
            let row_w = list.w - ui::bar_room(content, list.h);
            let tw = row_w - 98.0;
            self.sc.region(c, cx, list, content, |c, top| {
                let mut y = top;
                for (i, (x, h)) in items.iter().zip(&hs).enumerate() {
                    let ry = y;
                    y += h + ROW_GAP;
                    if ry + h < list.y || ry > list.y + list.h { continue; }
                    let done = x["done"].as_bool() == Some(true);
                    let text = x["text"].as_str().unwrap_or("");
                    c.rect(R::new(list.x, ry, row_w, *h), 17.0, t.c("surfaceContainer"));
                    let ck = R::new(list.x + 12.0, ry + (h - 22.0) / 2.0, 22.0, 22.0);
                    if done {
                        c.circle(ck.x + 11.0, ck.y + 11.0, 11.0, t.c("primary"));
                        c.icon("check", ck, ico(15.0, false), t.c("onPrimary"));
                    } else {
                        c.outline(ck, 11.0, 2.0, t.c("outline"));
                    }
                    c.hit(R::new(ck.x - 4.0, ry, 30.0, *h), CHECK + i as u32);
                    let th = c.g.measure_wrapped(text, txt(13.5, 400), tw);
                    let tr = R::new(list.x + 44.0, ry + (h - th) / 2.0, tw, th);
                    let col = if done { t.c("onSurfaceVariant") } else { t.c("onSurface") };
                    c.para(text, tr, txt(13.5, 400), col, Align::Left);
                    // shortcut: the strike-through is drawn for one-line tasks only
                    if done && *h <= 44.0 { let w = c.g.measure(text, txt(13.5, 400)).0.min(tw); c.line((tr.x, ry + h / 2.0), (tr.x + w, ry + h / 2.0), 1.2, col); }
                    ui::icon_btn(c, cx, R::new(list.x + row_w - 44.0, ry + (h - 36.0) / 2.0, 36.0, 36.0), DELETE + i as u32, "delete", ui::IconKind::Plain, 20.0, false);
                }
            });
        }
        let input = R::new(pr.x, add, pr.w - 36.0 - crate::tokens::SP_S, FIELD_H);
        // a fill and an outline, not two stacked fills: the macOS look's colours are see-through
        c.rect(input, FIELD_H / 2.0, t.c("surfaceContainer"));
        c.outline(input, FIELD_H / 2.0, 1.0, if self.focus { t.c("primary") } else { t.c("outlineVariant") });
        c.hit(input, FIELD);
        self.field.draw(c, cx, R::new(input.x + 14.0, input.y, input.w - 28.0, FIELD_H), txt(14.0, 400), "Add a task", self.focus);
        ui::icon_btn(c, cx, R::new(pr.x + pr.w - 36.0, add + (FIELD_H - 36.0) / 2.0, 36.0, 36.0), ADD, "add", ui::IconKind::Filled, 20.0, false);
    }

    /// Scrolls the list; false when it has nothing to scroll.
    pub fn wheel(&mut self, d: i32) -> bool {
        if self.sc.scrolls() { self.sc.wheel(d); }
        self.sc.scrolls()
    }

    /// Handles input while the list is showing; false leaves it to the panel. A click elsewhere takes the keyboard from the field.
    pub fn input(&mut self, ev: &Input) -> bool {
        match *ev {
            Input::Click(FIELD, _) => {}
            Input::Click(id, btn) => {
                self.focus = false;
                if btn == Btn::Right || !(CHECK..LIST).contains(&id) { return false; }
                match id {
                    ADD => self.add(),
                    i if i >= DELETE => save(remove_at(hub::get_json(KEY), (i - DELETE) as usize), "deleted a task"),
                    i => save(toggled(hub::get_json(KEY), (i - CHECK) as usize), "ticked or reopened a task"),
                }
            }
            Input::Drag(FIELD, x, y, ph) => if ph == Phase::Start { self.field.press(x, y); self.focus = true; },
            Input::Key { vk, ctrl, shift, alt } if self.focus => if self.field.key(vk, ctrl, shift, alt) == ui::Edit::Submit { self.add(); },
            Input::Char(ch) if self.focus => { self.field.ch(ch); }
            Input::Focus(false) => { self.focus = false; return false; }
            _ => return false,
        }
        true
    }

    fn add(&mut self) {
        let Some(list) = appended(hub::get_json(KEY), &self.field.text) else { return };
        save(list, "added a task");
        self.field.set("");
    }
}

/// Saves the list and logs what changed, without the task's words.
fn save(list: Value, what: &str) {
    let all = list.as_array().map_or(&[][..], |a| a);
    log::line(&format!("to-do: {what}, {} open of {}", all.iter().filter(|x| x["done"] != true).count(), all.len()));
    hub::set(KEY, Some(list.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_grows_with_its_tasks_up_to_the_cap() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let tasks = |n: usize, text: &str| vec![serde_json::json!({ "text": text, "done": false }); n];
        assert_eq!(list_h(&g, &[], 390.0, 320.0), EMPTY_H);
        assert_eq!(list_h(&g, &tasks(2, "Milk"), 390.0, 320.0), 2.0 * 44.0 + ROW_GAP, "a gap between rows, none after the last");
        assert_eq!(list_h(&g, &tasks(40, "Milk"), 390.0, 320.0), 320.0);
        assert!(list_h(&g, &tasks(1, &"a long task ".repeat(20)), 390.0, 320.0) > 44.0, "a long task wraps");
    }

    #[test]
    fn the_field_takes_the_keyboard_only_after_a_press() {
        let mut t = Todo::new();
        assert!(!t.input(&Input::Char('a')) && !t.input(&Input::Key { vk: 9, ctrl: true, shift: false, alt: false }));
        assert!(t.input(&Input::Drag(FIELD, 0.0, 0.0, Phase::Start)) && t.input(&Input::Char('a')));
        assert_eq!(t.field.text, "a");
        assert!(!t.input(&Input::Click(1, Btn::Left)), "a click elsewhere is the panel's");
        assert!(!t.focus);
        t.input(&Input::Drag(FIELD, 0.0, 0.0, Phase::Start));
        assert!(!t.input(&Input::Focus(false)) && !t.focus, "the panel hears about the focus too");
    }
}
