//! Menu bar and Dock symbols drawn as vectors, at the proportions macOS uses.

use crate::gfx::{alpha, Canvas, Color, Geom, R};
use tiny_skia::{PathBuilder, Transform};

const APPLE: &str = "M12.152 6.896c-.948 0-2.415-1.078-3.96-1.04-2.04.027-3.91 1.183-4.961 3.014-2.117 3.675-.546 9.103 1.519 12.09 1.013 1.454 2.208 3.09 3.792 3.039 1.52-.065 2.09-.987 3.935-.987 1.831 0 2.35.987 3.96.948 1.637-.026 2.676-1.48 3.676-2.948 1.156-1.688 1.636-3.325 1.662-3.415-.039-.013-3.182-1.221-3.22-4.857-.026-3.04 2.48-4.494 2.597-4.559-1.429-2.09-3.623-2.324-4.39-2.376-2-.156-3.675 1.09-4.61 1.09zM15.53 3.83c.843-1.012 1.4-2.427 1.245-3.83-1.207.052-2.662.805-3.532 1.818-.78.896-1.454 2.338-1.273 3.714 1.338.104 2.715-.688 3.559-1.701z";

/// Reads the SVG path commands these icons use: M, L, C (absolute or relative) and Z.
fn svg(d: &str) -> Option<Geom> {
    let mut b = PathBuilder::new();
    let (mut at, mut start, mut cmd) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32), 'M');
    let bytes = d.as_bytes();
    let mut i = 0;
    let mut nums: Vec<f32> = vec![];
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_ascii_alphabetic() {
            cmd = ch;
            nums.clear();
            i += 1;
            if matches!(ch, 'z' | 'Z') { b.close(); at = start; }
            continue;
        }
        if ch == ' ' || ch == ',' { i += 1; continue; }
        // a number ends at a sign or at its second dot ("0-2.4", ".9.1")
        let from = i;
        let mut dot = false;
        while i < bytes.len() {
            match bytes[i] { b'-' if i > from => break, b'.' if dot => break, b'.' => dot = true, b'-' | b'0'..=b'9' => {} _ => break }
            i += 1;
        }
        nums.push(d[from..i].parse().ok()?);
        let need = if matches!(cmd, 'c' | 'C') { 6 } else { 2 };
        if nums.len() < need { continue; }
        let (ox, oy) = if cmd.is_ascii_lowercase() { at } else { (0.0, 0.0) };
        let p = |k: usize| (nums[k] + ox, nums[k + 1] + oy);
        let end = p(need - 2);
        match cmd {
            'M' | 'm' => { b.move_to(end.0, end.1); start = end; }
            'L' | 'l' => b.line_to(end.0, end.1),
            'C' | 'c' => { let (q, r) = (p(0), p(2)); b.cubic_to(q.0, q.1, r.0, r.1, end.0, end.1); }
            _ => return None,
        }
        at = end;
        nums.clear();
    }
    b.finish()
}

/// The Apple logo, `h` tall, centred on (x, y).
pub fn apple(c: &mut Canvas, x: f32, y: f32, h: f32, col: Color) {
    let s = h / 24.0;
    if let Some(p) = svg(APPLE).and_then(|p| p.transform(Transform::from_row(s, 0.0, 0.0, s, x - 12.0 * s, y - 12.0 * s))) { c.fill_path(&p, col); }
}

/// A ring sector as a filled shape, angles in radians from straight up.
fn sector(cx: f32, cy: f32, inner: f32, outer: f32, half: f32) -> Option<Geom> {
    let at = |r: f32, a: f32| (cx + r * a.sin(), cy - r * a.cos());
    let steps = 24;
    let mut pts: Vec<(f32, f32)> = (0..=steps).map(|i| at(outer, -half + 2.0 * half * i as f32 / steps as f32)).collect();
    if inner <= 0.0 { pts.push((cx, cy)) } else { pts.extend((0..=steps).rev().map(|i| at(inner, -half + 2.0 * half * i as f32 / steps as f32))); }
    crate::gfx::polygon(&pts)
}

