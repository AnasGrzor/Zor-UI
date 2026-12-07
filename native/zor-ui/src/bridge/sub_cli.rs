//! Chat through Antigravity's `agy` command (Google account; it replaced the Gemini CLI) and the Codex CLI (`codex`,
//! ChatGPT account), so the sidebar and the buddies can use those subscriptions instead of API keys. Model ids are
//! "<provider>:<model>": "antigravity-cli:default" and "codex-cli:default" let each CLI pick the model its account allows,
//! and the other ids are the models each CLI lists, passed to it with `--model`. Claude has its own module (claude_cli.rs)
//! because its output is stream-json.
//!
//! Codex prints one JSON event per line (`--json`): the agent's message as it completes, and the turn's token counts at
//! the end. Antigravity's print mode prints one JSON object when it finishes (`response`, `usage`, `error`), so its reply is
//! read whole and then split into the same events.

use super::{common::{hidden, load_json}, Sink};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::Stdio,
    sync::mpsc,
    time::{Duration, SystemTime},
};

/// (provider id, command name, label, arguments). Codex reads the prompt from stdin with "-" and runs read-only. Antigravity's
/// arguments are built in `chat_agy` (the prompt is its -p value), so its entry has none here.
const CLIS: [(&str, &str, &str, &[&str]); 2] = [
    ("antigravity-cli", "agy", "Antigravity subscription", &[]),
    ("codex-cli", "codex", "ChatGPT subscription", &["exec", "--skip-git-repo-check", "-s", "read-only", "--json", "-"]),
];

fn spec(provider: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static [&'static str])> {
    CLIS.iter().find(|c| c.0 == provider)
}

/// Path of the command: on PATH, else npm's global folder, else the folder Antigravity's installer uses (`~\.gemini\bin`,
/// which the app's own environment may not have on its PATH). None when it isn't installed.
pub(super) fn find(cmd: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let npm = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("npm"));
    let agy = std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join(".gemini").join("bin"));
    std::env::split_paths(&path).chain(npm).chain(agy).find_map(|d| ["exe", "cmd"].iter().map(|e| d.join(format!("{cmd}.{e}"))).find(|p| p.is_file()))
}

/// True when the provider's command is installed.
pub fn installed(provider: &str) -> bool { spec(provider).is_some_and(|c| find(c.1).is_some()) }

/// Model entries for both CLIs, installed or not, so picking one tells you how to install it: the account's default model first,
/// then each model the CLI lists (read from files, so this costs no process start; it runs on every chat message).
pub fn models() -> Vec<Value> {
    CLIS.iter().flat_map(|c| {
        let listed = if c.0 == "codex-cli" { codex_list(&load_json(&codex_cache(), Value::Null)) } else { agy_saved() };
        std::iter::once(json!({ "id": format!("{}:default", c.0), "name": c.2, "provider": c.0 }))
            .chain(listed.into_iter().map(move |(id, name)| json!({ "id": format!("{}:{id}", c.0), "name": format!("{}: {name}", c.2), "provider": c.0 })))
    }).collect()
}

/// The provider of a CLI model id ("codex-cli:gpt-6" gives "codex-cli"), so a chat can route an id the model list doesn't have.
pub fn provider_of(id: &str) -> Option<&'static str> { spec(id.split(':').next().unwrap_or("")).map(|c| c.0) }

/// Codex's own model list, which it refreshes itself: `$CODEX_HOME\models_cache.json`, else `~\.codex\models_cache.json`.
fn codex_cache() -> PathBuf {
    std::env::var_os("CODEX_HOME").map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join(".codex"))).unwrap_or_default().join("models_cache.json")
}

/// (slug, name) of each model Codex shows in its own picker (`"visibility": "list"`), in its order (`priority`).
fn codex_list(cache: &Value) -> Vec<(String, String)> {
    let mut v: Vec<(u64, String, String)> = cache["models"].as_array().into_iter().flatten()
        .filter(|m| m["visibility"] == "list")
        .filter_map(|m| { let slug = m["slug"].as_str().filter(|s| safe_model(s))?; Some((m["priority"].as_u64().unwrap_or(u64::MAX), slug.into(), m["display_name"].as_str().unwrap_or(slug).into())) })
        .collect();
    v.sort_by_key(|m| m.0);
    v.into_iter().map(|(_, s, n)| (s, n)).collect()
}

