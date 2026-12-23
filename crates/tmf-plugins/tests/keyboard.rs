//! `capture_keyboard` (ABI 1.1, docs/PLUGIN-API.md 5.2) with two real plugin libraries: one with its own ImGui window
//! as TMVS has, one that only holds the keyboard. Own process, because the host is a process-wide singleton. The end
//! releases the keyboard by crash (Windows) or `disable_self`; each needs a fresh host, so the second one runs in a
//! child process.

use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};
use tmf_plugins::abi::*;
use tmf_plugins::input;

fn install(plugins: &Path, id: &str, perms: &str) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let lib = if cfg!(windows) { format!("otmf_{id}.dll") } else if cfg!(target_os = "macos") { format!("libotmf_{id}.dylib") } else { format!("libotmf_{id}.so") };
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(&lib), dir.join(&lib)).unwrap();
    let json = format!(
        r#"{{"id":"{id}","name":"{id}","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],
            "binaries":{{"windows-x64":"otmf_{id}.dll","linux-x64":"libotmf_{id}.so","macos":"libotmf_{id}.dylib"}},"permissions":[{perms}]}}"#
    );
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

fn start(name: &str, holder_perms: &str) -> PathBuf {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-keys-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let plugins = data.join("plugins");
    install(&plugins, "keywindow", r#""ui""#);
    install(&plugins, "keyholder", holder_perms);
    // No start-up toasts or widgets: frames run only for the overlay and the capture.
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
    for (id, st) in tmf_plugins::plugin_states() {
        assert_eq!(st, "On", "{id}");
    }
    tmf_plugins::set_game(tmf_plugins::GameView { state: STATE_SOLO_RACE, play_mode: MODE_SOLO, local_players: 1, ..Default::default() });
    data
}

fn frame() -> tmf_plugins::FrameOutput {
    let i = tmf_plugins::FrameInput { width: 1280.0, height: 720.0, monitor_height: 1080.0, dpi_scale: 1.0, dt: 1.0 / 60.0, focused: true, driving: true, ..Default::default() };
    tmf_plugins::frame(&i)
}

fn window() -> String {
    let f: unsafe extern "C" fn() -> *const c_char = tmf_plugins::plugin_symbol("keywindow", b"otmf_test_result\0").unwrap();
    unsafe { CStr::from_ptr(f()) }.to_string_lossy().into_owned()
}

fn hold(on: i32) -> i32 {
    let f: unsafe extern "C" fn(i32) -> i32 = tmf_plugins::plugin_symbol("keyholder", b"otmf_test_capture\0").unwrap();
    unsafe { f(on) }
}

fn press(name: &str) -> bool {
    input::key(name, true, false, false, false, false)
}

fn release(name: &str) -> bool {
    input::key(name, false, false, false, false, false)
}

fn event(kind: u32) {
    tmf_plugins::push_event(tmf_plugins::Event { kind, time_ms: 1, ..Default::default() });
    frame();
}

#[test]
fn capture_keyboard() {
    let data = start("main", r#""ui","read-game""#);
    let out = frame();
    assert!(!out.own_cursor && !input::captured());
    assert!(!press("LeftArrow") && !release("LeftArrow"), "nothing held: the game keeps its keys");
    frame();
    assert!(window().contains("left=0"), "{}", window());

    // F8 opens the window; the pointer shows although a race runs.
    assert!(press("F8"));
    assert!(!release("F8"));
    let out = frame();
    assert!(out.own_cursor && out.drawn && input::captured());
    assert!(!out.wants_keys, "no field has the focus");
    frame();
    assert!(window().contains("open=1 f8=1") && window().contains("cursor=1"), "{}", window());

    // Without a focused field ImGui sees the keys and the game keeps driving.
    assert!(!press("LeftArrow"), "steering goes on");
    frame();
    assert!(window().contains("left=1"), "{}", window());
    assert!(press("M"), "a letter hotkey fires");

    // With a focused text field: letters are text, F keys stay hotkeys, the game sees no press. The arrow held since
    // before is released to the game, so the car does not keep steering.
    let focus: unsafe extern "C" fn() = tmf_plugins::plugin_symbol("keywindow", b"otmf_test_focus\0").unwrap();
    unsafe { focus() };
    for _ in 0..3 {
        frame();
    }
    assert!(input::wants_text());
    assert!(!release("LeftArrow"), "release of a press the game had");
    assert!(press("M") && input::text("m") && release("M"));
    frame();
    frame();
    assert!(window().contains(" m=1 ") && window().ends_with("text=m"), "{}", window());
    assert!(press("Insert"), "the menu key is no F key: it goes to the field");
    assert!(!frame().menu_open);
    release("Insert");
    assert!(press("F8"));
    frame();
    assert!(window().contains("open=0 f8=2") && !input::captured(), "{}", window());

    // The field's focus ends one frame after its window.
    frame();
    assert!(!input::wants_text());

    // Esc goes to ImGui only, although the plugin gives the keyboard back before the release.
    press("F8");
    frame();
    frame();
    assert!(press("Escape"));
    frame();
    assert!(window().contains("open=0") && window().contains("esc=1") && !input::captured(), "{}", window());
    assert!(input::key("Escape", true, false, false, false, true), "auto-repeat of that press");
    assert!(release("Escape"), "its release");
    assert!(!frame().own_cursor);
    assert!(!press("Escape") && !release("Escape"), "the next Esc is the game's");

    // Again: the release reached ImGui, so a new press counts.
    press("F8");
    frame();
    frame();
    press("Escape");
    frame();
    release("Escape");
    frame();
    assert!(window().contains("esc=2"), "{}", window());

    // Two holders: one letting go does not free the other's.
    press("F8");
    assert_eq!(hold(1), OK);
    assert_eq!(hold(1), OK);
    press("F8");
    assert!(input::captured() && frame().own_cursor);
    assert_eq!(hold(0), OK);
    assert!(!input::captured());
    frame();
    assert!(!frame().own_cursor);

    // Switching a holder off frees it; switching it on again does not bring it back.
    press("F8");
    assert!(input::captured());
    tmf_plugins::set_plugin_enabled("keywindow", false);
    frame();
    assert!(!input::captured());
    tmf_plugins::set_plugin_enabled("keywindow", true);
    frame();
    assert!(!input::captured());

    event(EVENT_MAP_LOADED);
    assert!(input::captured());
    // Off Windows a plugin crash ends the process.
    event(if cfg!(windows) { EVENT_CHECKPOINT } else { EVENT_RESPAWN });
    assert!(!input::captured(), "freed after the error");
    assert!(!frame().own_cursor);
    let st = tmf_plugins::plugin_states();
    assert!(st.iter().any(|(i, s)| i == "keyholder" && s.starts_with("Failed")), "{st:?}");
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
}

const CHILD: &str = "OTMF_TEST_KEYS_CHILD";

#[test]
fn child() {
    match std::env::var(CHILD).as_deref() {
        Ok("disable") => {
            let data = start("disable", r#""ui","read-game""#);
            event(EVENT_MAP_LOADED);
            assert!(input::captured());
            event(EVENT_RESPAWN);
            assert!(!input::captured());
            frame();
            let st = tmf_plugins::plugin_states();
            assert!(st.iter().any(|(i, s)| i == "keyholder" && s.contains("gave up on purpose")), "{st:?}");
            // Leaving the game frees it as well.
            press("F8");
            assert!(input::captured());
            tmf_plugins::shutdown();
            assert!(!input::captured());
            let _ = std::fs::remove_dir_all(&data);
        }
        Ok("permission") => {
            let data = start("permission", r#""read-game""#);
            assert_eq!(hold(1), ERR_PERMISSION);
            assert!(!input::captured());
            tmf_plugins::shutdown();
            let _ = std::fs::remove_dir_all(&data);
        }
        _ => {}
    }
}

#[test]
fn capture_keyboard_in_fresh_hosts() {
    for case in ["disable", "permission"] {
        let o = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child", "--test-threads=1", "--nocapture"])
            .env(CHILD, case)
            .output()
            .unwrap();
        assert!(o.status.success(), "{case}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    }
}
