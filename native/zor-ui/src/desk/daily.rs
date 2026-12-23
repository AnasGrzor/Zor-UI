//! Four Daily clock layouts used by community presets.
use crate::{
    app::Ctx, conf::Theme,
    gfx::{cookie_points, ico, polygon, txt, Align, Canvas, R},
    tokens::{CARD_INSET, SP_S},
    util::{clock, date_fmt},
    weather,
};
use windows::Win32::Foundation::SYSTEMTIME;

pub const OPTIONS: [(&str, &str); 4] = [("badge", "Badge"), ("morning", "Morning"), ("script", "Script"), ("bold", "Bold")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant { Badge, Morning, Script, Bold }

impl Variant {
    pub fn parse(value: &str) -> Self {
        match value {
            "morning" => Self::Morning,
            "script" => Self::Script,
            "bold" => Self::Bold,
            _ => Self::Badge,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Badge => "badge",
            Self::Morning => "morning",
            Self::Script => "script",
            Self::Bold => "bold",
        }
    }

    pub fn height(self) -> f32 {
        match self {
            Self::Badge => 244.0,
            Self::Morning => 208.0,
            Self::Script => 204.0,
            Self::Bold => 192.0,
        }
    }
}

pub struct Display {
    time: String,
    weekday: String,
    date: String,
    month: String,
    day: u16,
    greeting: &'static str,
    weather: String,
    icon: &'static str,
    battery: Option<String>,
}

impl Display {
    pub fn current(cx: &Ctx, now: &SYSTEMTIME, h24: bool) -> Self {
        let unit = cx.cfg.str("tempUnit");
        let weather = cx.weather.as_ref().map(|w| (w.status, weather::temp(w, unit)));
        let battery = cx.battery.map(|b| b.percent);
        Self::from_readings(now, h24, weather, battery)
    }

    pub fn sample(unit: &str) -> Self {
        let now = SYSTEMTIME { wYear: 2026, wMonth: 6, wDay: 15, wDayOfWeek: 1, wHour: 9, wMinute: 41, ..Default::default() };
        let degrees = if unit == "F" { "75°F" } else { "24°C" };
        Self::from_readings(&now, true, Some(("cloudy_day", degrees.into())), Some(78.0))
    }

    fn from_readings(now: &SYSTEMTIME, h24: bool, current: Option<(&str, String)>, battery: Option<f32>) -> Self {
        let (icon, weather) = current.map_or(("schedule", String::new()), |(status, temperature)| {
            (weather::icon(status), format!("{temperature}  ·  {}", weather::text(status)))
        });
        Self {
            time: clock(now.wHour, now.wMinute, h24),
            weekday: date_fmt(now, "dddd"),
            date: date_fmt(now, "MMMM d, yyyy"),
            month: date_fmt(now, "MMMM"),
            day: now.wDay,
            greeting: greeting(now.wHour),
            weather,
            icon,
            battery: battery.map(|p| format!("Battery {p:.0}%")),
        }
    }
}

fn greeting(hour: u16) -> &'static str {
    match hour {
        0..=5 => "Good night",
        6..=11 => "Good morning",
        12..=18 => "Good afternoon",
        _ => "Good evening",
    }
}

