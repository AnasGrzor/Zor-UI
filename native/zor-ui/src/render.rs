//! `zorui.exe --render <part> <out.png> [w h scale]`: paints one view offscreen with the real config and
//! theme and sample media, and writes a PNG, so drawing code can be checked without windows.
//! Parts: a desk card id ("clock", "weather"...), "coastal", "bar", "dock", "visualizer", "gojo", or a popup name
//! ("settings:<page>" opens that settings page, e.g. "settings:presets").
//! w, h are CSS px (default: the view's own size, or the popup preset on a 1920x1080 screen); scale defaults to 1.
//! ZORUI_RENDER_INPUT can replay view input before capturing. Use an isolated profile for interactions that save data.

use crate::{
    app::Ctx,
    bar::Bar,
    conf::{self, Config, Theme},
    desk::Card,
    dock::Dock,
    gfx::{Canvas, Gfx},
    buddy,
    media::{Audio, Media},
    popup,
    viz::Viz,
    win::{Btn, Input, Phase, View},
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::GENERIC_WRITE,
        Graphics::Imaging::*,
    },
};

const FLAT: [u8; 3] = [0x3C, 0x38, 0x44]; // transparent pixels show as this, in the PNG

/// `macos` draws the whole coastal desktop as one picture: wallpaper, widgets, menu bar and Dock. `macos:<name>` opens
/// a menu ("apple", "file", "wifi") or a panel (a popup name; "finder-1" for the Finder, "finder" is its menu) over it. ZORUI_DOCK_HOVER=<n> puts the pointer on icon n.
fn mac_desktop(g: &Gfx, cx: &mut Ctx, what: &str, (w, h): (u32, u32), scale: f32) -> Option<Vec<u8>> {
    use crate::{desk::coastal, macos::{self, menubar::MenuBar, menus}};
    let mut all = tiny_skia::Pixmap::new(w, h)?;
    cx.motion = false; // everything where it settles
    cx.weather.get_or_insert_with(coastal::sample_weather);
    let mut add = |view: &mut dyn View, cx: &Ctx, hover: u32, at: &dyn Fn((i32, i32)) -> (i32, i32)| -> Option<()> {
        let (vw, vh) = view.size(g, cx, scale);
        let size = ((vw * scale).ceil() as i32, (vh * scale).ceil() as i32);
        let (x, y) = at(size);
        view.behind(macos::crop(&all, x, y, size));
        let mut layer = tiny_skia::Pixmap::new(size.0 as u32, size.1 as u32)?;
        for _ in 0..2 { // the second paint has the first one's layout
            layer.fill(tiny_skia::Color::TRANSPARENT);
            let mut c = Canvas::new(g, layer.data_mut(), size.0 as u32, size.1 as u32, scale, hover)?;
            view.paint(&mut c, cx);
        }
        all.draw_pixmap(x, y, layer.as_ref(), &Default::default(), Default::default(), None);
        Some(())
    };
    const MENUS: [&str; 7] = ["finder", "file", "edit", "view", "go", "window", "help"];
    let mut panel = (!what.is_empty() && !["apple", "wifi"].contains(&what) && !MENUS.contains(&what)).then(|| popup::make(what, popup::area(what, w as f32 / scale, h as f32 / scale, crate::bar::Edge::Top), false)).flatten();
    if let Some(view) = panel.as_mut().filter(|_| what == macos::APPS || macos::finder::named(what)) {
        // these fill in from their own threads; the wallpaper covers this first try
        for _ in 0..3 { add(view.as_mut(), cx, 0, &|_| (0, 0))?; std::thread::sleep(std::time::Duration::from_millis(900)); }
    }
    let mut scene = coastal::Scene::for_render((w as i32, h as i32));
    let _ = scene.key(cx);
    add(&mut scene, cx, 0, &|_| (0, 0))?;
    let image = scene.picture()?;
    coastal::publish_wallpaper(windows::Win32::Foundation::RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }, &image);
    if coastal::selected(&cx.cfg, "widgetStyle") && cx.cfg.get("desktopWidgets").as_bool() != Some(false) {
        let ids: Vec<String> = cx.cfg.strs("desktop.widgets").into_iter().filter(|id| crate::desk::PORTED.contains(&id.as_str())).collect();
        let sizes: Vec<_> = ids.iter().map(|id| crate::desk::mac::tile_size(&cx.cfg, id)).collect();
        let top = macos::menubar::height(&cx.cfg) + 16.0;
        let area = crate::gfx::R::new(16.0, top, w as f32 / scale - 32.0, h as f32 / scale - top - 16.0 - crate::dock::room(cx));
        for (id, (x, y)) in ids.iter().zip(crate::desk::mac::arrange(&sizes, &[], area, coastal::number(&cx.cfg, "widgetSize", 1.0, 0.8, 1.5))) {
            add(&mut Card::mac(id), cx, 0, &|_| (((x - coastal::WINDOW_MARGIN) * scale).round() as i32, ((y - coastal::WINDOW_MARGIN) * scale).round() as i32))?;
        }
    }
    if macos::stacks::shown(&cx.cfg) {
        let free = crate::desk::free_area(cx, windows::Win32::Foundation::RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }, scale);
        macos::stacks::place_in(free, (0, 0), vec![]);
        let mut files = macos::stacks::Files::new();
        // it reads the folders and the pictures on its own threads
        for _ in 0..4 { add(&mut files, cx, 0, &|_| (w as i32, 0))?; std::thread::sleep(std::time::Duration::from_millis(500)); }
        if let Some(id) = std::env::var("ZORUI_OPEN_STACK").ok().and_then(|v| v.parse().ok()) { files.input(Input::Drag(id, 0.0, 0.0, crate::win::Phase::Start), cx); files.input(Input::Click(id, crate::win::Btn::Left), cx); add(&mut files, cx, 0, &|_| (w as i32, 0))?; std::thread::sleep(std::time::Duration::from_millis(900)); }
        add(&mut files, cx, 0, &|size| (((free.x + free.w) * scale) as i32 - size.0, (free.y * scale) as i32))?;
    }
    let mon = (0, 0, w as i32, h as i32);
    let menu = match what { "apple" => Some(1), "wifi" => Some(macos::menubar::WIFI), t => MENUS.iter().position(|n| *n == t).map(|i| 10 + i as u32) };
    let front = menus::Front::desktop();
    let mut bar = MenuBar::sample(mon, front.clone());
    // the menu's owner first, so the bar paints its title lit
    let rows = menu.map(|id| match id { 1 => menus::apple(&front), 104 => menus::wifi(Some(true), Some(&serde_json::json!({"networks": [{"ssid": "Home", "connected": true, "saved": true, "secure": true}, {"ssid": "Cafe", "secure": false}]}))), _ => { let i = (id - 10) as usize; menus::entries(&front, i, &front.titles()[i], cx) } });
    let mut open = rows.zip(menu).map(|(rows, id)| (menus::MacMenu::new(rows, (id, 0, 0)), id));
    add(&mut bar, cx, 0, &|_| (0, 0))?;
    let mut dock = Dock::for_render([0, 0, w as i32, h as i32], crate::dock::on_right(cx));
    let _ = dock.key(cx);
    let hover = std::env::var("ZORUI_DOCK_HOVER").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    dock.input(Input::Hover(hover), cx);
    add(&mut dock, cx, hover, &|size| (0, h as i32 - size.1))?;
    if let Some((view, id)) = open.as_mut() {
        let at = bar.below(*id, false);
        let hover = std::env::var("ZORUI_MENU_HOVER").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        view.input(Input::Hover(hover), cx);
        add(view, cx, hover, &|size| ((at.0 - (macos::SHADOW * scale) as i32).min(w as i32 - size.0 + (macos::SHADOW * scale) as i32 - 4), at.1))?;
    }
    // right-click menus: ZORUI_RENDER_CONTEXT=desktop, or a Dock hit id, with the click at ZORUI_CONTEXT_AT=x,y
    if let Ok(which) = std::env::var("ZORUI_RENDER_CONTEXT") {
        let at = std::env::var("ZORUI_CONTEXT_AT").ok().and_then(|v| { let (x, y) = v.split_once(',')?; Some((x.parse().ok()?, y.parse().ok()?)) }).unwrap_or((w as i32 / 3, h as i32 / 3));
        let rows = if which == "desktop" { macos::desktop::menu(cx, Default::default()) } else { dock.context(which.parse().ok()?, cx).into_iter().map(Into::into).collect() };
        let mut view = menus::MacMenu::new(rows, (0, 0, 0));
        let bottom = if which == "desktop" { h as i32 } else { h as i32 - (crate::dock::room(cx) * scale) as i32 };
        let spot = view.context_at(g, at, [0, 0, w as i32, bottom], scale);
        let hover = std::env::var("ZORUI_MENU_HOVER").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        view.input(Input::Hover(hover), cx);
        add(&mut view, cx, hover, &|_| spot)?;
    }
    if let Some(view) = panel.as_mut() {
        if let Ok(text) = std::env::var("ZORUI_TYPE") { std::thread::sleep(std::time::Duration::from_millis(100)); for ch in text.chars() { view.input(Input::Char(ch), cx); } }
        let mon = windows::Win32::Foundation::RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        let bar_h = macos::menubar::height(&cx.cfg);
        add(view.as_mut(), cx, 0, &|size| popup::spot_with_bar(what, mon, scale, size, None, crate::bar::Edge::Top, bar_h))?;
        if std::env::var_os("ZORUI_TYPE").is_some() { std::thread::sleep(std::time::Duration::from_secs(2)); add(view.as_mut(), cx, 0, &|size| popup::spot_with_bar(what, mon, scale, size, None, crate::bar::Edge::Top, bar_h))?; }
    }
    Some(all.take())
}


