//! `clips_get_state` and `clips_save` (ABI 1.1, docs/PLUGIN-API.md 8.6b) through a real plugin library, with the test in
//! the client's place. Own process, because the host is a process-wide singleton.

use std::ffi::{c_char, CStr, CString};
use std::path::{Path, PathBuf};
use tmf_plugins::abi::*;
use tmf_plugins::clips::{finish_save, publish, set_now, set_supported, take_saves, text, Saved, PREFIX};

type State = unsafe extern "C" fn(*mut OtmfClipsState) -> OtmfResult;
type Save = unsafe extern "C" fn(f64, f64, *const c_char) -> OtmfResult;
type Last = unsafe extern "C" fn(*mut OtmfClipSaved) -> i32;

fn install(plugins: &Path) {
    let dir = plugins.join("clipctl");
    std::fs::create_dir_all(&dir).unwrap();
    let lib = if cfg!(windows) { "otmf_clipctl.dll" } else if cfg!(target_os = "macos") { "libotmf_clipctl.dylib" } else { "libotmf_clipctl.so" };
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib), dir.join(lib)).unwrap();
    std::fs::write(dir.join("g.wgsl"), "@group(1) @binding(0) var scene_tex: texture_2d<f32>;\n@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    return textureSampleLevel(scene_tex, samp, in.uv, 0.0);\n}\n").unwrap();
    let json = format!(
        r#"{{"id":"clipctl","name":"clipctl","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],"permissions":["shader"],
        "binaries":{{"windows-x64":"{lib}","linux-x64":"{lib}","macos":"{lib}"}},
        "shader":{{"slot":"after-scene","passes":[{{"name":"g","shader":"g.wgsl","inputs":["scene"],"output":"scene"}}],"params":[]}}}}"#
    );
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

