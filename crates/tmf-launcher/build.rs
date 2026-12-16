//! Captures build metadata (git commit hash and build profile) for the launcher UI.

use std::process::Command;

fn main() {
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
