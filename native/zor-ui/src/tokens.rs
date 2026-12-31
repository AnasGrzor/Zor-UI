//! Design tokens: the numbers the shared widgets (`ui.rs`) and the Settings layout (`settings/form.rs`)
//! draw with. Each value equals what was hard-coded there before, so naming them changes no pixels.
//! Change a value here and every widget that uses it follows.

// ---- spacing scale: a 4 px grid ----
/// Every gap and inset in the app is one of these, or a role built from them below. Add a step here before using a new number.
pub const SP_XS: f32 = 4.0;
pub const SP_S: f32 = 8.0;
pub const SP_M: f32 = 12.0;
pub const SP_L: f32 = 16.0;
pub const SP_XL: f32 = 24.0;
pub const SP_XXL: f32 = 32.0;
/// Roles, named for what they space. Each one is a step of the scale.
/// Inside a card, on every side.
pub const CARD_INSET: f32 = SP_M;
/// Above and below a chip, inside its row, and between two chips across the row.
pub const CHIP_EDGE_PAD: f32 = SP_S;
/// Above each usage row (a limit bar with its label).
pub const USAGE_GAP: f32 = SP_S;
/// Above a count or hint line that follows a block of rows.
pub const BLOCK_GAP: f32 = SP_M;
/// Between cards in a list.
pub const ITEM_GAP: f32 = SP_M;
/// Between sections or agents.
pub const SECTION_GAP: f32 = SP_XL;

// ---- spacing ----
/// Space between two rows in a Settings card. The divider line sits in the middle of it.
pub const ROW_GAP: f32 = 29.0;
/// Height of the divider line.
pub const HAIRLINE: f32 = 1.0;
/// Where the divider starts inside the row gap, so there is the same air above and below it.
pub const DIVIDER_Y: f32 = (ROW_GAP - HAIRLINE) / 2.0;
/// Settings groups have no card box. Space above the first row and below the last one, and the side inset
/// that lines the rows up with the group's title text.
pub const SECTION_PAD: f32 = 6.0;
pub const SECTION_INSET: f32 = 4.0;
/// Size of a group heading's plain accent icon, and the gap to its title.
pub const HEAD_ICON: f32 = 24.0;
pub const HEAD_GAP: f32 = 10.0;

// ---- corners ----
/// Chip height. A chip is a pill, so its corner radius is half of this.
pub const CHIP_H: f32 = 32.0;
pub const CHIP_R: f32 = CHIP_H / 2.0;
/// Slider track corner radius, and the radius of its fill.
pub const SLIDER_R: f32 = 17.0;
pub const SLIDER_FILL_R: f32 = 6.0;
/// Corner radius of a card: a box around a group of rows, or a session card in the Dynamic Island.
pub const CARD_R: f32 = 14.0;

// ---- controls ----
/// Space inside a chip, left and right, and between its icon and label.
pub const CHIP_PAD: f32 = 14.0;
pub const CHIP_ICON: f32 = 18.0;
pub const CHIP_ICON_GAP: f32 = 6.0;
/// The Settings switch: track size, the ring around its fill, and the knob radius off and on.
pub const SWITCH_W: f32 = 52.0;
pub const SWITCH_H: f32 = 32.0;
pub const SWITCH_RING: f32 = 2.0;
pub const KNOB_OFF_R: f32 = 8.0;
pub const KNOB_ON_R: f32 = 12.0;

// ---- states and elevation ----
/// Tint of `onSurface` over a control the pointer is on.
pub const HOVER_A: f32 = 0.08;
/// Opacity of the 1 px border of a popup panel.
pub const PANEL_EDGE_A: f32 = 0.45;
/// Drop shadow under a popup panel: offset down, blur and opacity.
pub const SHADOW_DY: f32 = 6.0;
pub const SHADOW_BLUR: f32 = 24.0;
pub const SHADOW_A: f32 = 0.35;

// ---- bar spacing: groups on the scale ----
/// Above and below the island's capsule in the macOS menu bar, which is only 31 px tall.
pub const MAC_ISLAND_GAP: f32 = 3.0;
/// Gap between two groups on the bar, across a horizontal bar or down a side bar.
pub const BAR_GROUP_GAP: f32 = SP_S;
/// Inside a group, left and right (horizontal) or top and bottom (side bar).
pub const BAR_GROUP_PAD: f32 = SP_S;
/// The clock is the one group with more air than the others.
pub const CLOCK_PAD: f32 = SP_M;
/// Margin from the screen edge to the bar: a floating bar, and a flat one that is attached to the edge.
pub const BAR_EDGE: f32 = SP_S;
pub const BAR_EDGE_FLAT: f32 = SP_M;

// ---- bar spacing ----
/// Width of a workspace button, and of the active one (a wider accent pill) on a horizontal bar.
pub const WS_W: f32 = 26.0;
pub const WS_ACTIVE_W: f32 = 44.0;

