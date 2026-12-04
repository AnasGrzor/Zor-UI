mod windows_resources;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(personal)");
    println!("cargo:rerun-if-env-changed=ZORUI_PUBLIC");
    if std::env::var_os("ZORUI_PUBLIC").is_none() {
        let personal = "src/cast_personal.rs";
        if std::path::Path::new(personal).exists() {
            println!("cargo:rerun-if-changed={personal}");
            println!("cargo:rustc-cfg=personal");
        } else {
            // Watching a missing file forces Cargo to rerun on every build.
            // Watch its directory so adding the optional module still triggers a build.
            println!("cargo:rerun-if-changed=src");
        }
    }
    windows_resources::build();
}