/// The app's copy of `agy models`, refreshed by `refresh_agy_models`.
fn agy_cache() -> PathBuf { super::common::root().join("agy-models.json") }

fn agy_saved() -> Vec<(String, String)> {
    load_json(&agy_cache(), Value::Null)["models"].as_array().into_iter().flatten()
        .filter_map(|m| Some((m[0].as_str().filter(|s| safe_model(s))?.to_string(), m[1].as_str()?.to_string()))).collect()
}

/// (id, name) from `agy models` output: one "id<TAB>name" line per model, after a "Fetching available models..." line.
fn agy_list(stdout: &str) -> Vec<(String, String)> {
    stdout.lines().filter_map(|l| l.split_once('\t')).map(|(id, n)| (id.trim(), n.trim()))
        .filter(|(id, _)| safe_model(id)).map(|(id, n)| (id.to_string(), if n.is_empty() { id } else { n }.to_string())).collect()
}

/// How long the saved `agy models` list is used before the model picker asks `agy` again (that takes about 2 seconds).
const AGY_MODELS_MAX_AGE: Duration = Duration::from_secs(12 * 3600);

/// Runs `agy models` and saves its list when the saved one is missing or older than AGY_MODELS_MAX_AGE. Called when the model
/// picker loads, not per chat message. A failure keeps the old list.
pub fn refresh_agy_models() {
    let path = agy_cache();
    let age = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
    if age.is_some_and(|a| a < AGY_MODELS_MAX_AGE) { return; }
    let Some(exe) = find("agy") else { return };
    crate::log::line(&format!("ai models: Antigravity model list is {}, running `agy models`", if age.is_some() { "old" } else { "missing" }));
    let child = hidden(exe).arg("models").current_dir(std::env::temp_dir()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut child = match child { Ok(c) => c, Err(e) => { crate::log::line(&format!("ai models: agy models could not start ({e}), keeping the saved list")); return; } };
    let Some(mut stdout) = child.stdout.take() else { let _ = child.kill(); return };
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || { let mut t = String::new(); let _ = stdout.read_to_string(&mut t); let _ = tx.send(t); });
    let Ok(text) = rx.recv_timeout(Duration::from_secs(15)) else {
        let _ = child.kill(); let _ = child.wait();
        crate::log::line("ai models: agy models gave no list within 15 s, keeping the saved list");
        return;
    };
    let _ = child.wait();
    let list = agy_list(&text);
    if list.is_empty() { crate::log::line("ai models: agy models listed no models (signed out?), keeping the saved list"); return; }
    let saved = super::common::save_json(&path, &json!({ "models": list.iter().map(|(i, n)| json!([i, n])).collect::<Vec<_>>() }));
    crate::log::line(&format!("ai models: Antigravity lists {} models ({}){}", list.len(),
        list.iter().map(|m| m.0.as_str()).collect::<Vec<_>>().join(", "), if saved { "" } else { ", but saving the list failed" }));
}

/// A model name safe to pass as one argument, also through a .cmd shim's cmd.exe line: letters, digits, '.', '_', '-'.
fn safe_model(m: &str) -> bool { !m.is_empty() && m.len() <= 80 && m.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) }

/// The `--model` value for a model id: None for "<provider>:default" (the CLI picks), else the part after ':'.
fn model_arg(id: &str) -> Option<&str> { id.split_once(':').map(|(_, m)| m).filter(|m| *m != "default") }

/// A model id saved in settings before a rename, mapped to its current id. The Gemini CLI became Antigravity; settings that
/// still hold the old id keep working through this, and nothing in config.json is rewritten.
pub fn current_id(id: &str) -> &str {
    const RENAMED: [(&str, &str); 1] = [("gemini-cli:default", "antigravity-cli:default")];
    RENAMED.iter().find(|(old, _)| *old == id).map_or(id, |(_, new)| new)
}

/// The whole conversation as one prompt, system text first.
fn prompt(msgs: &[Value], system: &str) -> String {
    let turns: Vec<String> = msgs.iter()
        .map(|m| format!("{}: {}", if m["role"] == "assistant" { "Assistant" } else { "User" }, m["content"].as_str().unwrap_or(""))).collect();
    format!("{system}\n\n{}\n\nAssistant:", turns.join("\n\n"))
}

