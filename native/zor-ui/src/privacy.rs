//! Which app is using the microphone or camera, from Windows' privacy consent store. While an app
//! holds the device its key has `LastUsedTimeStop = 0`; the island shows a dot until that changes.

use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_QWORD},
    },
};

const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
/// 100 ns ticks in a day. A key whose Stop was never written (a crashed app) older than this is ignored.
const DAY: u64 = 864_000_000_000;

/// The app that started most recently, for each device, and where the mic answer came from (for the log).
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Privacy { pub mic: Option<String>, pub cam: Option<String>, pub mic_from: &'static str }

/// True when an app holds the device: it started, and either never stopped or stopped before it started.
/// `now` and the times are FILETIME (100 ns since 1601).
pub fn in_use(start: u64, stop: u64, now: u64) -> bool {
    start > 0 && stop < start && now.saturating_sub(start) < DAY
}

/// A readable name from a consent-store key: "Discord" from a path with `#` for `\`, "slackdesktop"
/// from "com.tinyspeck.slackdesktop_8yrtsj140pw4g".
/// shortcut: a packaged app shows its last id segment, not its display name; upgrade if that reads badly.
pub fn app_name(key: &str) -> String {
    if key.contains('#') {
        let exe = key.rsplit('#').next().unwrap_or(key);
        return if exe.to_ascii_lowercase().ends_with(".exe") { exe[..exe.len() - 4].into() } else { exe.into() };
    }
    let id = key.split('_').next().unwrap_or(key);
    id.rsplit('.').next().unwrap_or(id).into()
}

/// The newest in-use app out of (key name, start, stop).
fn newest(entries: &[(String, u64, u64)], now: u64) -> Option<String> {
    entries.iter().filter(|e| in_use(e.1, e.2, now)).max_by_key(|e| e.1).map(|e| app_name(&e.0))
}

/// What to announce when `new` differs from `old`: (icon, text). The microphone comes first.
pub fn notice(old: &Privacy, new: &Privacy) -> Option<(&'static str, String)> {
    if new.mic.is_some() && new.mic != old.mic { return Some(("mic", format!("{} is using the microphone", new.mic.as_ref()?))); }
    if new.cam.is_some() && new.cam != old.cam { return Some(("videocam", format!("{} is using the camera", new.cam.as_ref()?))); }
    None
}

/// Peak level (0-1) from which the mic counts as picking up a voice, and how long it stays "speaking" after.
const SPEAK_PEAK: f32 = 0.04;
const SPEAK_HOLD_MS: f64 = 300.0;

/// Turns the mic's peak level into "speaking", held for 300 ms so the icon doesn't flicker between words.
#[derive(Default)]
pub struct Hold { loud_at: Option<f64> }
impl Hold {
    pub fn feed(&mut self, peak: f32, now_ms: f64) -> bool {
        if peak >= SPEAK_PEAK { self.loud_at = Some(now_ms); }
        self.loud_at.is_some_and(|t| now_ms - t < SPEAK_HOLD_MS)
    }
}

/// The island's mic icon and its colour: red when muted, green while speaking, else orange.
/// shortcut: the level is the whole mic's, so any sound counts, and an app's own mute button can't be seen.
pub fn mic_look(muted: bool, speaking: bool) -> (&'static str, u32) {
    match (muted, speaking) {
        (true, _) => ("mic_off", 0xFFFF453A),
        (false, true) => ("mic", 0xFF30D158),
        (false, false) => ("mic", 0xFFFF9F0A),
    }
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

/// Names of the subkeys of HKCU\`path`.
pub(crate) fn subkeys(path: &str) -> Vec<String> {
    let mut out = vec![];
    unsafe {
        let mut key = HKEY::default();
        let p = wide(path);
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr()), 0, KEY_READ, &mut key) != ERROR_SUCCESS { return out; }
        for i in 0.. {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            if RegEnumKeyExW(key, i, PWSTR(buf.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None) != ERROR_SUCCESS { break; }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    out
}

fn qword(path: &str, name: PCWSTR) -> u64 {
    let (p, mut v, mut size) = (wide(path), 0u64, 8u32);
    unsafe {
        let r = RegGetValueW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr()), name, RRF_RT_REG_QWORD, None, Some(&mut v as *mut u64 as *mut _), Some(&mut size));
        if r == ERROR_SUCCESS { v } else { 0 }
    }
}

fn filetime_now() -> u64 {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() / 100) as u64;
    unix + 116_444_736_000_000_000 // 1601 to 1970
}

