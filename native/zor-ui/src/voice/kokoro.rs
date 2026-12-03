//! Kokoro v1.0 (82M parameters), a local neural TTS, run through sherpa-onnx's C API. The model loads in a hidden
//! child process, `zorui.exe --bridge kokoro <dll> <model folder> <lexicon>`. The child stays up between lines,
//! because loading takes about 2 s, and is stopped after a minute with nothing to say, which frees its memory.
//! A crash in the native library takes down only the child.
//!
//! Lines use Piper's protocol (see piper.rs): {"text", "output_file", "sid", "speed"} goes in, and the child prints
//! the output path once the WAV is written. When synthesis fails, the child logs why to zorui.log and still prints
//! the path, so the app stops waiting and reports that no audio came.

use super::audio;
use super::contract::*;
use super::piper::{watch, Session};
use super::{profile::new_id, wav};
use serde_json::{json, Value};
use std::ffi::{c_char, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const ID: &str = "kokoro";
/// The bridge stream name the child runs under.
pub const STREAMS: &[&str] = &["kokoro"];
/// How long the child stays up with nothing to say.
pub const IDLE: Duration = Duration::from_secs(60);
/// How long one line may take before the child is treated as stuck. Long lines run at about 0.4x real time.
const LINE_TIMEOUT: Duration = Duration::from_secs(90);
/// Files the model folder must hold.
const MODEL_FILES: [&str; 3] = ["model.onnx", "voices.bin", "tokens.txt"];

/// The English voices of Kokoro v1.0, in speaker-id order (read from the model's `speaker_names` metadata).
/// The model has 54 voices. The other languages need phonemizers this build does not ship, so they are not offered.
pub const VOICES: [&str; 28] = [
    "af_alloy", "af_aoede", "af_bella", "af_heart", "af_jessica", "af_kore", "af_nicole", "af_nova", "af_river",
    "af_sarah", "af_sky", "am_adam", "am_echo", "am_eric", "am_fenrir", "am_liam", "am_michael", "am_onyx", "am_puck",
    "am_santa", "bf_alice", "bf_emma", "bf_isabella", "bf_lily", "bm_daniel", "bm_fable", "bm_george", "bm_lewis",
];

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|p| p.into_inner()) }

/// The speaker id of `voice`, or None when it is not one of the offered voices.
pub fn sid(voice: &str) -> Option<i32> { VOICES.iter().position(|v| *v == voice).map(|i| i as i32) }

/// British voices (b...) read words with the British lexicon, the rest with the American one.
pub fn lexicon_for(voice: &str) -> &'static str { if voice.starts_with('b') { "lexicon-gb-en.txt" } else { "lexicon-us-en.txt" } }

/// "Heart (US, female)" for "af_heart".
pub fn display_name(voice: &str) -> String {
    let (prefix, name) = voice.split_once('_').unwrap_or(("", voice));
    let region = if prefix.starts_with('b') { "UK" } else { "US" };
    let kind = if prefix.ends_with('m') { "male" } else { "female" };
    let mut c = name.chars();
    let name = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
    format!("{name} ({region}, {kind})")
}

/// The folder under `root` (itself, or up to two levels down, where the archive unpacks) that holds a complete model.
pub fn model_dir(root: &Path) -> Option<PathBuf> {
    let complete = |d: &Path| MODEL_FILES.iter().all(|f| d.join(f).is_file());
    if complete(root) { return Some(root.to_path_buf()); }
    let subdirs = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()).collect();
        v.sort();
        v
    };
    subdirs(root).into_iter().find_map(|d| if complete(&d) { Some(d) } else { subdirs(&d).into_iter().find(|s| complete(s)) })
}

/// The request line for one utterance. Text is JSON-escaped, so it can never end the line early.
pub fn request_line(text: &str, out: &Path, sid: i32, speed: f32) -> String {
    json!({ "text": text, "output_file": out.to_string_lossy(), "sid": sid, "speed": speed }).to_string()
}

/// Kokoro sounds right between half and double speed.
pub fn clamp_speed(speed: f32) -> f32 { speed.clamp(0.5, 2.0) }

/// The arguments that start the child. The text is never among them; it goes on each request line.
pub fn session_args(dll: &Path, model: &Path, lexicon: &str) -> Vec<String> {
    vec!["--bridge".into(), "kokoro".into(), dll.to_string_lossy().into_owned(), model.to_string_lossy().into_owned(), lexicon.into()]
}

