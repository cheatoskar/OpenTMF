use super::*;
use std::path::Path;

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tmf-shaderpack-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("passes")).unwrap();
    std::fs::create_dir_all(d.join("looks")).unwrap();
    std::fs::create_dir_all(d.join("luts")).unwrap();
    d
}

const GRADE: &str = r#"
@group(1) @binding(0) var scene_tex: texture_2d<f32>;
@group(1) @binding(1) var lut_tex: texture_3d<f32>;
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var c = textureSampleLevel(scene_tex, samp, in.uv, 0.0).rgb * params.Gain;
    if (params.Lut >= 0 && params.On != 0) { c = textureSampleLevel(lut_tex, samp, c, 0.0).rgb; }
    return vec4<f32>(c * params.Tint.rgb * linear_depth(0.5) * view_ray(in.uv).z * frame.mode.x, 1.0);
}
@fragment
fn fs_other(in: VsOut) -> @location(0) vec4<f32> { return vec4<f32>(0.0); }
"#;

const CUBE: &str = "TITLE \"x\"\nLUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";

fn manifest(passes: &str) -> String {
    format!(
        r#"{{"id":"t","name":"T","version":"1.0.0","kind":"shader","abi":1,"games":["opentmf"],"permissions":["shader"],
        "shader":{{"slot":"hdr","targets":[{{"name":"a","scale":0.5}},{{"name":"st","format":"r32float","persistent":true}}],
        "luts":[{{"name":"n","file":"luts/n.cube"}}],
        "passes":{passes},
        "params":[{{"name":"Gain","type":"float","default":1.5,"min":0,"max":2,"host":"improved.ao"}},
                  {{"name":"On","type":"bool","default":true}},
                  {{"name":"Tint","type":"color","default":[1,0.5,0.25]}},
                  {{"name":"Lut","type":"lut","default":-1}},
                  {{"name":"Mode","type":"enum","options":["a","b"],"default":5}}],
        "looks":{{"default":"day","per_mood":{{"Night":"night"}},"levels":["low","medium","high"]}}}}}}"#
    )
}

fn write(d: &Path, passes: &str, wgsl: &str) {
    std::fs::write(d.join("plugin.json"), manifest(passes)).unwrap();
    std::fs::write(d.join("passes/g.wgsl"), wgsl).unwrap();
    std::fs::write(d.join("luts/n.cube"), CUBE).unwrap();
}

const PASSES: &str = r#"[{"name":"late","shader":"passes/g.wgsl","inputs":["scene","lut:@Lut"],"output":"scene","slot":"after-scene"},
    {"name":"one","shader":"passes/g.wgsl","inputs":["scene","lut:n"],"output":"a","enabled_by":"On"},
    {"name":"two","shader":"passes/g.wgsl","entry":"fs_other","inputs":["a","st"],"output":"scene"}]"#;

#[test]
fn loads_orders_and_lays_out() {
    let d = scratch("load");
    write(&d, PASSES, GRADE);
    let p = Pack::load(&d, None).unwrap();
    assert_eq!(p.modules.len(), 1, "one module for one file");
    let names: Vec<_> = p.passes.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, ["one", "two", "late"], "hdr first, manifest order inside a slot");
    assert_eq!(p.passes[2].inputs, [Input::Scene, Input::LutParam(3)]);
    assert_eq!(p.passes[1].inputs, [Input::Target(0), Input::Target(1)], "persistent target readable before written");
    assert!(p.needs_depth == false && p.has_slot(Slot::Hdr) && p.has_slot(Slot::AfterScene));
    // Gain f32 @0, On i32 @4, Tint vec4 @16, Lut i32 @32, Mode i32 @36, size 48.
    let off: Vec<u32> = p.params.iter().map(|x| x.offset).collect();
    assert_eq!(off, [0, 4, 16, 32, 36]);
    assert_eq!(p.uniform_size, 48);
    assert_eq!(p.targets[0].size(2561, 1441), (1281, 721), "rounded up");
    assert_eq!(p.targets[1].size(2560, 1440), (1, 1));
    let st = p.default_state();
    assert_eq!(st.values[4], Value::Int(1), "enum default clamped");
    let u = p.uniform(&st);
    assert_eq!(f32::from_le_bytes(u[0..4].try_into().unwrap()), 1.5);
    assert_eq!(i32::from_le_bytes(u[4..8].try_into().unwrap()), 1);
    assert_eq!(f32::from_le_bytes(u[20..24].try_into().unwrap()), 0.5);
    assert_eq!(f32::from_le_bytes(u[28..32].try_into().unwrap()), 1.0, "colour alpha defaults to 1");
    assert_eq!(i32::from_le_bytes(u[32..36].try_into().unwrap()), -1);
    assert_eq!(p.host_params(&st).ao, Some(1.5));
}