// ---- settings navigation rail ----
/// One page in the rail: its height, the step to the next one, and the corner radius of its highlight.
/// Tight enough that all 13 pages fit a default-height window without scrolling.
pub const NAV_ITEM_H: f32 = 38.0;
pub const NAV_STEP: f32 = 45.0;
pub const NAV_R: f32 = 12.0;
/// Room above each category's first page in the rail, for the category name (11 px text plus air).
pub const NAV_HEAD_H: f32 = 28.0;
/// Left edge and width of the rail, the divider line between rail and page, and the left edge of the page.
/// The rail ends 16 px before the divider and the page starts 35 px after it.
pub const NAV_X: f32 = 22.0;
pub const NAV_W: f32 = 200.0;
pub const DIVIDER_X: f32 = 238.0;
pub const PAGE_X: f32 = 274.0;
/// Collapsed rail dimensions for compact mode / icon-only navigation.
pub const NAV_COLLAPSED_W: f32 = 48.0;
pub const DIVIDER_COLLAPSED_X: f32 = NAV_X + NAV_COLLAPSED_W + 16.0;
pub const PAGE_COLLAPSED_X: f32 = DIVIDER_COLLAPSED_X + 35.0;
/// Top edge of the page area. The title starts here, so this is the air above it (the rail starts at 22).
pub const PAGE_Y: f32 = 44.0;
/// Air above and below the section jump chips under a Settings page title.
pub const JUMP_PAD: f32 = 8.0;
/// Corner radius for interactive preview studios and cards.
pub const STUDIO_R: f32 = 16.0;
/// Room kept free on the Settings page's right edge for the scrollbar: cards stop this far from the thumb's side.
pub const SCROLL_GUTTER: f32 = 24.0;
/// Room any other scrolled list keeps free on its right for `ui::Scroll::region`'s thumb. The hovered
/// thumb starts 6 px in from the edge, so content stops 8 px before it.
pub const BAR_ROOM: f32 = 14.0;

// ---- island panel ----
/// Width of the Dynamic Island panel (the window adds a margin each side for the shadow), and the transport buttons in it.
pub const ISLAND_W: f32 = 420.0;
pub const TRANSPORT_BTN: f32 = 44.0;
/// Gap above the volume slider in the Dynamic Island, between it and the lyrics block above it.
pub const ISLAND_VOL_GAP: f32 = SP_S;
/// Edge of the panel to its content: a 1 px border and 14 px of padding.
pub const ISLAND_PAD: f32 = 15.0;
/// Gap between two sections of the panel: 12 px, the 1 px divider, then 12 px more.
pub const ISLAND_SEP: f32 = 25.0;
/// Gap from an agent's usage bars down to its first session card.
pub const ISLAND_SESS_LEAD: f32 = 12.0;
/// Room the window leaves around the panel for its shadow, on each side.
pub const ISLAND_SHADOW_ROOM: f32 = 12.0;
/// Corner radius of the panel.
pub const ISLAND_PANEL_R: f32 = 28.0;
/// Corner radius of the album art and of the big play button.
pub const ISLAND_ART_R: f32 = 20.0;
/// Corner radius of a 24 px filter chip and of a permit option row.
pub const ISLAND_ROW_R: f32 = 12.0;
/// Corner radius of an 18 px state pill, and of an agent header's hover box.
pub const ISLAND_PILL_R: f32 = 9.0;
/// Corner radius of the count badge on a tab (16 px tall).
pub const ISLAND_BADGE_R: f32 = 8.0;
/// Corner radius of a clipboard history thumbnail.
pub const ISLAND_THUMB_R: f32 = 8.0;
/// Corner radius of a 22 px text button (Dismiss, Clear all).
pub const ISLAND_BTN_R: f32 = 11.0;
/// Corner radius of a usage bar (6 px tall).
pub const ISLAND_BAR_R: f32 = 3.0;
/// Gap between two island rows or blocks: two notifications or clipboard rows, a clip and its text, a block and its buttons.
pub const ISLAND_GAP: f32 = 10.0;
/// Inset of text from the edge of a lyric line or a question, and the width a wrapped text keeps free on its right.
pub const ISLAND_TEXT_INSET: f32 = 8.0;
/// Inset of the typed text from the left of the reply box, and the room kept free on its right for the mic and send buttons.
pub const ISLAND_BOX_PAD: f32 = 14.0;
/// Where a section title starts: right of its 16 px icon, with a 6 px gap.
pub const ISLAND_TITLE_X: f32 = 22.0;
/// Height of a section header row: its 16 px icon or title, then the 10 px gap under it.
pub const ISLAND_HEAD_H: f32 = 26.0;
/// Inside a text button (Dismiss, Clear all): space left of the icon and right of the label.
pub const ISLAND_BTN_PAD: f32 = 9.0;
/// An agent's label is indented past the 16 px chevron slot and its 4 px gap.
pub const ISLAND_INDENT: f32 = 20.0;
/// A subagent line: how far its text is indented from the card edge.
pub const ISLAND_SUB_INDENT: f32 = 14.0;
/// The gap in a subagent line: the space above each line.
pub const ISLAND_SUB_GAP: f32 = 3.0;