pub fn paint(c: &mut Canvas, theme: &Theme, card: R, variant: Variant, data: &Display) {
    let x = card.x + CARD_INSET;
    let y = card.y + CARD_INSET;
    let w = card.w - 2.0 * CARD_INSET;
    let line = |dy, height| R::new(x, y + dy, w, height);
    let fg = theme.c("onSurface");
    let muted = theme.c("onSurfaceVariant");
    let accent = theme.c("primary");
    let bg = theme.c("surfaceContainerLow");
    let time_fg = theme.c("onSecondaryContainer");
    c.rect(card, 23.0, bg);
    match variant {
        Variant::Badge => {
            let badge = R::new(x, y, 78.0, 78.0);
            if let Some(path) = polygon(&cookie_points(x + 39.0, y + 39.0, 39.0, 12, 0.055, 144)) {
                c.fill_path(&path, theme.c("secondaryContainer"));
            }
            c.icon(data.icon, badge, ico(34.0, true), time_fg);
            let dx = badge.x + badge.w + CARD_INSET;
            let dw = w - badge.w - CARD_INSET;
            c.text(&data.day.to_string(), R::new(dx, y, dw, 50.0), txt(38.0, 600), fg, Align::Left);
            c.text(&format!("{} · {}", data.weekday, data.month), R::new(dx, y + 50.0, dw, 24.0), txt(13.0, 400), muted, Align::Left);
            c.text(data.greeting, line(94.0, 42.0), txt(27.0, 400), fg, Align::Left);
            c.text(&data.weather, line(142.0, 22.0), txt(13.0, 400), muted, Align::Left);
            let pill = R::new(x, y + 176.0, 112.0, 40.0);
            c.rect(pill, 20.0, theme.c("secondaryContainer"));
            c.text(&data.time, pill, txt(18.0, 600), time_fg, Align::Center);
        }
        Variant::Morning => {
            c.text(data.greeting, line(0.0, 38.0), txt(26.0, 400), accent, Align::Left);
            c.text(&data.weekday.to_uppercase(), line(44.0, 26.0), txt(18.0, 700), fg, Align::Left);
            c.text(&data.date.to_uppercase(), line(74.0, 26.0), txt(18.0, 700), fg, Align::Left);
            c.line((x, y + 112.0), (x + w.min(90.0), y + 112.0), 1.0, muted);
            let detail = data.battery.as_deref().unwrap_or(&data.weather);
            c.text(detail, line(122.0, 24.0), txt(13.0, 400), muted, Align::Left);
            let time = R::new(x + 24.0 + SP_S, y + 152.0, w - 24.0 - SP_S, 30.0);
            c.icon("schedule", R::new(x, time.y, 24.0, time.h), ico(18.0, false), accent);
            c.text(&data.time, time, txt(18.0, 600), fg, Align::Left);
        }
        Variant::Script => {
            c.text(&data.time, line(0.0, 32.0), txt(23.0, 600), fg, Align::Left);
            let title = format!("{}.", data.weekday);
            let measured = c.g.measure(&title, txt(48.0, 400)).0;
            let size = 48.0 * (w / measured.max(1.0)).min(1.0);
            c.text(&title, line(38.0, 64.0), txt(size, 400), accent, Align::Left);
            let date_width = (c.g.measure(&data.date, txt(13.0, 500)).0 + 2.0 * CARD_INSET).min(w);
            let date = R::new(x, y + 108.0, date_width, 32.0);
            c.rect(date, 12.0, theme.c("secondaryContainer"));
            c.text(&data.date, date, txt(13.0, 500), time_fg, Align::Center);
            c.text(&data.weather, line(150.0, 24.0), txt(13.0, 400), muted, Align::Left);
        }
        Variant::Bold => {
            let time_width = c.g.measure(&data.time, txt(54.0, 700)).0;
            let size = 54.0 * (w / time_width.max(1.0)).min(1.0);
            c.text(&data.time, line(0.0, 72.0), txt(size, 700), accent, Align::Left);
            c.text(&data.weekday.to_uppercase(), line(80.0, 26.0), txt(18.0, 700), fg, Align::Left);
            c.text(&data.date, line(112.0, 20.0), txt(14.0, 500), muted, Align::Left);
            c.text(&data.weather, line(142.0, 22.0), txt(13.0, 400), muted, Align::Left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_clock_formats_live_and_preview_readings() {
        let demo = Display::sample("F");
        assert_eq!(demo.time, "09:41");
        assert_eq!(demo.day, 15);
        assert!(demo.weather.starts_with("75°F"));
        assert_eq!(demo.battery.as_deref(), Some("Battery 78%"));
        let empty = Display::from_readings(&SYSTEMTIME { wHour: 22, ..Default::default() }, true, None, None);
        assert_eq!(empty.greeting, "Good evening");
        assert_eq!(empty.icon, "schedule");
        assert!(empty.weather.is_empty());
        assert!(empty.battery.is_none());
    }
}
