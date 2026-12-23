//! `photo_get_state` and `photo_set` (ABI 1.1, docs/PLUGIN-API.md 8.6a) through a real plugin library, with the test in
//! the client's place. Own process, because the host is a process-wide singleton.

use std::ffi::{c_char, CString};
use std::path::{Path, PathBuf};
use tmf_plugins::abi::*;
use tmf_plugins::photo::{look_name, publish, take_commands, Command, OtherLook};

type State = unsafe extern "C" fn(*mut OtmfPhotoState) -> OtmfResult;
type Set = unsafe extern "C" fn(u32, f32, *const c_char) -> OtmfResult;

fn install(plugins: &Path) {
    let dir = plugins.join("photoctl");
    std::fs::create_dir_all(dir.join("looks")).unwrap();
    let lib = if cfg!(windows) { "otmf_photoctl.dll" } else if cfg!(target_os = "macos") { "libotmf_photoctl.dylib" } else { "libotmf_photoctl.so" };
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib), dir.join(lib)).unwrap();
    std::fs::write(dir.join("looks/dusk.ini"), "[Preset]\nGain=0.5\n").unwrap();
    std::fs::write(dir.join("g.wgsl"), "@group(1) @binding(0) var scene_tex: texture_2d<f32>;\n@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    return textureSampleLevel(scene_tex, samp, in.uv, 0.0) * params.Gain;\n}\n").unwrap();
    let json = format!(
        r#"{{"id":"photoctl","name":"photoctl","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],"permissions":["shader"],
        "binaries":{{"windows-x64":"{lib}","linux-x64":"{lib}","macos":"{lib}"}},
        "shader":{{"slot":"after-scene","passes":[{{"name":"g","shader":"g.wgsl","inputs":["scene"],"output":"scene"}}],
        "params":[{{"name":"Gain","type":"float","default":1,"min":0,"max":2}}],"looks":{{"folder":"looks"}}}}}}"#
    );
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

#[test]
fn a_panel_reads_and_steers_photo_mode() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-photo-{}", std::process::id()));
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
    assert_eq!(tmf_plugins::plugin_states(), [("photoctl".to_string(), "On".to_string())]);
    let state: State = tmf_plugins::plugin_symbol("photoctl", b"otmf_test_state\0").unwrap();
    let set: Set = tmf_plugins::plugin_symbol("photoctl", b"otmf_test_set\0").unwrap();
    let full = std::mem::size_of::<OtmfPhotoState>() as u32;
    let get = || {
        let mut s = OtmfPhotoState { size: full, ..Default::default() };
        assert_eq!(unsafe { state(&mut s) }, OK);
        s
    };
    let put = |what, v: f32| unsafe { set(what, v, std::ptr::null()) };
    let look = |t: &str| {
        let t = CString::new(t).unwrap();
        unsafe { set(OTMF_PHOTO_SET_SPLIT_LOOK, 0.0, t.as_ptr()) }
    };

    let s = get();
    assert_eq!((s.size, s.flags, s.zoom, [s.view_x, s.view_y, s.view_w, s.view_h]), (full, 0, 1.0, [0.0, 0.0, 1.0, 1.0]));
    for what in [OTMF_PHOTO_SET_ZOOM, OTMF_PHOTO_SET_CLEAR_FOCUS, OTMF_PHOTO_SET_SPLIT] {
        assert_eq!(put(what, 1.0), ERR_WRONG_STATE, "no race on screen: {what}");
    }

    // An older plugin's shorter struct: nothing past its size.
    publish(OtmfPhotoState { flags: OTMF_PHOTO_AVAILABLE | OTMF_PHOTO_ACTIVE | OTMF_PHOTO_FOCUS_SET, zoom: 2.0, ..Default::default() });
    let mut s = OtmfPhotoState { size: 12, aperture: -7.0, ..Default::default() };
    assert_eq!(unsafe { state(&mut s) }, OK);
    assert_eq!((s.size, s.zoom, s.aperture), (12, 2.0, -7.0));
    s.size = 0;
    assert_eq!(unsafe { state(&mut s) }, ERR_INVALID_ARG);
    assert_eq!(unsafe { state(std::ptr::null_mut()) }, ERR_INVALID_ARG);

    assert!(take_commands().is_empty());
    for (what, v) in [(1, 20.0), (2, 0.25), (3, 0.0), (4, 1.0), (5, -1.0), (6, 1.0)] {
        assert_eq!(put(what, v), OK, "{what}");
    }
    let s = get();
    assert_eq!((s.zoom, s.aperture, s.split_at), (8.0, 0.25, 0.0), "clamped, shown at once");
    assert_eq!(s.flags, OTMF_PHOTO_AVAILABLE | OTMF_PHOTO_ACTIVE | OTMF_PHOTO_SPLIT | OTMF_PHOTO_SWAP);
    use Command::*;
    assert_eq!(take_commands(), [Zoom(8.0), Aperture(0.25), ClearFocus, Split(true), SplitAt(0.0), SplitSwap(true)]);
    for (what, v) in [(0, 1.0), (99, 1.0), (1, f32::NAN), (5, f32::INFINITY)] {
        assert_eq!(put(what, v), ERR_INVALID_ARG, "{what}");
    }

    assert_eq!(look("dusk"), OK);
    assert_eq!(get().split_look, look_name("dusk"));
    assert_eq!(look("[Info]\r\nName=My look\r\n[Preset]\r\nGain=1.5\r\nOldKey=3\r\n"), OK);
    assert_eq!(get().split_look, look_name("My look"));
    let big = format!("[Info]\nName=x\n[Preset]\nGain=1\n;{}", "x".repeat(OTMF_PHOTO_LOOK_TEXT_MAX));
    for bad in ["nope", "../dusk", "[Preset]\nGain=1", "[Info]\nName=x\nGain 1", "[Info]\nName=x\n[Preset]\nGain=much", "[Info]\nName=x\n[Preset]\nOther=1", "[Info]\nName=x", &big] {
        assert_eq!(look(bad), ERR_INVALID_ARG, "{}", &bad[..bad.len().min(40)]);
    }
    assert_eq!(unsafe { set(OTMF_PHOTO_SET_SPLIT_LOOK, 0.0, c"\xff".as_ptr()) }, ERR_INVALID_ARG);
    assert_eq!(get().split_look, look_name("My look"), "nothing changed");
    assert_eq!(look(""), OK);
    assert_eq!(get().split_look, [0; 64]);
    let c = take_commands();
    assert_eq!((c.len(), &c[0], &c[2]), (3, &SplitLook(Some(OtherLook { name: "dusk".into(), text: None })), &SplitLook(None)));
    assert!(matches!(&c[1], SplitLook(Some(OtherLook { name, text: Some(l) })) if name == "My look" && l.entries.len() == 2));

    publish(OtmfPhotoState { flags: OTMF_PHOTO_ACTIVE | OTMF_PHOTO_BUSY, tile: 3, tiles: 9, ..Default::default() });
    assert_eq!((get().tile, get().tiles), (3, 9));
    assert_eq!((put(OTMF_PHOTO_SET_SPLIT_AT, 0.5), look("dusk")), (ERR_BUSY, ERR_BUSY));
    assert!(take_commands().is_empty());

    let f = set as usize;
    let other = std::thread::spawn(move || {
        // SAFETY: the same export.
        let set: Set = unsafe { std::mem::transmute(f) };
        unsafe { set(OTMF_PHOTO_SET_ZOOM, 2.0, std::ptr::null()) }
    });
    assert_eq!(other.join().unwrap(), ERR_WRONG_THREAD);
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
}
