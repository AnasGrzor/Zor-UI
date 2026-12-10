//! Hold-to-talk transcription into the field that had focus when the shortcut fired.

use crate::{app, assist, bridge::{listen, Sink}, log, pill};
use serde_json::Value;
use std::{
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HWND},
    System::{
        Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        Ole::CF_UNICODETEXT,
    },
    UI::{
        Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationElement},
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT},
        WindowsAndMessaging::{GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO},
    },
};

pub const COPY: &str = "zorui:copy-dictation";
const BANNER_MS: f64 = 60_000.0;
const RELEASE_GRACE: Duration = Duration::from_secs(3);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static TRANSCRIPT: Mutex<Option<String>> = Mutex::new(None);

pub fn active() -> bool { ACTIVE.load(Ordering::Acquire) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    window: isize,
    control: isize,
    process: u32,
}

impl Focus {
    pub fn capture() -> Option<Self> {
        unsafe {
            let window = GetForegroundWindow();
            let mut process = 0;
            let thread = GetWindowThreadProcessId(window, Some(&mut process));
            let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            if thread == 0 || GetGUIThreadInfo(thread, &mut info).is_err() || info.hwndFocus.is_invalid() {
                return None;
            }
            Some(Self { window: window.0 as isize, control: info.hwndFocus.0 as isize, process })
        }
    }

    // Browser and Electron editors can share one native window across several fields.
    fn element(self, uia: &IUIAutomation) -> Option<IUIAutomationElement> {
        if Self::capture() != Some(self) { return None; }
        let field = unsafe { uia.GetFocusedElement().ok()? };
        (Self::capture() == Some(self)).then_some(field)
    }
}

pub fn start(app: &mut app::App, target: Option<Focus>, released: Arc<AtomicBool>) {
    if active() || pill::active() {
        log::line("dictation: shortcut ignored while a voice recording is active");
        return;
    }
    if released.load(Ordering::Acquire) {
        log::line("dictation: shortcut released before the recorder started");
        return;
    }
    let Some(target) = target else {
        banner("Focus a text field before dictating.", String::new());
        return;
    };

    let cfg = &app.cx.cfg;
    let mut args = assist::listen_args(cfg.str("buddies.model"), cfg.str("buddies.mic"), "hold");
    args.extend(assist::clean_args(cfg));
    if let Some(wav) = assist::test_wav() { args.extend(["--wav".into(), wav]); }
    ACTIVE.store(true, Ordering::Release);
    assist::wake_sync(cfg);
    *TRANSCRIPT.lock().unwrap() = None;
    pill::set_mode("hold");
    pill::set_look(false);
    pill::open(app);
    log::line("dictation: starting hold-to-talk recording");
    std::thread::spawn(move || record(target, &released, &args));
}

fn record(target: Focus, released: &AtomicBool, args: &[String]) {
    struct Recording;
    impl Drop for Recording {
        fn drop(&mut self) {
            pill::set(0);
            ACTIVE.store(false, Ordering::Release);
            app::post(Box::new(|cx| assist::wake_sync(&cx.cfg)));
        }
    }
    let _recording = Recording;
    let com = Com::open();
    let uia: Option<IUIAutomation> = com.as_ref().and_then(|_| unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok() });
    let original = uia.as_ref().and_then(|uia| target.element(uia));
    if original.as_ref().and_then(password) == Some(true) {
        banner("Dictation is unavailable in password fields.", String::new());
        return;
    }
    if released.load(Ordering::Acquire) && !args.iter().any(|arg| arg == "--wav") {
        log::line("dictation: shortcut released before the microphone opened");
        return;
    }

    let result = Arc::new(Mutex::new(None));
    let answer = result.clone();
    let sink = Sink::new(move |line| {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        if let Some(level) = v["level"].as_f64() {
            pill::meter(level as f32, v["peak"].as_f64().unwrap_or_default() as f32, v["floor"].as_f64().unwrap_or_default() as f32);
        }
        if let Some(partial) = v["partial"].as_str() { pill::partial(partial); }
        match v["state"].as_str() {
            Some("listening") => pill::set(pill::LISTENING),
            Some("thinking") => pill::set(pill::THINKING),
            _ => {}
        }
        if let Some(text) = v["text"].as_str() { *answer.lock().unwrap() = Some(Ok(text.to_string())); }
        if let Some(error) = v["error"].as_str() { *answer.lock().unwrap() = Some(Err(error.to_string())); }
    }, Arc::new(AtomicBool::new(false)));
    listen::dictate(args, &sink, released);
    let text = match result.lock().unwrap().take() {
        Some(Ok(text)) => plain_text(&text),
        Some(Err(error)) => return banner(&format!("Dictation failed: {error}"), String::new()),
        None => return banner("The dictation recorder returned no result.", String::new()),
    };
    if text.is_empty() {
        banner("No speech recognized.", String::new());
        return;
    }
    log::line(&format!("dictation: transcribed {} characters", text.chars().count()));
    let input = crate::drive::text_inputs(&text);
    let reason = if !wait_for_release(released) {
        "Shortcut keys are still held."
    } else if !same_field(target, uia.as_ref(), original.as_ref()) {
        "Couldn't confirm the original text field."
    } else if !modifiers_released() || Focus::capture() != Some(target) {
        "The editor may have changed."
    } else if !crate::drive::send(&input) {
        "Windows didn't accept all the dictated text."
    } else {
        log::line("dictation: inserted transcript into the focused app");
        return;
    };
    *TRANSCRIPT.lock().unwrap() = Some(text);
    banner(&format!("Click to copy dictation. {reason}"), COPY.into());
}

