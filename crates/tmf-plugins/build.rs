// Builds the C++ half of the host (Dear ImGui 1.91.5, horizon-ui-core, cpp/otmf_host) with cc, and on desktop targets
// the example plugin and the size-rule test plugins as shared libraries (OTMF_TEST_PLUGINS). Android: the NDK's clang
// from scripts/android-env.sh, libc++ linked statically (spec 6.10).
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    // Not canonicalize(): its \\?\ form breaks cl's /I.
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.parent().and_then(Path::parent).unwrap().to_path_buf();
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    println!("cargo:rerun-if-changed=build.rs");
    for d in ["cpp/otmf_host", "cpp/horizon-ui-core/src", "cpp/horizon-ui-core/include", "cpp/imgui", "docs/plugin-api", "crates/tmf-plugins/tests/plugins"] {
        println!("cargo:rerun-if-changed={}", root.join(d).display());
    }
    let includes = [
        root.join("cpp/imgui"),
        root.join("cpp/horizon-ui-core/include"),
        root.join("cpp/horizon-ui-core/abi"),
        root.join("docs/plugin-api"),
        root.join("cpp/otmf_host"),
    ];
    let mut b = cc::Build::new();
    b.cpp(true).std("c++17").opt_level(2).define("NDEBUG", None).warnings(false);
    for i in &includes {
        b.include(i);
    }
    if msvc {
        b.flag("/EHsc").flag("/utf-8");
    } else {
        b.flag("-fvisibility=hidden").flag("-fPIC");
    }
    let android = target_os == "android";
    if android {
        // One copy of libc++ inside libtmf_android.so; plugins bring their own (spec 5.4), so no libc++_shared.so.
        b.cpp_link_stdlib("c++_static");
    }
    for f in ["imgui.cpp", "imgui_draw.cpp", "imgui_tables.cpp", "imgui_widgets.cpp"] {
        b.file(root.join("cpp/imgui").join(f));
    }
    for f in ["anchor.cpp", "panels.cpp", "scale.cpp", "ui_bar.cpp", "ui_menu.cpp", "ui_style.cpp", "ui_toasts.cpp"] {
        b.file(root.join("cpp/horizon-ui-core/src").join(f));
    }
    b.file(root.join("cpp/otmf_host/otmf_host.cpp"));
    b.file(root.join("cpp/otmf_host/otmf_guard.cpp"));
    b.compile("otmf_host");
    if android {
        println!("cargo:rustc-link-lib=c++abi");
        return;
    }

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("plugins");
    std::fs::create_dir_all(&out).unwrap();
    if let Err(e) = build_test_plugins(&root, &out, msvc, target_os == "macos") {
        println!("cargo:warning=test plugins not built: {e}");
    }
    println!("cargo:rustc-env=OTMF_TEST_PLUGINS={}", out.display());
}

/// The example plugin (C++, its own static Dear ImGui as every real plugin has) and two C plugins built against an
/// older and a newer copy of the header structs.
fn build_test_plugins(root: &Path, out: &Path, msvc: bool, macos: bool) -> Result<(), String> {
    let tool = cc::Build::new().cpp(true).get_compiler();
    let imgui = root.join("cpp/imgui");
    let api = root.join("docs/plugin-api");
    let example = root.join("docs/plugin-api/examples/native-example/example.cpp");
    let tests = root.join("crates/tmf-plugins/tests/plugins");
    let with_imgui = |src: PathBuf| {
        let mut v = vec![src];
        v.extend(["imgui.cpp", "imgui_draw.cpp", "imgui_tables.cpp", "imgui_widgets.cpp"].map(|f| imgui.join(f)));
        v
    };
    let mut jobs: Vec<(String, Vec<PathBuf>, bool)> = vec![
        ("otmf_example".into(), with_imgui(example), true),
        ("otmf_keywindow".into(), with_imgui(tests.join("keywindow.cpp")), true),
        ("otmf_glasswindow".into(), with_imgui(tests.join("glasswindow.cpp")), true),
        ("otmf_hudrects".into(), with_imgui(tests.join("hudrects.cpp")), true),
    ];
    for n in ["sizerule_old", "sizerule_new", "crasher", "nettest", "savetest", "shaderlook", "keyholder", "gfxtest", "mapcomments", "modlist", "photoctl", "clipctl"] {
        jobs.push((format!("otmf_{n}"), vec![tests.join(format!("{n}.c"))], false));
    }
    for (name, files, cpp) in jobs {
        let mut cmd: Command = tool.to_command();
        cmd.current_dir(out);
        if msvc {
            cmd.args(["/nologo", "/LD", "/O2", "/MT", "/DNDEBUG", "/DOTMF_PLUGIN_BUILD", "/utf-8"]);
            if cpp {
                cmd.args(["/EHsc", "/std:c++17"]);
            } else {
                cmd.arg("/TC");
            }
            cmd.arg(format!("/I{}", imgui.display())).arg(format!("/I{}", api.display()));
            cmd.args(&files);
            cmd.arg(format!("/Fe{}", out.join(format!("{name}.dll")).display()));
            cmd.arg(format!("/Fo{}\\", out.display()));
        } else {
            cmd.args(["-shared", "-fPIC", "-O2", "-DNDEBUG", "-DOTMF_PLUGIN_BUILD", "-fvisibility=hidden"]);
            if cpp {
                cmd.arg("-std=c++17");
                if !macos {
                    cmd.arg("-static-libstdc++");
                }
            } else {
                cmd.args(["-x", "c"]);
            }
            cmd.arg(format!("-I{}", imgui.display())).arg(format!("-I{}", api.display()));
            cmd.args(&files);
            // Apple's linker knows neither option; its two-level namespace binds a library to its own symbols anyway.
            if !macos {
                cmd.args(["-Wl,--exclude-libs,ALL", "-Wl,-Bsymbolic"]);
            }
            cmd.arg("-o").arg(out.join(format!("lib{name}.{}", if macos { "dylib" } else { "so" })));
        }
        let o = cmd.output().map_err(|e| format!("{name}: {e}"))?;
        if !o.status.success() {
            return Err(format!("{name}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)));
        }
    }
    Ok(())
}
