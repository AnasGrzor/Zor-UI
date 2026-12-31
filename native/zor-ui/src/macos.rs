//! The macOS desktop parts used by the coastal desktop: the menu bar and its menus, Control Center,
//! Notification Center, Spotlight and the system dialogs. They share one look, defined here.

pub mod apps;
pub mod center;
pub mod control;
pub mod desktop;
pub mod dialogs;
pub mod finder;
pub mod icons;
pub mod menubar;
pub mod menus;
pub mod pics;
pub mod shellmenu;
pub mod spotlight;
pub mod stacks;

use crate::{
    app::Ctx,
    conf::Config,
    desk::coastal,
    gfx::{alpha, Canvas, Color, Font, Gfx, Pixmap, R},
    glass,
};
use std::cell::Cell;

pub const CONTROL: &str = "control-center";
pub const CENTER: &str = "notification-center";
pub const SPOTLIGHT: &str = "spotlight";
pub const APPS: &str = "apps";
pub const QUICK: &str = "quick-look";
pub const INFO: &str = "finder-info";
pub const ABOUT: &str = "about-mac";
pub const CONFIRM: &str = "mac-confirm";
/// Room around a floating panel for its shadow.
pub const SHADOW: f32 = 24.0;
/// Space between the menu bar and a panel that hangs from it, and between a panel and the screen edge. It is less than
/// SHADOW, so a panel's window starts at the bar's edge and its shadow never takes the bar's clicks.
pub const EDGE_GAP: f32 = 8.0;

/// The coastal bar is the macOS menu bar.
pub fn on(cfg: &Config) -> bool { coastal::selected(cfg, "barStyle") }

/// The Apps panel stands in for the Start menu: the macOS bar is on and Settings has not turned this off.
pub fn apps_on(cfg: &Config) -> bool { on(cfg) && cfg.get("desktop.coastalOptions.apps").as_bool() != Some(false) }

/// Apple's system fonts when they are installed (their licence does not allow shipping them), else the closest one there is.
const FAMILIES: [&str; 7] = ["SF Pro Text", "SF Pro", "SF Pro Display", "SF UI Text", "SF UI Display", "Inter", "Segoe UI Variable Text"];

/// Draws with the macOS text font.
pub fn with_font(c: &mut Canvas, draw: impl FnOnce(&mut Canvas)) {
    let g = c.g;
    g.with_text_family(family(g), || draw(c));
}

/// Measures with the macOS text font.
pub fn measure(g: &Gfx, run: impl FnOnce()) { g.with_text_family(family(g), run) }

fn family(g: &Gfx) -> &'static str {
    thread_local! { static FOUND: Cell<Option<&'static str>> = const { Cell::new(None) }; }
    if let Some(name) = FOUND.get() { return name; }
    let name = FAMILIES.into_iter().find(|f| g.installed_family(f).is_some()).unwrap_or("");
    crate::log::line(&format!("macos: text font is {}", if name.is_empty() { "the desktop font, no Apple-like font is installed" } else { name }));
    FOUND.set(Some(name));
    name
}

/// A text font at its true macOS size: the desktop's own size and weight settings are cancelled out.
pub fn font(g: &Gfx, size: f32, weight: u16) -> Font {
    let (scale, shift) = g.text_prefs();
    // this family has no regular weight, and its light one is too thin at menu size
    let weight = if weight == 400 && size < 20.0 && family(g) == "SF UI Display" { 500 } else { weight };
    crate::gfx::txt(size / scale, (weight as i32 - shift).clamp(1, 1000) as u16)
}

pub fn width(g: &Gfx, s: &str, size: f32, weight: u16) -> f32 {
    let mut w = 0.0;
    g.with_text_family(family(g), || w = g.measure(s, font(g, size, weight)).0);
    w
}

/// System colors of the light and dark appearance.
#[derive(Clone, Copy)]
pub struct Look { pub dark: bool, pub ink: Color, pub dim: Color, pub line: Color, pub accent: Color, pub tile: Color, pub solid: Color }

pub const LIGHT: Look = Look { dark: false, ink: 0xD9000000, dim: 0x80000000, line: 0x1F000000, accent: 0xFF007AFF, tile: 0x14000000, solid: 0xFFF2F2F5 };
pub const DARK: Look = Look { dark: true, ink: 0xEBFFFFFF, dim: 0x8CFFFFFF, line: 0x29FFFFFF, accent: 0xFF0A84FF, tile: 0x24FFFFFF, solid: 0xFF26262A };