/// (key name, start, stop) of every app that ever asked for `device` ("microphone" or "webcam").
fn entries(device: &str) -> Vec<(String, u64, u64)> {
    let base = format!(r"{STORE}\{device}");
    let read = |dir: &str, name: &str| {
        let p = format!(r"{dir}\{name}");
        (name.to_string(), qword(&p, w!("LastUsedTimeStart")), qword(&p, w!("LastUsedTimeStop")))
    };
    let mut out: Vec<_> = subkeys(&base).iter().filter(|n| *n != "NonPackaged").map(|n| read(&base, n)).collect();
    let np = format!(r"{base}\NonPackaged");
    out.extend(subkeys(&np).iter().map(|n| read(&np, n)));
    out
}

/// File stem of an exe path: "Discord" from `C:\...\Discord.exe`.
fn exe_stem(path: &str) -> String {
    std::path::Path::new(path).file_stem().map_or_else(|| path.to_string(), |s| s.to_string_lossy().into_owned())
}

/// The apps with an active capture session on any working microphone, in the order Windows lists them.
/// Skipped: the system's own session (pid 0) and zorui itself, whose wake-word listener holds the mic all
/// the time and would keep the dot on for good (the buddy shows its own listening). Needs COM on the calling thread.
pub fn mic_sessions() -> windows::core::Result<Vec<String>> {
    use windows::{
        core::Interface,
        Win32::{Media::Audio::{eCapture, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE}, System::Com::{CoCreateInstance, CLSCTX_ALL}},
    };
    let mut out = vec![];
    let me = std::env::current_exe().ok().map(|p| p.to_string_lossy().to_lowercase());
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devs = en.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        for d in 0..devs.GetCount()? {
            // one mic that won't open must not hide an app on another
            let Ok(m) = devs.Item(d).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)) else { continue };
            let Ok(list) = m.GetSessionEnumerator() else { continue };
            for i in 0..list.GetCount().unwrap_or(0) {
                let Ok(c) = list.GetSession(i) else { continue };
                if c.GetState().ok() != Some(AudioSessionStateActive) { continue; }
                let pid = c.cast::<IAudioSessionControl2>().and_then(|c| c.GetProcessId()).unwrap_or(0);
                if pid == 0 { continue; }
                let exe = crate::bridge::sys::exe_of(pid);
                if exe.as_ref().is_some_and(|e| Some(e.to_lowercase()) == me) { continue; }
                let name = exe.map_or_else(|| format!("process {pid}"), |e| exe_stem(&e));
                if !out.contains(&name) { out.push(name); }
            }
        }
    }
    Ok(out)
}

/// Who holds the mic: an active audio session wins, the consent store's times are the fallback.
/// Windows 11 25H2 (26200.9974, KB5132061 on 2026-11-17) stopped writing those times here, so the store alone
/// never saw a mic in use again.
fn pick_mic(sessions: Option<Vec<String>>, store: impl FnOnce() -> Option<String>) -> (Option<String>, &'static str) {
    if let Some(n) = sessions.and_then(|s| s.into_iter().next()) { return (Some(n), "audio session"); }
    match store() { Some(n) => (Some(n), "consent store"), None => (None, "") }
}