pub struct KokoroTts {
    /// This app's own executable, which runs the child.
    exe: PathBuf,
    /// sherpa-onnx-c-api.dll in the provider's install folder.
    dll: PathBuf,
    /// voice-models/kokoro.
    models: PathBuf,
    tmp: PathBuf,
    version: &'static str,
    slot: Arc<Mutex<Option<Session>>>,
    next_id: AtomicU64,
    idle: Duration,
}

impl KokoroTts {
    /// shortcut: the version string is leaked once so the trait can return 'static; one short string per install.
    pub fn new(exe: PathBuf, dll: PathBuf, models: PathBuf, tmp: PathBuf, version: &str) -> KokoroTts {
        KokoroTts {
            exe, dll, models, tmp,
            version: Box::leak(version.to_string().into_boxed_str()),
            slot: Arc::new(Mutex::new(None)),
            next_id: AtomicU64::new(1),
            idle: IDLE,
        }
    }

    /// Whether the child is up right now.
    pub fn running(&self) -> bool { lock(&self.slot).is_some() }

    /// Makes sure `slot` holds a child for `model` with `lexicon`, starting one (and its idle watcher) if not.
    fn ensure(&self, slot: &mut Option<Session>, model: &Path, lexicon: &str) -> Result<(), ProviderError> {
        let key = format!("{}|{lexicon}", model.display());
        if slot.as_ref().is_some_and(|s| s.key == key) { return Ok(()); }
        *slot = None;
        crate::log::line(&format!("kokoro: starting the engine with {lexicon} (model {})", model.display()));
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        *slot = Some(Session::spawn(id, key, &self.exe, &session_args(&self.dll, model, lexicon))?);
        watch(self.slot.clone(), id, self.idle);
        Ok(())
    }
}

impl TtsProvider for KokoroTts {
    fn id(&self) -> &'static str { ID }
    fn name(&self) -> &'static str { "Kokoro (local)" }
    fn kind(&self) -> ProviderKind { ProviderKind::Sidecar }
    fn version(&self) -> &'static str { self.version }
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities { voice: VoiceCapabilities { speed: true, ..Default::default() }, ..Default::default() }
    }

    fn voices(&self) -> Result<Vec<VoiceInfo>, ProviderError> {
        if model_dir(&self.models).is_none() { return Ok(vec![]); }
        Ok(VOICES.iter().map(|v| VoiceInfo {
            id: v.to_string(),
            name: display_name(v),
            language: if v.starts_with('b') { "en_GB" } else { "en_US" }.into(),
        }).collect())
    }

    fn health(&self) -> Result<(), ProviderError> {
        if !self.dll.is_file() { return Err(ProviderError::ModelLoad("Kokoro's engine is not installed".into())); }
        if model_dir(&self.models).is_none() { return Err(ProviderError::ModelLoad("Kokoro's model is not installed".into())); }
        Ok(())
    }

    fn synthesize(&self, req: &SynthesisRequest, cancel: &Cancel) -> Result<SynthesisResult, ProviderError> {
        let sid = sid(&req.voice_id).ok_or_else(|| ProviderError::Other(format!("Kokoro has no voice called '{}'", req.voice_id)))?;
        let model = model_dir(&self.models).ok_or_else(|| ProviderError::ModelLoad("Kokoro's model is not installed".into()))?;
        if cancel.is_cancelled() { return Err(ProviderError::Cancelled); }
        let out = self.tmp.join(format!("{}.wav", new_id()));
        let speed = clamp_speed(req.settings.speed);
        let outcome = {
            // held for the whole line: the idle watcher waits for it, and a second line waits its turn
            let mut slot = lock(&self.slot);
            self.ensure(&mut slot, &model, lexicon_for(&req.voice_id))?;
            let s = slot.as_mut().expect("started above");
            let r = s.request(&request_line(&req.text, &out, sid, speed), &out.to_string_lossy(), cancel, LINE_TIMEOUT);
            if r.is_ok() { s.last_used = Instant::now(); }
            if r.is_err() { *slot = None; }
            r
        };
        let bytes = std::fs::read(&out);
        std::fs::remove_file(&out).ok();
        if let Err(e) = &outcome {
            if *e != ProviderError::Cancelled { crate::log::line(&format!("kokoro: line failed ({} chars, voice {}): {e}", req.text.chars().count(), req.voice_id)); }
        }
        outcome?;
        let bytes = bytes.map_err(|_| ProviderError::InvalidAudio("Kokoro wrote no audio. zorui.log says why".into()))?;
        let w = wav::parse(&bytes)?;
        let samples = audio::normalize(&w.samples, w.rate, w.channels)?;
        Ok(SynthesisResult { audio: AudioOutput::Pcm { samples, rate: audio::INTERNAL_RATE, channels: 1 } })
    }

    /// Starts the child with the voice's lexicon now, so the model has loaded by the time the first line comes.
    fn warm(&self, req: &SynthesisRequest) {
        if sid(&req.voice_id).is_none() { return; }
        let Some(model) = model_dir(&self.models) else { return };
        if let Err(e) = self.ensure(&mut lock(&self.slot), &model, lexicon_for(&req.voice_id)) {
            crate::log::line(&format!("kokoro: could not start the engine ahead of speech: {e}"));
        }
    }

    /// Stops the child now. The next line starts it again.
    fn shutdown(&self) { *lock(&self.slot) = None; }
}

