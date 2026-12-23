//! `get_hud_rects` (ABI 1.1, docs/PLUGIN-API.md 5.6) through a real plugin library. Own process, because the host is a
//! process-wide singleton.

use std::path::{Path, PathBuf};
use tmf_plugins::abi::*;

const NONE: OtmfHudRect = OtmfHudRect { x: -1.0, y: -1.0, w: -1.0, h: -1.0, kind: 99, reserved: 99 };

type Get = unsafe extern "C" fn(*mut OtmfHudRect, i32) -> i32;

fn install(plugins: &Path, id: &str, perms: &str) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let lib = if cfg!(windows) { "otmf_hudrects.dll" } else if cfg!(target_os = "macos") { "libotmf_hudrects.dylib" } else { "libotmf_hudrects.so" };
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib), dir.join(lib)).unwrap();
    let json = format!(
        r#"{{"id":"{id}","name":"{id}","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],
            "binaries":{{"windows-x64":"otmf_hudrects.dll","linux-x64":"libotmf_hudrects.so","macos":"libotmf_hudrects.dylib"}},"permissions":[{perms}]}}"#
    );
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

#[test]
fn hud_rects_reach_a_plugin() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-hud-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    install(&data.join("plugins"), "hudrects", r#""ui""#);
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
    assert_eq!(tmf_plugins::plugin_states(), [("hudrects".to_string(), "On".to_string())]);
    let get: Get = tmf_plugins::plugin_symbol("hudrects", b"otmf_test_rects\0").unwrap();
    let ask = |cap: i32| {
        let mut out = [NONE; 4];
        let n = unsafe { get(out.as_mut_ptr(), cap) };
        (n, out)
    };
    assert_eq!(ask(4), (0, [NONE; 4]), "nothing reported yet");

    // Edges in window pixels; clipped to the window, empty ones dropped.
    tmf_plugins::set_hud_rects(
        [1280.0, 720.0],
        [
            (OTMF_HUD_REPLAY, [10.0, 20.0, 110.0, 60.0]),
            (OTMF_HUD_REPLAY, [1300.0, 0.0, 1400.0, 50.0]),
            (OTMF_HUD_REPLAY, [50.0, 50.0, 50.0, 90.0]),
            (OTMF_HUD_TOUCH, [1200.0, 650.0, 1320.0, 770.0]),
        ],
    );
    let a = OtmfHudRect { x: 10.0, y: 20.0, w: 100.0, h: 40.0, kind: OTMF_HUD_REPLAY, reserved: 0 };
    let b = OtmfHudRect { x: 1200.0, y: 650.0, w: 80.0, h: 70.0, kind: OTMF_HUD_TOUCH, reserved: 0 };
    assert_eq!(ask(4), (2, [a, b, NONE, NONE]));
    assert_eq!(ask(1), (2, [a, NONE, NONE, NONE]), "the total, but no write past the capacity");
    assert_eq!(ask(0), (2, [NONE; 4]));
    assert_eq!(ask(-1), (2, [NONE; 4]));
    assert_eq!(unsafe { get(std::ptr::null_mut(), 4) }, 2);
    let f = get as usize;
    let other = std::thread::spawn(move || {
        // SAFETY: the same export.
        let get: Get = unsafe { std::mem::transmute(f) };
        unsafe { get(std::ptr::null_mut(), 0) }
    });
    assert_eq!(other.join().unwrap(), 0, "main thread only");

    tmf_plugins::set_hud_rects([1280.0, 720.0], []);
    assert_eq!(ask(4), (0, [NONE; 4]));
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
}
