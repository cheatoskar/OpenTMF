//! The Android loading path on the desktop (spec 6.10): the library is copied to a content-named folder outside the
//! package, loaded from there, and draws with touch input. Own test binary, because the host is a process singleton.

use std::path::{Path, PathBuf};

fn lib_name(stem: &str) -> String {
    format!("{}{stem}{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX)
}

#[test]
fn example_plugin_loads_from_an_executable_copy() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-android-path-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let bin = data.join("internal").join("plugins-bin");
    let ex = data.join("plugins").join("otmf-example");
    std::fs::create_dir_all(&ex).unwrap();
    let manifest = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/plugin-api/examples/native-example/plugin.json")).unwrap();
    let key = tmf_plugins::loader::platform_key();
    let manifest = manifest.replacen("\"binaries\": {", &format!("\"binaries\": {{\n    \"{key}\": \"{}\",", lib_name("otmf_example")), 1);
    std::fs::write(ex.join("plugin.json"), manifest).unwrap();
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib_name("otmf_example")), ex.join(lib_name("otmf_example"))).unwrap();

    tmf_plugins::loader::set_bin_dir(Some(bin.clone()));
    let ok = tmf_plugins::start(tmf_plugins::Config {
        data_dir: data.clone(),
        host_version: "0.4.0-dev".into(),
        language: "en".into(),
        game_folder: String::new(),
        user_folder: String::new(),
        install_folder: String::new(),
        variant: tmf_plugins::abi::OTMF_VARIANT_NATIONS,
        environments: 1,
        safe_mode: false,
        started_file: "android".into(),
        clipboard_get: || None,
        clipboard_set: |_| {},
    });
    assert!(ok);
    let states = tmf_plugins::plugin_states();
    assert_eq!(states, vec![("otmf-example".to_string(), "On".to_string())]);

    let copies: Vec<PathBuf> = std::fs::read_dir(bin.join("otmf-example")).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(copies.len(), 1, "{copies:?}");
    let copy = copies[0].join(lib_name("otmf_example"));
    assert!(std::fs::metadata(&copy).unwrap().permissions().readonly());
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(ex.join(lib_name("otmf_example"))).unwrap());

    let input = |touch| tmf_plugins::FrameInput {
        width: 2340.0,
        height: 1080.0,
        monitor_height: 1080.0,
        dpi_scale: 3.0,
        dt: 1.0 / 60.0,
        focused: true,
        touch,
        ..Default::default()
    };
    assert!((0..5).any(|_| tmf_plugins::frame(&input(true)).drawn), "widget and toast drawn");
    let mut verts = 0;
    tmf_plugins::for_each_draw_list(|v, _, _| verts += v.len() / 20);
    assert!(verts > 0);

    // A finger on the open plugin menu: the menu takes it (touch arrives as mouse events, spec 5.2).
    tmf_plugins::input::set_menu(true);
    let out = tmf_plugins::frame(&input(true));
    assert!(out.menu_open && out.drawn);
    assert!(tmf_plugins::input::mouse_pos(1170.0, 540.0));
    assert!(tmf_plugins::input::mouse_button(0, true));
    tmf_plugins::frame(&input(true));
    assert!(tmf_plugins::input::mouse_button(0, false));
    tmf_plugins::frame(&input(true));

    tmf_plugins::shutdown();
    let log = std::fs::read_to_string(data.join("logs").join("plugins-android.log")).unwrap();
    assert!(log.contains("[otmf-example] init done, ImGui attached"), "{log}");
}
