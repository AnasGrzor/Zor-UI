//! Plays a song for real, in whatever is live, and checks that it started. Routes in order, each only when it can apply:
//! the Spotify app, a Spotify Web tab that is already open (your login is in it), a YouTube tab that is already open, and
//! last a new YouTube tab. A route counts only when a media session starts playing something new; otherwise the next one
//! is tried, and if all fail the answer says what was tried. Windows are found and pressed through UI Automation, and keys go
//! to whatever is in front, so every step checks its result first (see `webchat`).
//!
//! The Spotify app plays in the background: it stays minimized or in the tray (`spotify_app_route`). Its buttons answer UI Automation
//! while it is minimized or hidden, so only the search link shows it, and it is made transparent for that and put back at once.

use crate::{assist, bridge::sys::shell_open_result, media::{self, Media}, util, webchat};
use std::time::Instant;
use windows::{
    core::{Interface, VARIANT},
    Win32::{
        Foundation::{CloseHandle, BOOL, COLORREF, HWND, LPARAM},
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
            Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
        },
        UI::{
            Accessibility::*,
            WindowsAndMessaging::{
                EnumWindows, GetClassNameW, GetForegroundWindow, GetLayeredWindowAttributes, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId,
                IsIconic, IsWindowVisible, SetLayeredWindowAttributes, SetWindowLongPtrW, ShowWindow, GWL_EXSTYLE, LWA_ALPHA, SHOW_WINDOW_CMD, SW_HIDE,
                SW_SHOWMINNOACTIVE, WS_EX_LAYERED,
            },
        },
    },
};

/// One way to start the song.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Route { SpotifyApp, SpotifyTab, YoutubeTab, YoutubeNew }

/// The routes to try, in order. `spotify_app`: installed or running. Asking for YouTube (or YouTube Music) skips Spotify;
/// naming Spotify, or no service, tries it first.
pub fn routes(service: &str, spotify_app: bool, youtube_tab: bool) -> Vec<Route> {
    let s = service.to_lowercase();
    let spotify = s.trim().is_empty() || s.contains("spotify");
    let mut v = vec![];
    if spotify && spotify_app { v.push(Route::SpotifyApp); }
    // always tried for Spotify: an open Spotify tab is used (your login is in it), otherwise a new one opens
    if spotify { v.push(Route::SpotifyTab); }
    // A named service is a constraint, not permission to switch providers.
    if s.contains("spotify") { return v; }
    if youtube_tab { v.push(Route::YoutubeTab); }
    v.push(Route::YoutubeNew);
    v
}

/// Runs `run` on each route until one succeeds: (the route, what it said, why the routes before it failed). Err lists what each said.
fn first_that_plays(routes: &[Route], mut run: impl FnMut(Route) -> Result<String, String>, mut log: impl FnMut(&str)) -> Result<(Route, String, Vec<String>), String> {
    let mut why = vec![];
    for (i, &route) in routes.iter().enumerate() {
        let start = Instant::now();
        log(&format!("play: {route:?} started (attempt {}/{})", i + 1, routes.len()));
        let result = run(route);
        let elapsed = start.elapsed().as_millis();
        match result {
            Ok(message) => {
                log(&format!("play: {route:?} finished after {elapsed} ms: {message}"));
                return Ok((route, message, why));
            }
            Err(error) => {
                let next = routes.get(i + 1).map_or_else(|| "no routes left".into(), |r| format!("trying {r:?}"));
                log(&format!("play: {route:?} failed after {elapsed} ms: {error}; {next}"));
                why.push(format!("{route:?}: {error}"));
            }
        }
    }
    Err(format!("I couldn't start it. {}", why.join("; ")))
}

/// The first search result's video id on a YouTube results page. Results are the `"videoRenderer":{"videoId":"` entries; a bare
/// `"videoId"` can come from a suggestion or an ad above them. None for a page without results (a consent wall, a changed layout).
pub fn youtube_id(html: &str) -> Option<String> {
    const MARK: &str = "\"videoRenderer\":{\"videoId\":\"";
    let at = html.find(MARK)? + MARK.len();
    let id = html.get(at..at + 11)?;
    id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-').then(|| id.to_string())
}

/// Is this a Spotify Web tab? Its title names Spotify while idle ("Spotify - Web Player", "Search - Spotify") and reads
/// "Song • Artist" while playing, so a tab whose title holds a playing browser session's title counts too.
pub fn is_spotify_tab(title: &str, browser_session_titles: &[String]) -> bool {
    let t = title.to_lowercase();
    t.contains("spotify") || (title.contains(" • ") && browser_session_titles.iter().any(|s| !s.is_empty() && title.contains(s.as_str())))
}

/// The Spotify tab to use (the selected one if several), or None.
pub fn pick_spotify_tab(tabs: &[(String, bool)], session_titles: &[String]) -> Option<usize> {
    let hits: Vec<usize> = (0..tabs.len()).filter(|&i| is_spotify_tab(&tabs[i].0, session_titles)).collect();
    hits.iter().copied().find(|&i| tabs[i].1).or_else(|| hits.first().copied())
}

/// A YouTube tab: the title ends "- YouTube", before any browser suffix such as " - Audio playing".
pub fn is_youtube_tab(title: &str) -> bool { title.contains(" - YouTube") || title.trim() == "YouTube" }