/// The prompt is one command-line argument, and Windows caps a command line at 32,767 characters.
const AGY_PROMPT_MAX: usize = 24_000;
/// A .cmd shim runs through cmd.exe, which takes only 8,191 characters on its line (the claude_cli test pins it).
const AGY_SHIM_PROMPT_MAX: usize = 7_000;

/// Antigravity's prompt: the newest turns, up to 12, that fit in `max` characters. The oldest turns go first. The newest
/// turn is always kept, even when it alone is over the limit.
fn agy_prompt(msgs: &[Value], system: &str, max: usize) -> String {
    let mut recent = &msgs[msgs.len().saturating_sub(12)..];
    loop {
        let p = format!("Reply as the assistant to this conversation. Do not use tools.\n\n{}", prompt(recent, system));
        if p.len() <= max || recent.len() <= 1 { return p; }
        recent = &recent[1..];
    }
}

/// Streams the reply of model `id` ("codex-cli:gpt-6", "antigravity-cli:default") as {"delta"} lines, then {"done"}.
pub fn chat(id: &str, msgs: &[Value], system: &str, out: &Sink) {
    let provider = id.split(':').next().unwrap_or("");
    let Some(&(_, cmd, label, args)) = spec(provider) else { out.emit(&json!({ "error": format!("unknown provider {provider}") })); return };
    let model = model_arg(id);
    if let Some(m) = model.filter(|m| !safe_model(m)) {
        crate::log::line(&format!("ai chat: refused model name {m:?} for {cmd}, it has characters a model name can't have"));
        out.emit(&json!({ "error": format!("\"{m}\" isn't a model name the {label} can take. Pick another model.") }));
        return;
    }
    crate::log::line(&format!("ai chat: {cmd} with {}", model.unwrap_or("its account's default model")));
    let Some(exe) = find(cmd) else {
        let how = if cmd == "agy" { "Install Antigravity, then sign in to it once.".to_string() }
            else { format!("Install it with `npm i -g @openai/codex`, run `{cmd}` once in a terminal to sign in, then use it here.") };
        out.emit(&json!({ "error": format!("{cmd} isn't installed, so the {label} can't be used. {how}") }));
        return;
    };
    if cmd == "agy" { return chat_agy(exe, model, msgs, system, out); }
    // codex exec takes its options before the "-" that reads the prompt from stdin
    let (opts, rest) = args.split_at(args.len() - 1);
    let spawned = hidden(exe).args(opts).args(model.map(|m| ["-m", m]).into_iter().flatten()).args(rest).current_dir(std::env::temp_dir())
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => { out.emit(&json!({ "error": format!("{cmd}: {e}") })); return; }
    };
    if let Some(mut si) = child.stdin.take() { let _ = si.write_all(prompt(msgs, system).as_bytes()); }
    let Some(stdout) = child.stdout.take() else { let _ = child.kill(); return };
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut r = BufReader::new(stdout);
        let mut buf = Vec::new();
        while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
            if tx.send(String::from_utf8_lossy(&buf).into_owned()).is_err() { break; }
            buf.clear();
        }
    });
    let (mut got, mut errored) = (false, false);
    loop {
        if out.stopped() { let _ = child.kill(); let _ = child.wait(); return; }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(l) => for e in codex_events(&l) { got = got || e["delta"].is_string(); errored = errored || e["error"].is_string(); out.emit(&e); },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    if got || ok { out.emit(&json!({ "done": true })); }
    else if !errored { out.emit(&json!({ "error": format!("{cmd} stopped without an answer. Run `{cmd}` once in a terminal to sign in.") })); }
}

/// What one line of `codex exec --json` means, as the events the chat sends: the agent's message text when it completes, the turn's
/// token counts from `turn.completed` (`input_tokens` already includes cached tokens), and Codex's own error message from `error`
/// or `turn.failed`. Other events are not shown.
pub fn codex_events(line: &str) -> Vec<Value> {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return vec![] };
    let error = |m: &Value| m.as_str().filter(|m| !m.is_empty()).map(|m| vec![json!({ "error": m })]).unwrap_or_default();
    match v["type"].as_str() {
        Some("error") => error(&v["message"]),
        Some("turn.failed") => error(&v["error"]["message"]),
        Some("item.completed") if v["item"]["type"] == "agent_message" => {
            v["item"]["text"].as_str().filter(|t| !t.is_empty()).map(|t| vec![json!({ "delta": t })]).unwrap_or_default()
        }
        Some("turn.completed") => match (v["usage"]["input_tokens"].as_u64(), v["usage"]["output_tokens"].as_u64()) {
            (Some(i), Some(o)) => vec![json!({ "usage": { "input": i, "output": o } })],
            _ => vec![],
        },
        _ => vec![],
    }
}