fn password(field: &IUIAutomationElement) -> Option<bool> {
    unsafe { field.CurrentIsPassword().ok().map(|value| value.as_bool()) }
}

fn same_field(target: Focus, uia: Option<&IUIAutomation>, original: Option<&IUIAutomationElement>) -> bool {
    let (Some(uia), Some(original)) = (uia, original) else { return false };
    let Some(current) = target.element(uia) else { return false };
    password(&current) == Some(false)
        && unsafe { uia.CompareElements(original, &current).is_ok_and(|same| same.as_bool()) }
        && Focus::capture() == Some(target)
}

fn wait_for_release(released: &AtomicBool) -> bool {
    let deadline = Instant::now() + RELEASE_GRACE;
    loop {
        if released.load(Ordering::Acquire) && modifiers_released() { return true; }
        if Instant::now() >= deadline { return false; }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn modifiers_released() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().all(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } >= 0)
}

fn plain_text(text: &str) -> String {
    // Enter and Tab can submit messages or move focus. Speak a single paragraph per shortcut press.
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|ch| !ch.is_control()).collect()
}

fn banner(message: &str, open: String) {
    log::line(&format!("dictation: {message}"));
    let text = message.to_string();
    app::post(Box::new(move |cx| cx.notif = Some(app::Notif {
        app: "Dictation".into(), text, until: crate::hub::now_ms() + BANNER_MS, open,
    })));
}

pub fn copy(owner: HWND) {
    let Some(text) = TRANSCRIPT.lock().unwrap().take() else {
        banner("There is no dictation to copy.", String::new());
        return;
    };
    if copy_text(owner, &text).is_ok() {
        banner("Dictation copied.", String::new());
    } else {
        *TRANSCRIPT.lock().unwrap() = Some(text);
        banner("Clipboard unavailable. Click to retry.", COPY.into());
    }
}

fn copy_text(owner: HWND, text: &str) -> windows::core::Result<()> {
    let utf16: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, utf16.len() * size_of::<u16>())?;
        let result = (|| {
            let ptr = GlobalLock(memory).cast::<u16>();
            if ptr.is_null() { return Err(windows::core::Error::from_win32()); }
            std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr, utf16.len());
            let _ = GlobalUnlock(memory);
            OpenClipboard(owner)?;
            let result = EmptyClipboard().and_then(|()| SetClipboardData(u32::from(CF_UNICODETEXT.0), HANDLE(memory.0)));
            let _ = CloseClipboard();
            result.map(|_| ())
        })();
        if result.is_err() { let _ = GlobalFree(memory); }
        result
    }
}

struct Com;
impl Com {
    fn open() -> Option<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok().then(|| Self) }
    }
}
impl Drop for Com {
    fn drop(&mut self) { unsafe { CoUninitialize(); } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictation_only_generates_unicode_text_events() {
        let text = plain_text("\tHello\r\nworld\tمرحبا  👋\u{001b}  ");
        assert_eq!(text, "Hello world مرحبا 👋");
        for event in crate::drive::text_inputs(&text) {
            let key = unsafe { event.Anonymous.ki };
            assert_eq!(key.wVk.0, 0);
        }
        assert!(plain_text(" \t\r\n").is_empty());
    }
}