pub fn pick_youtube_tab(tabs: &[(String, bool)]) -> Option<usize> {
    let hits: Vec<usize> = (0..tabs.len()).filter(|&i| is_youtube_tab(&tabs[i].0)).collect();
    hits.iter().copied().find(|&i| tabs[i].1).or_else(|| hits.first().copied())
}

/// A button name that plays a result: "Play Interstellar by Hans Zimmer" on a row, or a plain "Play" on the top result's card. The
/// player bar has a plain "Play" too; `pick_play` tells it apart by where it is. "Play on a device" and Connect entries are not it.
pub fn is_result_play(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    (n == "play" || n.starts_with("play ")) && !n.starts_with("play on ") && !n.contains("connect")
}

/// The button to press out of (top, left, name) rows: the top-most, then left-most result button above `bar_top` (the player bar
/// along the bottom of the window is skipped). None without one.
pub fn pick_play(buttons: &[(i32, i32, String)], bar_top: i32) -> Option<usize> {
    (0..buttons.len()).filter(|&i| is_result_play(&buttons[i].2) && buttons[i].0 < bar_top).min_by_key(|&i| (buttons[i].0, buttons[i].1))
}

/// A session now playing something it wasn't playing before the attempt: a new session, a new song, or one that just resumed.
pub fn started(before: &[Media], after: &[Media]) -> Option<Media> {
    after.iter().find(|m| m.playing && !before.iter().any(|b| b.playing && b.id == m.id && b.title == m.title && b.artist == m.artist)).cloned()
}

fn now_playing(m: &Media) -> String { if m.artist.is_empty() { m.title.clone() } else { format!("{} by {}", m.title, m.artist) } }

/// Waits up to `secs` for a session that started playing (see `started`).
fn verify(before: &[Media], secs: u64) -> Option<Media> {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    loop {
        let sessions = media::sessions();
        if let Some(m) = started(before, &sessions) {
            crate::log::line(&format!("play: Windows media session {:?} reported playback of {:?}", m.id, m.title));
            return Some(m);
        }
        if std::time::Instant::now() >= end {
            let playing = sessions.iter().filter(|m| m.playing).count();
            crate::log::line(&format!("play: Windows media session check timed out after {secs} s; {} sessions before, {} now ({playing} playing), no new or resumed track", before.len(), sessions.len()));
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}

fn uia() -> Option<IUIAutomation> {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    match unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) } {
        Ok(uia) => Some(uia),
        Err(error) => {
            crate::log::line(&format!("play: could not initialize Windows UI Automation: {error}"));
            None
        }
    }
}

/// The result "Play ..." buttons in `window`, as (top, left, name, element).
#[derive(Default)]
struct PlayButtons {
    candidates: Vec<(i32, i32, String, IUIAutomationElement)>,
    total: i32,
    error: Option<windows::core::Error>,
}

fn play_buttons(uia: &IUIAutomation, window: HWND) -> PlayButtons {
    let mut scan = PlayButtons::default();
    scan.error = (|| -> windows::core::Result<()> {
        unsafe {
            let root = uia.ElementFromHandle(window)?;
            let cond = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_ButtonControlTypeId.0))?;
            let all = root.FindAll(TreeScope_Descendants, &cond)?;
            scan.total = all.Length()?;
            for i in 0..scan.total {
                let e = all.GetElement(i)?;
                let name = e.CurrentName()?.to_string();
                if !is_result_play(&name) || e.CurrentIsOffscreen().is_ok_and(|b| b.as_bool()) { continue; }
                let r = e.CurrentBoundingRectangle()?;
                scan.candidates.push((r.top, r.left, name, e));
            }
        }
        Ok(())
    })().err();
    scan
}