#[test]
fn values_clamp_and_check_types() {
    let d = scratch("values");
    write(&d, PASSES, GRADE);
    let p = Pack::load(&d, None).unwrap();
    let mut st = p.default_state();
    p.set_float(&mut st, "Gain", 9.0).unwrap();
    assert_eq!(p.get(&st, "Gain"), Some(Value::Float(2.0)));
    assert_eq!(p.set_int(&mut st, "Gain", 1), Err(SetError::WrongType));
    assert_eq!(p.set_float(&mut st, "Nope", 1.0), Err(SetError::NoSuchParam));
    p.set_int(&mut st, "Lut", 7).unwrap();
    assert_eq!(p.get(&st, "Lut"), Some(Value::Int(0)), "lut index clamped to the list");
    assert_eq!(p.lut_choice(&st, Input::LutParam(3)), Some(0));
    p.set_int(&mut st, "Lut", -1).unwrap();
    assert_eq!(p.lut_choice(&st, Input::LutParam(3)), None);
    assert!(p.pass_enabled(&st, 0));
    p.set_int(&mut st, "On", 0).unwrap();
    assert!(!p.pass_enabled(&st, 0), "enabled_by");
    st.pass_off[1] = true;
    assert!(!p.pass_enabled(&st, 1));
}

#[test]
fn looks_levels_and_moods() {
    let d = scratch("looks");
    write(&d, PASSES, GRADE);
    std::fs::write(d.join("looks/day.ini"), "[Info]\nDescription=Day\n[Preset]\nGain=0.5\nTint=0.1,0.2,0.3\nUnknownKey=1\n").unwrap();
    std::fs::write(d.join("looks/day-high.ini"), "[Preset]\nGain=1.9\nOn=false\n").unwrap();
    let user = d.join("user");
    std::fs::create_dir_all(user.join("looks")).unwrap();
    std::fs::create_dir_all(user.join("luts")).unwrap();
    std::fs::write(user.join("looks/mine.ini"), "Gain=0.25\n").unwrap();
    std::fs::write(user.join("luts/warm.cube"), CUBE).unwrap();
    let p = Pack::load(&d, Some(&user)).unwrap();
    assert_eq!(p.luts.len(), 2, "pack LUT, then the player's");
    assert_eq!(p.luts[1].name, "warm");
    assert_eq!(p.look_names(), ["day", "day-high", "mine"]);
    assert_eq!(p.mood_look(3), Some("night"));
    assert_eq!(p.mood_look(1), Some("day"));
    let mut st = p.default_state();
    let unknown = p.load_look(&mut st, &p.look_path("day", Some("medium")).unwrap()).unwrap();
    assert_eq!(unknown, ["UnknownKey"]);
    assert_eq!(p.get(&st, "Gain"), Some(Value::Float(0.5)));
    assert_eq!(p.get(&st, "Tint"), Some(Value::Vec4([0.1, 0.2, 0.3, 1.0])));
    p.load_look(&mut st, &p.look_path("day", Some("HIGH")).unwrap()).unwrap();
    assert_eq!(p.get(&st, "Gain"), Some(Value::Float(1.9)));
    assert_eq!(p.get(&st, "On"), Some(Value::Int(0)));
    assert!(p.look_path("mine", None).is_some());
    assert!(p.look_path("../plugin", None).is_none());
    assert_eq!(parse_look("[Info]\nDescription=x y\n").description, "x y");
}