pub fn run(args: &[String]) {
    let (Some(part), Some(out)) = (args.first(), args.get(1)) else { return eprintln_ui("usage: zorui.exe --render <part> <out.png> [w h scale]") };
    let num = |i: usize| args.get(i).and_then(|a| a.parse::<f32>().ok());
    let pack = conf::pack_dir();
    let Ok(g) = Gfx::new(&pack.join(r"assets\fonts"), &conf::data_dir()) else { return };
    let mut cx = Ctx::new(true);
    cx.agents = crate::hub::get_json("zor-ui.agents").as_array().cloned().unwrap_or_default();
    cx.cfg = Config::parse(&std::fs::read_to_string(pack.join("config.json")).unwrap_or_default());
    cx.theme = Theme::parse(&std::fs::read_to_string(pack.join("theme.json")).unwrap_or_default());
    g.set_font(cx.cfg.str("font.family"), cx.cfg.get("font.size").as_f64().unwrap_or(1.0) as f32, cx.cfg.get("font.weight").as_i64().unwrap_or(0) as i32);
    sample(&mut cx);
    if part == "dock" { cx.motion = false; }
    #[cfg(debug_assertions)]
    if part == "coastal" && std::env::var_os("ZORUI_RENDER_COASTAL_WEATHER").is_some() {
        cx.weather = crate::weather::fetch();
    }
    #[cfg(debug_assertions)]
    if part == "coastal" && std::env::var_os("ZORUI_RENDER_COASTAL_LAYER").is_some() {
        crate::desk::coastal::probe_layer(&g, &cx);
    }
    // a stand-in for Discord's pipe (discord_call.rs): the picture then shows its call
    #[cfg(debug_assertions)]
    if std::env::var_os("ZORUI_DISCORD_PIPE").is_some() { crate::discord_call::sync(&cx.cfg); std::thread::sleep(std::time::Duration::from_millis(1500)); }
    // Preview the drag target without moving the user's pointer or starting a transfer.
    if std::env::var_os("ZORUI_RENDER_DROP").is_some() { crate::localsend::set_drag_hover(true); }
    // settings pages that load from the network draw spinners without sample data
    if part.starts_with("settings") { std::env::set_var("ZORUI_RENDER_DEMO", "1"); }
    let scale = num(4).unwrap_or(1.0);
    let area = match (num(2), num(3)) {
        (Some(w), Some(h)) => (w, h),
        _ if part == "coastal" => (1600.0, 900.0),
        _ => popup::area(part, 1920.0, 1080.0, crate::bar::Edge::Top),
    };
    if let Some(what) = part.strip_prefix("macos") {
        let (w, h) = if num(2).is_some() { area } else { (1920.0, 1080.0) };
        let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
        let Some(px) = mac_desktop(&g, &mut cx, what.trim_start_matches(':'), (pw, ph), scale) else { return eprintln_ui("the macOS desktop did not render") };
        if write_png(&g, out, &px, pw, ph).is_none() { eprintln_ui("could not write the PNG"); }
        return;
    }
    let mon = (0, 0, (1920.0 * scale) as i32);
    let mon_bottom = (1080.0 * scale) as i32;
    let _dock_wallpaper = if part == "dock" && crate::dock::coastal_style(&cx) && crate::desk::coastal::selected(&cx.cfg, "wallpaperStyle") {
        use crate::desk::coastal;
        let night = coastal::night(&cx);
        coastal::wallpaper(&g, coastal::wallpaper_name(&cx.cfg, night), night, mon.2 as u32, mon_bottom as u32).0
            .map(|image| {
                let image = std::rc::Rc::new(image);
                coastal::publish_wallpaper(windows::Win32::Foundation::RECT { left: 0, top: 0, right: mon.2, bottom: mon_bottom }, &image);
                image
            })
    } else { None };
    let mut view: Box<dyn View> = match part.as_str() {
        "coastal" => Box::new(crate::desk::coastal::Scene::for_render(((area.0 * scale).round() as i32, (area.1 * scale).round() as i32))),
        // ZORUI_BAR_EDGE=left|right|bottom previews a bar on another edge (a 1080 px tall monitor)
        "bar" => Box::new(Bar::new((0, 0, mon.2, (1080.0 * scale) as i32), crate::bar::Edge::parse(&std::env::var("ZORUI_BAR_EDGE").unwrap_or_default()), (0, 0))),
        "dock" => Box::new(Dock::for_render([0, 0, mon.2, mon_bottom], crate::dock::on_right(&cx))),
        "visualizer" => Box::new(Viz::new(mon)),
        "gojo" => Box::new(buddy::Gojo::new()),
        "pill" => Box::new(crate::pill::Pill::demo()),
        p => popup::make(p, area, false).unwrap_or_else(|| Box::new(crate::desk::mac::card_of(p).map_or_else(|| Card::new(p), Card::mac))),
    };
    let (w, h) = if num(2).is_some() && num(3).is_some() { area } else { view.size(&g, &cx, scale) };
    let (pw, ph) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
    let mut px = vec![0u8; (pw * ph * 4) as usize];
    if part == "coastal" { let _ = view.key(&cx); }
    if let Ok(script) = std::env::var("ZORUI_RENDER_INPUT") {
        for step in script.split(';') {
            // Scroll regions register bars each paint. The real window takes and clears that list.
            crate::ui::BARS.with(|bars| bars.borrow_mut().clear());
            let Some(mut c) = Canvas::new(&g, &mut px, pw, ph, scale, 0) else { return };
            view.paint(&mut c, &cx);
            if let Err(error) = render_input(view.as_mut(), &mut cx, &c, step) {
                crate::log::line(&format!("render input {part}: {error}"));
                eprintln_ui(&error);
                return;
            }
        }
        crate::ui::BARS.with(|bars| bars.borrow_mut().clear());
    }
    // a Quick Look or Get Info the input opened is the picture then
    if let Some(name) = cx.actions.iter().find_map(|a| match a { crate::app::Action::Open { name, .. } if [crate::macos::QUICK, crate::macos::INFO].contains(&name.as_str()) => Some(name.clone()), _ => None }) {
        if let Some(v) = popup::make(&name, popup::area(&name, area.0, area.1, crate::bar::Edge::Top), false) { view = v; }
        for _ in 0..2 { if let Some(mut c) = Canvas::new(&g, &mut px, pw, ph, scale, 0) { view.paint(&mut c, &cx); } std::thread::sleep(std::time::Duration::from_millis(600)); }
        px.fill(0);
    }
    {
        let Some(mut c) = Canvas::new(&g, &mut px, pw, ph, scale, 0) else { return };
        view.paint(&mut c, &cx);
        if std::env::var("ZORUI_BENCH").is_ok() { // TEMP
            let t = std::time::Instant::now();
            for _ in 0..20 { view.paint(&mut c, &cx); }
            eprintln!("{part} paint avg {:?}", t.elapsed() / 20);
        }
    }
    // premultiplied BGRA over a flat backdrop -> opaque BGRA
    for p in px.as_chunks_mut::<4>().0 {
        let inv = 255 - p[3] as u32;
        for k in 0..3 { p[k] = (p[k] as u32 + FLAT[2 - k] as u32 * inv / 255).min(255) as u8; }
        p[3] = 255;
    }
    if write_png(&g, out, &px, pw, ph).is_none() { eprintln_ui("could not write the PNG"); }
}