/// Waits up to `secs` for a result "Play" button in `window` (search results load after the page does) and presses the first one.
/// Returns its name.
fn press_first_play(window: HWND, secs: u64) -> Result<String, String> {
    let uia = uia().ok_or("I can't use UI Automation")?;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    loop {
        let scan = play_buttons(&uia, window);
        let found = &scan.candidates;
        if let Some(i) = pick_play(&found.iter().map(|b| (b.0, b.1, b.2.clone())).collect::<Vec<_>>(), bar_top(&uia, window)) {
            let (_, _, name, el) = &found[i];
            let result = unsafe { el.GetCurrentPattern(UIA_InvokePatternId) }
                .and_then(|p| p.cast::<IUIAutomationInvokePattern>())
                .and_then(|p| unsafe { p.Invoke() });
            match result {
                Ok(()) => {
                    crate::log::line(&format!("play: invoked Spotify button {name:?} through UI Automation"));
                    return Ok(name.clone());
                }
                Err(error) => {
                    crate::log::line(&format!("play: UI Automation could not invoke Spotify button {name:?}: {error}"));
                    return Err(format!("I found \"{name}\" but couldn't press it"));
                }
            }
        }
        if std::time::Instant::now() >= end {
            let screen = if window.is_invalid() { "no window handle" } else { "window available" };
            crate::log::line(&format!("play: Spotify result button search timed out after {secs} s ({screen}); UI Automation exposed {} buttons with {} visible Play candidates, none above the player bar; scan error: {:?}", scan.total, found.len(), scan.error));
            return Err("I couldn't find a play button on the results".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// The track named by Spotify's player bar ("Now playing: Cornfield Chase by Hans Zimmer" -> "Cornfield Chase by Hans Zimmer").
pub fn track_from(names: &[String]) -> Option<String> {
    names.iter().find_map(|n| n.strip_prefix("Now playing: ")).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// Did the press work? `pre` is the bar before it ((playing, track), None when there was no bar yet), `now` after. It did when the bar
/// shows playing and either nothing was playing before or the track changed. (A browser has one media session for all its tabs and
/// reports the wrong song, so Spotify is checked on its own page.)
pub fn took(pre: &Option<(bool, String)>, now: &(bool, String)) -> bool {
    now.0 && pre.as_ref().is_none_or(|p| !p.0 || p.1 != now.1)
}

/// Every element of control type `t` in `window`.
fn by_type(uia: &IUIAutomation, window: HWND, t: UIA_CONTROLTYPE_ID) -> Vec<IUIAutomationElement> {
    let mut v = vec![];
    let _ = (|| -> windows::core::Result<()> {
        unsafe {
            let cond = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(t.0))?;
            let all = uia.ElementFromHandle(window)?.FindAll(TreeScope_Descendants, &cond)?;
            for i in 0..all.Length()? { v.push(all.GetElement(i)?); }
        }
        Ok(())
    })();
    v
}

fn name_of(e: &IUIAutomationElement) -> String { unsafe { e.CurrentName() }.map(|n| n.to_string()).unwrap_or_default() }

/// Top of the player bar along the bottom: Spotify's "Now playing bar" group, else the bottom 15% of the window. The group comes
/// first because a minimized or hidden window has an empty rectangle, while its page keeps the layout it had when last shown.
fn bar_top(uia: &IUIAutomation, window: HWND) -> i32 {
    let group = by_type(uia, window, UIA_GroupControlTypeId).into_iter().find(|g| name_of(g) == "Now playing bar")
        .and_then(|g| unsafe { g.CurrentBoundingRectangle() }.ok()).filter(|r| r.bottom > r.top);
    group.map(|r| r.top).or_else(|| unsafe { uia.ElementFromHandle(window).and_then(|w| w.CurrentBoundingRectangle()) }.ok()
        .filter(|r| r.bottom > r.top).map(|r| r.top + (r.bottom - r.top) * 85 / 100)).unwrap_or(i32::MAX)
}

/// (is it playing, the track) from the Spotify page or app in `window`; None when there is no player bar.
fn spotify_state(uia: &IUIAutomation, window: HWND) -> Option<(bool, String)> {
    let track = track_from(&by_type(uia, window, UIA_GroupControlTypeId).iter().map(name_of).collect::<Vec<_>>())?;
    let bar_top = bar_top(uia, window);
    let playing = by_type(uia, window, UIA_ButtonControlTypeId).iter().any(|b| name_of(b) == "Pause" && unsafe { b.CurrentBoundingRectangle() }.is_ok_and(|r| r.top >= bar_top));
    Some((playing, track))
}

/// Presses the first result's Play on the Spotify page or app in `window` and waits for the player bar to show it playing, and
/// returns the track. Spotify's player ignores a press until the page has loaded, so a press that starts nothing is repeated, up to
/// three times; a repeat finds no plain "Play" once the first took, so it can't pause what it started. `pressed` runs after each press.
fn press_until_playing(window: HWND, pressed: impl Fn()) -> Result<String, String> {
    let uia = uia().ok_or("I can't use UI Automation")?;
    let pre = spotify_state(&uia, window);
    for attempt in 0..3 {
        crate::log::line(&format!("play: Spotify Play attempt {}/3; player bar before first press: {pre:?}", attempt + 1));
        if let Err(e) = press_first_play(window, if attempt == 0 { 10 } else { 4 }) {
            // no Play to press because the top result is already the thing playing
            if pre.as_ref().is_some_and(|p| p.0) {
                crate::log::line(&format!("play: Spotify Play attempt stopped: {e}; using the track already playing in the player bar"));
            }
            return match &pre { Some((true, t)) => Ok(t.clone()), _ => Err(e) };
        }
        pressed();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut observed = None;
        while std::time::Instant::now() < end {
            observed = spotify_state(&uia, window);
            if let Some(now) = observed.as_ref().filter(|n| took(&pre, n)) {
                // the bar shows Pause a moment before it names the new track: read the name again once it settles
                std::thread::sleep(std::time::Duration::from_millis(1800));
                return Ok(spotify_state(&uia, window).filter(|n| n.0).map_or_else(|| now.1.clone(), |n| n.1));
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        crate::log::line(&format!("play: Spotify Play attempt {} did not show a new or resumed track after 5 s; player bar: {observed:?}", attempt + 1));
    }
    Err("I pressed Play but the player didn't start".into())
}

/// Resumes Spotify Web when a "play" through Windows started nothing: a paused tab the browser put to sleep has no media session
/// left to take it. Selecting the tab wakes it (its window stays where it is), then the player bar's own Play is pressed and the bar
/// is checked for Pause. Call from a worker thread.
pub fn resume_spotify_tab() -> Result<String, String> {
    let titles: Vec<String> = media::sessions().iter().filter(|m| m.browser()).map(|m| m.title.clone()).collect();
    let window = webchat::select_tab(|t| pick_spotify_tab(t, &titles)).ok_or("there is no Spotify tab to resume")?;
    let uia = uia().ok_or("I can't use UI Automation")?;
    let playing = |uia: &IUIAutomation| spotify_state(uia, window).filter(|s| s.0).map(|s| format!("Playing {} on Spotify.", s.1));
    // a woken page builds its player bar again before its Play button shows up
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(said) = playing(&uia) { return Ok(said); }
        let bar_top = bar_top(&uia, window);
        if let Some((_, _, _, el)) = play_buttons(&uia, window).candidates.into_iter().find(|b| b.2.trim().eq_ignore_ascii_case("play") && b.0 >= bar_top) {
            let pressed = unsafe { el.GetCurrentPattern(UIA_InvokePatternId) }.ok().and_then(|p| p.cast::<IUIAutomationInvokePattern>().ok()).is_some_and(|p| unsafe { p.Invoke() }.is_ok());
            crate::log::line(&format!("resume: pressed the Spotify tab's Play (invoked: {pressed})"));
            let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while std::time::Instant::now() < end {
                if let Some(said) = playing(&uia) { return Ok(said); }
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
            return Err("I pressed Play in the Spotify tab but it didn't start".into());
        }
        if std::time::Instant::now() >= end { return Err("the Spotify tab shows no Play button".into()); }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

pub(crate) fn exe_name(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..n as usize]).rsplit('\\').next().unwrap_or("").to_lowercase())
    }
}

/// The Spotify app's main window: titled, owned by spotify.exe, shown or hidden in the tray (it has only one titled
/// Chrome_WidgetWin_1 window, so a hidden one is still the right one).
fn spotify_window() -> Option<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let out = &mut *(l.0 as *mut Option<HWND>);
        let (mut pid, mut class, mut title) = (0u32, [0u16; 64], [0u16; 8]);
        GetWindowThreadProcessId(h, Some(&mut pid));
        let (n, t) = (GetClassNameW(h, &mut class).max(0) as usize, GetWindowTextW(h, &mut title));
        if out.is_none() && t > 0 && String::from_utf16_lossy(&class[..n]) == "Chrome_WidgetWin_1" && exe_name(pid).as_deref() == Some("spotify.exe") { *out = Some(h); }
        BOOL(1)
    }
    let mut found: Option<HWND> = None;
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize)); }
    found
}

