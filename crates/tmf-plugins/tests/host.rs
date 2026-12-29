//! The host with real plugin libraries built by build.rs: the example plugin, two plugins built against an older and
//! a newer header (size rule, spec 6.2) and one that crashes on purpose (spec 6.6). One test, because the host is a
//! process-wide singleton.

use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};
use tmf_plugins::abi::*;

fn lib_name(stem: &str) -> String {
    if cfg!(windows) { format!("{stem}.dll") } else if cfg!(target_os = "macos") { format!("lib{stem}.dylib") } else { format!("lib{stem}.so") }
}

fn install(plugins: &Path, id: &str, stem: &str, perms: &[&str], games: &str) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let built = PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib_name(stem));
    std::fs::copy(&built, dir.join(lib_name(stem))).unwrap_or_else(|e| panic!("{}: {e}", built.display()));
    let perms: Vec<String> = perms.iter().map(|p| format!("\"{p}\"")).collect();
    let json = format!(
        r#"{{"id":"{id}","name":"{id}","version":"1.0.0","kind":"native","abi":1,"games":["{games}"],
            "binaries":{{"windows-x64":"{stem}.dll","linux-x64":"lib{stem}.so","macos":"lib{stem}.dylib"}},"permissions":[{}]}}"#,
        perms.join(",")
    );
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

fn result_of(id: &str) -> String {
    let f: unsafe extern "C" fn() -> *const c_char = tmf_plugins::plugin_symbol(id, b"otmf_test_result\0").expect(id);
    unsafe { CStr::from_ptr(f()) }.to_string_lossy().into_owned()
}

fn input() -> tmf_plugins::FrameInput {
    tmf_plugins::FrameInput { width: 1920.0, height: 1080.0, monitor_height: 1080.0, dpi_scale: 1.0, dt: 1.0 / 60.0, focused: true, ..Default::default() }
}

fn config(data: &Path) -> tmf_plugins::Config {
    tmf_plugins::Config {
        data_dir: data.to_path_buf(),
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
    }
}

const CRASH_CHILD: &str = "OTMF_TEST_CRASH_CHILD";

/// Child half of the Linux crash test: without SEH the crash ends the process after the signal handler wrote the
/// marker (spec 6.6). Does nothing unless the parent set the variable.
#[test]
fn crash_child() {
    let Some(data) = std::env::var_os(CRASH_CHILD) else { return };
    let data = PathBuf::from(data);
    assert!(tmf_plugins::start(config(&data)));
    tmf_plugins::push_event(tmf_plugins::Event { kind: EVENT_CHECKPOINT, time_ms: 1, ..Default::default() });
    tmf_plugins::frame(&input());
    unreachable!("the crasher plugin should have ended this process");
}

/// Runs `crash_child` in its own process; afterwards `<data>/plugins/.crash` names the crasher.
#[cfg(not(windows))]
fn crash_in_child(plugins: &Path) {
    use std::os::unix::process::ExitStatusExt;
    let data = plugins.parent().unwrap().with_extension("child");
    let _ = std::fs::remove_dir_all(&data);
    install(&data.join("plugins"), "crasher", "otmf_crasher", &["read-game"], "opentmf");
    let st = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child", "--test-threads=1", "--nocapture"])
        .env(CRASH_CHILD, &data)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    const SIGSEGV: i32 = 11;
    assert_eq!(st.signal(), Some(SIGSEGV), "child ended by the plugin's SIGSEGV: {st:?}");
    let marker = std::fs::read_to_string(data.join("plugins").join(".crash")).unwrap();
    assert_eq!(marker.trim(), "crasher");
    std::fs::copy(data.join("plugins").join(".crash"), plugins.join(".crash")).unwrap();
}