// ---- quick panel (right sidebar) ----
/// Space between the panel edge and its content.
pub const QP_PAD: f32 = 18.0;
/// A toggle tile: height, and the gap between tiles (across and down).
pub const TILE_H: f32 = 58.0;
pub const TILE_GAP: f32 = 10.0;
/// A volume, mic or brightness slider: height, and the gap between two of them.
pub const QP_SLIDER_H: f32 = 44.0;
pub const QP_SLIDER_GAP: f32 = 10.0;

// ---- glass, accent and surface steps ----
/// Opacity of the light 1 px border around a glass bar group.
pub const GLASS_EDGE_A: f32 = 0.55;
/// Accent boost: the wallpaper's `primary` is pushed toward the brighter, more saturated Tidepool accent.
/// Value is raised only in a dark theme, so `onPrimary` text keeps its contrast in a light one.
pub const ACCENT_SAT: f32 = 1.15;
pub const ACCENT_VAL: f32 = 1.05;
/// Idle chips sit one step above the `surfaceContainerLow` cards they are drawn on.
pub const CONTROL_SURFACE: &str = "surfaceContainerHigh";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spacing_scale_is_a_4_px_grid_and_grows() {
        for v in [SP_XS, SP_S, SP_M, SP_L, SP_XL, SP_XXL] { assert_eq!(v % 4.0, 0.0, "{v} is off the grid"); }
        assert!(SP_XS < SP_S && SP_S < SP_M && SP_M < SP_L && SP_L < SP_XL && SP_XL < SP_XXL);
        for role in [CARD_INSET, CHIP_EDGE_PAD, USAGE_GAP, BLOCK_GAP, ITEM_GAP, SECTION_GAP, BAR_GROUP_GAP, BAR_GROUP_PAD, CLOCK_PAD, BAR_EDGE, BAR_EDGE_FLAT] { assert_eq!(role % 4.0, 0.0, "role {role} is off the grid"); }
        assert!(BAR_GROUP_GAP >= SP_S && BAR_GROUP_PAD >= SP_S, "a bar group keeps at least 8 px around its content");
    }

    #[test]
    fn the_divider_has_the_same_air_above_and_below() {
        assert_eq!(DIVIDER_Y, ROW_GAP - DIVIDER_Y - HAIRLINE);
        assert!(SECTION_PAD < ROW_GAP / 2.0, "a group edge is tighter than a divider gap, since no box frames it");
    }

    #[test]
    fn a_settings_row_is_at_least_as_tall_as_its_pitch_needs() {
        // a 40 px control plus the gap gives a row pitch near 70 px, and the divider falls on a whole pixel
        assert!(40.0 + ROW_GAP >= 68.0);
        assert_eq!(DIVIDER_Y.fract(), 0.0);
    }

    #[test]
    fn chips_and_the_switch_are_pills() {
        assert_eq!(CHIP_R * 2.0, CHIP_H);
        let inner = SWITCH_H - 2.0 * SWITCH_RING;
        assert!(KNOB_ON_R * 2.0 <= inner, "the knob fits inside the switch fill");
        assert!(KNOB_OFF_R < KNOB_ON_R, "the knob grows when the switch is on");
        assert!(SWITCH_W > SWITCH_H, "the switch is wider than it is tall");
    }

    #[test]
    fn nav_items_do_not_touch_and_have_square_ish_highlights() {
        assert!(NAV_STEP > NAV_ITEM_H, "a gap between two pages");
        assert!(NAV_R < NAV_ITEM_H / 2.0, "a rounded box, not a pill");
    }

    #[test]
    fn rail_divider_and_page_have_room_between_them() {
        assert!(DIVIDER_X - (NAV_X + NAV_W) >= 16.0, "rail to divider");
        assert!(PAGE_X - (DIVIDER_X + 1.0) >= 32.0, "divider to page");
        assert!(DIVIDER_COLLAPSED_X - (NAV_X + NAV_COLLAPSED_W) >= 16.0, "collapsed rail to divider");
        assert!(PAGE_COLLAPSED_X - (DIVIDER_COLLAPSED_X + 1.0) >= 32.0, "collapsed divider to page");
    }

    #[test]
    fn the_page_title_has_air_above_it() {
        assert!(PAGE_Y >= NAV_X + 16.0, "more room above the title than the rail margin");
    }

    #[test]
    fn the_island_panel_fits_its_controls() {
        // previous, play (60 px) and next sit in a row inside the panel's 15 px border and padding
        assert!(ISLAND_W - 30.0 >= 2.0 * TRANSPORT_BTN + 60.0 + 2.0 * 10.0);
        assert!(TRANSPORT_BTN >= 44.0, "a comfortable tap target");
    }

    #[test]
    fn scrolled_content_clears_the_hovered_thumb() {
        // ui::Scroll::region draws the hovered thumb from 6 px in from the right edge
        assert!(BAR_ROOM - 6.0 >= 8.0);
        assert!(SCROLL_GUTTER >= BAR_ROOM);
    }

    #[test]
    fn alphas_are_fractions() {
        for a in [HOVER_A, PANEL_EDGE_A, SHADOW_A, GLASS_EDGE_A] { assert!(a > 0.0 && a < 1.0); }
    }

    /// A spacing, radius or edge const with a plain number is a token that belongs in this file.
    fn is_spacing_const(line: &str) -> bool {
        const SUFFIXES: [&str; 9] = ["_PAD", "_GAP", "_INSET", "_R", "_RADIUS", "_EDGE", "_SP", "_MARGIN", "_GUTTER"];
        const EXACT: [&str; 7] = ["PAD", "GAP", "MARGIN", "INSET", "R", "SEP", "SESS_LEAD"];
        let t = line.trim_start();
        let t = t.strip_prefix("pub ").or_else(|| t.strip_prefix("pub(crate) ")).unwrap_or(t);
        let Some(rest) = t.strip_prefix("const ") else { return false };
        let Some((name, tail)) = rest.split_once(": f32 = ") else { return false };
        // a trailing `// comment` on the line is not part of the value
        let Some(number) = tail.split("//").next().and_then(|v| v.trim_end().strip_suffix(';')) else { return false };
        let spacing_name = SUFFIXES.iter().any(|s| name.ends_with(s)) || EXACT.contains(&name);
        !number.is_empty() && number.chars().all(|c| c.is_ascii_digit() || c == '.') && spacing_name
    }

    #[test]
    fn no_spacing_const_is_declared_outside_tokens() {
        assert!(is_spacing_const("const CARD_PAD: f32 = 12.0;"), "the scan must catch a plain-number spacing const");
        assert!(!is_spacing_const("const CARD_PAD: f32 = crate::tokens::CARD_INSET;"), "an alias of a token is fine");
        assert!(is_spacing_const("const PAD: f32 = 15.0; // border"), "a trailing comment must not hide the value");
        assert!(!is_spacing_const("const PREVIEW_W: f32 = 200.0;"), "a width is not a spacing const");
        // One-off sizes that stay local on purpose: paste the whole declaration line here to allow it.
        // settings/picker.rs: the colour picker popup's own inset (its 300 px panel). Local to that file, which this pass does not edit.
        // island_legacy.rs: the committed island panel (island.version = "current"); its own copy of the padding, not in this pass.
        // bar.rs: the gap between the side groups and the centre, inside one layout function.
        // bar.rs: the space between scrolling text and its looping copy; part of the scroll motion, not layout padding.
        const ALLOW: &[(&str, &str)] = &[
            ("settings/picker.rs", "const PAD: f32 = 14.0;"),
            ("island_legacy.rs", "const PAD: f32 = 15.0;"),
            ("island_legacy.rs", "const SEP: f32 = 25.0;"),
            ("bar.rs", "const MARGIN: f32 = 12.0;"),
            ("bar.rs", "const SCROLL_GAP: f32 = 32.0;"),
        ];
        let files: [(&str, &str); 10] = [
            ("settings/form.rs", include_str!("settings/form.rs")),
            ("settings/pages.rs", include_str!("settings/pages.rs")),
            ("settings/layout.rs", include_str!("settings/layout.rs")),
            ("settings/picker.rs", include_str!("settings/picker.rs")),
            ("settings/wallpaper.rs", include_str!("settings/wallpaper.rs")),
            ("settings/store.rs", include_str!("settings/store.rs")),
            ("settings.rs", include_str!("settings.rs")),
            ("island.rs", include_str!("island.rs")),
            ("island_legacy.rs", include_str!("island_legacy.rs")),
            ("bar.rs", include_str!("bar.rs")),
        ];
        let mut hits = Vec::new();
        for (file, src) in files {
            for line in src.lines() {
                if is_spacing_const(line) && !ALLOW.iter().any(|(f, t)| *f == file && line.contains(t)) {
                    hits.push(format!("{file}: {}", line.trim()));
                }
            }
        }
        assert!(hits.is_empty(), "move these into tokens.rs, or allow them in ALLOW:\n{}", hits.join("\n"));
    }
}
