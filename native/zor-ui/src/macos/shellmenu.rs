//! Puts the rows of Windows' own right-click menu into a macOS one. `bridge::shell_menu` reads them in a child
//! process, which stays until a row is picked or the menu closes.

use super::menus::{self, Entry};
use crate::{app::{self, Action, Ctx}, bridge::common::hidden, log};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{ChildStdin, Stdio},
    rc::Rc,
    sync::mpsc,
    time::Instant,
};
use windows::{core::{w, HSTRING, PCWSTR}, Win32::{Foundation::HWND, UI::{Shell::{FOLDERID_Desktop, ShellExecuteW}, WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY, SW_SHOWNORMAL}}}};

type Join = fn(Vec<Entry>, Vec<Entry>) -> Vec<Entry>;
/// Takes the picked row to the thread that holds the child. When the menu's rows go away unpicked, the child ends.
type Pick = Rc<RefCell<Option<mpsc::Sender<String>>>>;

struct Waiting { at: (i32, i32), own: Vec<Entry>, join: Join, pick: Pick, folder: Option<PathBuf> }

thread_local! {
    /// The menu that Windows' rows are still being read for.
    static WAITING: RefCell<Option<Waiting>> = const { RefCell::new(None) };
    static SOON: RefCell<Option<(Vec<Entry>, Vec<String>, (i32, i32), Join)>> = const { RefCell::new(None) };
    /// The desktop's rows as read last. Reading takes up to a second, and they rarely change.
    static DESKTOP: RefCell<Vec<Value>> = const { RefCell::new(vec![]) };
}

/// Reads the desktop's rows ahead of the first right-click.
pub fn warm() {
    std::thread::spawn(|| match ask(&["desktop".into()]) {
        Ok((rows, _)) => { log::line(&format!("macos menu: read {} Windows rows for the desktop", rows.len())); app::post(Box::new(move |_| DESKTOP.set(rows))); }
        Err(e) => log::line(&format!("macos menu: no Windows rows for the desktop yet: {e}")),
    });
}

/// `open` for a view that has no `&mut Ctx` at hand.
pub fn open_soon(own: Vec<Entry>, args: Vec<String>, at: (i32, i32), join: Join) {
    SOON.set(Some((own, args, at, join)));
    app::post(Box::new(|cx| if let Some((own, args, at, join)) = SOON.take() { open(cx, own, args, at, join); }));
}

/// Shows `own` at `at` with Windows' rows for `args` ("desktop", "folder" and a path, "items" and paths). The menu opens
/// at once and Windows' rows come into it when they are read. UI thread.
pub fn open(cx: &mut Ctx, own: Vec<Entry>, args: Vec<String>, at: (i32, i32), join: Join) {
    let kind = args[0].clone();
    let folder = match kind.as_str() { "desktop" => super::finder::files::known(&FOLDERID_Desktop), "folder" => args.get(1).map(PathBuf::from), _ => None };
    let known = if kind == "desktop" { DESKTOP.with_borrow(Vec::clone) } else { vec![] };
    let (picked, picks) = mpsc::channel::<String>();
    let pick = Rc::new(RefCell::new(Some(picked)));
    let wait = if known.is_empty() { vec![Entry::off("", "Loading\u{2026}")] } else { entries(&known, &pick, &[], folder.as_ref()) };
    cx.actions.extend([Action::CloseMenu, Action::MacMenu(join(own.clone(), wait), at, (0, at.0, at.1))]); // closed first: a fresh picture of the screen for the glass
    WAITING.set(Some(Waiting { at, own, join, pick, folder }));
    std::thread::spawn(move || {
        let began = Instant::now();
        let (rows, input) = match ask(&args) {
            Ok((rows, input)) => { log::line(&format!("macos menu: {} Windows rows for the {kind} in {} ms", rows.len(), began.elapsed().as_millis())); (rows, Some(input)) }
            Err(e) => { log::line(&format!("macos menu: no Windows rows for the {kind}, only our own: {e}")); (vec![], None) }
        };
        app::post(Box::new(move |cx| {
            let same = !known.is_empty() && known == rows;
            if kind == "desktop" && !rows.is_empty() { DESKTOP.set(rows.clone()); }
            // a newer right-click took its place, or this one closed before the rows came
            let Some(w) = WAITING.with_borrow_mut(|w| w.take_if(|w| w.at == at)) else { return };
            let owner = (0, at.0, at.1);
            if !same && menus::open() == Some(owner) { cx.actions.push(Action::MacMenu((w.join)(w.own, entries(&rows, &w.pick, &[], w.folder.as_ref())), at, owner)); }
        }));
        let (Some(mut input), Ok(pick)) = (input, picks.recv()) else { return };
        if let Err(e) = writeln!(input, "{pick}") { log::line(&format!("macos menu: Windows' command did not run: {e}")); }
    });
}