/// The Wi-Fi fan, `w` wide, centred on (x, y): `bars` 0..=3 are lit, the rest dimmed. `off` strikes it through.
pub fn wifi(c: &mut Canvas, x: f32, y: f32, w: f32, bars: u32, off: bool, col: Color) {
    let half: f32 = 0.80;
    let r = w / 2.0 / half.sin();
    let cy = y + r * 0.5;
    for (i, (a, b)) in [(0.0, 0.30), (0.45, 0.66), (0.81, 1.0)].into_iter().enumerate() {
        if let Some(p) = sector(x, cy, a * r, b * r, half) { c.fill_path(&p, if !off && i < bars as usize { col } else { alpha(col, 0.32) }); }
    }
    if off { c.line((x - w * 0.40, y - w * 0.36), (x + w * 0.40, y + w * 0.36), w * 0.09, col); }
}

/// The battery, 25 x 12: the level inside a rounded shell with its cap. `ink` draws the shell, `fill` the level.
pub fn battery(c: &mut Canvas, x: f32, y: f32, percent: f32, charging: bool, ink: Color, fill: Color) {
    c.outline(R::new(x + 0.5, y - 5.5, 21.0, 11.0), 3.6, 1.0, alpha(ink, 0.42));
    c.rect(R::new(x + 23.0, y - 2.0, 1.6, 4.0), 0.8, alpha(ink, 0.5));
    let w = 18.0 * (percent / 100.0).clamp(0.0, 1.0);
    if w > 0.5 { c.rect(R::new(x + 2.0, y - 4.0, w, 8.0), 2.2, fill); }
    if charging {
        let bolt = [(12.6, -6.2), (6.8, 0.9), (10.7, 0.9), (9.4, 6.2), (15.2, -0.9), (11.3, -0.9)];
        if let Some(p) = crate::gfx::polygon(&bolt.map(|(px, py)| (x + px, y + py))) { c.fill_path(&p, ink); }
    }
}

/// The Spotlight magnifier, `s` across, centred on (x, y).
pub fn search(c: &mut Canvas, x: f32, y: f32, s: f32, col: Color) {
    let r = s * 0.36;
    let (cx, cy) = (x - s * 0.09, y - s * 0.09);
    let w = s * 0.115;
    c.arc(cx, cy, r, 1.0, w, col);
    let k = r * std::f32::consts::FRAC_1_SQRT_2 + w * 0.3;
    c.line((cx + k, cy + k), (x + s * 0.43, y + s * 0.43), w * 1.15, col);
}

/// The Control Center symbol: two switches, the upper one on.
pub fn control(c: &mut Canvas, x: f32, y: f32, w: f32, col: Color) {
    let h = w * 0.40;
    let r = h / 2.0;
    let (left, line) = (x - w / 2.0, w * 0.075);
    let (top, low) = (y - h - w * 0.05, y + w * 0.05);
    c.outline(R::new(left + line / 2.0, top + line / 2.0, w - line, h - line), r - line / 2.0, line, col);
    c.circle(left + r, top + r, r * 0.52, col);
    // the lower switch is solid, with its knob cut out on the right
    let hole = (left + w - r, low + r, r * 0.55);
    let mut b = PathBuilder::new();
    if let Some(p) = crate::gfx::round_rect(R::new(left, low, w, h), r) { b.push_path(&p); }
    // wound against the shell, so the nonzero fill leaves it open
    let n = 24;
    for i in 0..n {
        let a = -(i as f32) / n as f32 * std::f32::consts::TAU;
        let (px, py) = (hole.0 + hole.2 * a.cos(), hole.1 + hole.2 * a.sin());
        if i == 0 { b.move_to(px, py) } else { b.line_to(px, py) }
    }
    b.close();
    if let Some(p) = b.finish() { c.fill_path(&p, col); }
}

/// Now Playing: a ring around a play triangle.
pub fn now_playing(c: &mut Canvas, x: f32, y: f32, s: f32, col: Color) {
    c.arc(x, y, s * 0.45, 1.0, s * 0.09, col);
    let k = s * 0.19;
    if let Some(p) = crate::gfx::polygon(&[(x - k * 0.75, y - k * 1.1), (x + k * 1.25, y), (x - k * 0.75, y + k * 1.1)]) { c.fill_path(&p, col); }
}

