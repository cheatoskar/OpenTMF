//! `set_map_comments` (ABI 1.1, docs/PLUGIN-API.md 6.12a) through a real plugin library: who may call it when, and what
//! the client gets. Own process, because the host is a process-wide singleton.

use std::ffi::{c_char, CStr, CString};
use std::path::PathBuf;
use tmf_plugins::abi::*;
use tmf_plugins::control::{self, Command, ERR_BUSY};

type Set = unsafe extern "C" fn(*const c_char) -> i32;
type Get = unsafe extern "C" fn() -> *const c_char;

fn state(state: u32) {
    tmf_plugins::set_game(tmf_plugins::GameView { state, play_mode: MODE_UNKNOWN, local_players: 1, ..Default::default() });
}

#[test]
fn set_map_comments() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-comments-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let lib = if cfg!(windows) { "otmf_mapcomments.dll" } else if cfg!(target_os = "macos") { "libotmf_mapcomments.dylib" } else { "libotmf_mapcomments.so" };
    let dir = data.join("plugins").join("mapcomments");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib), dir.join(lib)).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        r#"{"id":"mapcomments","name":"Map comments","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],
            "binaries":{"windows-x64":"otmf_mapcomments.dll","linux-x64":"libotmf_mapcomments.so","macos":"libotmf_mapcomments.dylib"},
            "permissions":["read-game","game-control"]}"#,
    )
    .unwrap();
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
    assert_eq!(tmf_plugins::plugin_states(), [("mapcomments".to_string(), "On".to_string())]);
    let set: Set = tmf_plugins::plugin_symbol("mapcomments", b"otmf_test_set\0").unwrap();
    let get: Get = tmf_plugins::plugin_symbol("mapcomments", b"otmf_test_get\0").unwrap();
    let ask = |s: &str| {
        let c = CString::new(s).unwrap();
        unsafe { set(c.as_ptr()) }
    };
    let comments = || {
        let p = unsafe { get() };
        (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    };
    let map = |c: &str| tmf_plugins::MapData { name: "M".into(), comments: c.into(), ..Default::default() };

    state(STATE_MAIN_MENU);
    assert_eq!(ask("x"), ERR_WRONG_STATE, "no map");
    state(STATE_LOADING);
    assert_eq!(ask("x"), ERR_BUSY);
    tmf_plugins::set_map(Some(&map("race")));
    state(STATE_SOLO_RACE);
    assert_eq!(ask("x"), ERR_WRONG_STATE, "the map of a race is not edited");
    tmf_plugins::set_map(None);
    state(STATE_EDITOR);
    assert_eq!((ask("x"), comments()), (ERR_WRONG_STATE, None), "painter");
    assert!(control::take().is_empty());

    tmf_plugins::set_map(Some(&map("von früher")));
    assert_eq!(comments().as_deref(), Some("von früher"));
    assert_eq!(unsafe { set(std::ptr::null()) }, ERR_INVALID_ARG);
    assert_eq!(unsafe { set(c"\xff\xfe".as_ptr()) }, ERR_INVALID_ARG, "not UTF-8");
    let long = format!("[TMVS:{}] ümlaut", "a".repeat(300));
    assert_eq!((ask(&long), ask("")), (OK, OK), "no length limit; empty clears");
    let queued = |c: &str| Command::SetMapComments { plugin: "mapcomments".into(), comments: c.into() };
    assert_eq!(control::take(), [queued(&long), queued("")]);

    let f = set as usize;
    let other = std::thread::spawn(move || {
        // SAFETY: the same export.
        let set: Set = unsafe { std::mem::transmute(f) };
        unsafe { set(c"x".as_ptr()) }
    });
    assert_eq!(other.join().unwrap(), ERR_WRONG_THREAD);
    assert!(control::take().is_empty());
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
}