/// Spotify is running: it has a media session (its id names it), or a window.
fn spotify_running() -> bool { media::sessions().iter().any(|m| m.id.to_lowercase().contains("spotify")) || spotify_window().is_some() }

/// How the Spotify window was before the search link, which shows it and takes the focus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Was { Front, Behind, Minimized, Hidden, NotRunning }

fn was_of(window: Option<HWND>, front: HWND) -> Was {
    match window {
        None => Was::NotRunning,
        Some(w) if w == front => Was::Front,
        Some(w) if !unsafe { IsWindowVisible(w) }.as_bool() => Was::Hidden,
        Some(w) if unsafe { IsIconic(w) }.as_bool() => Was::Minimized,
        Some(_) => Was::Behind,
    }
}

/// How to put the window back once the link has shown it: hidden in the tray again, minimized (also for a Spotify the link just
/// started), or left as it is (it was in front, or open behind your window, which gets the focus back and covers it again).
pub fn put_back(was: Was) -> Option<SHOW_WINDOW_CMD> {
    match was {
        Was::Hidden => Some(SW_HIDE),
        Was::Minimized | Was::NotRunning => Some(SW_SHOWMINNOACTIVE),
        Was::Front | Was::Behind => None,
    }
}

/// Is the window where `put_back` wants it? (Behind: not in front.)
fn is_back(window: HWND, was: Was) -> bool {
    unsafe {
        match was {
            Was::Hidden => !IsWindowVisible(window).as_bool(),
            Was::Minimized | Was::NotRunning => IsIconic(window).as_bool(),
            Was::Behind => GetForegroundWindow() != window,
            Was::Front => true,
        }
    }
}

/// Does the search box show `query`? Spotify writes it as it was in the link ("hans+zimmer", "hans%20zimmer"), so only the letters
/// and digits are compared.
pub fn search_shows(value: &str, query: &str) -> bool {
    let norm = |s: &str| s.replace("%20", " ").chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let q = norm(query);
    !q.is_empty() && norm(value) == q
}

/// The text in Spotify's search box, None without one (another page, another language).
fn search_value(uia: &IUIAutomation, window: HWND) -> Option<String> {
    let bx = by_type(uia, window, UIA_ComboBoxControlTypeId).into_iter().find(|e| name_of(e) == "What do you want to play?")?;
    let p = unsafe { bx.GetCurrentPattern(UIA_ValuePatternId) }.ok()?.cast::<IUIAutomationValuePattern>().ok()?;
    unsafe { p.CurrentValue() }.ok().map(|v| v.to_string())
}

/// Makes another app's window fully transparent until dropped, then gives it back its own style and opacity.
struct Veil { window: HWND, style: isize, alpha: Option<u8> }

impl Veil {
    fn on(window: HWND) -> Veil {
        unsafe {
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
            let mut a = 255u8;
            let alpha = (style & WS_EX_LAYERED.0 as isize != 0 && GetLayeredWindowAttributes(window, None, Some(&mut a), None).is_ok()).then_some(a);
            SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
            if SetLayeredWindowAttributes(window, COLORREF(0), 0, LWA_ALPHA).is_err() { crate::log::line("play: couldn't make the Spotify window transparent, it may flash"); }
            Veil { window, style, alpha }
        }
    }
}