/// The Finder tile: a two-tone smiling face on a rounded square, `side` across.
pub fn finder(c: &mut Canvas, x: f32, y: f32, side: f32, opacity: f32) {
    let r = R::new(x - side / 2.0, y - side / 2.0, side, side);
    let rad = side * 0.235;
    let at = |px: f32, py: f32| (r.x + px * side, r.y + py * side);
    c.gradient_rect(r, rad, alpha(0xFFF7FBFF, opacity), alpha(0xFFD3E7FA, opacity), false);
    // the blue half, its edge running down the profile's nose
    let edge = [(0.60, 0.0), (0.535, 0.14), (0.485, 0.32), (0.465, 0.50), (0.462, 0.565), (0.57, 0.565), (0.565, 0.72), (0.585, 0.87), (0.62, 1.0)];
    let mut blue = vec![at(0.0, 0.0)];
    blue.extend(edge.iter().map(|&(px, py)| at(px, py)));
    blue.push(at(0.0, 1.0));
    c.clip_round(r, rad, |c| c.clip(crate::gfx::polygon(&blue), |c| c.gradient_rect(r, 0.0, alpha(0xFF22B7FA, opacity), alpha(0xFF1766EA, opacity), false)));
    let ink = alpha(0xFF10294A, opacity);
    let w = side * 0.045;
    c.polyline(&edge[1..8].iter().map(|&(px, py)| at(px, py)).collect::<Vec<_>>(), w * 0.7, ink);
    for ex in [0.27, 0.74] { c.line(at(ex, 0.30), at(ex, 0.41), w, ink); }
    let smile: Vec<_> = (0..=20).map(|i| { let t = i as f32 / 20.0; at(0.18 + 0.65 * t, 0.66 + 0.15 * (t * std::f32::consts::PI).sin()) }).collect();
    c.polyline(&smile, w, ink);
}

/// The Trash: a translucent tapered bin, with paper in it when `full`.
pub fn trash(c: &mut Canvas, x: f32, y: f32, side: f32, full: bool, opacity: f32) {
    let at = |px: f32, py: f32| (x + (px - 0.5) * side, y + (py - 0.5) * side);
    let body = [at(0.17, 0.17), at(0.83, 0.17), at(0.74, 0.93), at(0.70, 0.97), at(0.30, 0.97), at(0.26, 0.93)];
    if full {
        for (px, py, s) in [(0.36, 0.15, 0.15), (0.54, 0.11, 0.17), (0.67, 0.17, 0.12)] {
            let (cx, cy) = at(px, py);
            let pts: Vec<_> = (0..9).map(|i| { let a = i as f32 / 9.0 * std::f32::consts::TAU; let r = s * side * if i % 2 == 0 { 1.0 } else { 0.78 }; (cx + r * a.cos(), cy + r * a.sin()) }).collect();
            if let Some(p) = crate::gfx::polygon(&pts) { c.fill_path(&p, alpha(0xFFF4F6F9, opacity)); }
            c.polyline(&pts, side * 0.012, alpha(0xFFB9C1CC, opacity));
        }
    }
    let area = R::new(x - side / 2.0, y - side / 2.0, side, side);
    c.clip(crate::gfx::polygon(&body), |c| {
        c.gradient_rect(area, 0.0, alpha(0xFFF9FBFD, 0.82 * opacity), alpha(0xFFBEC8D4, 0.82 * opacity), false);
        for i in 0..7 { // the ribs, leaning in towards the base
            let t = i as f32 / 6.0;
            c.line(at(0.23 + 0.54 * t, 0.24), at(0.31 + 0.38 * t, 0.92), side * 0.016, alpha(0xFF8492A4, 0.45 * opacity));
        }
    });
    let (lx, ly) = at(0.13, 0.12);
    c.rect(R::new(lx, ly, side * 0.74, side * 0.07), side * 0.035, alpha(0xFFFFFFFF, 0.95 * opacity));
    c.outline(R::new(lx, ly, side * 0.74, side * 0.07), side * 0.035, 0.8, alpha(0xFF98A5B5, 0.7 * opacity));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_apple_path_parses_inside_its_24_unit_box() {
        let b = svg(APPLE).expect("valid path").bounds();
        assert!(b.left() > 0.0 && b.right() < 24.0 && b.top() >= -0.1 && b.bottom() <= 24.1, "{b:?}");
        assert!(b.height() > 23.0, "both the body and the leaf are there");
        assert!(svg("M0 0q1 1 2 2").is_none(), "an unsupported command is refused, not misdrawn");
    }
}
