//! Shared inline LocalSend controls for both island versions.
use crate::{app::Ctx, gfx::{Canvas, Gfx, R, txt, Align}, tokens::{CHIP_H, CHIP_ICON, CHIP_ICON_GAP, CHIP_PAD, SP_M, SP_S, SP_XS}, ui};
pub const SEND_REFRESH: u32 = 450;
pub const SEND_PHONE: u32 = 460;
pub const SEND_PHONE_MAX: usize = 20;
// Twelve pixels above and below each phone label.
const SEND_ROW_H: f32 = 44.0;
/// The hint starts here, under the title.
const TEXT_Y: f32 = 20.0 + SP_XS;
const FIND: &str = "Find phone";
/// Width left for the title and hint beside the button.
fn text_w(g: &Gfx, width: f32) -> f32 { (width - SP_M - 2.0 * CHIP_PAD - CHIP_ICON - CHIP_ICON_GAP - g.measure(FIND, txt(13.0, 400)).0.ceil()).max(1.0) }
pub struct Panel { status: crate::localsend::Status, hint: String }
impl Panel {
    pub fn new(cx: &Ctx) -> Self {
        let status = crate::localsend::status();
        let alias = cx.state.v["localsendPhone"]["alias"].as_str().unwrap_or("");
        let hint = if crate::localsend::drag_hover() { "Release to send to your phone".into() }
            else if !status.message.is_empty() { status.message.clone() }
            else if alias.is_empty() { "Drop files on the island to send to your phone. Open LocalSend on the same Wi-Fi.".into() }
            else { format!("Drop files to send to {alias}.") };
        Self { status, hint }
    }
    /// The title and hint, with the Find phone button on their right.
    fn head_h(&self, g: &Gfx, width: f32) -> f32 { (TEXT_Y + g.measure_wrapped(&self.hint, txt(12.5, 400), text_w(g, width))).max(CHIP_H) }
    pub fn height(&self, g: &Gfx, width: f32) -> f32 {
        self.head_h(g, width) + self.status.phones.len().min(SEND_PHONE_MAX) as f32 * (SP_S + SEND_ROW_H)
    }
    pub fn paint(&self, c: &mut Canvas, cx: &Ctx, x: f32, y: f32, width: f32) {
        let (head, tw) = (self.head_h(c.g, width), text_w(c.g, width));
        c.text("LocalSend", R::new(x, y, tw, 20.0), txt(13.0, 600), cx.theme.c(if crate::localsend::drag_hover() { "primary" } else { "onSurface" }), Align::Left);
        c.para(&self.hint, R::new(x, y + TEXT_Y, tw, head - TEXT_Y), txt(12.5, 400), cx.theme.c("onSurfaceVariant"), Align::Left);
        let button = R::new(x + tw + SP_M, y + (head - CHIP_H) / 2.0, width - tw - SP_M, CHIP_H);
        if self.status.busy {
            let label = if self.status.discovering { "Finding phone…" } else { "Sending…" };
            c.text(label, button, txt(12.5, 400), cx.theme.c("onSurfaceVariant"), Align::Right);
        } else {
            ui::chip(c, cx, button.x, button.y, SEND_REFRESH, Some("refresh"), FIND, false);
        }
        let mut sy = y + head + SP_S;
        for (i, phone) in self.status.phones.iter().take(SEND_PHONE_MAX).enumerate() {
            let selected = cx.state.v["localsendPhone"]["fingerprint"].as_str() == Some(phone.fingerprint.as_str());
            let r = R::new(x, sy, width, SEND_ROW_H);
            c.rect(r, 12.0, cx.theme.c(if selected { "secondaryContainer" } else { "surfaceContainerHigh" }));
            if !self.status.busy { c.hit(r, SEND_PHONE + i as u32); }
            c.text(&phone.alias, R::new(x + crate::tokens::CARD_INSET, sy + 12.0, (width - 2.0 * crate::tokens::CARD_INSET).max(0.0), 20.0), txt(13.0, 400), cx.theme.c(if selected { "onSecondaryContainer" } else { "onSurface" }), Align::Left);
            sy += SEND_ROW_H + SP_S;
        }
    }
}
