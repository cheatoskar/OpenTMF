//! minimp3 for the weather recordings (src/weather.rs).
use std::path::Path;

fn main() {
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../cpp/minimp3");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", dir.display());
    cc::Build::new().file(dir.join("tmf_minimp3.c")).include(&dir).opt_level(2).warnings(false).compile("tmf_minimp3");
}