/// "Auto" appearance: it follows the coastal day and night, or the theme without that wallpaper.
pub fn look(cx: &Ctx) -> Look {
    let dark = if coastal::selected(&cx.cfg, "wallpaperStyle") { coastal::night(cx) } else { cx.theme.dark };
    if dark { DARK } else { LIGHT }
}

/// The theme colour names in the system colors, for a view that also draws in the desktop's own style.
pub fn palette(look: Look) -> std::collections::HashMap<String, Color> {
    let orange = if look.dark { 0xFFFF9F0A } else { 0xFFC93400 };
    let red = if look.dark { 0xFFFF453A } else { 0xFFD70015 };
    let hair = if look.dark { 0x66FFFFFF } else { 0x4D000000 }; // drawn at 0.4 as a divider
    let raised = if look.dark { 0x38FFFFFF } else { 0x24000000 };
    [("background", look.solid), ("onBackground", look.ink), ("surface", look.solid), ("surfaceContainerLowest", look.tile), ("surfaceContainerLow", look.tile),
        ("surfaceContainer", look.tile), ("surfaceContainerHigh", look.tile), ("surfaceContainerHighest", raised), ("onSurface", look.ink), ("onSurfaceVariant", look.dim),
        ("outline", look.dim), ("outlineVariant", hair), ("primary", look.accent), ("onPrimary", 0xFFFFFFFF), ("primaryContainer", look.accent), ("onPrimaryContainer", 0xFFFFFFFF),
        ("secondary", look.dim), ("onSecondary", 0xFFFFFFFF), ("secondaryContainer", look.accent), ("onSecondaryContainer", 0xFFFFFFFF),
        ("tertiary", orange), ("onTertiary", 0xFFFFFFFF), ("tertiaryContainer", alpha(orange, 0.22)), ("onTertiaryContainer", orange),
        ("error", red), ("onError", 0xFFFFFFFF), ("inverseSurface", look.ink), ("inverseOnSurface", look.solid)].into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

/// A thin macOS slider on the track `t` (6 px tall), `v` 0-1 filled. The caller adds the hit.
pub fn slider(c: &mut Canvas, t: R, v: f32, look: Look) {
    c.rect(t, t.h / 2.0, look.line);
    c.rect(R::new(t.x, t.y, (t.w * v).max(6.0), t.h), t.h / 2.0, look.accent);
    let knob = R::new(t.x + v * (t.w - 22.0), t.y - 5.0, 22.0, 16.0);
    c.rect(R::new(knob.x, knob.y + 1.0, knob.w, knob.h), 8.0, 0x33000000);
    c.rect(knob, 8.0, 0xFFFFFFFF);
}

type Shape = (f32, f32, f32, f32, f32);

/// Liquid Glass over a picture of what was behind the window when it opened.
#[derive(Default)]
pub struct Glass { back: Option<Pixmap>, kept: Option<(Vec<Shape>, bool, Pixmap)> }

impl Glass {
    pub fn set(&mut self, behind: Pixmap) { *self = Glass { back: Some(behind), kept: None }; }

    /// Fills every (rect, radius) with glass, its shadow and its lit edge.
    pub fn paint(&mut self, c: &mut Canvas, look: Look, shapes: &[(R, f32)]) {
        let s = c.scale;
        let px: Vec<Shape> = shapes.iter().map(|(r, rad)| (r.x * s, r.y * s, r.w * s, r.h * s, rad * s)).collect();
        if self.kept.as_ref().is_none_or(|k| k.0 != px || k.1 != look.dark) {
            let (w, h) = ((c.w * s).round() as u32, (c.h * s).round() as u32);
            let Some(mut out) = Pixmap::new(w, h) else { return };
            if let Some(mut layer) = Canvas::new(c.g, out.data_mut(), w, h, s, 0) {
                layer.shadow(6.0, 22.0, if look.dark { 0.42 } else { 0.22 }, |c, col| if let Some(col) = col { for (r, rad) in shapes { c.rect(*r, *rad, col); } });
                let level = if look.dark { 0.12 } else { 0.97 };
                let material = glass::Glass { frost: 0.02, haze: 17.0, pull: 55.0, rim: 9.0, sheen: 0.16, split: 0.04, tint: (level, level, level + 0.01),
                    tint_strength: if look.dark { 0.60 } else { 0.66 }, vivid: 1.5 };
                match self.back.as_ref().filter(|b| b.width() == w && b.height() == h).and_then(|b| glass::render(b, &px, &material, s)) {
                    Some(fill) => layer.image(&fill, R::default(), 1.0),
                    None => for (r, rad) in shapes { layer.rect(*r, *rad, look.solid); },
                }
                for (r, rad) in shapes { layer.outline(R::new(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0), rad - 0.5, 1.0, if look.dark { 0x30FFFFFF } else { 0x8CFFFFFF }); }
            }
            self.kept = Some((px, look.dark, out));
        }
        if let Some((_, _, img)) = &self.kept { c.image(img, R::default(), 1.0); }
    }
}

/// The screen under a window that is about to show (physical px).
pub fn behind(x: i32, y: i32, (w, h): (i32, i32)) -> Option<Pixmap> {
    let shot = crate::screen::grab(x, y, w, h, w, h)
        .and_then(|px| Pixmap::from_vec(px, tiny_skia::IntSize::from_wh(w as u32, h as u32)?));
    if shot.is_none() { crate::log::line("macos: could not read the screen behind a panel, drawing it solid"); }
    shot
}

/// Part of a picture of the screen; past its edges the nearest pixel repeats.
pub fn crop(img: &Pixmap, x: i32, y: i32, (w, h): (i32, i32)) -> Option<Pixmap> {
    let mut out = Pixmap::new(w.max(1) as u32, h.max(1) as u32)?;
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let src = img.data();
    for (row, line) in out.data_mut().chunks_exact_mut(w.max(1) as usize * 4).enumerate() {
        let sy = (y + row as i32).clamp(0, ih - 1);
        for (col, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let at = ((sy * iw + (x + col as i32).clamp(0, iw - 1)) * 4) as usize;
            px.copy_from_slice(&src[at..at + 4]);
        }
    }
    Some(out)
}

/// A round macOS switch, 38 x 22.
pub fn switch(c: &mut Canvas, x: f32, y: f32, on: bool, look: Look) {
    c.rect(R::new(x, y, 38.0, 22.0), 11.0, if on { look.accent } else { look.line });
    c.rect(R::new(if on { x + 14.0 } else { x + 2.0 }, y + 2.0, 22.0, 18.0), 9.0, 0xFFFFFFFF);
}

/// White text on the accent color, or the normal ink.
pub fn on_accent(lit: bool, look: Look) -> Color { if lit { 0xFFFFFFFF } else { look.ink } }

/// Mean brightness (0..1) of a BGRA picture's rows `0..rows`.
pub fn brightness(img: &Pixmap, rows: u32) -> f32 {
    let n = (img.width() * rows.clamp(1, img.height())) as usize;
    // every 7th pixel is plenty for an average
    let (sum, count) = img.data().as_chunks::<4>().0.iter().take(n).step_by(7)
        .fold((0.0, 0u32), |(sum, count), p| (sum + 0.0722 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.2126 * p[2] as f32, count + 1));
    sum / count.max(1) as f32 / 255.0
}

/// The chosen segment of a segmented control, which stands out of its track.
pub fn segment(look: Look) -> Color { if look.dark { 0x47FFFFFF } else { 0xFFFFFFFF } }

/// Corner radius of a sidebar's glass panel.
pub const SIDEBAR_RADIUS: f32 = 26.0;

/// A soft press or hover wash.
pub fn wash(look: Look, a: f32) -> Color { alpha(if look.dark { 0xFFFFFFFF } else { 0xFF000000 }, a) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_separates_a_dark_sky_from_a_light_one() {
        let mut img = Pixmap::new(20, 10).unwrap();
        img.fill(tiny_skia::Color::BLACK);
        assert_eq!(brightness(&img, 4), 0.0);
        img.fill(tiny_skia::Color::WHITE);
        assert!(brightness(&img, 40) > 0.99, "more rows than the picture has is fine");
    }

    #[test]
    fn crop_repeats_the_edge_outside_the_picture() {
        let mut img = Pixmap::new(2, 1).unwrap();
        img.data_mut().copy_from_slice(&[1, 1, 1, 255, 9, 9, 9, 255]);
        let out = crop(&img, -1, -1, (4, 2)).unwrap();
        let reds: Vec<u8> = out.data().as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        assert_eq!(reds, [1, 1, 9, 9, 1, 1, 9, 9]);
    }

    #[test]
    fn the_system_palette_has_every_theme_colour() {
        for look in [LIGHT, DARK] {
            let p = palette(look);
            for (name, _) in crate::conf::FALLBACK { assert!(p.contains_key(*name), "{name} would keep the wallpaper's colour"); }
        }
    }

    #[test]
    fn the_menu_bar_follows_the_coastal_bar_setting() {
        assert!(on(&Config::parse(r#"{"desktop":{"coastal":true}}"#)));
        assert!(!on(&Config::parse("{}")));
        assert!(!on(&Config::parse(r#"{"desktop":{"coastal":true,"coastalOptions":{"barStyle":"standard"}}}"#)));
    }
}
