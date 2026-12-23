//! `capture_view` and `gpu_times` (ABI 1.1) through a real plugin library, with the test in the renderer's place. One
//! test, because the host is a process-wide singleton.

use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};
use tmf_plugins::abi::*;
use tmf_plugins::gfx::{self, ViewPixels};

fn install(plugins: &Path, id: &str, perms: &str) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let lib = if cfg!(windows) { "otmf_gfxtest.dll" } else if cfg!(target_os = "macos") { "libotmf_gfxtest.dylib" } else { "libotmf_gfxtest.so" };
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib), dir.join(lib)).unwrap();
    let json = format!(
        r#"{{"id":"{id}","name":"Gfx test","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],"permissions":[{perms}],
        "binaries":{{"windows-x64":"otmf_gfxtest.dll","linux-x64":"libotmf_gfxtest.so","macos":"libotmf_gfxtest.dylib"}}}}"#
    );
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

type Capture = unsafe extern "C" fn(u32, u32, i32) -> i32;
type View = unsafe extern "C" fn(*mut [i32; 6]);
type Times = unsafe extern "C" fn() -> *const c_char;

fn state(s: u32) {
    tmf_plugins::set_game(tmf_plugins::GameView { state: s, ..Default::default() });
}

#[test]
fn view_images_and_gpu_times() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-gfx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    install(&data.join("plugins"), "gfxtest", r#""ui""#);
    assert!(!gfx::gpu_times_wanted() && !gfx::view_wanted(), "nothing before the host runs");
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
    assert_eq!(tmf_plugins::plugin_states(), [("gfxtest".to_string(), "On".to_string())]);
    let capture: Capture = tmf_plugins::plugin_symbol("gfxtest", b"otmf_test_capture\0").unwrap();
    let view: View = tmf_plugins::plugin_symbol("gfxtest", b"otmf_test_view\0").unwrap();
    let times: Times = tmf_plugins::plugin_symbol("gfxtest", b"otmf_test_times\0").unwrap();
    let seen = || {
        let mut v = [0; 6];
        unsafe { view(&mut v) };
        v
    };
    let ask = |w, h| unsafe { capture(w, h, 1) };

    // Refused without a request left behind.
    state(STATE_MAIN_MENU);
    assert_eq!(ask(64, 36), ERR_WRONG_STATE);
    state(STATE_SOLO_RACE);
    assert_eq!(ask(0, 36), ERR_INVALID_ARG);
    assert_eq!(ask(64, VIEW_IMAGE_MAX + 1), ERR_INVALID_ARG);
    assert_eq!(unsafe { capture(64, 36, 0) }, ERR_INVALID_ARG, "no callback");
    assert_eq!(std::thread::spawn(move || unsafe { capture(64, 36, 1) }).join().unwrap(), ERR_WRONG_THREAD);
    assert!(!gfx::view_wanted());

    // One open request, taken once, answered once; padded rows as wgpu maps them.
    assert_eq!(ask(64, 36), OK);
    assert_eq!(ask(64, 36), ERR_BUSY);
    let r = gfx::take_view_requests();
    assert_eq!((r.len(), r[0].width, r[0].height), (1, 64, 36));
    assert!(gfx::take_view_requests().is_empty() && !gfx::view_wanted());
    assert_eq!(ask(64, 36), ERR_BUSY, "still open until it is answered");
    assert_eq!(seen()[0], 0);
    let mut rgba = vec![0u8; 512 * 36];
    rgba[..4].copy_from_slice(&[1, 2, 3, 255]);
    gfx::finish_view(r[0].id, Ok(ViewPixels { row_bytes: 512, rgba: &rgba }));
    assert_eq!(seen(), [1, OK, 64, 36, 512, i32::from_ne_bytes([1, 2, 3, 255])]);
    gfx::finish_view(r[0].id, Ok(ViewPixels { row_bytes: 512, rgba: &rgba }));
    assert_eq!(seen()[0], 1, "answered once");

    // Errors reach the plugin, too few bytes never do.
    assert_eq!(ask(64, 36), OK);
    gfx::finish_view(gfx::take_view_requests()[0].id, Err(ERR_WRONG_STATE));
    assert_eq!(seen()[..2], [2, ERR_WRONG_STATE]);
    assert_eq!(ask(64, 36), OK);
    gfx::finish_view(gfx::take_view_requests()[0].id, Ok(ViewPixels { row_bytes: 256, rgba: &rgba[..256 * 35] }));
    assert_eq!(seen()[..2], [3, ERR_FAILED]);

    // GPU times: asking switches the measurement on, it ends about a second after the last question.
    let text = || unsafe { CStr::from_ptr(times()) }.to_string_lossy().into_owned();
    assert!(!gfx::gpu_times_wanted());
    assert_eq!(text(), "0 total 0.000", "measuring has just begun");
    assert!(gfx::gpu_times_wanted());
    gfx::set_gpu_times(&[("scene/opaque".into(), 1.5), ("tmvs/GI".into(), 0.25)]);
    assert_eq!(text(), "0 total 1.750 | scene/opaque 1.500 | tmvs/GI 0.250");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert!(!gfx::gpu_times_wanted());
    assert_eq!(text(), "0 total 0.000", "old values are gone");
    gfx::set_gpu_times_supported(false);
    assert_eq!(text(), format!("{ERR_NOT_SUPPORTED} total 0.000"));

    // Switched off with a request open: not called any more.
    assert_eq!(ask(64, 36), OK);
    let id = gfx::take_view_requests()[0].id;
    tmf_plugins::shutdown();
    gfx::finish_view(id, Ok(ViewPixels { row_bytes: 512, rgba: &rgba }));
    assert_eq!(seen()[0], 3);
    let _ = std::fs::remove_dir_all(&data);
}