// ---- The child: sherpa-onnx's C API (v2.0.3, 64-bit). Field order and sizes follow c-api.h of that release;
// ---- the layout test below pins them. Unused model families are opaque blocks of the right size.

#[repr(C)]
struct KokoroConfig {
    model: *const c_char,
    voices: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    length_scale: f32,
    dict_dir: *const c_char,
    lexicon: *const c_char,
    lang: *const c_char,
}

#[repr(C)]
struct ModelConfig {
    vits: [usize; 7],
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    matcha: [usize; 7],
    kokoro: KokoroConfig,
    kitten: [usize; 6],
    zipvoice: [usize; 8],
    pocket: [usize; 8],
    supertonic: [usize; 7],
}

#[repr(C)]
struct TtsConfig {
    model: ModelConfig,
    rule_fsts: *const c_char,
    max_num_sentences: i32,
    rule_fars: *const c_char,
    silence_scale: f32,
}

#[repr(C)]
struct GeneratedAudio {
    samples: *const f32,
    n: i32,
    sample_rate: i32,
}

type CreateFn = unsafe extern "C" fn(*const TtsConfig) -> *const c_void;
type GenerateFn = unsafe extern "C" fn(*const c_void, *const c_char, i32, f32) -> *const GeneratedAudio;
type FreeAudioFn = unsafe extern "C" fn(*const GeneratedAudio);

/// A loaded Kokoro model in the child. Lives until the child exits.
struct Engine { tts: *const c_void, generate: GenerateFn, free_audio: FreeAudioFn }

impl Engine {
    fn load(dll: &Path, model: &Path, lexicon: &str, threads: i32) -> Result<Engine, String> {
        use windows::core::{HSTRING, PCSTR, PCWSTR};
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH};
        unsafe {
            // altered search path: onnxruntime.dll next to the C API dll is found, not System32's older copy (ORT 1.17,
            // which sherpa-onnx 2.0.3 refuses). It only works with backslashes: a path with '/' got System32's copy.
            let dll = &backslashed(dll);
            let h = LoadLibraryExW(PCWSTR(HSTRING::from(dll.as_os_str()).as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH)
                .map_err(|e| format!("could not load {}: {e}", dll.display()))?;
            let sym = |n: &str| {
                let c = CString::new(n).unwrap();
                GetProcAddress(h, PCSTR(c.as_ptr() as _)).ok_or(format!("{} has no {n}", dll.display()))
            };
            let create: CreateFn = std::mem::transmute(sym("SherpaOnnxCreateOfflineTts")?);
            let generate: GenerateFn = std::mem::transmute(sym("SherpaOnnxOfflineTtsGenerate")?);
            let free_audio: FreeAudioFn = std::mem::transmute(sym("SherpaOnnxDestroyOfflineTtsGeneratedAudio")?);
            let path = |f: &str| CString::new(model.join(f).to_string_lossy().into_owned()).map_err(|e| e.to_string());
            let (onnx, voices, tokens, lex) = (path("model.onnx")?, path("voices.bin")?, path("tokens.txt")?, path(lexicon)?);
            let provider = CString::new("cpu").unwrap();
            // all-zero is a valid config: null strings and zero numbers mean "not used"
            let mut cfg: TtsConfig = std::mem::zeroed();
            cfg.model.num_threads = threads;
            cfg.model.provider = provider.as_ptr();
            cfg.model.kokoro.model = onnx.as_ptr();
            cfg.model.kokoro.voices = voices.as_ptr();
            cfg.model.kokoro.tokens = tokens.as_ptr();
            cfg.model.kokoro.lexicon = lex.as_ptr();
            cfg.model.kokoro.length_scale = 1.0;
            cfg.max_num_sentences = 1;
            cfg.silence_scale = 0.2;
            let tts = create(&cfg);
            if tts.is_null() { return Err("sherpa-onnx could not load the Kokoro model".into()); }
            Ok(Engine { tts, generate, free_audio })
        }
    }

