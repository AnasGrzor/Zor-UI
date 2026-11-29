//! Keyboard focus for the custom-drawn settings controls.
use super::*;

pub(super) struct Keyboard {
    pub focus: Option<String>,
    pub visible: bool,
    pub picker: u32,
    pending: Vec<bool>,
    pages: HashMap<usize, String>,
}

impl Default for Keyboard {
    fn default() -> Self {
        Self { focus: None, visible: false, picker: picker::HEX, pending: vec![], pages: HashMap::new() }
    }
}

impl Keyboard {
    pub fn remember(&mut self, page: usize) {
        if let Some(id) = &self.focus { self.pages.insert(page, id.clone()); }
    }
    pub fn restore(&mut self, page: usize) { self.focus = self.pages.get(&page).cloned(); }
}

fn next_index(current: Option<usize>, len: usize, backwards: bool) -> Option<usize> {
    if len == 0 { return None; }
    Some(match current {
        Some(i) if backwards => (i + len - 1) % len,
        Some(i) => (i + 1) % len,
        None if backwards => len - 1,
        None => 0,
    })
}

fn reveal(scroll: &mut Scroll, top: f32, height: f32, viewport: f32, content: f32) {
    let y = if top < scroll.y { top } else if top + height > scroll.y + viewport { top + height - viewport } else { return; };
    *scroll = Scroll::default();
    scroll.y = y.clamp(0.0, (content - viewport).max(0.0));
}