fn ask(args: &[String]) -> Result<(Vec<Value>, ChildStdin), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = hidden(exe).args(["--bridge", "shell-menu"]).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let (input, mut out) = (child.stdin.take().ok_or("no stdin")?, BufReader::new(child.stdout.take().ok_or("no stdout")?));
    let mut line = String::new();
    out.read_line(&mut line).map_err(|e| e.to_string())?;
    // what the pick came to, and the end of the child
    std::thread::spawn(move || {
        for l in out.lines().map_while(Result::ok) { log::line(&format!("macos menu: Windows' command: {l}")); }
        let _ = child.wait();
    });
    let mut v: Value = serde_json::from_str(&line).map_err(|_| "it said nothing".to_string())?;
    match v["rows"].take() { Value::Array(rows) => Ok((rows, input)), _ => Err(v["error"].as_str().unwrap_or("no rows").to_string()) }
}

/// `path`: the labels of the submenus these rows are in. `folder`: adds Open in Terminal for it, which Windows 11 keeps
/// out of the menu that programs can read.
fn entries(rows: &[Value], to: &Pick, path: &[String], folder: Option<&PathBuf>) -> Vec<Entry> {
    let mut out: Vec<Entry> = rows.iter().map(|r| {
        if r["line"] == true { return Entry::line(); }
        let label = r["label"].as_str().unwrap_or_default();
        let mut e = Entry::off(icon(r["verb"].as_str().unwrap_or_default()), label.replace("...", "\u{2026}")).keys(r["keys"].as_str().unwrap_or_default()).check(r["checked"] == true);
        if r["off"] == true { return e; }
        let path: Vec<String> = path.iter().cloned().chain([label.to_string()]).collect();
        let sub = r["sub"].as_array().map_or(&[][..], Vec::as_slice);
        if !sub.is_empty() { e.sub = entries(sub, to, &path, None); return e; }
        let (pick, to) = (json!({ "id": r["id"], "path": path }).to_string(), to.clone());
        e.run = Some(Rc::new(move |_| {
            let Some(to) = to.take() else { return };
            unsafe { let _ = AllowSetForegroundWindow(ASFW_ANY); } // the command's window comes forward
            if to.send(pick.clone()).is_err() { log::line("macos menu: Windows' command did not run, its reader is gone"); }
        }));
        e
    }).collect();
    if let Some(dir) = folder.cloned() { out.insert(0, Entry::new("terminal", "Open in Terminal", move |_| terminal(dir.clone()))); }
    out
}

fn terminal(dir: PathBuf) {
    std::thread::spawn(move || {
        let dir = HSTRING::from(dir.as_os_str());
        // Windows Terminal starts in the folder it is started from; without it, PowerShell does
        let run = |exe: PCWSTR, args: PCWSTR| unsafe { ShellExecuteW(HWND::default(), w!("open"), exe, args, &dir, SW_SHOWNORMAL) }.0 as isize > 32;
        let what = if run(w!("wt.exe"), w!("-d .")) { "Windows Terminal" } else if run(w!("powershell.exe"), PCWSTR::null()) { "PowerShell, there is no Windows Terminal" } else { "nothing, Windows refused both" };
        log::line(&format!("macos menu: Open in Terminal started {what}"));
    });
}

fn icon(verb: &str) -> &'static str {
    match verb.to_lowercase().as_str() {
        "cut" => "content_cut", "copy" => "content_copy", "paste" => "content_paste", "delete" => "delete", "properties" => "info",
        "display" => "desktop_windows", "personalize" => "palette", "undo" => "undo", _ => "",
    }
}

/// Windows' rows behind one row at the end, for menus that have their own rows for the common ones.
pub fn behind_one(mut own: Vec<Entry>, windows: Vec<Entry>) -> Vec<Entry> {
    if !windows.is_empty() { own.extend([Entry::line(), Entry::sub("window", "Windows Options", windows)]); }
    own
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_rows_become_macos_rows() {
        let (tx, rx) = mpsc::channel();
        let v = [json!({ "label": "Open...", "id": 4 }), json!({ "line": true }), json!({ "label": "Paste", "id": 5, "off": true, "verb": "paste" }), json!({ "label": "New", "sub": [{ "label": "Folder", "id": 6, "checked": true }] })];
        let e = entries(&v, &Rc::new(RefCell::new(Some(tx))), &[], None);
        assert_eq!((e[0].label.as_str(), e[0].run.is_some(), e[1].label.as_str()), ("Open\u{2026}", true, ""));
        assert!(e[2].run.is_none() && e[2].icon == "content_paste");
        assert!(e[3].run.is_none() && e[3].sub[0].checked && e[3].sub[0].run.is_some());
        for _ in 0..2 { e[3].sub[0].run.as_ref().unwrap()(&mut Ctx::new(false)); }
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [r#"{"id":6,"path":["New","Folder"]}"#], "the pick goes out once");
        assert_eq!(behind_one(vec![Entry::off("", "A")], e).last().unwrap().sub.len(), 4);
        assert_eq!(behind_one(vec![Entry::off("", "A")], vec![]).len(), 1);
    }
}