    /// Mono f32 samples and their rate for `text`.
    fn say(&self, text: &str, sid: i32, speed: f32) -> Result<(Vec<f32>, u32), String> {
        let c = CString::new(text.replace('\0', " ")).map_err(|e| e.to_string())?;
        unsafe {
            let a = (self.generate)(self.tts, c.as_ptr(), sid, speed);
            if a.is_null() { return Err("sherpa-onnx returned no audio".into()); }
            let r = &*a;
            let samples = if r.samples.is_null() || r.n <= 0 { vec![] } else { std::slice::from_raw_parts(r.samples, r.n as usize).to_vec() };
            let rate = r.sample_rate.max(1) as u32;
            (self.free_audio)(a);
            if samples.is_empty() { return Err("sherpa-onnx made an empty clip".into()); }
            Ok((samples, rate))
        }
    }
}

/// `p` with every '/' turned into '\', as LoadLibraryExW's altered search path needs.
pub fn backslashed(p: &Path) -> PathBuf { PathBuf::from(p.to_string_lossy().replace('/', "\\")) }

/// f32 samples in -1..1 to 16-bit PCM.
pub fn to_i16(samples: &[f32]) -> Vec<i16> { samples.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect() }

/// Threads for synthesis: four was as fast as six or eight on a 12-thread CPU, and leaves the rest to the app.
fn threads() -> i32 { std::thread::available_parallelism().map_or(2, |n| n.get().min(4)) as i32 }

/// One request line: synthesizes it into its output file. Errors are returned for the log.
fn handle(engine: &Engine, line: &str) -> (Option<String>, Result<String, String>) {
    // a byte-order mark (PowerShell adds one when it pipes text) is not part of the request
    let v: Value = match serde_json::from_str(line.trim_start_matches('\u{feff}')) { Ok(v) => v, Err(e) => return (None, Err(format!("bad request: {e}"))) };
    let Some(out) = v["output_file"].as_str().map(String::from) else { return (None, Err("request has no output_file".into())) };
    let text = v["text"].as_str().unwrap_or("");
    let sid = v["sid"].as_i64().unwrap_or(0) as i32;
    let speed = clamp_speed(v["speed"].as_f64().unwrap_or(1.0) as f32);
    let started = Instant::now();
    let result = engine.say(text, sid, speed).and_then(|(samples, rate)| {
        std::fs::write(&out, wav::encode(rate, 1, &to_i16(&samples))).map_err(|e| format!("could not write {out}: {e}"))?;
        Ok(format!("{} chars, voice {sid}, speed {speed:.2}: {:.2} s of audio in {} ms",
            text.chars().count(), samples.len() as f32 / rate as f32, started.elapsed().as_millis()))
    });
    (Some(out), result)
}

