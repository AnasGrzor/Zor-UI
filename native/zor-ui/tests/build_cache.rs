#![cfg(windows)]

use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("zor-build-cache-{}-{stamp}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn package(&self, name: &str, source: &Path) -> PathBuf {
        let dir = self.0.join(name);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::copy(source.join("build.rs"), dir.join("build.rs")).unwrap();
        fs::copy(source.join("icon.ico"), dir.join("icon.ico")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n"),
        )
        .unwrap();
        let main = if name == "zor-ui" {
            fs::copy(
                source.join("windows_resources.rs"),
                dir.join("windows_resources.rs"),
            )
            .unwrap();
            "#[cfg(personal)] mod cast_personal;\nfn main() {}"
        } else {
            "fn main() { let _ = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/app.zip\")); }"
        };
        fs::write(dir.join("src/main.rs"), main).unwrap();
        dir
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn check(dir: &Path, public: bool, payload: Option<&Path>) -> String {
    let mut cargo = Command::new(env!("CARGO"));
    cargo
        .creation_flags(0x0800_0000)
        .current_dir(dir)
        .args([
            "check",
            "--offline",
            "--color",
            "never",
            "-vv",
            "--target-dir",
            "target",
        ])
        .env_remove("ZORUI_PUBLIC")
        .env_remove("ZORSETUP_ZIP");
    if public {
        cargo.env("ZORUI_PUBLIC", "1");
    }
    if let Some(payload) = payload {
        cargo.env("ZORSETUP_ZIP", payload);
    }
    let output = cargo.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let log = format!("{stderr}\n{stdout}");
    assert!(output.status.success(), "{log}");
    log
}

fn assert_fresh(log: &str, package: &str) {
    assert!(log.contains(&format!("Fresh {package} v0.0.0")), "{log}");
}

#[test]
fn private_build_stays_fresh_and_tracks_the_optional_module() {
    let fixture = Fixture::new();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"));
    let app = fixture.package("zor-ui", source);
    let personal = app.join("src/cast_personal.rs");

    check(&app, false, None);
    assert_fresh(&check(&app, false, None), "zor-ui");

    fs::write(&personal, "// optional module\n").unwrap();
    let added = check(&app, false, None);
    assert!(added.contains("cargo:rustc-cfg=personal"), "{added}");
    assert_fresh(&check(&app, false, None), "zor-ui");

    fs::write(&personal, "// edited module\n").unwrap();
    let edited = check(&app, false, None);
    assert!(edited.contains("cargo:rustc-cfg=personal"), "{edited}");

    let public = check(&app, true, None);
    assert!(!public.contains("cargo:rustc-cfg=personal"), "{public}");
    fs::remove_file(&personal).unwrap();
    assert_fresh(&check(&app, true, None), "zor-ui");

    fs::write(&personal, "// restored module\n").unwrap();
    let private = check(&app, false, None);
    assert!(private.contains("cargo:rustc-cfg=personal"), "{private}");
    fs::remove_file(&personal).unwrap();
    let removed = check(&app, false, None);
    assert!(removed.contains("Dirty zor-ui"), "{removed}");
    assert!(!removed.contains("cargo:rustc-cfg=personal"), "{removed}");
    assert_fresh(&check(&app, false, None), "zor-ui");
}

#[test]
fn installer_stays_fresh_and_tracks_the_payload() {
    let fixture = Fixture::new();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"));
    fixture.package("zor-ui", source);
    let setup = fixture.package("zor-setup", &source.with_file_name("zor-setup"));
    let payload = fixture.0.join("app.zip");
    fs::write(&payload, b"first payload").unwrap();

    check(&setup, true, Some(&payload));
    assert_fresh(&check(&setup, true, Some(&payload)), "zor-setup");

    fs::write(&payload, b"updated payload").unwrap();
    let updated = check(&setup, true, Some(&payload));
    assert!(
        updated.contains("Dirty zor-setup") && updated.contains("app.zip"),
        "{updated}"
    );
    assert_fresh(&check(&setup, true, Some(&payload)), "zor-setup");
}
