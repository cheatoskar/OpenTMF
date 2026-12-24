//! `OtmfStyle.menu_blur` for a plugin's own window (docs/PLUGIN-API.md 5.5): the blurred frame is in the draw lists,
//! and so gets computed, exactly while the window or the plugin menu shows it. Own process: the host is a singleton.

use std::path::PathBuf;
use tmf_plugins::{gfx, input};

fn frame() -> bool {
    gfx::set_menu_blur(320, 180);
    let i = tmf_plugins::FrameInput { width: 1280.0, height: 720.0, monitor_height: 1080.0, dpi_scale: 1.0, dt: 1.0 / 60.0, focused: true, driving: true, ..Default::default() };
    if !tmf_plugins::frame(&i).drawn {
        return false;
    }
    let mut glass = false;
    tmf_plugins::for_each_draw_list(|_, _, cmds| glass |= cmds.iter().any(|c| c.texture == gfx::MENU_BLUR_TEXTURE));
    glass
}

fn tap(name: &str) {
    input::key(name, true, false, false, false, false);
    input::key(name, false, false, false, false, false);
}

#[test]
fn a_plugin_window_lies_on_the_blurred_frame() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-glass-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let dir = data.join("plugins/glasswindow");
    std::fs::create_dir_all(&dir).unwrap();
    let lib = if cfg!(windows) { "otmf_glasswindow.dll" } else if cfg!(target_os = "macos") { "libotmf_glasswindow.dylib" } else { "libotmf_glasswindow.so" };
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib), dir.join(lib)).unwrap();
    let json = r#"{"id":"glasswindow","name":"Glass window","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],"permissions":["ui"],
        "binaries":{"windows-x64":"otmf_glasswindow.dll","linux-x64":"libotmf_glasswindow.so","macos":"libotmf_glasswindow.dylib"}}"#;
    std::fs::write(dir.join("plugin.json"), json).unwrap();
    // Of the looks Stadium has a menu of glass.
    std::fs::create_dir_all(data.join("plugins/settings")).unwrap();
    std::fs::write(data.join("plugins/settings/host.json"), r#"{"ui.theme":0,"ui.theme_picked":1}"#).unwrap();
    assert!(tmf_plugins::start(tmf_plugins::Config {
        data_dir: data.clone(),
        host_version: "0.0.0-test".into(),
        language: "en".into(),
        game_folder: String::new(),
        user_folder: String::new(),
        install_folder: String::new(),
        variant: tmf_plugins::abi::OTMF_VARIANT_UNITED,
        environments: 0x7f,
        safe_mode: false,
        started_file: "test".into(),
        clipboard_get: || None,
        clipboard_set: |_| {},
    }));
    assert_eq!(tmf_plugins::plugin_states(), [("glasswindow".to_string(), "On".to_string())]);
    assert!(!frame() && !frame(), "nothing open: nobody draws the glass");
    tap("F8");
    assert!(frame(), "the plugin's window, with the plugin menu closed");
    assert!(!gfx::menu_blur_on(), "which only says the plugin menu lies on it");
    tap("F8");
    assert!(!frame(), "closed again");
    input::set_menu(true);
    frame();
    assert!(gfx::menu_blur_on());
    assert!(frame(), "the menu, from its second frame on (ImGui lays a new window out first)");
    input::set_menu(false);
    assert!(!frame());
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
}