#[test]
fn a_plugin_saves_clips() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-clips-{}", std::process::id()));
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
    assert_eq!(tmf_plugins::plugin_states(), [("clipctl".to_string(), "On".to_string())]);
    let state: State = tmf_plugins::plugin_symbol("clipctl", b"otmf_test_state\0").unwrap();
    let save: Save = tmf_plugins::plugin_symbol("clipctl", b"otmf_test_save\0").unwrap();
    let last: Last = tmf_plugins::plugin_symbol("clipctl", b"otmf_test_last\0").unwrap();
    let full = std::mem::size_of::<OtmfClipsState>() as u32;
    let get = || {
        let mut s = OtmfClipsState { size: full, ..Default::default() };
        (unsafe { state(&mut s) }, s)
    };
    let ask = |from: f64, to: f64, name: &str| {
        let name = CString::new(name).unwrap();
        unsafe { save(from, to, name.as_ptr()) }
    };
    let answer = || {
        let mut c = unsafe { std::mem::zeroed::<OtmfClipSaved>() };
        let n = unsafe { last(&mut c) };
        let t = |p: *const c_char| if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() };
        (n, c.result, t(c.path), t(c.message), c.seconds, c.bytes)
    };
    assert_eq!(tmf_plugins::shader_plugin_settings(PREFIX), Some(vec![("Enabled".to_string(), "1".to_string())]));

    // A build that cannot record.
    assert_eq!((get().0, ask(0.0, 1.0, "x")), (ERR_NOT_SUPPORTED, ERR_NOT_SUPPORTED));

    let folder = data.join("video").join("Clips");
    set_supported(&folder);
    set_now(10.0);
    let (r, s) = get();
    assert_eq!((r, s.size, s.status, s.now_s, s.oldest_s, s.saves), (OK, full, OTMF_CLIPS_OFF, 10.0, -1.0, 0));
    assert_eq!(s.folder, text(&folder.to_string_lossy().replace('\\', "/")));
    assert!(folder.is_dir());
    for status in [OTMF_CLIPS_OFF, OTMF_CLIPS_STARTING, OTMF_CLIPS_FAILED] {
        publish(OtmfClipsState { status, ..Default::default() });
        assert_eq!(ask(9.0, 10.5, "x"), ERR_WRONG_STATE);
    }

    publish(OtmfClipsState { status: OTMF_CLIPS_RUNNING, oldest_s: 4.0, sounds: 1, encoder: text("H.264"), ..Default::default() });
    // An older plugin's shorter struct: nothing past its size.
    let mut short = OtmfClipsState { size: 24, oldest_s: 77.0, ..Default::default() };
    assert_eq!(unsafe { state(&mut short) }, OK);
    assert_eq!((short.size, short.now_s, short.oldest_s), (24, 10.0, 77.0));
    for (from, to, name) in [(f64::NAN, 5.0, "x"), (1.0, f64::INFINITY, "x"), (6.0, 6.0, "x"), (6.0, 5.0, "x"), (6.0, 70.5, "x"), (6.0, 8.0, ""), (6.0, 8.0, "  ")] {
        assert_eq!(ask(from, to, name), ERR_INVALID_ARG, "{from} {to} {name:?}");
    }
    assert_eq!(unsafe { save(6.0, 8.0, std::ptr::null()) }, ERR_INVALID_ARG);
    assert_eq!(unsafe { save(6.0, 8.0, c"\xff".as_ptr()) }, ERR_INVALID_ARG);
    assert_eq!(ask(1.0, 3.9, "x"), ERR_WRONG_STATE, "older than the buffer");
    assert!(take_saves().is_empty());

    assert_eq!((ask(1.0, 8.0, "a: run"), ask(6.0, 70.0, "b")), (OK, OK));
    assert_eq!(get().1.saves, 2);
    let list = take_saves();
    assert_eq!(list.iter().map(|q| (q.from_s, q.to_s, q.name.as_str())).collect::<Vec<_>>(), [(1.0, 8.0, "a: run"), (6.0, 70.0, "b")]);
    assert!(take_saves().is_empty());
    assert_eq!(answer().0, 0);
    finish_save(list[1].id, Ok(Saved { path: folder.join("b.mp4"), seconds: 12.5, bytes: 99 }));
    finish_save(list[1].id, Err((ERR_FAILED, "twice".into())));
    let (n, r, path, message, seconds, bytes) = answer();
    assert_eq!((n, r, message.as_str(), seconds, bytes), (1, OK, "", 12.5, 99));
    assert!(path.ends_with("video/Clips/b.mp4"), "{path}");
    finish_save(list[0].id, Err((ERR_FAILED, "disk full".into())));
    assert_eq!(answer().0, 2);
    assert_eq!((answer().1, answer().3), (ERR_FAILED, "disk full".to_string()));
    assert_eq!(get().1.saves, 0);

    for i in 0..OTMF_CLIPS_SAVES_MAX {
        assert_eq!(ask(6.0, 8.0, &format!("{i}")), OK);
    }
    assert_eq!(ask(6.0, 8.0, "one more"), ERR_BUSY);
    let list = take_saves();
    assert_eq!(list.len(), OTMF_CLIPS_SAVES_MAX);
    finish_save(list[0].id, Err((ERR_WRONG_STATE, String::new())));
    assert_eq!(ask(6.0, 8.0, "again"), OK);

    let f = save as usize;
    let other = std::thread::spawn(move || {
        // SAFETY: the same export.
        let save: Save = unsafe { std::mem::transmute(f) };
        unsafe { save(6.0, 8.0, c"x".as_ptr()) }
    });
    assert_eq!(other.join().unwrap(), ERR_WRONG_THREAD);
    let calls = answer().0;
    tmf_plugins::shutdown();
    finish_save(list[1].id, Err((ERR_FAILED, String::new())));
    assert_eq!(answer().0, calls, "no callback into a plugin that is off");
    let _ = std::fs::remove_dir_all(&data);
}
