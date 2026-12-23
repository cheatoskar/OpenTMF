//! Shader packages in the host (docs/PLUGIN-API.md 8): a working one runs and reaches the renderer list, a broken one
//! fails at load, a pack the renderer refuses is switched off. One test, because the host is a process-wide singleton.

use std::ffi::{c_char, CStr};
use std::path::Path;
use tmf_plugins::abi::*;

const WGSL: &str = "@group(1) @binding(0) var scene_tex: texture_2d<f32>;
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSampleLevel(scene_tex, samp, in.uv, 0.0) * params.Gain;
}
";

fn install(plugins: &Path, id: &str, wgsl: &str) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(dir.join("looks")).unwrap();
    std::fs::write(dir.join("grade.wgsl"), wgsl).unwrap();
    std::fs::write(dir.join("looks/soft.ini"), "[Info]\nDescription=soft\n[Look]\nGain=0.5\n").unwrap();
    std::fs::write(dir.join("looks/soft-low.ini"), "[Look]\nGain=0.25\n").unwrap();
    let json = format!(
        r#"{{"id":"{id}","name":"{id}","version":"1.0.0","kind":"shader","abi":1,"games":["opentmf"],"permissions":["shader"],
        "shader":{{"slot":"after-scene","passes":[{{"name":"grade","shader":"grade.wgsl","inputs":["scene"],"output":"scene"}}],
        "params":[{{"name":"Gain","type":"float","default":1,"min":0,"max":2}}],
        "looks":{{"default":"soft","levels":["low","medium"]}}}}}}"#
    );
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

/// A native package with a shader section (spec 8.4) whose library calls shader_set_look / shader_get_look.
fn install_hybrid(plugins: &Path) {
    let dir = plugins.join("hybrid");
    std::fs::create_dir_all(dir.join("looks")).unwrap();
    let lib = if cfg!(windows) { "otmf_shaderlook.dll" } else if cfg!(target_os = "macos") { "libotmf_shaderlook.dylib" } else { "libotmf_shaderlook.so" };
    std::fs::copy(std::path::PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib), dir.join(lib)).unwrap();
    std::fs::write(dir.join("grade.wgsl"), WGSL).unwrap();
    for (file, gain) in [("day-low", 0.1), ("day-medium", 0.2), ("night-low", 0.3), ("night-medium", 0.4), ("vivid-low", 0.5), ("vivid-medium", 0.6)] {
        std::fs::write(dir.join(format!("looks/{file}.ini")), format!("[Look]\nGain={gain}\n")).unwrap();
    }
    let json = r#"{"id":"hybrid","name":"hybrid","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],"permissions":["shader"],
        "binaries":{"windows-x64":"otmf_shaderlook.dll","linux-x64":"libotmf_shaderlook.so","macos":"libotmf_shaderlook.dylib"},
        "shader":{"slot":"after-scene","passes":[{"name":"grade","shader":"grade.wgsl","inputs":["scene"],"output":"scene"}],
        "params":[{"name":"Gain","type":"float","default":1,"min":0,"max":2}],
        "looks":{"default":"day","per_mood":{"Night":"night"},"levels":["low","medium"]}}}"#;
    std::fs::write(dir.join("plugin.json"), json).unwrap();
}

type SetLook = unsafe extern "C" fn(*const c_char, *const c_char) -> i32;
type GetLook = unsafe extern "C" fn(*mut c_char, usize, *mut c_char, usize, *mut i32) -> i32;

fn get_look(f: GetLook, look_size: usize) -> (i32, String, String, i32) {
    let mut look = [0 as c_char; 64];
    let mut level = [0 as c_char; 64];
    let mut auto = -1;
    let r = unsafe { f(look.as_mut_ptr(), look_size, level.as_mut_ptr(), level.len(), &mut auto) };
    let s = |b: &[c_char]| unsafe { CStr::from_ptr(b.as_ptr()) }.to_string_lossy().into_owned();
    (r, s(&look), s(&level), auto)
}

fn gain_of(id: &str) -> Option<tmf_plugins::shader::tmf_shaderpack::Value> {
    let h = tmf_plugins::shader::take_update().unwrap_or_default();
    h.iter().find(|(p, _)| p.id == id).and_then(|(p, st)| p.get(st, "Gain"))
}

