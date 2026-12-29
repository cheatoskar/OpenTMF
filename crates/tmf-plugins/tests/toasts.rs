//! Where notices stand (cpp/horizon-ui-core/src/ui_toasts.cpp), from the triangles of a frame. One test, because the host
//! is a process-wide singleton.

use std::path::{Path, PathBuf};
use tmf_plugins::abi::*;

const SCREEN: [f32; 2] = [1280.0, 720.0];

fn install(plugins: &Path) {
    let dir = plugins.join("keyholder");
    std::fs::create_dir_all(&dir).unwrap();
    let lib = if cfg!(windows) { "otmf_keyholder.dll" } else if cfg!(target_os = "macos") { "libotmf_keyholder.dylib" } else { "libotmf_keyholder.so" };
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib), dir.join(lib)).unwrap();
    let json = format!(
        r#"{{"id":"keyholder","name":"keyholder","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],
            "binaries":{{"windows-x64":"{lib}","linux-x64":"{lib}","macos":"{lib}"}},"permissions":["ui"]}}"#
    );
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

/// Top and bottom of what the last draw list, the one over all windows, has at the right edge.
fn notice() -> [f32; 2] {
    let i = tmf_plugins::FrameInput { width: SCREEN[0], height: SCREEN[1], monitor_height: 1080.0, dpi_scale: 1.0, dt: 1.0 / 60.0, focused: true, ..Default::default() };
    for _ in 0..60 {
        tmf_plugins::frame(&i);
    }
    let mut last = [f32::MAX, f32::MIN];
    tmf_plugins::for_each_draw_list(|v, _, _| {
        last = v.chunks_exact(20).fold([f32::MAX, f32::MIN], |[a, b], c| {
            let [x, y] = [0, 4].map(|o| f32::from_le_bytes(c[o..o + 4].try_into().unwrap()));
            if x > SCREEN[0] - 360.0 { [a.min(y), b.max(y)] } else { [a, b] }
        });
    });
    last
}

#[test]
fn a_notice_leaves_the_head_of_the_open_menu_free() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-toasts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    install(&data.join("plugins"));
    assert!(tmf_plugins::start(tmf_plugins::Config {
        data_dir: data.clone(),
        host_version: "0.0.0-test".into(),
        language: "en".into(),
        game_folder: String::new(),
        user_folder: String::new(),
        install_folder: String::new(),
        variant: OTMF_VARIANT_UNITED,
        environments: 0x7f,
        safe_mode: false,
        started_file: "test".into(),
        clipboard_get: || None,
        clipboard_set: |_| {},
    }));
    tmf_plugins::shader::toast_preparing("Preparing shaders", "The picture changes when they are ready.");
    let [top, bottom] = notice();
    assert!(top > 50.0 && bottom < 200.0, "in the race below the bar: {top} to {bottom}");
    assert!(tmf_plugins::input::key("Insert", true, false, false, false, false));
    let [top, bottom] = notice();
    // The menu fills four fifths of the window; its footer begins at 598.
    assert!(top > 598.0 && bottom < SCREEN[1], "beside the menu's foot, off its close button and switches: {top} to {bottom}");
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
}