static SESSIONS_FAILING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Reads the audio sessions and the store: a few COM calls and about 100 registry calls, cheap enough for once a second.
pub fn read() -> Privacy {
    use std::sync::atomic::Ordering::Relaxed;
    let now = filetime_now();
    let sessions = match mic_sessions() {
        Ok(s) => { if SESSIONS_FAILING.swap(false, Relaxed) { crate::log::line("privacy: mic audio sessions readable again"); } Some(s) }
        Err(e) => {
            if !SESSIONS_FAILING.swap(true, Relaxed) { crate::log::line(&format!("privacy: could not read mic audio sessions ({e}), using the consent store only")); }
            None
        }
    };
    let (mic, mic_from) = pick_mic(sessions, || newest(&entries("microphone"), now));
    Privacy { mic, cam: newest(&entries("webcam"), now), mic_from }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: u64 = 134_385_390_602_421_285; // from the live check on 2026-11-07

    #[test]
    fn open_while_stop_is_zero_or_older() {
        assert!(in_use(NOW - 10_000_000, 0, NOW)); // Discord joined 1 s ago, never stopped
        assert!(!in_use(NOW - 20_000_000, NOW - 10_000_000, NOW)); // stopped after it started
        assert!(!in_use(0, 0, NOW)); // never used
        assert!(in_use(NOW - 10_000_000, NOW - 20_000_000, NOW)); // restarted after its last stop
    }

    #[test]
    fn an_audio_session_wins_over_the_store() {
        let s = |v: &[&str]| Some(v.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(pick_mic(s(&["Discord", "obs64"]), || Some("Old".into())), (Some("Discord".into()), "audio session"));
        assert_eq!(pick_mic(s(&[]), || Some("Old".into())), (Some("Old".into()), "consent store"));
        assert_eq!(pick_mic(None, || Some("Old".into())), (Some("Old".into()), "consent store"));
        assert_eq!(pick_mic(s(&[]), || None), (None, ""));
        assert_eq!(exe_stem(r"C:\Users\x\AppData\Local\Discord\app-1.0.9270\Discord.exe"), "Discord");
    }

    #[test]
    #[ignore] // live: run with --ignored while an app records, it prints who Windows says holds the mic
    fn live_mic_sessions() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        println!("sessions: {:?}", mic_sessions());
    }

    #[test]
    fn a_key_stuck_open_for_a_day_is_ignored() {
        assert!(in_use(NOW - DAY + 1, 0, NOW));
        assert!(!in_use(NOW - DAY, 0, NOW));
    }

    #[test]
    fn names() {
        assert_eq!(app_name(r"C:#Users#Anas#AppData#Local#Discord#app-1.0.9267#Discord.exe"), "Discord");
        assert_eq!(app_name("C:#Program Files#Brave#brave.EXE"), "brave");
        assert_eq!(app_name("com.tinyspeck.slackdesktop_8yrtsj140pw4g"), "slackdesktop");
        assert_eq!(app_name("Claude_pzs8sxrjxfjjc"), "Claude");
        assert_eq!(app_name("MSTeams_8wekyb3d8bbwe"), "MSTeams");
    }

    #[test]
    fn the_newest_user_wins() {
        let e = |n: &str, a, b| (n.to_string(), a, b);
        let list = [e("Old_x", NOW - 90_000_000, 0), e("C:#a#Discord.exe", NOW - 10_000_000, 0), e("Idle_x", NOW - 5_000_000, NOW - 1_000_000)];
        assert_eq!(newest(&list, NOW).as_deref(), Some("Discord"));
        assert_eq!(newest(&[], NOW), None);
    }

    #[test]
    fn announces_only_a_new_user() {
        let none = Privacy::default();
        let mic = Privacy { mic: Some("Discord".into()), ..Default::default() };
        assert_eq!(notice(&none, &mic), Some(("mic", "Discord is using the microphone".into())));
        assert_eq!(notice(&mic, &mic), None);
        assert_eq!(notice(&mic, &none), None); // stopping is silent: the dot just goes
        let both = Privacy { mic: Some("Discord".into()), cam: Some("Zoom".into()), ..Default::default() };
        assert_eq!(notice(&mic, &both), Some(("videocam", "Zoom is using the camera".into())));
    }

    #[test]
    fn speaking_holds_for_300_ms() {
        let mut h = Hold::default();
        assert!(!h.feed(0.0, 0.0)); // silence before any voice
        assert!(h.feed(0.2, 1000.0));
        assert!(h.feed(0.0, 1299.0)); // a pause between words
        assert!(!h.feed(0.0, 1300.0));
        assert!(!h.feed(0.039, 1400.0)); // background hiss stays under the line
        assert!(h.feed(0.04, 1500.0));
    }

    #[test]
    fn mic_icon_and_colour() {
        assert_eq!(mic_look(false, false), ("mic", 0xFFFF9F0A));
        assert_eq!(mic_look(false, true), ("mic", 0xFF30D158));
        assert_eq!(mic_look(true, false), ("mic_off", 0xFFFF453A));
        assert_eq!(mic_look(true, true), ("mic_off", 0xFFFF453A)); // muted wins, whatever the meter says
    }

    #[test]
    fn filetime_is_after_the_live_sample() {
        assert!(filetime_now() > NOW);
    }
}