/// Replay clicks, keys, text, wheel input or a drop at files:<hit id>|<path>|<path>.
/// point:<x>,<y> clicks a position in the rendered view.
/// hover:<x>,<y> moves the view's hover target without moving the system pointer.
/// wait:<milliseconds> lets a background operation settle before the next frame.
fn render_input(view: &mut dyn View, cx: &mut Ctx, c: &Canvas, step: &str) -> Result<(), String> {
    let bad = || format!("invalid render input {step:?}");
    let (command, value) = step.split_once(':').ok_or_else(bad)?;
    match command {
        "click" | "point" | "hover" => {
            let target = |x, y| c.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, id)| *id);
            let (id, x, y) = if command != "click" {
                let (x, y) = value.split_once(',').ok_or_else(bad)?;
                let (x, y) = (x.parse().map_err(|_| bad())?, y.parse().map_err(|_| bad())?);
                (target(x, y).ok_or_else(bad)?, x, y)
            } else {
                let id = value.parse().map_err(|_| bad())?;
                let &(r, _) = c.hits.iter().rev().find(|(r, hit)| *hit == id && r.w > 0.0 && r.h > 0.0)
                    .ok_or_else(|| format!("render input target {id} is outside the visible view"))?;
                let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                if target(x, y) != Some(id) { return Err(format!("render input target {id} is covered")); }
                (id, x, y)
            };
            if command == "hover" {
                view.input(Input::Hover(id), cx);
            } else {
                view.input(Input::Drag(id, x, y, Phase::Start), cx);
                view.input(Input::Drag(id, x, y, Phase::End), cx);
                view.input(Input::Click(id, Btn::Left), cx);
            }
        }
        "key" => {
            let (vk, modifier) = value.split_once(':').unwrap_or((value, ""));
            let vk = vk.parse().map_err(|_| bad())?;
            view.input(Input::Key { vk, ctrl: modifier.contains("ctrl"), shift: modifier.contains("shift"), alt: modifier.contains("alt") }, cx);
        }
        "text" => for ch in value.chars().filter(|ch| !ch.is_control()) { view.input(Input::Char(ch), cx); },
        "wheel" => view.input(Input::Wheel(0, value.parse().map_err(|_| bad())?), cx),
        "files" => {
            let (id, paths) = value.split_once('|').ok_or_else(bad)?;
            let id = id.parse().map_err(|_| bad())?;
            if !view.accepts_files() || !c.hits.iter().any(|(_, hit)| *hit == id) {
                return Err(format!("render input target {id} cannot receive files"));
            }
            let paths = paths.split('|').filter(|path| !path.is_empty()).map(std::path::PathBuf::from).collect::<Vec<_>>();
            if paths.is_empty() { return Err(bad()); }
            view.input(Input::Files(id, paths), cx);
        }
        "wait" => {
            let ms = value.parse::<u64>().ok().filter(|ms| *ms <= 10_000).ok_or_else(bad)?;
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        _ => return Err(bad()),
    }
    Ok(())
}

