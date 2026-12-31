//! How the shell calls the helper commands: toggles / switchwall (`run`), the bridge commands
//! (`bridge`, `stream`), all implemented in `crate::bridge`.

use crate::conf::Config;
use serde_json::Value;
use std::sync::{atomic::{AtomicBool, Ordering}, Arc};

/// run() in core.js: toggles or switchwall with their -Name value arguments. Null for anything else.
pub fn run(cfg: &Config, script: &str, args: &[&str]) -> Value {
    crate::log::line(&format!("run {script} {}", args.join(" ")));
    let r = crate::bridge::script(cfg, script, args).unwrap_or(Value::Null);
    crate::log::line(&format!("run {script} -> {}", r["error"].as_str().map_or("ok".to_string(), |e| format!("error: {e}"))));
    r
}

/// Fire and forget, on a thread (clicks must never wait for the command).
pub fn run_bg(cfg: &Config, script: &str, args: &[&str]) {
    let (cfg, script, args) = (cfg.clone(), script.to_string(), args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    std::thread::spawn(move || {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        run(&cfg, &script, &a);
    });
}

/// bridge() in core.js: one bridge command, its JSON answer (Null for an unknown command).
pub fn bridge(cfg: &Config, name: &str, args: &[&str]) -> Value {
    crate::bridge::call(cfg, name, args).unwrap_or(Value::Null)
}

/// Starts the screen recorder, or stops it while it runs. The answer is whether it records now, or why it didn't start.
/// Stopping joins the sound to the video, so this can take seconds: call it off the UI thread.
pub fn toggle_recording(cfg: &Config) -> Result<bool, String> {
    use crate::hub;
    if hub::get("zor-ui.rec").is_some() {
        hub::set("zor-ui.rec", None); // first, so the recording pill goes away at once
        let r = bridge(cfg, "record", &["stop"]);
        crate::log::line(&format!("screen recording: stopped, saved {}", r["file"].as_str().unwrap_or("nothing (it had already ended)")));
        return Ok(false);
    }
    let r = bridge(cfg, "record", &["start"]);
    if r["recording"] != true {
        let why = r["error"].as_str().unwrap_or("the recorder gave no reason").to_string();
        crate::log::line(&format!("screen recording: did not start, {why}"));
        return Err(why);
    }
    hub::set("zor-ui.rec", Some(((r["started"].as_f64().unwrap_or(0.0) * 1000.0).round() as i64).to_string()));
    crate::log::line(&format!("screen recording: started, sound {}, to {}", cfg.str("record.audio"), r["file"].as_str().unwrap_or("")));
    Ok(true)
}

/// A running bridge stream; dropping it asks the command to stop.
pub struct Stream(Arc<AtomicBool>);
impl Drop for Stream {
    fn drop(&mut self) { self.0.store(true, Ordering::Relaxed); }
}

/// bridgeStream() in core.js: a long-running bridge command; `on_line` gets each line (on its own thread).
pub fn stream(cfg: &Config, name: &str, args: &[&str], on_line: impl Fn(&str) + Send + Sync + 'static) -> Option<Stream> {
    crate::bridge::stream(cfg, name, args, "", on_line, || {}).map(Stream)
}

/// `stream`, run in a child process (`zorui.exe --bridge <name> ...`) instead of a thread. A command that loads big native
/// models (the wake word's onnxruntime and Parakeet) then gives all of its memory back to Windows when it ends, instead of
/// leaving this process's heap fragmented. Dropping the Stream kills the child; the child exits on its own if this process
/// dies (ZORUI_PARENT, see `bridge::cli`).
pub fn stream_child(name: &str, args: &[&str], on_line: impl Fn(&str) + Send + 'static) -> Option<Stream> {
    use std::io::BufRead;
    let exe = match std::env::current_exe() { Ok(e) => e, Err(e) => { crate::log::line(&format!("bridge {name}: can't find zorui.exe to run it in a child process ({e})")); return None } };
    let mut c = crate::bridge::common::hidden(exe);
    c.arg("--bridge").arg(name).args(args).env("ZORUI_PARENT", std::process::id().to_string())
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let mut child = match c.spawn() { Ok(c) => c, Err(e) => { crate::log::line(&format!("bridge {name}: child process failed to start ({e})")); return None } };
    let Some(out) = child.stdout.take() else { let _ = child.kill(); crate::log::line(&format!("bridge {name}: child process has no output pipe, stopped it")); return None };
    crate::log::line(&format!("bridge {name}: started in child process {}", child.id()));
    std::thread::spawn(move || { for l in std::io::BufReader::new(out).lines().map_while(Result::ok) { on_line(&l); } });
    let (stop, name) = (Arc::new(AtomicBool::new(false)), name.to_string());
    let flag = stop.clone();
    std::thread::spawn(move || loop {
        if flag.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            crate::log::line(&format!("bridge {name}: stopped child process {}", child.id()));
            return;
        }
        match child.try_wait() {
            Ok(Some(s)) => { crate::log::line(&format!("bridge {name}: child process {} ended on its own ({s})", child.id())); return; }
            Err(e) => { crate::log::line(&format!("bridge {name}: lost track of child process {} ({e})", child.id())); return; }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(200)),
        }
    });
    Some(Stream(stop))
}

/// `stream` for commands that read a JSON conversation (ai-chat): `on_exit` runs once the command ends.
pub fn stream_stdin(cfg: &Config, name: &str, args: &[&str], stdin: &str, on_line: impl Fn(&str) + Send + Sync + 'static, on_exit: impl FnOnce() + Send + 'static) -> Option<Stream> {
    crate::bridge::stream(cfg, name, args, stdin, on_line, on_exit).map(Stream)
}