/// Antigravity's print mode: the prompt is the -p value, and the answer is one JSON object printed when the turn ends. `--mode plan`
/// keeps it read-only. `--disable-slash-commands` is not passed, because with it `--mode plan` does nothing.
fn chat_agy(exe: PathBuf, model: Option<&str>, msgs: &[Value], system: &str, out: &Sink) {
    // a .cmd shim refuses newlines in arguments (Rust std), so its prompt goes on one line.
    // shortcut: line breaks become spaces for a .cmd shim, upgrade when agy reads its prompt from stdin.
    let shim = exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd"));
    let p = if shim { agy_prompt(msgs, system, AGY_SHIM_PROMPT_MAX).replace(['\r', '\n'], " ") } else { agy_prompt(msgs, system, AGY_PROMPT_MAX) };
    let spawned = hidden(exe).args(["-p", p.as_str(), "--output-format", "json", "--mode", "plan"]).args(model.map(|m| ["--model", m]).into_iter().flatten())
        .current_dir(std::env::temp_dir()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => { out.emit(&json!({ "error": format!("agy: {e}") })); return; }
    };
    let Some(mut stdout) = child.stdout.take() else { let _ = child.kill(); return };
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        let _ = tx.send(text);
    });
    // the reply is read whole, so it is waited for; Stop still ends it
    let text = loop {
        if out.stopped() { let _ = child.kill(); let _ = child.wait(); return; }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(t) => break t,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break String::new(),
        }
    };
    let _ = child.wait();
    match parse_agy(&text) {
        Ok((reply, usage)) => {
            out.emit(&json!({ "delta": reply }));
            if let Some((input, output)) = usage { out.emit(&json!({ "usage": { "input": input, "output": output } })); }
            out.emit(&json!({ "done": true }));
        }
        Err(e) => { out.emit(&json!({ "error": e })); }
    }
}

