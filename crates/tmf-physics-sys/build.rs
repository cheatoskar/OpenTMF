//! Links the ForeverValidator shim and copies its runtime libraries next to the built binaries.
//!
//! Builds no C++: `scripts/build-fv.ps1` (Windows) and `scripts/build-fv.sh` (Linux/macOS) do that.
//! Where the result lives: `TMF_FV_DIST`, then the other places of `tmf_paths::fv_dist_dirs`.
//!
//! | target | link library | runtime files copied |
//! |---|---|---|
//! | Windows | `fv_shim.lib` | `fv_shim.dll`, `libcrypto-3-x64.dll`, `z.dll` |
//! | Linux | `libfv_shim.so` | `libfv_shim.so` |
//! | macOS | `libfv_shim.dylib` | `libfv_shim.dylib` |
//!
//! Outside Windows the shim finds OpenSSL and zlib in the system; the loader must find the shim itself
//! (rpath `$ORIGIN`/`@loader_path` from `.cargo/config.toml`; a `RUSTFLAGS` variable overrides it, then
//! add the rpath there or use `LD_LIBRARY_PATH`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

struct Layout {
    link_file: &'static str,
    runtime: &'static [&'static str],
}

fn layout(target_os: &str) -> Layout {
    match target_os {
        "windows" => Layout {
            link_file: "fv_shim.lib",
            runtime: &["fv_shim.dll", "libcrypto-3-x64.dll", "z.dll"],
        },
        "macos" => Layout { link_file: "libfv_shim.dylib", runtime: &["libfv_shim.dylib"] },
        _ => Layout { link_file: "libfv_shim.so", runtime: &["libfv_shim.so"] },
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=TMF_FV_DIST");
    println!("cargo:rerun-if-env-changed=TMF_PATHS_CONFIG");
    println!("cargo:rerun-if-changed=build.rs");
    if let Some(cfg) = tmf_paths::config_file() {
        println!("cargo:rerun-if-changed={}", cfg.display());
    }

    // The target, not the host: build scripts run on the host.
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let layout = layout(&target_os);
    let needed: Vec<&str> = std::iter::once(layout.link_file).chain(layout.runtime.iter().copied()).collect();

    let candidates = tmf_paths::fv_dist_dirs();
    let Some(dist) = candidates.iter().find(|d| needed.iter().all(|n| d.join(n).is_file())) else {
        let tried: Vec<String> = candidates.iter().map(|d| d.display().to_string()).collect();
        let how = if target_os == "windows" {
            "powershell -NoProfile -ExecutionPolicy Bypass -File scripts\\build-fv.ps1"
        } else {
            "scripts/build-fv.sh"
        };
        panic!(
            "\n\nForeverValidator shim missing (looked for: {}; checked: {}).\n\
             Build the C++ part first:\n\
             \x20   {how}\n\
             (anderer Ablageort: Umgebungsvariable TMF_FV_DIST setzen)\n\n",
            needed.join(", "),
            if tried.is_empty() { "-".to_string() } else { tried.join("; ") },
        );
    };

    check_version(dist, layout.link_file);
    for name in &needed {
        println!("cargo:rerun-if-changed={}", dist.join(name).display());
    }
    println!("cargo:rustc-link-search=native={}", dist.display());
    println!("cargo:rustc-link-lib=dylib=fv_shim");
    // For dependent build scripts/tools: DEP_FV_SHIM_DIST
    println!("cargo:dist={}", dist.display());

    // OUT_DIR = <target>/<profile>/build/<pkg>-<hash>/out (cargo <= 1.99) or <target>/<profile>/build/<pkg>/<hash>/out
    // (cargo 1.100 build-dir layout)  ->  <target>/<profile>, the parent of the nearest `build` folder.
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let profile_dir = out_dir
        .ancestors()
        .skip(1)
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent);
    let Some(profile_dir) = profile_dir else {
        println!("cargo:warning=Target folder cannot be derived from OUT_DIR; libraries not copied");
        return;
    };
    for target in [profile_dir.to_path_buf(), profile_dir.join("deps"), profile_dir.join("examples")] {
        if fs::create_dir_all(&target).is_err() {
            continue;
        }
        for name in layout.runtime {
            copy_if_changed(&dist.join(name), &target.join(name));
        }
    }
}

/// The header the scripts lay beside the library says which interface it was built with. An empty library is the
/// placeholder of a `cargo check`, which does not link.
fn check_version(dist: &Path, library: &str) {
    if fs::metadata(dist.join(library)).is_ok_and(|m| m.len() == 0) {
        return;
    }
    println!("cargo:rerun-if-changed={}", dist.join("fv_shim.h").display());
    println!("cargo:rerun-if-changed=src/lib.rs");
    let number = |file: PathBuf, before: &str| -> Option<u32> {
        let text = fs::read_to_string(file).ok()?;
        let rest = text.lines().find_map(|l| l.strip_prefix(before))?;
        rest.trim_end_matches([';', 'u', ' ']).parse().ok()
    };
    let src = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR")).join("src/lib.rs");
    let want = number(src, "pub const FV_SHIM_ABI_VERSION: u32 = ").expect("FV_SHIM_ABI_VERSION in src/lib.rs");
    match number(dist.join("fv_shim.h"), "#define FV_SHIM_ABI_VERSION ") {
        Some(got) if got == want => {}
        got => panic!(
            "\n\nThe ForeverValidator shim in {} has interface version {}, this source needs {want}.\n\
             Build the C++ part again (scripts/build-fv*) or point TMF_FV_DIST to a folder that fits.\n\n",
            dist.display(),
            got.map_or("unknown (no fv_shim.h beside it)".to_string(), |v| v.to_string()),
        ),
    }
}

fn copy_if_changed(src: &Path, dst: &Path) {
    let same = match (fs::metadata(src), fs::metadata(dst)) {
        (Ok(a), Ok(b)) => a.len() == b.len() && a.modified().ok() <= b.modified().ok(),
        _ => false,
    };
    if same {
        return;
    }
    if let Err(err) = fs::copy(src, dst) {
        // Typical: the library is loaded by a running program.
        println!("cargo:warning=Could not copy {} to {}: {err}", src.display(), dst.display());
    }
}
