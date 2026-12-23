//! Weather: location from ipinfo.io, current weather from Open-Meteo.

use crate::util::http_get;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub status: &'static str, pub celsius: f64, pub wind: Option<f64>, pub city: String,
    /// The detail tiles of the big weather card; None when the service left a value out.
    pub feels: Option<f64>, pub humidity: Option<f64>, pub rain: Option<f64>, pub visibility_km: Option<f64>,
    /// "HH:MM" local time.
    pub sunrise: String, pub sunset: String,
    pub solar_days: Vec<SolarDay>,
    pub hourly: Vec<Hourly>,
    pub observed_at: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SolarDay {
    pub date: String,
    pub sunrise: String,
    pub sunset: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hourly {
    pub time: String,
    pub celsius: f64,
    pub status: &'static str,
}

/// Mapping from WMO weather codes to status names.
pub fn status(code: u64, day: bool) -> &'static str {
    let dn = |d: &'static str, n: &'static str| if day { d } else { n };
    match code {
        0 => dn("clear_day", "clear_night"),
        1..=50 => dn("cloudy_day", "cloudy_night"),
        51..=62 => dn("light_rain_day", "light_rain_night"),
        63..=70 | 80..=84 => dn("heavy_rain_day", "heavy_rain_night"),
        71..=79 | 85..=94 => dn("snow_day", "snow_night"),
        _ => dn("thunder_day", "thunder_night"),
    }
}

/// weatherIcon() in core.js.
pub fn icon(status: &str) -> &'static str {
    match status {
        "clear_day" => "sunny", "clear_night" => "clear_night",
        "cloudy_day" => "partly_cloudy_day", "cloudy_night" => "partly_cloudy_night",
        s if s.contains("rain") => "rainy",
        s if s.starts_with("snow") => "weather_snowy",
        s if s.starts_with("thunder") => "thunderstorm",
        _ => "cloud",
    }
}

/// weatherText() in core.js: "light_rain_day" -> "light rain", "clear_day" -> "clear sky".
pub fn text(status: &str) -> String {
    let s = status.trim_end_matches("_day").trim_end_matches("_night").replace('_', " ");
    if s == "clear" { "clear sky".into() } else { s }
}

/// temp() in core.js.
pub fn temp(w: &Weather, unit: &str) -> String {
    format!("{}°{}", degrees(w.celsius, unit), if unit == "F" { "F" } else { "C" })
}

pub fn degrees(celsius: f64, unit: &str) -> f64 {
    if unit == "F" { (celsius * 9.0 / 5.0 + 32.0).round() } else { celsius.round() }
}

pub fn fetch() -> Option<Weather> {
    let ip: Value = serde_json::from_str(&http_get("https://ipinfo.io/json")?).ok()?;
    let (lat, lon) = ip.get("loc")?.as_str()?.split_once(',')?;
    let url = format!("https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current_weather=true&hourly=apparent_temperature,relative_humidity_2m,precipitation_probability,visibility,temperature_2m,weather_code,is_day&daily=sunrise,sunset&forecast_days=2&timezone=auto");
    let w: Value = serde_json::from_str(&http_get(&url)?).ok()?;
    parse(&w, ip.get("city").and_then(Value::as_str).unwrap_or(""))
}

fn parse(w: &Value, city: &str) -> Option<Weather> {
    let cur = w.get("current_weather")?;
    let hour = cur.get("time").and_then(Value::as_str).and_then(|t| t.get(11..13)).and_then(|h| h.parse::<usize>().ok()).unwrap_or(0);
    let at = |key: &str| w["hourly"][key].get(hour).and_then(Value::as_f64);
    let clock = |key: &str, i: usize| w["daily"][key][i].as_str().and_then(|t| t.get(11..16)).unwrap_or("").to_string();
    let solar_days = w["daily"]["time"].as_array().into_iter().flatten().enumerate()
        .filter_map(|(i, date)| Some(SolarDay { date: date.as_str()?.into(), sunrise: clock("sunrise", i), sunset: clock("sunset", i) })).collect();
    let hourly = w["hourly"]["time"].as_array().into_iter().flatten().enumerate().filter_map(|(i, time)| {
        let hours = &w["hourly"];
        Some(Hourly { time: time.as_str()?.into(), celsius: hours["temperature_2m"][i].as_f64()?,
            status: status(hours["weather_code"][i].as_u64()?, hours["is_day"][i].as_u64()? == 1) })
    }).collect();
    Some(Weather {
        feels: at("apparent_temperature"), humidity: at("relative_humidity_2m"),
        rain: at("precipitation_probability"), visibility_km: at("visibility").map(|m| (m / 100.0).round() / 10.0),
        sunrise: clock("sunrise", 0), sunset: clock("sunset", 0), solar_days, hourly,
        observed_at: cur["time"].as_str().unwrap_or("").into(),
        status: status(cur.get("weathercode")?.as_u64()?, cur.get("is_day").and_then(Value::as_u64) != Some(0)),
        celsius: cur.get("temperature")?.as_f64()?,
        wind: cur.get("windspeed").and_then(Value::as_f64),
        city: city.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(status(61, true), "light_rain_day");
        assert_eq!(status(0, false), "clear_night");
        assert_eq!(icon("heavy_rain_night"), "rainy");
        assert_eq!(text("clear_day"), "clear sky");
        assert_eq!(text("light_rain_night"), "light rain");
        let w = Weather { status: "clear_day", celsius: 21.6, wind: None, city: String::new(), feels: None, humidity: None, rain: None, visibility_km: None, sunrise: String::new(), sunset: String::new(), solar_days: vec![], hourly: vec![], observed_at: String::new() };
        assert_eq!(temp(&w, "F"), "71°F");
        assert_eq!(temp(&w, "C"), "22°C");
    }

    #[test]
    fn coastal_data_keeps_tomorrows_solar_times_and_skips_incomplete_hours() {
        let response = serde_json::json!({
            "current_weather": {"time": "2026-12-10T23:45", "temperature": 16.0, "weathercode": 0, "is_day": 0},
            "daily": {
                "time": ["2026-12-10", "2026-12-11"],
                "sunrise": ["2026-12-10T07:04", "2026-12-11T07:05"],
                "sunset": ["2026-12-10T17:37", "2026-12-11T17:38"]
            },
            "hourly": {
                "time": ["2026-12-10T23:00", "2026-12-11T00:00", "2026-12-11T01:00"],
                "temperature_2m": [16.0, null, 15.0],
                "weather_code": [0, 0, 2],
                "is_day": [0, 0, 0]
            }
        });
        let w = parse(&response, "Karachi").unwrap();
        assert_eq!(w.sunset, "17:37");
        assert_eq!(w.solar_days[1].date, "2026-12-11");
        assert_eq!(w.solar_days[1].sunrise, "07:05");
        assert_eq!(w.hourly.len(), 2);
        assert_eq!(w.hourly[1].time, "2026-12-11T01:00");
        assert_eq!(w.hourly[1].status, "cloudy_night");
    }
}