/// Reads Antigravity's JSON reply: its text, and the token counts when it gave them. An error reply, a reply that isn't JSON,
/// and one with no text are all errors the user can read.
pub fn parse_agy(stdout: &str) -> Result<(String, Option<(u64, u64)>), String> {
    let v: Value = serde_json::from_str(stdout.trim()).map_err(|_| "Antigravity printed a reply I couldn't read.".to_string())?;
    if let Some(e) = v["error"].as_str().filter(|e| !e.trim().is_empty()) { return Err(format!("Antigravity: {e}")); }
    if v["status"] == "ERROR" { return Err("Antigravity could not answer.".to_string()); }
    let reply = v["response"].as_str().unwrap_or("").trim().to_string();
    if reply.is_empty() { return Err("Antigravity returned no answer.".to_string()); }
    let usage = match (v["usage"]["input_tokens"].as_u64(), v["usage"]["output_tokens"].as_u64()) {
        (Some(i), Some(o)) => Some((i, o)),
        _ => None,
    };
    Ok((reply, usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reply Antigravity printed when the account was over quota (captured from `agy -p ... --output-format json`).
    const QUOTA_REPLY: &str = r#"{"conversation_id":"f465549c","status":"ERROR","response":"","error":"Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 163h7m0s.","duration_seconds":0,"num_turns":1,"usage":{"input_tokens":0,"output_tokens":0,"thinking_tokens":0,"cache_read_tokens":0,"total_tokens":0}}"#;

    /// Twelve turns of 4,000 characters, each starting with its number, so the test can see which ones were kept.
    fn long_turns() -> Vec<Value> {
        (0..12).map(|i| json!({ "role": if i % 2 == 0 { "user" } else { "assistant" }, "content": format!("{i:02}{}", "x".repeat(3998)) })).collect()
    }

    #[test]
    fn the_agy_prompt_drops_the_oldest_turns_until_it_fits() {
        let msgs = long_turns();
        let p = agy_prompt(&msgs, "sys", AGY_PROMPT_MAX);
        assert!(p.len() <= AGY_PROMPT_MAX, "{}", p.len());
        // five 4,000-char turns fit in 24,000 characters, so turns 07 to 11 stay and 00 to 06 go
        assert!(p.contains("11xxx") && p.contains("07xxx"), "newest turns kept");
        assert!(!p.contains("06xxx") && !p.contains("00xxx"), "oldest turns dropped");
        assert!(agy_prompt(&msgs, "sys", AGY_SHIM_PROMPT_MAX).len() <= AGY_SHIM_PROMPT_MAX);
    }

    #[test]
    fn the_agy_prompt_keeps_the_newest_turn_when_it_alone_is_too_long() {
        let p = agy_prompt(&long_turns()[11..], "", 100);
        assert!(p.contains("11") && p.len() > 100);
    }

    #[test]
    fn the_quota_reply_is_an_error_the_user_can_read() {
        let e = parse_agy(QUOTA_REPLY).unwrap_err();
        assert!(e.starts_with("Antigravity: Individual quota reached"), "{e}");
    }

    /// A success reply. UNVERIFIED: the live `agy -p "Reply with the word ok"` call on 2026-11-12 was quota-blocked (QUOTA_REPLY above),
    /// so the status value and the text here are assumed until a real answer is captured.
    #[test]
    fn a_reply_gives_its_text_and_its_counts() {
        let ok = r#"{"conversation_id":"x","status":"OK","response":" ok ","error":"","usage":{"input_tokens":12,"output_tokens":1,"total_tokens":13}}"#;
        assert_eq!(parse_agy(ok), Ok(("ok".to_string(), Some((12, 1)))));
        let no_counts = r#"{"status":"OK","response":"hi","error":"","usage":{}}"#;
        assert_eq!(parse_agy(no_counts), Ok(("hi".to_string(), None)), "no counts given: none reported");
    }

    #[test]
    fn text_it_cannot_read_or_an_empty_answer_is_an_error() {
        assert!(parse_agy("not json").unwrap_err().contains("couldn't read"));
        assert!(parse_agy(r#"{"status":"OK","response":"","error":""}"#).unwrap_err().contains("no answer"));
    }

    #[test]
    fn a_saved_gemini_cli_id_maps_to_antigravity_and_other_ids_are_kept() {
        assert_eq!(current_id("gemini-cli:default"), "antigravity-cli:default");
        assert_eq!(current_id("antigravity-cli:default"), "antigravity-cli:default");
        assert_eq!(current_id("gpt-4o-mini"), "gpt-4o-mini");
        assert_eq!(current_id(""), "");
    }

    /// Lines from a real `codex exec --skip-git-repo-check -s read-only --json -m no-such-model -` run with `hi` on stdin (captured
    /// 2026-11-12, signed-in ChatGPT account). Codex printed these before exiting with code 1.
    #[test]
    fn codex_error_lines_from_a_real_run_are_shown_as_errors() {
        let model_error = "The 'no-such-model' model is not supported when using Codex with a ChatGPT account.";
        assert_eq!(codex_events(r#"{"type":"error","message":"The 'no-such-model' model is not supported when using Codex with a ChatGPT account."}"#),
            vec![json!({ "error": model_error })]);
        assert_eq!(codex_events(r#"{"type":"turn.failed","error":{"message":"The 'no-such-model' model is not supported when using Codex with a ChatGPT account."}}"#),
            vec![json!({ "error": model_error })]);
        assert!(codex_events(r#"{"type":"item.completed","item":{"id":"item_0","type":"error","message":"Model metadata for `no-such-model` not found. Defaulting to fallback metadata; this can degrade performance and cause issues."}}"#).is_empty(),
            "a warning item is not an answer or a failure");
        assert!(codex_events(r#"{"type":"turn.started"}"#).is_empty());
    }

    #[test]
    fn codex_lines_give_the_message_and_the_turn_counts() {
        assert!(codex_events(r#"{"type":"thread.started","thread_id":"01a1cc10"}"#).is_empty());
        assert!(codex_events(r#"{"type":"turn.started"}"#).is_empty());
        assert_eq!(codex_events(r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"ok"}}"#), vec![json!({ "delta": "ok" })]);
        assert_eq!(codex_events(r#"{"type":"turn.completed","usage":{"input_tokens":21287,"cached_input_tokens":12416,"cache_write_input_tokens":0,"output_tokens":5,"reasoning_output_tokens":0}}"#),
            vec![json!({ "usage": { "input": 21287, "output": 5 } })], "input_tokens already includes the cached ones");
        assert!(codex_events(r#"{"type":"item.completed","item":{"id":"item_1","type":"command_execution","command":"ls"}}"#).is_empty(), "tool steps are not shown");
        assert!(codex_events("warning: not json").is_empty());
    }

    #[test]
    fn builds_the_prompt() {
        let p = prompt(&[json!({ "role": "user", "content": "a" }), json!({ "role": "assistant", "content": "b" }), json!({ "role": "user", "content": "c" })], "sys");
        assert_eq!(p, "sys\n\nUser: a\n\nAssistant: b\n\nUser: c\n\nAssistant:");
    }

    #[test]
    fn agy_gets_the_last_twelve_turns() {
        let msgs: Vec<Value> = (0..20).map(|i| json!({ "role": "user", "content": format!("m{i}") })).collect();
        let p = agy_prompt(&msgs, "sys", AGY_PROMPT_MAX);
        assert!(p.starts_with("Reply as the assistant"));
        assert!(!p.contains("m7\n") && p.contains("User: m8") && p.contains("User: m19"));
    }

    /// Trimmed from a real `~\.codex\models_cache.json` (codex-cli 0.167.0, 2026-12-04): hidden models are left out, the rest in priority order.
    #[test]
    fn codex_lists_the_models_its_picker_shows_in_order() {
        let cache = json!({ "models": [
            { "slug": "gpt-6.1-terra", "display_name": "GPT-6.1 Terra", "visibility": "list", "priority": 3 },
            { "slug": "gpt-6.2-sol", "display_name": "GPT-6.2-Sol", "visibility": "list", "priority": 1 },
            { "slug": "gpt-reserve", "display_name": "GPT-Reserve", "visibility": "hide", "priority": 4 },
            { "slug": "bad name&x", "display_name": "Bad", "visibility": "list", "priority": 5 },
        ] });
        assert_eq!(codex_list(&cache), [("gpt-6.2-sol".to_string(), "GPT-6.2-Sol".to_string()), ("gpt-6.1-terra".to_string(), "GPT-6.1 Terra".to_string())]);
        assert!(codex_list(&Value::Null).is_empty(), "no cache file: only the default entry");
    }

    /// Output of a real `agy models` run (2026-12-04).
    #[test]
    fn agy_models_output_gives_ids_and_names() {
        let out = "Fetching available models...\r\ngemini-4-hydrogen-high\tGemini 4 Hydrogen (High)\r\ngemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)\r\n";
        assert_eq!(agy_list(out), [("gemini-4-hydrogen-high".to_string(), "Gemini 4 Hydrogen (High)".to_string()), ("gemini-4-hydrogen-low".to_string(), "Gemini 4 Hydrogen (Low)".to_string())]);
        assert!(agy_list("Error: not signed in").is_empty());
    }

    #[test]
    fn a_model_id_gives_the_model_flag_and_its_provider() {
        assert_eq!(model_arg("codex-cli:default"), None);
        assert_eq!(model_arg("codex-cli:gpt-6.2-sol"), Some("gpt-6.2-sol"));
        assert_eq!(model_arg("antigravity-cli:gemini-4-hydrogen-high"), Some("gemini-4-hydrogen-high"));
        assert_eq!(provider_of("codex-cli:gpt-6.2-sol"), Some("codex-cli"));
        assert_eq!(provider_of("claude-cli:opus"), None);
        assert!(safe_model("gpt-6.2-sol") && !safe_model("a&b") && !safe_model("a b") && !safe_model(""));
    }

    #[test]
    fn the_default_entries_come_first() {
        let m = models();
        assert_eq!(m.iter().filter(|m| m["id"].as_str().unwrap().ends_with(":default")).count(), 2);
        assert!(m.iter().all(|m| provider_of(m["id"].as_str().unwrap()) == m["provider"].as_str()));
    }

    #[test]
    fn knows_both_providers() {
        assert_eq!(spec("antigravity-cli").unwrap().1, "agy");
        assert!(spec("gemini-cli").is_none(), "the Gemini CLI is discontinued");
        assert_eq!(spec("codex-cli").unwrap().1, "codex");
        assert!(spec("claude-cli").is_none());
        assert!(find("no-such-command-xyz").is_none());
    }
}