impl Drop for Veil {
    fn drop(&mut self) {
        unsafe {
            match self.alpha {
                Some(a) => { let _ = SetLayeredWindowAttributes(self.window, COLORREF(0), a, LWA_ALPHA); }
                None => { SetWindowLongPtrW(self.window, GWL_EXSTYLE, self.style); }
            }
        }
    }
}

/// Does a spotify.exe window have the keyboard? Pressing Play hands it to Spotify's hidden 0x0 helper window, not the main one.
fn spotify_has_focus() -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)); }
    pid != 0 && exe_name(pid).as_deref() == Some("spotify.exe")
}

/// Gives the keyboard back to `front` (the window you were in) when Spotify took it. `when` goes to the log.
fn focus_back(front: HWND, when: &str) {
    if front.is_invalid() || !spotify_has_focus() { return; }
    let ok = webchat::bring_to_front(front);
    crate::log::line(&format!("play: Spotify took the focus {when}; {}", if ok { "gave it back to your window" } else { "couldn't give it back to your window" }));
}

/// The names of the result Play buttons Spotify shows, to tell when a new search has replaced them.
fn result_names(uia: &IUIAutomation, window: HWND) -> Vec<String> { play_buttons(uia, window).candidates.into_iter().map(|b| b.2).filter(|n| n.trim() != "Play").collect() }

fn spotify_app_route(query: &str) -> Result<String, String> {
    let ms = |n| std::time::Duration::from_millis(n);
    let front = unsafe { GetForegroundWindow() };
    let old = spotify_window();
    let was = was_of(old, front);
    crate::log::line(&format!("play: Spotify app was {was:?}; searching {query:?} with it kept in the background"));
    let names_before = old.zip(uia()).map(|(w, u)| result_names(&u, w)).unwrap_or_default();
    // in front already: you are looking at it, so nothing is hidden or handed back
    let mut veil = old.filter(|_| was != Was::Front).map(Veil::on);
    if let Err(code) = shell_open_result(&format!("spotify:search:{}", util::url_encode(query))) {
        crate::log::line(&format!("play: Windows rejected the Spotify search link (ShellExecute code {code})"));
        return Err("Windows couldn't open Spotify".into());
    }
    crate::log::line("play: Windows accepted the Spotify search link; waiting up to 12 s for a titled Spotify main window");
    let start = std::time::Instant::now();
    let window = loop {
        if let Some(w) = spotify_window() { break w; }
        if start.elapsed() > ms(12_000) {
            let focused = spotify_has_focus();
            crate::log::line(&format!("play: Spotify main window search timed out after {} ms; Spotify had foreground focus: {focused}", start.elapsed().as_millis()));
            return Err("Spotify didn't open a window".into());
        }
        std::thread::sleep(ms(100));
    };
    if veil.is_none() && was == Was::NotRunning { veil = Some(Veil::on(window)); }
    if was != Was::Front {
        // the link restores and focuses the window a moment after it opens (0.75 s measured); wait for that, then undo it
        let popped = |w| unsafe { GetForegroundWindow() == w || (IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() && was != Was::Behind) };
        let wait = std::time::Instant::now();
        while !popped(window) && wait.elapsed() < ms(4000) { std::thread::sleep(ms(50)); }
        crate::log::line(&format!("play: Spotify {} after {} ms", if popped(window) { "came up" } else { "didn't come up" }, start.elapsed().as_millis()));
        // a second raise can follow the first, so it is checked a few times
        for round in 0..4 {
            if !is_back(window, was) || round == 0 {
                if let Some(cmd) = put_back(was) { let _ = unsafe { ShowWindow(window, cmd) }; }
                focus_back(front, "when the search link showed it");
            }
            std::thread::sleep(ms(250));
        }
        crate::log::line(&format!("play: Spotify put back ({was:?}): {}", if is_back(window, was) { "done" } else { "it is still showing" }));
    }
    drop(veil);
    // the page changes after the link: wait for the new search so the old results' Play isn't pressed. The search box can keep old
    // text (Spotify ignores a value set from outside), so new result buttons count too.
    if let Some(uia) = uia() {
        let wait = std::time::Instant::now();
        let new_page = |uia: &IUIAutomation| -> Option<&'static str> {
            if search_value(uia, window).is_some_and(|v| search_shows(&v, query)) { return Some("the search box shows it"); }
            let now = result_names(uia, window);
            (!now.is_empty() && now != names_before).then_some("new results")
        };
        let mut why = None;
        while wait.elapsed() < ms(6000) {
            why = new_page(&uia);
            if why.is_some() { break; }
            std::thread::sleep(ms(250));
        }
        match why {
            Some(w) => crate::log::line(&format!("play: Spotify shows the search after {} ms ({w})", start.elapsed().as_millis())),
            None => crate::log::line(&format!("play: after 6 s Spotify showed no change in results and the search box did not match {query:?}; pressing Play anyway")),
        }
    } else {
        crate::log::line("play: could not inspect Spotify search results; trying the Play button check");
    }
    // the press hands the focus to Spotify a moment later, so it is checked right after each press and once more at the end
    let back = || if was != Was::Front { std::thread::sleep(ms(300)); focus_back(front, "when Play was pressed"); };
    let r = press_until_playing(window, back).map(|t| format!("Playing {t} on Spotify."));
    back();
    r
}

fn window_title(h: HWND) -> String {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut b) }.max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

