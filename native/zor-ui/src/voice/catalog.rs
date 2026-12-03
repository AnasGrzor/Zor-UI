//! The providers the app knows how to install. Each entry is a manifest. Sizes and hashes were taken from the
//! files themselves (Piper release 2023.11.14-2, and the voice's published etag), so a download that differs
//! is rejected before it is installed.

use serde_json::{json, Value};

const PIPER_ZIP_URL: &str = "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip";
const PIPER_ZIP_SHA: &str = "f3c58906402b24f3a96d92145f58acba6d86c9b5db896d207f78dc80811efcea";
const PIPER_ZIP_SIZE: u64 = 22_477_236;
const VOICE_BASE: &str = "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium";

// Pin JARVIS downloads so the files always match the verified hashes.
const JARVIS_BASE: &str = "https://huggingface.co/jgkawell/jarvis/resolve/37f8763122312665f091d1fc760abaf1f79b02cc/en/en_GB/jarvis/high";
pub const JARVIS_ID: &str = "en_GB-jarvis-high";

/// The Piper runtime with Lessac and JARVIS voices.
pub fn piper() -> Value {
    json!({
        "id": "piper",
        "name": "Piper (local voices)",
        "version": "2023.11.14-2",
        "adapter": "piper",
        "command": "piper/piper.exe",
        "capabilities": { "speed": true },
        "package": { "url": PIPER_ZIP_URL, "sha256": PIPER_ZIP_SHA, "size_bytes": PIPER_ZIP_SIZE },
        "models": [{
            "id": "en_US-lessac-medium",
            "name": "Lessac, US English (medium)",
            "files": [
                { "file": "en_US-lessac-medium.onnx",
                  "url": format!("{VOICE_BASE}/en_US-lessac-medium.onnx"),
                  "sha256": "5efe09e69902187827af646e1a6e9d269dee769f9877d17b16b1b46eeaaf019f",
                  "size_bytes": 63_201_294 },
                { "file": "en_US-lessac-medium.onnx.json",
                  "url": format!("{VOICE_BASE}/en_US-lessac-medium.onnx.json"),
                  "sha256": "efe19c417bed055f2d69908248c6ba650fa135bc868b0e6abb3da181dab690a0",
                  "size_bytes": 4_885 }
            ]
        }, {
            "id": JARVIS_ID,
            "name": "JARVIS, British English (high)",
            "files": [
                { "file": "jarvis-high.onnx",
                  "url": format!("{JARVIS_BASE}/jarvis-high.onnx"),
                  "sha256": "9791877d9c099fabbf30be2825e011451c39b3431e21e81e866f5b6507e72993",
                  "size_bytes": 114_199_011 },
                { "file": "jarvis-high.onnx.json",
                  "url": format!("{JARVIS_BASE}/jarvis-high.onnx.json"),
                  "sha256": "d0b8772d81c1da2fcdfd79e90bff027f46f040450e1deb89b43a9f6b1946c5a7",
                  "size_bytes": 7_262 }
            ]
        }]
    })
}

// sherpa-onnx's C API only (the -lib build, no tools). The MT build carries its own C runtime, so it needs no
// Visual C++ redistributable. Sizes and hashes are GitHub's published digests for these release assets.
const SHERPA_LIB_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-lib.tar.bz2";
const SHERPA_LIB_SHA: &str = "61a0b0371b54554c65068f994c83de482e78928fa9d0b7dfb7c35a451595e7fb";
const SHERPA_LIB_SIZE: u64 = 8_551_938;
// Full precision: the int8 file is smaller (132 MB) but ran at 1.5x real time on a 12-thread CPU, against 0.37x here.
const KOKORO_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-multi-lang-v1_0.tar.bz2";
const KOKORO_SHA: &str = "60703707bc05ccd48d60e1eb723f38b07d6e474795a0b6a588d7220400e0f7a4";
const KOKORO_SIZE: u64 = 349_886_476;
pub const KOKORO_MODEL_ID: &str = "kokoro-multi-lang-v1_0";

/// Kokoro v1.0 through sherpa-onnx: the engine dll and the model archive, unpacked on install.
pub fn kokoro() -> Value {
    json!({
        "id": "kokoro",
        "name": "Kokoro (local voices)",
        "version": "1.0-sherpa-2.0.3",
        "adapter": "kokoro",
        "command": "sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-lib/lib/sherpa-onnx-c-api.dll",
        "capabilities": { "speed": true },
        "package": { "url": SHERPA_LIB_URL, "sha256": SHERPA_LIB_SHA, "size_bytes": SHERPA_LIB_SIZE },
        "models": [{
            "id": KOKORO_MODEL_ID,
            "name": "Kokoro v1.0 (28 English voices)",
            "files": [{ "file": "kokoro-multi-lang-v1_0.tar.bz2", "url": KOKORO_URL, "sha256": KOKORO_SHA, "size_bytes": KOKORO_SIZE, "unpack": true }]
        }]
    })
}

/// Every provider the app can install, by id.
pub fn entries() -> Vec<Value> { vec![piper(), kokoro()] }

pub fn find(id: &str) -> Option<Value> { entries().into_iter().find(|v| v["id"] == id) }

#[cfg(test)]
mod tests {
    use super::super::manifest::{self, Adapter};
    use super::*;

    #[test]
    fn the_piper_entry_parses_and_is_the_piper_adapter() {
        let m = manifest::parse(&piper()).unwrap();
        assert_eq!(m.adapter, Adapter::PiperCli);
        assert_eq!(m.command, "piper/piper.exe");
        assert_eq!(m.models[0].id, "en_US-lessac-medium");
        assert_eq!(m.models[0].files.len(), 2, "the .onnx and its config");
    }

    #[test]
    fn the_sizes_are_the_measured_ones() {
        // measured on the downloaded files; a change here means the release or voice changed
        let m = manifest::parse(&piper()).unwrap();
        assert_eq!(m.package.as_ref().unwrap().size_bytes, 22_477_236);
        assert_eq!(m.models[0].size_bytes(), 63_201_294 + 4_885);
    }

    #[test]
    fn the_kokoro_entry_is_the_engine_dll_and_one_archive_model() {
        let m = manifest::parse(&kokoro()).unwrap();
        assert_eq!(m.adapter, Adapter::Kokoro);
        assert!(m.command.ends_with("lib/sherpa-onnx-c-api.dll"));
        assert_eq!(m.package.as_ref().unwrap().size_bytes, 8_551_938);
        assert_eq!(m.models.len(), 1);
        assert!(m.models[0].files[0].unpack, "the model ships as an archive");
        assert_eq!(m.models[0].size_bytes(), 349_886_476);
        assert!(m.capabilities.voice.speed);
    }

    #[test]
    fn find_knows_piper_and_kokoro_and_nothing_else() {
        assert!(find("piper").is_some());
        assert!(find("kokoro").is_some());
        assert!(find("nope").is_none());
    }
}