#[test]
fn host_with_real_plugins() {
    // ABI mirror against the C compiler's view.
    let c = tmf_plugins::c_layout();
    let r = rust_layout();
    assert_eq!(c.len(), r.len(), "otmf_abi_layout length");
    for (i, (a, b)) in c.iter().zip(&r).enumerate() {
        if *b != u32::MAX {
            assert_eq!(a, b, "layout entry {i}");
        }
    }

    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-host-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let plugins = data.join("plugins");
    // The real example package as shipped in docs/.
    let ex = plugins.join("otmf-example");
    std::fs::create_dir_all(&ex).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/plugin-api/examples/native-example/plugin.json"), ex.join("plugin.json")).unwrap();
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib_name("otmf_example")), ex.join(lib_name("otmf_example"))).unwrap();
    install(&plugins, "sizerule-old", "otmf_sizerule_old", &["read-game"], "opentmf");
    install(&plugins, "sizerule-new", "otmf_sizerule_new", &["read-game"], "all");
    install(&plugins, "crasher", "otmf_crasher", &["read-game"], "opentmf");
    install(&plugins, "other-game", "otmf_crasher", &["read-game"], "forever");
    install(&plugins, "needs-newer", "otmf_crasher", &["read-game"], "opentmf");
    for (id, min) in [("needs-newer", "9.0.0"), ("sizerule-old", "0.0.0-test")] {
        let f = plugins.join(id).join("plugin.json");
        let j = std::fs::read_to_string(&f).unwrap().replacen('{', &format!("{{\"min_host\":\"{min}\","), 1);
        std::fs::write(f, j).unwrap();
    }

    // Without SEH a plugin crash ends the process; the next start leaves that plugin out.
    #[cfg(not(windows))]
    crash_in_child(&plugins);

    let ok = tmf_plugins::start(config(&data));
    assert!(ok, "host active with packages installed");
    let states = tmf_plugins::plugin_states();
    println!("{states:?}");
    let state = |id: &str| states.iter().find(|(i, _)| i == id).map(|(_, s)| s.clone()).unwrap();
    assert_eq!(state("otmf-example"), "On");
    assert_eq!(state("sizerule-old"), "On");
    assert_eq!(state("sizerule-new"), "On");
    if cfg!(windows) {
        assert_eq!(state("crasher"), "On");
    } else {
        assert_eq!(state("crasher"), "Failed(\"crashed during the last start; off for this start\")");
    }
    assert_eq!(state("needs-newer"), "Failed(\"needs OpenTMF 9.0.0\")");
    assert!(state("other-game").contains("opentmf"), "{}", state("other-game"));

    // A race: map, car state and a checkpoint.
    tmf_plugins::set_map(Some(&tmf_plugins::MapData { name: "A01-Race".into(), environment: "Stadium".into(), checkpoint_count: 3, ..Default::default() }));
    let car = OtmfCarState { flags: CAR_VALID | CAR_RUNNING, race_time_ms: 12340, speed_kmh: 312.0, gear: 5, checkpoints_passed: 1, ..Default::default() };
    tmf_plugins::set_game(tmf_plugins::GameView {
        state: STATE_SOLO_RACE,
        play_mode: MODE_SOLO,
        local_players: 1,
        followed: 0,
        cars: vec![car],
        checkpoint_times: vec![vec![12340]],
        ghosts: vec![tmf_plugins::GhostData { flags: GHOST_PERSONAL, finish_ms: 48690, name: "me".into(), source: "a/b.Replay.Gbx".into(), checkpoints: vec![1, 2], ..Default::default() }],
        ..Default::default()
    });
    tmf_plugins::push_event(tmf_plugins::Event { kind: EVENT_CHECKPOINT, time_ms: 12340, checkpoint_index: 0, speed_kmh: 312.0, ..Default::default() });
    tmf_plugins::frame(&input());
    assert_eq!(result_of("sizerule-old"), "ok", "older plugin header");
    assert_eq!(result_of("sizerule-new"), "ok", "newer plugin header");
    if cfg!(windows) {
        let states = tmf_plugins::plugin_states();
        let crashed = states.iter().find(|(i, _)| i == "crasher").unwrap().1.clone();
        assert!(crashed.contains("stopped after an error in on_event"), "{crashed}");
        let calls: unsafe extern "C" fn() -> i32 = tmf_plugins::plugin_symbol("crasher", b"otmf_test_calls\0").unwrap();
        let before = unsafe { calls() };
        tmf_plugins::push_event(tmf_plugins::Event { kind: EVENT_RESPAWN, ..Default::default() });
        tmf_plugins::frame(&input());
        assert_eq!(unsafe { calls() }, before, "no calls into a crashed plugin");
    }

    // The example's toast and speed widget make a frame with triangles (ImGui hides a new window for its first
    // frame and the toast fades in); the atlas comes as a texture.
    let drawn = (0..5).any(|_| tmf_plugins::frame(&input()).drawn);
    assert!(drawn, "toast and widget drawn");
    let mut verts = 0;
    let mut textures = std::collections::BTreeSet::new();
    tmf_plugins::for_each_draw_list(|v, _i, cmds| {
        verts += v.len() / 20;
        textures.extend(cmds.iter().filter(|c| c.elem_count > 0).map(|c| c.texture));
    });
    assert!(verts > 0);
    let ops = tmf_plugins::take_texture_ops();
    assert!(ops.iter().any(|o| matches!(o, tmf_plugins::TextureOp::Upload { id: 1, .. })), "font atlas uploaded");
    assert!(textures.contains(&1), "draws with the atlas: {textures:?}");

    // Menu key opens the plugin menu.
    tmf_plugins::input::allow_menu(false);
    assert!(!tmf_plugins::input::key("Insert", true, false, false, false, false), "not wanted: the key is the game's");
    assert!(!tmf_plugins::input::menu_open());
    tmf_plugins::input::key("Insert", false, false, false, false, false);
    tmf_plugins::input::allow_menu(true);
    assert!(tmf_plugins::input::key("Insert", true, false, false, false, false));
    let out = tmf_plugins::frame(&input());
    assert!(out.menu_open && out.drawn && out.own_cursor);
    assert!(tmf_plugins::input::key("Insert", true, false, false, false, false));
    let out = tmf_plugins::frame(&input());
    assert!(!out.menu_open);

    // Live toggle (example has LIVE_TOGGLE): paused, written to profile.json.
    tmf_plugins::set_plugin_enabled("otmf-example", false);
    tmf_plugins::frame(&input());
    let st = tmf_plugins::plugin_states();
    assert_eq!(st.iter().find(|(i, _)| i == "otmf-example").unwrap().1, "Paused");
    let profile = std::fs::read_to_string(plugins.join("profile.json")).unwrap();
    assert!(profile.contains("\"otmf-example\"") && profile.contains("false"), "{profile}");
    tmf_plugins::set_plugin_enabled("otmf-example", true);
    tmf_plugins::frame(&input());

    tmf_plugins::shutdown();
    let log = std::fs::read_to_string(data.join("logs").join("plugins-test.log")).unwrap();
    println!("{log}");
    assert!(log.contains("[otmf-example] init done, ImGui attached"), "example attached to the host context");
    assert!(log.contains("[otmf-example] checkpoint 0 at 12340 ms, 312 km/h"));
    assert!(log.contains("[otmf-example] shutdown"));
    let marker = std::fs::read_to_string(plugins.join(".crash")).unwrap_or_default();
    assert!(marker.is_empty(), "no crash marker after a clean run: {marker}");
}
