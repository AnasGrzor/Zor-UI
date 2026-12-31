//! zor-ui native shell. config.json "native" lists the parts it runs (all of them by default).
//! `zorui.exe --all` runs every part regardless of that list.
#![windows_subsystem = "windows"]

mod agent;
mod anim;
mod app;
mod appicon;
mod assist;
mod bridge;
mod browse;
mod bar;
mod conf;
mod countdown;
mod creator;
mod desk;
mod discord_call;
mod dictation;
mod drive;
mod driveframe;
mod dock;
mod dock_windows;
mod frame;
mod filedrop;
mod gfx;
mod glass;
mod guides;
mod highlight;
mod glaze;
mod buddy;
mod buddy_chat;
mod chat_ui;
mod hub;
#[cfg(test)]
mod headless_test;
mod island;
mod localsend;
mod localsend_panel;
mod island_legacy;
mod mixer_app;
mod keymap;
mod cast;
mod claude_usage;
mod commands;
mod lastgame;
mod log;
mod macos;
mod messaging;
mod lyrics;
mod media;
mod mcp;
mod mcp_user;
mod menu;
mod overview;
mod pack;
mod peek;
mod perf;
mod pill;
mod playsong;
mod popup;
mod privacy;
mod proc;
mod render;
mod rescue;
mod screen;
mod settings;
mod sidebar_left;
mod sidebar_right;
mod social;
mod sys;
mod shellapp;
mod taskband;
mod tray;
mod tokens;
mod tray_flyout;
mod ui;
mod util;
mod viz;
mod voice;
mod webchat;
mod weather;
mod webread;
mod win;

use windows::{
    core::w,
    Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM},
        System::{Com::{CoInitializeEx, COINIT_APARTMENTTHREADED}, DataExchange::COPYDATASTRUCT, Threading::CreateMutexW},
        UI::{HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2}, WindowsAndMessaging::*},
    },
};

/// `zorui.exe --open <name>`: asks the running instance to open (or toggle) a popup; without one, nothing happens.
fn open_running(name: &str) {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') { return; }
    send_running(&format!("open {name}"));
}

/// Sends a command line to the running instance's message window; false when none is running.
fn send_running(text: &str) -> bool {
    unsafe {
        let Ok(h) = FindWindowExW(HWND_MESSAGE, None, win::CLASS, w!("zor-ui")) else { return false };
        let cds = COPYDATASTRUCT { dwData: app::COPYDATA_ID, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
        SendMessageW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize));
        true
    }
}

fn main() {
    // panic = "abort" ends the process with no message; this keeps the reason and line in crash.log
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let name = std::thread::current().name().unwrap_or("?").to_string();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(conf::data_dir().join("crash.log")) {
            let _ = writeln!(f, "[unix {t}] thread {name}: {info}");
        }
        // panic = "abort": nothing else runs after this, so a taskbar this process hid comes back now
        if tray::hid_taskbar() { tray::show_taskbar("crash"); }
        taskband::release("crash");
    }));
    let args: Vec<String> = std::env::args().collect();
    let arg = |flag: &str| args.iter().position(|a| a == flag);
    // agent hooks run on every tool call: answer before any window or COM setup
    if let Some(i) = arg("--agent") { std::process::exit(bridge::agent_hook::cli(&args[i + 1..])); }
    if arg("--install-agents").is_some() { std::process::exit(bridge::agent_hook::cli(&["--install".to_string()])); }
    log::init();
    log::line(&format!("zorui {} started", env!("CARGO_PKG_VERSION")));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        // `--buddy listen` records your voice for the primary buddy; `--buddy "open steam"` hands it text
        if let Some(i) = arg("--buddy") {
            let what = args[i + 1..].join(" ");
            let line = if what == "listen" { "buddy listen".to_string() } else { format!("buddy ask {what}") };
            if !what.is_empty() { send_running(&line); }
            return;
        }
        // `--buddy-look "where is save"`: words for the look hotkey's screen question, typed instead of spoken
        if let Some(i) = arg("--buddy-look") {
            let what = args[i + 1..].join(" ");
            // no words: the look hotkey itself, which starts the mic
            send_running(&if what.is_empty() { "buddy look".to_string() } else { format!("buddy look {what}") });
            return;
        }
        if let Some(i) = arg("--open") { return open_running(args.get(i + 1).map_or("", String::as_str)); }
        for kind in ["--bridge", "--script"] {
            if let Some(i) = arg(kind) { std::process::exit(bridge::cli(kind, &args[i + 1..])); }
        }
        if arg("--update").is_some() { std::process::exit(bridge::update::cli()); }
        if let Some(i) = arg("--render") { return render::run(&args[i + 1..]); }
        // one copy only: a second start (login + manual) would stack duplicate widgets
        let _single = CreateMutexW(None, true, w!("zor-ui-native"));
        if GetLastError() == ERROR_ALREADY_EXISTS { return; }
        if app::App::start(arg("--all").is_some()).is_err() { return; }
        // Start a voice install with its progress page visible (also useful for setup scripts).
        // `--install-voices [provider]`: Piper when no catalog id follows.
        if let Some(i) = arg("--install-voices") {
            let id = args.get(i + 1).filter(|a| !a.starts_with("--")).cloned().unwrap_or_else(|| "piper".into());
            // "<page>|<tab>": a bare page name does not parse as a goto
            hub::set(settings::GOTO, Some("voice|Speech output".into()));
            app::post(Box::new(|cx| cx.actions.push(app::Action::Open {
                name: "settings".into(), mon: None, at: None, pill: None,
            })));
            std::thread::spawn(move || {
                let result = voice::approvals_for(&id).and_then(|approvals| voice::install_catalog(&id, &approvals));
                if result.is_ok() { voice::refresh_providers(); }
            });
        }
        // only the main app starts the servers: helper processes (voice, scripts, updates) return above
        mcp_user::start_background(&conf::Config::load());
        bridge::update::spawn();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