impl Settings {
    /// Only Tab requests a full control layout. A one-pixel scratch canvas keeps
    /// offscreen drawing out of the window and avoids adding work to idle frames.
    pub(super) fn keyboard_layout(&mut self, c: &Canvas, cx: &Ctx) {
        if self.keyboard.pending.is_empty() { return; }
        let mut px = [0u8; 4];
        let Some(mut scratch) = Canvas::new(c.g, &mut px, 1, 1, 1.0, 0) else { return; };
        scratch.w = c.w;
        scratch.h = c.h;
        let collapsed = self.nav_collapsed || c.w < 760.0;
        let nav_w = if collapsed { crate::tokens::NAV_COLLAPSED_W } else { crate::tokens::NAV_W };
        let page_x = if collapsed { crate::tokens::PAGE_COLLAPSED_X } else { crate::tokens::PAGE_X };
        let mut nav = Pen::new(&mut scratch, cx, crate::tokens::NAV_X, 22.0, nav_w, f32::MIN, f32::MAX);
        let list_top = self.nav(&mut nav);
        let mut acts = nav.acts;
        let mut pen = Pen::new(&mut scratch, cx, crate::tokens::NAV_X, list_top, nav_w, f32::MIN, f32::MAX);
        pen.acts = std::mem::take(&mut acts);
        for (i, dy, _) in nav_rows() {
            self.nav_item(&mut pen, R::new(crate::tokens::NAV_X, list_top + dy, nav_w, NAV_ITEM_H), PAGES[i].icon, PAGES[i].title, Act::Page(i), i == self.page);
        }
        acts = pen.acts;
        let nav_count = acts.len();
        let mut pen = Pen::new(&mut scratch, cx, page_x, crate::tokens::PAGE_Y, c.w - page_x - 22.0 - crate::tokens::SCROLL_GUTTER, f32::MIN, f32::MAX);
        pen.acts = acts;
        self.page(&mut pen);
        let content = pen.y - crate::tokens::PAGE_Y;
        let acts = pen.acts;
        let mut targets: Vec<_> = scratch.hits.iter().filter_map(|(r, id)| {
            let i = id.checked_sub(ACT0)? as usize;
            Some((acts.get(i)?.clone(), *r, i < nav_count))
        }).collect();
        // Navigation controls first, then the page in reading order. Close comes last in the rail.
        targets.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.y.total_cmp(&b.1.y)).then_with(|| a.1.x.total_cmp(&b.1.x)));
        targets.dedup_by(|a, b| a.0.identity() == b.0.identity());
        for backwards in std::mem::take(&mut self.keyboard.pending) {
            let current = targets.iter().position(|t| Some(t.0.identity()).as_ref() == self.keyboard.focus.as_ref());
            let Some(i) = next_index(current, targets.len(), backwards) else { continue; };
            let (a, r, nav) = &targets[i];
            self.keyboard.focus = Some(a.identity());
            self.focus = match a { Act::Field(k) => Some(k.clone()), _ => None };
            self.bl_focus = match a { Act::Do("bl", id) => Some(id.clone()), _ => None };
            if *nav {
                if matches!(a, Act::Page(_)) {
                    let (_, ch) = nav_list(list_top, c.h);
                    let (_, vh) = (ch, nav_list(list_top, c.h).0.h);
                    reveal(&mut self.nav_scroll, r.y - list_top, r.h, vh, ch);
                }
            } else {
                reveal(&mut self.scroll, r.y - crate::tokens::PAGE_Y, r.h, c.h - crate::tokens::PAGE_Y - 22.0, content);
            }
        }
    }

    pub(super) fn paint_keyboard_focus(&self, c: &mut Canvas, cx: &Ctx) {
        if !self.active || !self.keyboard.visible || self.picker.is_some() { return; }
        let Some(key) = &self.keyboard.focus else { return; };
        let rect = c.hits.iter().find_map(|(r, id)| self.act_at(*id).filter(|a| a.identity() == *key).map(|_| *r));
        if let Some(r) = rect {
            c.outline(R::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0), 6.0, 2.0, cx.theme.c("primary"));
        }
    }

    pub(super) fn keyboard_input(&mut self, ev: &Input, cx: &mut Ctx) -> bool {
        match ev {
            Input::Click(id, Btn::Left) | Input::Drag(id, _, _, Phase::Start) => {
                self.keyboard.visible = false;
                if self.picker.is_some() {
                    if matches!(*id, picker::SQ | picker::HUE | picker::HEX | picker::OK | picker::CANCEL) || (picker::PRESET0..picker::PRESET0 + picker::PRESETS.len() as u32).contains(id) { self.keyboard.picker = *id; }
                } else if let Some(a) = self.act_at(*id) {
                    self.keyboard.focus = Some(a.identity());
                    self.keyboard.picker = picker::HEX;
                }
                return false;
            }
            _ => {}
        }
        let Input::Key { vk, ctrl, shift, alt } = *ev else { return false; };
        if self.rec.is_some() { return false; }
        if self.picker.is_some() { return self.picker_key(vk, ctrl, shift, alt, cx); }
        if let Some(m) = &mut self.menu {
            let len = m.opts.len().min(980);
            match vk {
                0x1B => self.menu = None,
                0x09 => { self.menu = None; self.blur(cx); self.keyboard.pending.push(shift); self.keyboard.visible = true; }
                0x26 | 0x28 | 0x24 | 0x23 if len > 0 => {
                    m.selected = match vk { 0x24 => 0, 0x23 => len - 1, 0x26 => m.selected.saturating_sub(1), _ => (m.selected + 1).min(len - 1) };
                    let (ch, vh) = menu_dims(m, self.area.1);
                    reveal(&mut m.scroll, m.selected as f32 * 36.0, 36.0, vh - 8.0, ch - 8.0);
                }
                0x0D | 0x20 if len > 0 => {
                    let id = MENU0 + m.selected as u32;
                    // Use the click path, including its model-download side effect.
                    self.input(Input::Click(id, Btn::Left), cx);
                    self.keyboard.visible = true;
                }
                _ => return false,
            }
            return true;
        }
        if vk == 0x09 && !ctrl && !alt {
            self.blur(cx);
            self.bl_focus = None;
            self.keyboard.pending.push(shift);
            self.keyboard.visible = true;
            return true;
        }
        let Some(a) = self.acts.iter().find(|a| Some(a.identity()).as_ref() == self.keyboard.focus.as_ref()).cloned() else { return false; };
        if ctrl || alt || matches!(a, Act::Field(_)) { return false; }
        if let Act::Slider(path, sl, r) = a {
            let value = self.gn(cx, &path);
            let next = match vk { 0x25 | 0x28 => value - sl.step, 0x27 | 0x26 => value + sl.step, 0x24 => sl.min, 0x23 => sl.max, _ => return false };
            self.sl = Some((path, sl, r));
            self.slider_to(r.x + ((next.clamp(sl.min, sl.max) - sl.min) / (sl.max - sl.min)) as f32 * r.w);
            self.input(Input::Drag(0, 0.0, 0.0, Phase::End), cx);
            self.keyboard.visible = true;
            return true;
        }
        if matches!(vk, 0x0D | 0x20) {
            self.blur(cx);
            if let Act::Do("bl", id) = &a { self.bl_focus = Some(id.clone()); }
            self.act(cx, a);
            self.keyboard.visible = true;
            return true;
        }
        false
    }

    fn picker_key(&mut self, vk: u32, ctrl: bool, shift: bool, alt: bool, cx: &mut Ctx) -> bool {
        if vk == 0x1B { self.close_picker(); return true; }
        let mut order = vec![picker::SQ, picker::HUE, picker::HEX];
        order.extend(picker::PRESET0..picker::PRESET0 + picker::PRESETS.len() as u32);
        order.extend([picker::CANCEL, picker::OK]);
        let id = self.keyboard.picker;
        if vk == 0x09 && !ctrl && !alt {
            let i = next_index(order.iter().position(|v| *v == id), order.len(), shift).unwrap();
            self.keyboard.picker = order[i];
            self.keyboard.visible = true;
            return true;
        }
        if id == picker::HEX { return false; }
        if matches!(vk, 0x0D | 0x20) {
            match id {
                picker::OK => self.apply_picked(cx),
                picker::CANCEL => self.close_picker(),
                i if (picker::PRESET0..picker::PRESET0 + picker::PRESETS.len() as u32).contains(&i) => {
                    self.picker.as_mut().unwrap().set_color(picker::PRESETS[(i - picker::PRESET0) as usize]);
                    self.update_preview();
                }
                _ => {}
            }
        } else if matches!(vk, 0x25..=0x28) {
            let p = self.picker.as_mut().unwrap();
            if id == picker::HUE { p.h = (p.h + if matches!(vk, 0x25 | 0x28) { -1.0 } else { 1.0 }).rem_euclid(360.0); }
            if id == picker::SQ {
                match vk { 0x25 => p.s -= 0.01, 0x27 => p.s += 0.01, 0x26 => p.v += 0.01, _ => p.v -= 0.01 }
                p.s = p.s.clamp(0.0, 1.0); p.v = p.v.clamp(0.0, 1.0);
            }
            p.tb.set(&p.hex());
            self.update_preview();
        }
        self.keyboard.visible = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traversal_wraps_and_handles_missing_focus() {
        assert_eq!(next_index(None, 0, false), None);
        assert_eq!(next_index(None, 3, false), Some(0));
        assert_eq!(next_index(None, 3, true), Some(2));
        assert_eq!(next_index(Some(2), 3, false), Some(0));
        assert_eq!(next_index(Some(0), 3, true), Some(2));
    }
    #[test]
    fn reveal_resets_animation_and_clamps_scroll() {
        let mut scroll = Scroll::default();
        reveal(&mut scroll, 450.0, 40.0, 200.0, 500.0);
        assert_eq!(scroll.y, 290.0);
        reveal(&mut scroll, 10.0, 40.0, 200.0, 500.0);
        assert_eq!(scroll.y, 10.0);
    }
    #[test]
    fn control_identity_ignores_transient_geometry() {
        let a = Act::Select("test".into(), R::new(0.0, 0.0, 10.0, 10.0), Rc::new(vec![]));
        let b = Act::Select("test".into(), R::new(200.0, 500.0, 20.0, 20.0), Rc::new(vec![]));
        assert_eq!(a.identity(), b.identity());
        assert_ne!(Act::Step("x".into(), -1, 0, 10).identity(), Act::Step("x".into(), 1, 0, 10).identity());
    }
}