fn browser_route(url: &str, host: &str, pick: impl Fn(&[(String, bool)]) -> Option<usize>, press: bool, before: &[Media]) -> Result<String, String> {
    // no open tab for the site: the link opens in a new one (the browser's own tab), and the page is then checked
    let mut launch = Ok(());
    match webchat::open_in_tab(url, host, pick, |u| { launch = shell_open_result(u); }) {
        webchat::Opened::LiveTab => crate::log::line(&format!("play: sent navigation to an existing {host} tab")),
        webchat::Opened::NewTab => match launch {
            Ok(()) => crate::log::line(&format!("play: Windows accepted the {host} link for a new tab")),
            Err(code) => crate::log::line(&format!("play: Windows rejected the {host} link for a new tab (ShellExecute code {code}); continuing the playback check")),
        },
        webchat::Opened::Failed(why) => return Err(why),
    }
    if press {
        webchat::pause(2500); // the page has to load before its player takes a press
        let window = unsafe { GetForegroundWindow() };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)); }
        let spotify_title = is_spotify_tab(&window_title(window), &[]);
        crate::log::line(&format!("play: inspecting foreground window for Spotify Web (process: {:?}, title identifies Spotify: {spotify_title})", exe_name(pid)));
        press_until_playing(window, || {})?;
        // success is a new track in the media session, not the button's label (the label can be stale)
        return verify(before, 10).map(|m| format!("Playing {} on Spotify.", now_playing(&m)))
            .ok_or_else(|| "Spotify's player showed playback, but Windows didn't report a new or resumed track".into());
    }
    verify(before, 10).map(|m| format!("Playing {}.", now_playing(&m))).ok_or_else(|| "nothing started playing".into())
}