/// The C path of ABI 1.1 through a real plugin library.
fn hybrid_look_calls() {
    use tmf_plugins::shader::tmf_shaderpack::Value::Float;
    let set: SetLook = tmf_plugins::plugin_symbol("hybrid", b"otmf_test_set_look\0").expect("hybrid loaded");
    let get: GetLook = tmf_plugins::plugin_symbol("hybrid", b"otmf_test_get_look\0").unwrap();
    assert_eq!(get_look(get, 64), (OK, "day".into(), "medium".into(), 1), "auto at load");

    assert_eq!(unsafe { set(c"vivid".as_ptr(), c"low".as_ptr()) }, OK);
    assert_eq!(get_look(get, 64), (OK, "vivid".into(), "low".into(), 0));
    assert_eq!(gain_of("hybrid"), Some(Float(0.5)));
    assert_eq!(unsafe { set(c"nope".as_ptr(), std::ptr::null()) }, ERR_INVALID_ARG);
    assert_eq!(unsafe { set(c"vivid".as_ptr(), c"extreme".as_ptr()) }, ERR_INVALID_ARG);
    assert_eq!(get_look(get, 64), (OK, "vivid".into(), "low".into(), 0), "unchanged after the errors");
    assert_eq!(get_look(get, 3).1, "vi", "cut like get_string");
    let r = unsafe { get(std::ptr::null_mut(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut()) };
    assert_eq!(r, OK, "all out pointers NULL");

    assert_eq!(unsafe { set(std::ptr::null(), std::ptr::null()) }, OK);
    assert_eq!(get_look(get, 64), (OK, "day".into(), "low".into(), 1), "back to auto, level kept");
    assert_eq!(gain_of("hybrid"), Some(Float(0.1)));
    tmf_plugins::shader::set_mood(3);
    assert_eq!(get_look(get, 64), (OK, "night".into(), "low".into(), 1), "auto follows the mood");
    assert_eq!(gain_of("hybrid"), Some(Float(0.3)));
}

#[test]
fn shader_packages() {
    let data = std::env::temp_dir().join(format!("otmf-shader-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let plugins = data.join("plugins");
    install(&plugins, "good", WGSL);
    install(&plugins, "broken", "fn nope( {");
    install_hybrid(&plugins);
    std::fs::create_dir_all(plugins.join("settings")).unwrap();
    std::fs::write(plugins.join("settings/good.json"), r#"{"shader.level":"low"}"#).unwrap();

    let ok = tmf_plugins::start(tmf_plugins::Config {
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
    });
    assert!(ok);
    let states = tmf_plugins::plugin_states();
    let state = |id: &str| states.iter().find(|(i, _)| i == id).map(|(_, s)| s.clone()).unwrap();
    assert_eq!(state("good"), "On");
    assert!(state("broken").starts_with("Failed"), "{}", state("broken"));
    assert_eq!(state("hybrid"), "On");

    let list = tmf_plugins::shader::take_update().expect("first list");
    assert_eq!(list.len(), 2);
    let (pack, st) = list.iter().find(|(p, _)| p.id == "good").expect("good in the list");
    assert_eq!(pack.get(st, "Gain"), Some(tmf_plugins::shader::tmf_shaderpack::Value::Float(0.25)), "level file from the settings");
    assert!(tmf_plugins::shader::take_update().is_none(), "unchanged");

    hybrid_look_calls();

    tmf_plugins::shader::report_failed("good", "pipeline refused");
    let states = tmf_plugins::plugin_states();
    assert!(states.iter().any(|(i, s)| i == "good" && s.starts_with("Failed")), "{states:?}");
    let left = tmf_plugins::shader::take_update().expect("list changed");
    assert_eq!(left.iter().map(|(p, _)| p.id.as_str()).collect::<Vec<_>>(), ["hybrid"]);
    tmf_plugins::shutdown();
    let saved = std::fs::read_to_string(plugins.join("settings/hybrid.json")).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!((saved["shader.look"].as_str(), saved["shader.level"].as_str()), (Some(""), Some("low")), "auto stored as \"\"");
    let _ = std::fs::remove_dir_all(&data);
}
