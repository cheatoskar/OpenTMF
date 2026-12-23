//! `shader_host_key_known` and `get_mod_packs` (ABI 1.1) through a real plugin library, with the test in the client's
//! place. One test, because the host is a process-wide singleton.

use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};
use tmf_plugins::abi::*;
use tmf_plugins::mods::{set_lister, ModFile};

fn install(plugins: &Path, id: &str, perms: &str) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let lib = if cfg!(windows) { "otmf_modlist.dll" } else if cfg!(target_os = "macos") { "libotmf_modlist.dylib" } else { "libotmf_modlist.so" };
    // An own file per plugin: the same library would be loaded once.
    let own = format!("{id}-{lib}");
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib), dir.join(&own)).unwrap();
    let json = format!(
        r#"{{"id":"{id}","name":"Mod list","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],"permissions":[{perms}],
        "binaries":{{"windows-x64":"{own}","linux-x64":"{own}","macos":"{own}"}}}}"#
    );
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

type Known = unsafe extern "C" fn(*const c_char) -> i32;
type Mods = unsafe extern "C" fn(i32) -> *const c_char;

#[test]
fn host_keys_and_mod_packs() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-modlist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    install(&data.join("plugins"), "modlist", r#""shader""#);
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
    assert_eq!(tmf_plugins::plugin_states(), [("modlist".to_string(), "On".to_string())]);

    let known: Known = tmf_plugins::plugin_symbol("modlist", b"otmf_test_known\0").unwrap();
    let ask = |k: &CStr| unsafe { known(k.as_ptr()) };
    for k in [c"tmvs.NeonLight", c"tmvs.FogDensity", c"improved.ao"] {
        assert_eq!(ask(k), 1, "{k:?}");
    }
    for k in [c"NeonLight", c"tmvs.", c"tmvs.neonlight", c"tmvs.NoSuchKey", c"", c"\xff"] {
        assert_eq!(ask(k), 0, "{k:?}");
    }
    assert_eq!(unsafe { known(std::ptr::null()) }, 0);

    let mods: Mods = tmf_plugins::plugin_symbol("modlist", b"otmf_test_mods\0").unwrap();
    let text = |cap| unsafe { CStr::from_ptr(mods(cap)) }.to_str().unwrap().to_string();
    assert_eq!(text(8), "0", "no client");
    set_lister(|| {
        let m = |environment, file: &str| ModFile { environment, file: file.into(), path: format!("X:/{environment}/{file}") };
        vec![m("Stadium", "a.zip"), m("Stadium", "\u{fc}.zip"), m("Speed", "c.zip")]
    });
    assert_eq!(text(0), "3", "the count alone");
    assert_eq!(text(2), "3|Stadium,a.zip,X:/Stadium/a.zip|Stadium,\u{fc}.zip,X:/Stadium/\u{fc}.zip");
    assert_eq!(text(8), "3|Stadium,a.zip,X:/Stadium/a.zip|Stadium,\u{fc}.zip,X:/Stadium/\u{fc}.zip|Speed,c.zip,X:/Speed/c.zip");
    assert_eq!(text(-1), "3");
    let other = std::thread::spawn(move || unsafe { CStr::from_ptr(mods(8)) }.to_str().unwrap().to_string());
    assert_eq!(other.join().unwrap(), "0", "main thread only");
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
}
