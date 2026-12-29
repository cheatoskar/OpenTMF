//! Packages the launcher installs, updates and switches on while the game runs. Own process: the host is a singleton.

use std::path::{Path, PathBuf};
use tmf_plugins::packages;

fn frame() {
    let i = tmf_plugins::FrameInput { width: 1280.0, height: 720.0, monitor_height: 1080.0, dpi_scale: 1.0, dt: 1.0 / 60.0, focused: true, ..Default::default() };
    tmf_plugins::frame(&i);
}

const LIB: &str = if cfg!(windows) { "otmf_glasswindow.dll" } else if cfg!(target_os = "macos") { "libotmf_glasswindow.dylib" } else { "libotmf_glasswindow.so" };

fn put(dir: &Path, id: &str, version: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(LIB), dir.join(LIB)).unwrap();
    let json = format!(
        r#"{{"id":"{id}","name":"Glass window","version":"{version}","kind":"native","abi":1,"games":["opentmf"],"permissions":["ui","network"],
        "network":{{"hosts":["a.example"]}},"binaries":{{"windows-x64":"{LIB}","linux-x64":"{LIB}","macos":"{LIB}"}}}}"#
    );
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

#[test]
fn packages_come_while_the_game_runs() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let dir = data.join("plugins");
    std::fs::create_dir_all(&dir).unwrap();
    let config = || tmf_plugins::Config {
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
    };
    // An update that waited is in place before anything is read.
    put(&dir.join("other"), "other", "1.0.0");
    put(&dir.join(".update-other"), "other", "1.1.0");
    std::fs::write(dir.join("profile.json"), r#"{"format":1,"plugins":[{"id":"other","enabled":false}]}"#).unwrap();
    assert!(tmf_plugins::start(config()));
    let list = || packages::installed().into_iter().map(|p| (p.id, p.version, p.on)).collect::<Vec<_>>();
    assert_eq!(list(), [("other".into(), "1.1.0".into(), false)]);
    frame();
    assert!(packages::take_new().is_empty());

    // The launcher's order: the profile says off, then the complete folder appears.
    let profile = |other: bool, glass: bool| {
        let text = format!(r#"{{"format":1,"plugins":[{{"id":"other","enabled":{other}}},{{"id":"glasswindow","enabled":{glass}}}]}}"#);
        std::fs::write(dir.join(".profile.tmp"), text).unwrap();
        std::fs::rename(dir.join(".profile.tmp"), dir.join("profile.json")).unwrap();
    };
    put(&dir.join(".staging-glasswindow"), "glasswindow", "1.0.0");
    profile(false, false);
    packages::look(true);
    assert_eq!(list().len(), 1, "not while it is unpacked");
    std::fs::rename(dir.join(".staging-glasswindow"), dir.join("glasswindow")).unwrap();
    packages::look(true);
    assert_eq!(list(), [("glasswindow".into(), "1.0.0".into(), false), ("other".into(), "1.1.0".into(), false)]);
    assert_eq!(packages::take_new(), ["glasswindow"]);
    let p = packages::installed().remove(0);
    assert!(p.ask && !p.restart && tmf_plugins::plugin_states()[0].1 == "Off", "new ones start off, whatever their manifest says");
    let r = packages::rights("glasswindow").unwrap();
    assert!(r.native && r.permissions == ["ui", "network"] && r.hosts == ["a.example"]);

    // One that never ran follows its folder.
    put(&dir.join(".staging-other"), "other", "1.2.0");
    std::fs::rename(dir.join("other"), dir.join(".previous-other2")).unwrap();
    std::fs::rename(dir.join(".staging-other"), dir.join("other")).unwrap();
    packages::look(true);
    assert_eq!(list()[1], ("other".into(), "1.2.0".into(), false));

    tmf_plugins::set_plugin_enabled("glasswindow", true);
    frame();
    let runs = |id: &str| tmf_plugins::plugin_states().iter().any(|(i, s)| i == id && s == "On");
    assert!(runs("glasswindow"), "{:?}", tmf_plugins::plugin_states());
    assert!(!packages::installed()[0].ask, "asked once");

    // An update of the loaded one waits, and it runs on.
    put(&dir.join(".update-glasswindow"), "glasswindow", "2.0.0");
    packages::look(true);
    frame();
    let p = packages::installed().remove(0);
    assert_eq!((p.version.as_str(), p.waiting.as_str(), p.on), ("1.0.0", "2.0.0", true));
    assert!(runs("glasswindow") && packages::take_new() == ["other"]);
    // Neither the launcher nor a second game swaps it now.
    assert!(tmf_update::packages::install_waiting(&dir).is_empty() && dir.join(".update-glasswindow").is_dir());

    // Gone from the disk: only one that never ran leaves the list.
    std::fs::rename(dir.join("other"), dir.join(".previous-other3")).unwrap();
    packages::look(true);
    assert_eq!(list().len(), 1);
    assert!(runs("glasswindow"));
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn a_folder_without_packages_has_none() {
    assert!(!packages::any_in(Path::new(env!("CARGO_TARGET_TMPDIR"))));
}