/// What a typical session looks like, so media views have something to draw.
fn sample(cx: &mut Ctx) {
    let m = Media { id: "Spotify.exe".into(), title: "Sample Song".into(), artist: "Sample Artist".into(), album: "Sample Album".into(), playing: true,
        can_prev: true, can_next: true, current: true, duration: 214.0, position: 73.0, at: crate::hub::now_ms(), snap: (73.0, 0.0), art: None };
    cx.media = Some(m.clone());
    cx.sessions = vec![m];
    cx.audio = Some(Audio { volume: 62.0, muted: false, mic_muted: Some(false), mic_volume: Some(80.0) });
    (cx.cpu, cx.mem, cx.disk) = (0.34, 0.58, 0.71);
}

fn eprintln_ui(msg: &str) { eprintln!("{msg}"); }

fn write_png(g: &Gfx, path: &str, bgra: &[u8], w: u32, h: u32) -> Option<()> {
    unsafe {
        let enc = g.wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).ok()?;
        let stream = g.wic.CreateStream().ok()?;
        stream.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0).ok()?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let (mut frame, mut props) = (None, None);
        enc.CreateNewFrame(&mut frame, &mut props).ok()?;
        let frame = frame?;
        frame.Initialize(props.as_ref()).ok()?;
        frame.SetSize(w, h).ok()?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt).ok()?;
        frame.WritePixels(h, w * 4, bgra).ok()?;
        frame.Commit().ok()?;
        enc.Commit().ok()
    }
}
