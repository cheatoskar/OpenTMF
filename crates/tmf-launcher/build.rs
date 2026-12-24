//! Captures build metadata (git commit hash and build profile) for the launcher UI.

use std::path::Path;
use std::process::Command;

/// `addon_pictures.rs`: the pictures and symbols of the built-in add-ons that exist; the Mods page draws a tile for the others.
fn addon_pictures() {
    let code = embed("PICTURES", "assets/addons", "jpg") + &embed("ICONS", "assets/addons/icons", "png");
    let out = std::env::var("OUT_DIR").expect("set by cargo");
    std::fs::write(Path::new(&out).join("addon_pictures.rs"), code).expect("write addon_pictures.rs");
}

fn embed(name: &str, dir: &str, ending: &str) -> String {
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo")).join(dir);
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|e| e == ending));
    files.sort();
    let mut code = format!("pub static {name}: &[(&str, &[u8])] = &[\n");
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let id = f.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        code += &format!("    ({id:?}, include_bytes!({:?})),\n", f.display().to_string());
    }
    code + "];\n"
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    addon_pictures();
    println!("cargo:rerun-if-env-changed=TMF_BUILD_SHA");
    let sha = std::env::var("TMF_BUILD_SHA").ok().filter(|s| !s.is_empty()).or_else(|| {
        Command::new("git")
            .args(["rev-parse", "--short", "HEAD"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    });
    println!("cargo:rustc-env=TMF_BUILD_SHA={}", sha.unwrap_or_else(|| "local".to_string()));
    let profile = std::env::var("PROFILE").unwrap_or_else(|_| "release".to_string());
    println!("cargo:rustc-env=TMF_BUILD_PROFILE={profile}");
    // Program icon shown by Explorer and the taskbar.
    println!("cargo:rerun-if-changed=opentmf.rc");
    println!("cargo:rerun-if-changed=../../assets/brand/opentmf.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("opentmf.rc", embed_resource::NONE).manifest_optional().expect("icon resource");
    }
}