/// The first YouTube result's id, fetched with curl (a short wait; None when the page can't be read or has no results).
fn youtube_lookup(query: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let url = format!("https://www.youtube.com/results?search_query={}", util::url_encode(query));
    let out = std::process::Command::new("curl.exe")
        .args(["-s", "-f", "-L", "--max-time", "10", "-A", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/120 Safari/537.36", "-H", "Accept-Language: en-US", "--", &url])
        .creation_flags(0x0800_0000).output();
    match out {
        Ok(out) if out.status.success() => {
            let id = youtube_id(&String::from_utf8_lossy(&out.stdout));
            match &id {
                Some(id) => crate::log::line(&format!("play: YouTube search selected video {id}")),
                None => crate::log::line("play: YouTube response had no recognizable video result; opening search results instead"),
            }
            id
        }
        Ok(out) => {
            crate::log::line(&format!("play: curl failed fetching YouTube search results ({}, 10 s limit); opening search results instead", out.status));
            None
        }
        Err(error) => {
            crate::log::line(&format!("play: could not run curl for YouTube lookup: {error}; opening search results instead"));
            None
        }
    }
}

/// Plays `query` in whatever is live. Call from a worker thread. `service`: "spotify", "youtube", "youtube music", or empty.
pub fn play_song(query: &str, service: &str) -> Result<String, String> {
    let before = media::sessions();
    let tabs = webchat::tab_titles();
    let session_titles: Vec<String> = before.iter().filter(|m| m.browser()).map(|m| m.title.clone()).collect();
    let spotify_app = assist::protocol_handled("spotify") || spotify_running();
    let youtube_tab = pick_youtube_tab(&tabs).is_some();
    let plan = routes(service, spotify_app, youtube_tab);
    crate::log::line(&format!("play: query {query:?}, requested service {service:?} (empty allows fallback); Spotify app detected: {spotify_app}, Spotify tab detected: {}, YouTube tab detected: {youtube_tab}; routes: {plan:?}", pick_spotify_tab(&tabs, &session_titles).is_some()));
    let mut watch: Option<Option<String>> = None; // looked up at most once
    let mut watch_url = |q: &str| -> String {
        let id = watch.get_or_insert_with(|| youtube_lookup(q)).clone();
        match id { Some(id) => format!("https://www.youtube.com/watch?v={id}"), None => format!("https://www.youtube.com/results?search_query={}", util::url_encode(q)) }
    };
    let (route, said, why) = first_that_plays(&plan, |r| match r {
        Route::SpotifyApp => spotify_app_route(query),
        Route::SpotifyTab => browser_route(&format!("https://open.spotify.com/search/{}", util::url_encode(query)), "open.spotify.com", |t| pick_spotify_tab(t, &session_titles), true, &before),
        Route::YoutubeTab => browser_route(&watch_url(query), "www.youtube.com", pick_youtube_tab, false, &before),
        Route::YoutubeNew => {
            let url = watch_url(query);
            if let Err(code) = shell_open_result(&url) {
                crate::log::line(&format!("play: Windows rejected the YouTube link (ShellExecute code {code})"));
                return Err("Windows couldn't open the browser".into());
            }
            crate::log::line("play: Windows accepted the YouTube link; checking the media session");
            Ok(match verify(&before, 10) {
                Some(m) => format!("Playing {} on YouTube.", now_playing(&m)),
                None => {
                    crate::log::line("play: YouTube opened but playback was unverified; asking the user to press Play if needed");
                    format!("Opened YouTube for {}. Press play if it doesn't start.", assist::short(query, 40))
                }
            })
        }
    }, crate::log::line)?;
    // named Spotify but it ended on YouTube: say why instead of guessing
    let asked_spotify = service.to_lowercase().contains("spotify");
    Ok(if asked_spotify && matches!(route, Route::YoutubeTab | Route::YoutubeNew) {
        let reason = if why.is_empty() { "Spotify isn't open here".to_string() } else { why.join("; ") };
        format!("I couldn't play it on Spotify ({reason}). {said}")
    } else { said })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, title: &str, artist: &str, playing: bool) -> Media { Media { id: id.into(), title: title.into(), artist: artist.into(), playing, ..Default::default() } }
    fn tabs(v: &[(&str, bool)]) -> Vec<(String, bool)> { v.iter().map(|(t, s)| (t.to_string(), *s)).collect() }

    #[test]
    fn routes_follow_what_is_live() {
        use Route::*;
        assert_eq!(routes("", true, true), [SpotifyApp, SpotifyTab, YoutubeTab, YoutubeNew], "the app first, then the web");
        assert_eq!(routes("Spotify", false, false), [SpotifyTab], "a named service never switches to YouTube");
        assert_eq!(routes("spotify", true, true), [SpotifyApp, SpotifyTab]);
        assert_eq!(routes("youtube", true, true), [YoutubeTab, YoutubeNew], "asking for YouTube skips Spotify");
        assert_eq!(routes("YouTube Music", true, false), [YoutubeNew]);
        assert_eq!(routes("", false, true), [SpotifyTab, YoutubeTab, YoutubeNew], "no service tries Spotify first");
    }

    #[test]
    fn a_failed_route_hands_over_to_the_next_and_the_end_lists_why() {
        use Route::*;
        let mut tried = vec![];
        let mut events = vec![];
        let r = first_that_plays(&[SpotifyApp, SpotifyTab, YoutubeNew], |r| {
            tried.push(r);
            if r == SpotifyTab { Ok("Playing x.".into()) } else { Err("Spotify didn't open a window".into()) }
        }, |event| events.push(event.to_owned()));
        assert_eq!(r, Ok((SpotifyTab, "Playing x.".into(), vec!["SpotifyApp: Spotify didn't open a window".to_string()])));
        assert_eq!(tried, [SpotifyApp, SpotifyTab], "nothing runs after a success");
        assert_eq!(events[0], "play: SpotifyApp started (attempt 1/3)");
        assert!(events[1].starts_with("play: SpotifyApp failed after "));
        assert!(events[1].ends_with(" ms: Spotify didn't open a window; trying SpotifyTab"));
        assert_eq!(events[2], "play: SpotifyTab started (attempt 2/3)");
        assert!(events[3].ends_with(" ms: Playing x."));
        assert_eq!(events.len(), 4);

        events.clear();
        let all = first_that_plays(&[SpotifyApp, YoutubeNew], |r| Err(format!("{r:?} broke")), |event| {
            crate::log::line(event);
            events.push(event.to_owned());
        }).unwrap_err();
        assert!(all.contains("SpotifyApp: SpotifyApp broke") && all.contains("YoutubeNew: YoutubeNew broke"), "{all}");
        assert!(events[1].ends_with("SpotifyApp broke; trying YoutubeNew"));
        assert!(events[3].ends_with("YoutubeNew broke; no routes left"));
        let log = std::env::temp_dir().join(format!("zorui-test-{}.log", std::process::id()));
        let recorded = std::fs::read_to_string(log).unwrap();
        for event in events {
            assert!(recorded.lines().any(|line| line.starts_with("[unix ") && line.ends_with(&event)), "{event}");
        }
    }

    #[test]
    fn the_first_video_id_is_read_from_the_results_page() {
        assert_eq!(youtube_id(r#"{"videoId":"adAdAdAdAd1"}..."videoRenderer":{"videoId":"rFZHOHl-L8A","thumbnail":{}"#), Some("rFZHOHl-L8A".into()), "a bare id above the results is skipped");
        assert_eq!(youtube_id(r#""videoRenderer":{"videoId":"a_b-c1D2e3F"}"videoRenderer":{"videoId":"zzzzzzzzzzz"}"#), Some("a_b-c1D2e3F".into()), "the first result");
        assert_eq!(youtube_id(r#"{"videoId":"rFZHOHl-L8A"}"#), None, "no result entry: the search page is opened instead");
        assert_eq!(youtube_id("<html>consent.youtube.com</html>"), None);
        assert_eq!(youtube_id(r#""videoRenderer":{"videoId":"short""#), None, "too short");
        assert_eq!(youtube_id(r#""videoRenderer":{"videoId":"ab cd&e=fgh""#), None, "an id has no spaces or symbols");
        assert_eq!(youtube_id(""), None);
    }

    #[test]
    fn tabs_are_picked_by_title() {
        let none: Vec<String> = vec![];
        assert!(is_spotify_tab("Spotify – Web Player: Music for everyone", &none) && is_spotify_tab("Search - Spotify", &none));
        assert!(!is_spotify_tab("Hans Zimmer - Interstellar - YouTube", &none) && !is_spotify_tab("Gmail", &none));
        let playing = vec!["Starboy".to_string()];
        assert!(is_spotify_tab("Starboy • The Weeknd", &playing), "a playing Spotify tab shows the song");
        assert!(!is_spotify_tab("Starboy • The Weeknd", &none), "without a session of that song it is not known");
        assert!(!is_spotify_tab("Other • Someone", &playing));
        assert_eq!(pick_spotify_tab(&tabs(&[("Gmail", true), ("Search - Spotify", false), ("Spotify - Web Player", true)]), &none), Some(2), "the selected one");
        assert_eq!(pick_spotify_tab(&tabs(&[("Gmail", true)]), &none), None);
        assert!(is_youtube_tab("Lofi - YouTube") && is_youtube_tab("Lofi - YouTube - Audio playing - Memory usage - 80 MB") && is_youtube_tab("YouTube"));
        assert!(!is_youtube_tab("Gmail") && !is_youtube_tab("Spotify - Web Player"));
        assert_eq!(pick_youtube_tab(&tabs(&[("Gmail", true), ("Lofi - YouTube", false)])), Some(1));
    }

    #[test]
    fn only_a_result_play_button_is_pressed() {
        for n in ["Play Interstellar", "Play Starboy by The Weeknd", "play x", "Play", " play "] { assert!(is_result_play(n), "{n:?}"); }
        for n in ["Pause", "Play on Spotify Connect", "Play on a device", "Playlist", "Playing", "Next", "Open Miniplayer", ""] { assert!(!is_result_play(n), "{n:?}"); }
        let b = |t: i32, l: i32, n: &str| (t, l, n.to_string());
        // what Spotify Web shows for a search: the top result's card has a plain "Play", rows are "Play <title>", the bar has a plain "Play"
        let page = [b(1002, 1040, "Play"), b(338, 381, "Play Interstellar Main Theme - Piano Version"), b(238, 1457, "Play"), b(246, 1377, "More options for X")];
        assert_eq!(pick_play(&page, 920), Some(2), "the top result's own Play, not a lower row and never the bar's");
        assert_eq!(pick_play(&page, i32::MAX), Some(2), "even without a bar position the top-most wins");
        assert_eq!(pick_play(&[b(1002, 1040, "Play")], 920), None, "only the bar's Play: nothing to press");
        assert_eq!(pick_play(&[b(400, 300, "Play Song B"), b(400, 100, "Play Song A")], 920), Some(1), "same height: the left-most");
        assert_eq!(pick_play(&[b(1, 1, "Pause")], 920), None);
        assert_eq!(pick_play(&[], 920), None);
    }

    #[test]
    fn spotify_is_checked_on_its_own_player_bar() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(track_from(&names(&["Now playing bar", "Now playing: Cornfield Chase by Hans Zimmer", "Now playing view"])), Some("Cornfield Chase by Hans Zimmer".into()));
        assert_eq!(track_from(&names(&["Now playing bar", "Now playing view"])), None, "no track named");
        assert_eq!(track_from(&names(&["Now playing: "])), None);
        let (idle, playing) = (Some((false, "Old by A".to_string())), Some((true, "Old by A".to_string())));
        let now = |p: bool, t: &str| (p, t.to_string());
        assert!(took(&idle, &now(true, "Old by A")), "it was paused and now plays");
        assert!(took(&playing, &now(true, "New by B")), "a new track while another played");
        assert!(!took(&playing, &now(true, "Old by A")), "still the same track: the press did nothing");
        assert!(!took(&idle, &now(false, "New by B")), "a track that is loaded but paused");
        assert!(took(&None, &now(true, "X by Y")), "no bar before");
    }

    #[test]
    fn spotify_goes_back_where_it_was() {
        assert_eq!(put_back(Was::Hidden), Some(SW_HIDE), "in the tray stays in the tray");
        assert_eq!(put_back(Was::Minimized), Some(SW_SHOWMINNOACTIVE));
        assert_eq!(put_back(Was::NotRunning), Some(SW_SHOWMINNOACTIVE), "a Spotify the link started is minimized");
        assert_eq!(put_back(Was::Behind), None, "your window takes the focus back and covers it");
        assert_eq!(put_back(Was::Front), None, "you were looking at it");
    }

    #[test]
    fn the_search_box_is_matched_on_letters_and_digits() {
        assert!(search_shows("hans+zimmer", "Hans Zimmer"));
        assert!(search_shows("hans%20zimmer", "hans zimmer"));
        assert!(search_shows("starboy the weeknd", "Starboy - The Weeknd"));
        assert!(!search_shows("hans+zimmer", "starboy"), "the old search is still showing");
        assert!(!search_shows("", ""), "an empty query never matches");
    }

    #[test]
    fn a_start_is_a_new_song_or_a_new_player() {
        let before = [m("Spotify.exe", "Old", "A", true), m("chrome.exe", "Lofi", "", false)];
        assert_eq!(started(&before, &before), None, "nothing changed");
        assert_eq!(started(&before, &[m("Spotify.exe", "New", "B", true)]).map(|x| x.title), Some("New".into()), "a new song");
        assert_eq!(started(&before, &[m("Spotify.exe", "Old", "A", true), m("msedge.exe", "Vid", "", true)]).map(|x| x.id), Some("msedge.exe".into()), "a new player");
        assert_eq!(started(&before, &[m("chrome.exe", "Lofi", "", true)]).map(|x| x.title), Some("Lofi".into()), "a paused one resumed");
        assert_eq!(started(&before, &[m("Spotify.exe", "New", "B", false)]), None, "a paused session is not playing");
        assert_eq!(now_playing(&m("x", "Song", "Me", true)), "Song by Me");
        assert_eq!(now_playing(&m("x", "Song", "", true)), "Song");
    }
}
