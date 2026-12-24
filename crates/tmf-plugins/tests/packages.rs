//! The switch for all packages (`safe_mode`), which the launcher shares. Own process: the host is a singleton.

use std::path::PathBuf;
use tmf_plugins::packages::{self, All};

fn frame() {
    let i = tmf_plugins::FrameInput { width: 1280.0, height: 720.0, monitor_height: 1080.0, dpi_scale: 1.0, dt: 1.0 / 60.0, focused: true, ..Default::default() };
    tmf_plugins::frame(&i);
}

#[test]
fn one_switch_for_all_packages() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-packages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let dir = data.join("plugins/glasswindow");
    std::fs::create_dir_all(&dir).unwrap();
    let lib = if cfg!(windows) { "otmf_glasswindow.dll" } else if cfg!(target_os = "macos") { "libotmf_glasswindow.dylib" } else { "libotmf_glasswindow.so" };
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib), dir.join(lib)).unwrap();
    let json = r#"{"id":"glasswindow","name":"Glass window","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],"permissions":["ui"],
        "binaries":{"windows-x64":"otmf_glasswindow.dll","linux-x64":"libotmf_glasswindow.so","macos":"libotmf_glasswindow.dylib"}}"#;
    std::fs::write(dir.join("plugin.json"), json).unwrap();
    std::fs::write(data.join("plugins/hub-state.json"), r#"{"ids":["glasswindow"]}"#).unwrap();
    let profile = data.join("plugins/profile.json");
    std::fs::write(&profile, r#"{"format":1,"safe_mode":true,"plugins":[{"id":"glasswindow","enabled":true}]}"#).unwrap();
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
    let runs = || tmf_plugins::plugin_states()[0].1 == "On";
    let read = || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&profile).unwrap()).unwrap();
    frame();
    assert!(!runs() && packages::all() == All::default());
    let p = &packages::installed()[0];
    assert!(p.on && p.hub && !p.page, "its own switch stays as the player set it");

    // The launcher writes while the game runs.
    let mut now = read();
    now["launcher"] = "kept".into();
    std::fs::write(&profile, now.to_string()).unwrap();
    packages::set_all(true);
    frame();
    assert!(runs() && packages::all().on, "on at once");
    assert!(read()["launcher"] == "kept" && read()["safe_mode"] == false && read()["plugins"][0]["enabled"] == true);

    packages::set_all(false);
    frame();
    assert_eq!(packages::all(), All { on: false, still_running: true, forced_off: false });
    assert!(runs() && packages::installed()[0].on && read()["safe_mode"] == true && read()["plugins"][0]["enabled"] == true);
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
}
