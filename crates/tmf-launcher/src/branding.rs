//! Single place for product naming and build metadata.

pub const APP_NAME: &str = "OpenTMF";

pub fn build_version() -> String {
    let ver = env!("CARGO_PKG_VERSION");
    let sha = option_env!("TMF_BUILD_SHA").unwrap_or("local");
    let profile = option_env!("TMF_BUILD_PROFILE").unwrap_or("release");
    let mode = if profile == "release" { "Release" } else { "Debug" };
    match (sha, mode) {
        ("local", "Release") => format!("v{ver}"),
        _ => format!("v{ver} ({sha} · {mode})"),
    }
}
