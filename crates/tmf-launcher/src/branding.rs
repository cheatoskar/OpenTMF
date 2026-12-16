//! Single place for product naming and build metadata.

pub const APP_NAME: &str = "OpenTMF";
pub const CLIENT_EXE: &str = "tmf-client";

pub fn build_version() -> String {
    let ver = env!("CARGO_PKG_VERSION");
    let sha = option_env!("TMF_BUILD_SHA").unwrap_or("local");
    let profile = option_env!("TMF_BUILD_PROFILE").unwrap_or("release");
    let mode = if profile == "release" { "Release" } else { "Debug" };
    format!("v{ver} ({sha} · {mode})")
}