#[test]
fn rejects_what_packs_may_not_do() {
    let d = scratch("reject");
    let bad = [
        ("storage", "@group(1) @binding(0) var<storage, read_write> s: array<f32>;\n@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32> { s[0] = 1.0; return vec4<f32>(0.0); }"),
        ("group", "@group(2) @binding(0) var t: texture_2d<f32>;\n@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32> { return textureLoad(t, vec2<i32>(0), 0); }"),
        ("syntax", "@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32> { return vec4<f32>(0.0) }"),
        ("storage-tex", "@group(1) @binding(0) var t: texture_storage_2d<rgba8unorm, write>;\n@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32> { textureStore(t, vec2<i32>(0), vec4<f32>(0.0)); return vec4<f32>(0.0); }"),
    ];
    let passes = r#"[{"name":"p","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene"}]"#;
    for (what, src) in bad {
        write(&d, passes, src);
        assert!(Pack::load(&d, None).is_err(), "{what} accepted");
    }
    let err = {
        write(&d, passes, "\n\n@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32> { return nope; }");
        Pack::load(&d, None).unwrap_err()
    };
    assert!(err.contains(":3:"), "line numbers of the pack's file: {err}");
    // A target read before any pass writes it.
    write(&d, r#"[{"name":"p","shader":"passes/g.wgsl","inputs":["a"],"output":"scene"}]"#, GRADE);
    assert!(Pack::load(&d, None).unwrap_err().contains("read before"));
    // Missing entry point.
    write(&d, r#"[{"name":"p","shader":"passes/g.wgsl","entry":"fs_x","inputs":[],"output":"scene"}]"#, GRADE);
    assert!(Pack::load(&d, None).unwrap_err().contains("fs_x"));
    // Paths outside the package.
    write(&d, r#"[{"name":"p","shader":"../g.wgsl","inputs":[],"output":"scene"}]"#, GRADE);
    assert!(Pack::load(&d, None).is_err());
    // bloom and focus only in hdr.
    write(&d, r#"[{"name":"p","shader":"passes/g.wgsl","inputs":["focus"],"output":"scene","slot":"after-scene"}]"#, GRADE);
    assert!(Pack::load(&d, None).unwrap_err().contains("hdr slot"));
    write(&d, r#"[{"name":"p","shader":"passes/g.wgsl","inputs":["bloom"],"output":"scene","slot":"after-scene"}]"#, GRADE);
    assert!(Pack::load(&d, None).is_err());
}

#[test]
fn persistent_only_tiny_r32float() {
    let d = scratch("persist");
    write(&d, PASSES, GRADE);
    let text = std::fs::read_to_string(d.join("plugin.json")).unwrap().replace(r#""format":"r32float","persistent""#, r#""format":"rgba16float","persistent""#);
    std::fs::write(d.join("plugin.json"), text).unwrap();
    assert!(Pack::load(&d, None).unwrap_err().contains("persistent"));
}

#[test]
fn cube_rules() {
    let l = parse_cube(CUBE).unwrap();
    assert_eq!(l.size, 2);
    assert_eq!(&l.rgba[4..8], &[1.0, 0.0, 0.0, 1.0], "red fastest");
    assert!(parse_cube("LUT_3D_SIZE 1\n0 0 0\n").is_err());
    assert!(parse_cube("LUT_3D_SIZE 2\nDOMAIN_MAX 2 2 2\n").is_err());
    assert!(parse_cube("LUT_3D_SIZE 2\n0 0 0\n").is_err());
    assert!(parse_cube("LUT_1D_SIZE 4\n").is_err());
}

/// The TMVS side's package (`TMF_TMVS_LOOK=<.../opentmf/tmvs-look>`).
#[test]
#[ignore]
fn tmvs_look_loads() {
    let dir = PathBuf::from(std::env::var("TMF_TMVS_LOOK").expect("TMF_TMVS_LOOK"));
    let p = Pack::load(&dir, None).unwrap();
    assert_eq!(p.passes.len(), 18);
    assert!(p.needs_depth);
    assert_eq!(p.passes.last().unwrap().name, "sharpen");
    let st = p.default_state();
    let h = p.host_params(&st);
    assert_eq!((h.shafts, h.shaft_decay, h.ao), (Some(0.9), Some(0.9), Some(0.9)));
    for look in p.look_names() {
        let mut s = p.default_state();
        let unknown = p.load_look(&mut s, &p.look_path(&look, None).unwrap()).unwrap();
        assert!(unknown.is_empty(), "{look}: {unknown:?}");
    }
    for w in &p.warnings {
        println!("warning: {w}");
    }
}

#[test]
fn tmvs_host_keys() {
    assert_eq!(TMVS_KEYS.len(), TMVS_COUNT);
    for (i, k) in TMVS_KEYS.iter().enumerate() {
        assert!(TMVS_KEYS[..i].iter().all(|o| o.key != k.key), "{} twice", k.key);
        assert!(k.min <= k.default && k.default <= k.max && k.min <= k.absent && k.absent <= k.max, "{}", k.key);
    }
    let d = scratch("tmvs-host");
    let m = manifest(PASSES).replace(
        r#"{"name":"On","type":"bool","default":true}"#,
        r#"{"name":"On","type":"bool","default":true},{"name":"FogDensity","type":"float","default":0.35,"min":0,"max":6,"host":"tmvs.FogDensity"},{"name":"SunColor","type":"color","default":[1,0.5,0.25,1],"host":"tmvs.SunColor"}"#,
    );
    write(&d, PASSES, GRADE);
    std::fs::write(d.join("plugin.json"), m).unwrap();
    let dir = d;
    let p = Pack::load(&dir, None).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let h = p.host_params(&p.default_state());
    assert!(h.tmvs.any());
    assert_eq!(h.tmvs.get("FogDensity"), 0.35);
    assert_eq!(h.tmvs.get("Rain"), 0.0, "absent: off");
    assert_eq!(h.tmvs.get("HazeDistance"), 1.0, "absent: the default shape");
    assert_eq!(h.tmvs.color("SunColor"), [1.0, 0.5, 0.25]);
    assert_eq!(HostParams::default().tmvs.any(), false);
    // Enabled: absent means on, 0 turns the pack off (F7).
    let mut v = h.tmvs;
    assert!(!v.off() && !HostParams::default().tmvs.off());
    v.0[tmvs_index("Enabled").unwrap()] = Some([0.0; 4]);
    assert!(v.off() && !v.any());
    let mut s = p.default_state();
    p.set_tmvs(&mut s, "FogDensity", 2.0);
    p.set_tmvs(&mut s, "Quality", 2.0);
    let t = p.host_params(&s).tmvs;
    assert_eq!((t.get("FogDensity"), t.has("Quality")), (2.0, false));
    // The video page's keys alone never start the chain.
    let mut v = TmvsValues::default();
    v.set("VideoCodec", [2.0, 0.0, 0.0, 0.0]);
    assert!(v.has("VideoCodec") && !v.has("VideoQuality") && !v.any());
    assert_eq!((v.get("VideoCodec"), v.get("VideoQuality"), v.get("VideoShutter")), (2.0, 80.0, 360.0));
    v.set("Rain", [1.0; 4]);
    assert!(v.any());
}

#[test]
fn host_step_taa_is_placed_between_passes() {
    let d = scratch("host-taa");
    let passes = r#"[{"name":"one","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","slot":"after-scene"},
        {"host":"taa"},
        {"name":"two","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","slot":"after-scene"}]"#;
    write(&d, passes, GRADE);
    let p = Pack::load(&d, None).unwrap();
    assert_eq!(p.passes.len(), 2, "a host step is no pass");
    assert_eq!(p.host_steps, [HostStepAt { step: HostStep::Taa, slot: Slot::AfterScene, before: 1, io: None }]);
}

#[test]
fn host_step_rules() {
    let d = scratch("host-bad");
    for (passes, why) in [
        (r#"[{"name":"one","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene"},{"host":"taa","slot":"hdr"}]"#, "hdr slot"),
        (r#"[{"host":"taa"},{"host":"taa"}]"#, "twice"),
        (r#"[{"host":"blur"}]"#, "unknown step"),
        (r#"[{"name":"one","shader":"passes/g.wgsl","inputs":["scene"],"output":"a"},{"host":"taa","input":"a","output":"scene"}]"#, "half-size target"),
    ] {
        write(&d, passes, GRADE);
        assert!(Pack::load(&d, None).is_err(), "{why}");
    }
}

#[test]
fn skip_if_parses_forwards_and_evaluates() {
    let d = scratch("skip");
    // One full-size rgba8unorm target pair in the after-scene slot, like an edge smoother under MSAA.
    let passes = r#"[{"name":"aa","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","slot":"after-scene",
            "skip_if":["frame.mode.y > 1","frame.mode.z>1","param:On==0"]},
        {"name":"blur","shader":"passes/g.wgsl","inputs":["scene","lut:n"],"output":"a","skip_if":["param:On!=1"]},
        {"name":"edge","shader":"passes/g.wgsl","inputs":["scene","lut:n"],"output":"a","skip_if":["frame.mode.y>1"]},
        {"name":"use","shader":"passes/g.wgsl","inputs":["scene","a"],"output":"scene","skip_if":["frame.mode.y>1"]}]"#;
    write(&d, passes, GRADE);
    let p = Pack::load(&d, None).unwrap();
    let names: Vec<_> = p.passes.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, ["blur", "edge", "use", "aa"]);
    let on = p.param_index("On").unwrap();
    assert_eq!(p.passes[3].skip_if, [SkipIf::Mode(1, Cmp::Gt, 1), SkipIf::Mode(2, Cmp::Gt, 1), SkipIf::Param(on, Cmp::Eq, 0)]);
    assert_eq!(p.passes[3].skip_forward, Some(0), "a pass that reads and writes scene forwards scene");
    assert_eq!(p.passes[0].skip_forward, None, "nothing reads its output before the next pass writes it");
    assert_eq!(p.passes[1].skip_forward, None, "nothing forwarded: its only reader is skipped with it");
    assert_eq!(p.passes[2].skip_forward, Some(0), "scene stays as it was");
    let mut st = p.default_state();
    assert!(!p.pass_skipped(&st, 3, [1, 1, 0]));
    assert!(p.pass_skipped(&st, 3, [8, 1, 0]), "MSAA 8x");
    assert!(p.pass_skipped(&st, 3, [1, 4, 0]), "4 samples per video frame");
    p.set_int(&mut st, "On", 0).unwrap();
    assert!(p.pass_skipped(&st, 3, [1, 1, 0]) && p.pass_skipped(&st, 0, [1, 1, 0]));
    assert!(!p.pass_runs(&st, 0, [1, 1, 0]));
}

#[test]
fn skip_if_knows_photo_mode() {
    let d = scratch("skip-photo");
    let passes = r#"[{"name":"half","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_if":["frame.mode.w==1"]},
        {"name":"full","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_if":["frame.mode.w != 1"]}]"#;
    write(&d, passes, GRADE);
    let p = Pack::load(&d, None).unwrap();
    assert_eq!(p.passes[0].skip_if, [SkipIf::Mode(3, Cmp::Eq, 1)]);
    let st = p.default_state();
    let runs = |w: u32| [0, 1].map(|k| p.pass_runs(&st, k, [8, 1, w]));
    assert_eq!((runs(0), runs(1)), ([true, false], [false, true]));
}

#[test]
fn skip_if_compares_float_params() {
    let d = scratch("skip-float");
    let passes = r#"[{"name":"dof","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_if":["param:Gain <= 0.5"]}]"#;
    write(&d, passes, GRADE);
    let p = Pack::load(&d, None).unwrap();
    let gain = p.param_index("Gain").unwrap();
    assert_eq!(p.passes[0].skip_if, [SkipIf::ParamF(gain, Cmp::Le, 0.5f32.to_bits())]);
    let mut st = p.default_state();
    assert!(!p.pass_skipped(&st, 0, [1, 1, 0]), "default 1.5");
    p.set_float(&mut st, "Gain", 0.5).unwrap();
    assert!(p.pass_skipped(&st, 0, [1, 1, 0]));
    p.set_float(&mut st, "Gain", 0.0).unwrap();
    assert!(p.pass_skipped(&st, 0, [1, 1, 0]));
}

#[test]
fn skip_if_rules() {
    let d = scratch("skip-bad");
    for (passes, why) in [
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_if":["frame.mode.x>1"]}]"#, "unknown term"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_if":["param:Gain>low"]}]"#, "float param against no number"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_if":["param:On>0"]}]"#, "param with >"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_if":["param:Nope==0"]}]"#, "no such param"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_if":["frame.mode.y>one"]}]"#, "not an integer"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_if":["frame.mode.y"]}]"#, "no comparison"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_forward":"scene"}]"#, "forward without skip_if"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","skip_if":["frame.mode.y>1"],"skip_forward":"depth"}]"#, "forward not an input"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["lut:n"],"output":"scene","skip_if":["frame.mode.y>1"]}]"#, "scene pass without scene input"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"a","skip_if":["frame.mode.y>1"]},
             {"name":"y","shader":"passes/g.wgsl","inputs":["a"],"output":"scene"}]"#, "reader not skipped with it"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"a","skip_if":["frame.mode.y>1"]},
             {"name":"y","shader":"passes/g.wgsl","inputs":["a"],"output":"scene","skip_if":["frame.mode.z>1"]}]"#, "reader skipped by other conditions"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene","lut:n"],"output":"a","skip_if":["frame.mode.y>1"],"skip_forward":"scene"}]"#, "forward of another size"),
        (r#"[{"name":"x","shader":"passes/g.wgsl","inputs":["scene"],"output":"scene","blend":"add","skip_if":["frame.mode.y>1"],"skip_forward":"scene"}]"#, "forward on a blended pass"),
    ] {
        write(&d, passes, GRADE);
        let e = Pack::load(&d, None).err();
        assert!(e.is_some(), "{why}");
    }
}

#[test]
fn packs_reach_the_video_export_with_their_values() {
    let d = scratch("handover");
    write(&d, PASSES, GRADE);
    let p = std::sync::Arc::new(Pack::load(&d, None).unwrap());
    let mut st = p.default_state();
    p.set_float(&mut st, "Gain", 1.37).unwrap();
    p.set_vec4(&mut st, "Tint", [0.1, 0.2, 0.3, 0.4]).unwrap();
    p.set_int(&mut st, "On", 0).unwrap();
    st.pass_off[1] = true;
    let back = read_packs(&write_packs(&[(p, st.clone(), d.join("user"))])).unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].1, st);
}