/// The child's main loop: load the model once, then answer request lines from stdin until it closes.
pub fn stream(_cfg: &crate::conf::Config, _name: &str, args: &[String], _stdin: &str, out: &crate::bridge::Sink) {
    use std::io::BufRead;
    let [dll, model, lexicon] = args else {
        crate::log::line(&format!("kokoro child: expected <dll> <model folder> <lexicon>, got {} arguments", args.len()));
        return;
    };
    let started = Instant::now();
    let threads = threads();
    // a crash inside the native library leaves this line with no "loaded" after it
    crate::log::line(&format!("kokoro child: loading {model} with {lexicon} through {dll}"));
    let engine = match Engine::load(Path::new(dll), Path::new(model), lexicon, threads) {
        Ok(e) => e,
        Err(e) => {
            crate::log::line(&format!("kokoro child: could not load the model: {e}"));
            out.emit(&json!({ "error": e }));
            return;
        }
    };
    crate::log::line(&format!("kokoro child: loaded {model} with {lexicon} on {threads} threads in {} ms", started.elapsed().as_millis()));
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() { continue; }
        let (path, result) = handle(&engine, &line);
        match result {
            Ok(what) => crate::log::line(&format!("kokoro child: said {what}")),
            Err(e) => crate::log::line(&format!("kokoro child: line failed: {e}")),
        }
        // printed on failure too, so the app stops waiting; it finds no file and reports that
        if let Some(p) = path { if !out.emit_line(&p) { break; } }
    }
    crate::log::line("kokoro child: input closed, exiting");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn the_config_layout_matches_sherpa_onnx_2_0_3() {
        // offsets worked out from c-api.h of v2.0.3 for 64-bit Windows
        assert_eq!(size_of::<KokoroConfig>(), 64);
        assert_eq!(offset_of!(ModelConfig, num_threads), 56);
        assert_eq!(offset_of!(ModelConfig, provider), 64);
        assert_eq!(offset_of!(ModelConfig, kokoro), 128);
        assert_eq!(offset_of!(ModelConfig, kitten), 192);
        assert_eq!(size_of::<ModelConfig>(), 424);
        assert_eq!(offset_of!(TtsConfig, max_num_sentences), 432);
        assert_eq!(offset_of!(TtsConfig, silence_scale), 448);
        assert_eq!(size_of::<GeneratedAudio>(), 16);
    }

    #[test]
    fn voices_map_to_their_speaker_ids_and_lexicons() {
        assert_eq!(sid("af_alloy"), Some(0));
        assert_eq!(sid("af_heart"), Some(3));
        assert_eq!(sid("bm_lewis"), Some(27));
        assert_eq!(sid("zf_xiaobei"), None, "other languages are not offered");
        assert_eq!(lexicon_for("bf_emma"), "lexicon-gb-en.txt");
        assert_eq!(lexicon_for("am_adam"), "lexicon-us-en.txt");
        assert_eq!(display_name("af_heart"), "Heart (US, female)");
        assert_eq!(display_name("bm_george"), "George (UK, male)");
    }

    #[test]
    fn a_request_line_is_one_json_object_and_speed_is_clamped() {
        let line = request_line("He said \"hi\"\nthen left", Path::new(r"C:\out\a.wav"), 3, 1.2);
        assert!(!line.contains('\n'));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!((v["text"].as_str(), v["sid"].as_i64()), (Some("He said \"hi\"\nthen left"), Some(3)));
        assert_eq!(clamp_speed(9.0), 2.0);
        assert_eq!(clamp_speed(0.1), 0.5);
    }

    #[test]
    fn the_child_arguments_name_the_engine_model_and_lexicon_and_never_the_text() {
        let a = session_args(Path::new("c.dll"), Path::new("m"), "lexicon-us-en.txt");
        assert_eq!(a, ["--bridge", "kokoro", "c.dll", "m", "lexicon-us-en.txt"]);
    }

    #[test]
    fn the_dll_path_is_loaded_with_backslashes_only() {
        let p = backslashed(Path::new("C:\\data/voice-providers\\kokoro/sherpa/lib/sherpa-onnx-c-api.dll"));
        assert_eq!(p, PathBuf::from("C:\\data\\voice-providers\\kokoro\\sherpa\\lib\\sherpa-onnx-c-api.dll"));
    }

    #[test]
    fn samples_convert_to_pcm_with_clipping() {
        assert_eq!(to_i16(&[0.0, 1.0, -1.0, 2.0]), vec![0, 32767, -32767, 32767]);
    }

    #[test]
    fn the_model_folder_is_found_where_the_archive_unpacks() {
        let root = std::env::temp_dir().join(format!("zorui-kokoro-{}", new_id()));
        assert!(model_dir(&root).is_none(), "missing folder");
        let inner = root.join("kokoro-multi-lang-v1_0").join("kokoro-multi-lang-v1_0");
        std::fs::create_dir_all(&inner).unwrap();
        for f in &MODEL_FILES[..2] { std::fs::write(inner.join(f), b"x").unwrap(); }
        assert!(model_dir(&root).is_none(), "incomplete model");
        std::fs::write(inner.join("tokens.txt"), b"x").unwrap();
        assert_eq!(model_dir(&root), Some(inner));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn health_and_voices_need_the_engine_and_model() {
        let root = std::env::temp_dir().join(format!("zorui-kokoro-h-{}", new_id()));
        let p = KokoroTts::new(PathBuf::from("zorui.exe"), root.join("none.dll"), root.clone(), root.clone(), "t");
        assert!(matches!(p.health(), Err(ProviderError::ModelLoad(_))));
        assert!(p.voices().unwrap().is_empty(), "no voices before the model is installed");
        let req = SynthesisRequest { voice_id: "ghost".into(), model_id: None, text: "hi".into(), settings: SpeechSettings::default() };
        assert!(matches!(p.synthesize(&req, &Cancel::new()), Err(ProviderError::Other(_))));
    }
}
