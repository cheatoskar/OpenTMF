//! Shader packs of installed packages (docs/PLUGIN-API.md 8, format in `tmf-shaderpack`): `kind: "shader"` packages and
//! the `shader` section of a native package (hybrid, 8.4). The host keeps their values; the client hands the running
//! ones to the renderer ([`take_update`]) and reports packs the GPU refused ([`report_failed`]).
//!
//! Look selection: `<plugins>/settings/<id>.json` keys `shader.look` (a look name, or empty for `per_mood`/`default`)
//! and `shader.level` (Intensity level, tmvs-needs H6), written back by `shader_set_look` (ABI 1.1);
//! `--shader-pack <id>[:<look>[:<level>]]` ([`force`]) for automated runs wins at load only.

use crate::abi::*;
use crate::settings::SettingsFile;
use crate::{cstring, host, lock, log_line, Plugin, Status, HOST};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tmf_shaderpack::{Pack, SetError, State, Value};

pub use tmf_shaderpack;

struct Entry {
    tag: u64,
    pack: Arc<Pack>,
    state: State,
    /// The look follows the map's mood (`per_mood`, else `default`).
    auto_look: bool,
    level: Option<String>,
    /// The look last applied (without `.ini`); in auto mode the one the mood picked.
    look: Option<String>,
}

static PACKS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static DIRTY: AtomicBool = AtomicBool::new(true);
/// Running tags at the last [`take_update`].
static SENT: Mutex<Vec<u64>> = Mutex::new(Vec::new());
/// 0 Sunrise, 1 Day, 2 Sunset, 3 Night.
static MOOD: AtomicU32 = AtomicU32::new(1);
/// `--shader-pack`: id, look, level.
type Forced = (String, Option<String>, Option<String>);
static FORCED: Mutex<Vec<Forced>> = Mutex::new(Vec::new());

fn plugin_data(p: &Plugin) -> std::path::PathBuf {
    crate::plugins_dir().join("data").join(&p.m.id)
}

fn has_shader_section(p: &Plugin) -> bool {
    std::fs::read_to_string(p.m.dir.join("plugin.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok())
        .is_some_and(|v| v.get("shader").is_some_and(|s| s.is_object()))
}

/// Applies the look the settings, `--shader-pack` or the mood ask for.
fn apply_initial_look(p: &Plugin, e: &mut Entry) {
    let forced = lock(&FORCED).iter().find(|f| f.0 == p.m.id).cloned();
    let saved = {
        let s = lock(&p.settings);
        (s.get_string("shader.look"), s.get_string("shader.level"))
    };
    init_look(&p.m.id, e, saved, forced.as_ref(), MOOD.load(Ordering::Relaxed) as usize);
}

fn init_look(id: &str, e: &mut Entry, saved: (Option<String>, Option<String>), forced: Option<&Forced>, mood: usize) {
    let look = forced.and_then(|f| f.1.clone()).or_else(|| saved.0.filter(|l| !l.is_empty()));
    let level = forced.and_then(|f| f.2.clone()).or_else(|| saved.1.filter(|l| !l.is_empty()));
    e.level = level.or_else(|| e.pack.looks.levels.iter().find(|l| l.eq_ignore_ascii_case("medium")).cloned());
    e.auto_look = look.is_none();
    let name = look.or_else(|| e.pack.mood_look(mood).map(str::to_string));
    if let Some(name) = name {
        apply_look(id, e, &name);
    }
}

fn slug(name: &str) -> &str {
    name.strip_suffix(".ini").unwrap_or(name)
}

/// Loads look `name` at `level` into `state`. A failed read leaves `state` as it was.
fn load_into(id: &str, pack: &Pack, state: &mut State, name: &str, level: Option<&str>) -> Result<(), OtmfResult> {
    let Some(path) = pack.look_path(name, level) else {
        log_line(LOG_WARN, id, &format!("look \"{name}\" not found"));
        return Err(ERR_INVALID_ARG);
    };
    match pack.load_look(state, &path) {
        Ok(unknown) => {
            let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            log_line(LOG_INFO, id, &format!("look {file}"));
            if !unknown.is_empty() {
                log_line(LOG_INFO, id, &format!("look {file}: skipped keys the pack does not have: {}", unknown.join(", ")));
            }
            DIRTY.store(true, Ordering::Release);
            Ok(())
        }
        Err(err) => {
            log_line(LOG_WARN, id, &err);
            Err(ERR_FAILED)
        }
    }
}

fn apply_look(id: &str, e: &mut Entry, name: &str) -> bool {
    let ok = load_into(id, &e.pack, &mut e.state, name, e.level.as_deref()).is_ok();
    if ok {
        e.look = Some(slug(name).to_string());
    }
    ok
}

/// `shader_set_look`: `look` None or empty = auto (the mood's look), `level` None = keep. Nothing changes on an error.
fn set_look(id: &str, e: &mut Entry, look: Option<&str>, level: Option<&str>, mood: usize) -> Result<(), OtmfResult> {
    let level = match level {
        None => e.level.clone(),
        Some(l) => Some(e.pack.looks.levels.iter().find(|x| x.eq_ignore_ascii_case(l)).cloned().ok_or(ERR_INVALID_ARG)?),
    };
    let explicit = look.filter(|l| !l.is_empty()).map(|l| slug(l).to_string());
    let target = explicit.clone().or_else(|| e.pack.mood_look(mood).map(str::to_string));
    if let Some(name) = &target {
        let pack = e.pack.clone();
        load_into(id, &pack, &mut e.state, name, level.as_deref()).map_err(|r| if explicit.is_some() { r } else { ERR_FAILED })?;
    }
    e.level = level;
    e.auto_look = explicit.is_none();
    e.look = target.map(|t| slug(&t).to_string());
    DIRTY.store(true, Ordering::Release);
    Ok(())
}

/// A package that changes the picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub id: String,
    pub name: String,
    pub on: bool,
    /// What its switch does not do at once, or why it is off.
    pub note: String,
}

/// The installed ones; [`crate::set_plugin_enabled`] switches them.
pub fn looks() -> Vec<Look> {
    let Some(h) = HOST.get() else { return Vec::new() };
    let of = |p: &&'static Plugin| {
        let (on, note) = match p.status() {
            Status::On => (true, String::new()),
            Status::NeedsRestart(w) => (lock(&h.profile).enabled(&p.m.id).unwrap_or(p.m.enabled_by_default), w),
            Status::Failed(w) => (false, w),
            Status::Off | Status::Paused => (false, String::new()),
        };
        Look { id: p.m.id.clone(), name: p.m.name.clone(), on, note }
    };
    lock(&h.plugins).iter().filter(|p| p.perms & crate::PERM_SHADER != 0).map(of).collect()
}

/// [`set_look`] for automated runs; not kept for the next start.
pub fn choose_look(id: &str, look: &str, level: Option<&str>) -> bool {
    lock(&PACKS).iter_mut().find(|e| e.pack.id == id).is_some_and(|e| set_look(id, e, Some(look), level, MOOD.load(Ordering::Relaxed) as usize).is_ok())
}

/// The keys `apply_initial_look` reads, so the choice survives a restart.
fn persist(e: &Entry, s: &mut SettingsFile) {
    s.set_string("shader.look", if e.auto_look { "" } else { e.look.as_deref().unwrap_or("") });
    s.set_string("shader.level", e.level.as_deref().unwrap_or(""));
}

/// `shader_get_look`: (look in effect, level or "" without levels, auto).
fn get_look(e: &Entry) -> (String, String, bool) {
    let level = if e.pack.looks.levels.is_empty() { String::new() } else { e.level.clone().unwrap_or_default() };
    (e.look.clone().unwrap_or_default(), level, e.auto_look)
}

fn register(p: &Plugin) -> Result<(), String> {
    let pack = Pack::load(&p.m.dir, Some(&plugin_data(p)))?;
    for w in &pack.warnings {
        log_line(LOG_WARN, &p.m.id, w);
    }
    let mut e = Entry { tag: p.tag, state: pack.default_state(), pack: Arc::new(pack), auto_look: true, level: None, look: None };
    apply_initial_look(p, &mut e);
    let mut list = lock(&PACKS);
    list.retain(|x| x.tag != p.tag);
    list.push(e);
    DIRTY.store(true, Ordering::Release);
    Ok(())
}

/// Loads a `kind: "shader"` package (from `crate::load`). Main thread.
pub(crate) fn load_pack(p: &'static Plugin) {
    let fail = |why: String| {
        log_line(LOG_ERROR, &p.m.id, &why);
        p.set_status(Status::Failed(why));
    };
    if !p.m.games_ok {
        return fail("plugin.json games does not list \"opentmf\"".into());
    }
    if p.m.abi != 0 && p.m.abi != OTMF_ABI {
        return fail(format!("built for ABI {}, this OpenTMF has ABI {OTMF_ABI}", p.m.abi));
    }
    if p.perms & crate::PERM_SHADER == 0 {
        return fail("plugin.json permissions do not list \"shader\"".into());
    }
    if let Err(e) = register(p) {
        toast(&p.m.name, &e);
        return fail(e);
    }
    p.granted.store(crate::PERM_SHADER, Ordering::Relaxed);
    p.info_flags.store(FLAG_LIVE_TOGGLE, Ordering::Relaxed);
    p.set_status(Status::On);
    if host().ui() {
        // SAFETY: owner created in start.
        unsafe { crate::ffi::otmf_owner_state(p.owner(), 1, 1) };
    }
    log_line(LOG_INFO, &p.m.id, &format!("loaded shader pack {} {}", p.m.name, p.m.version));
}

/// The `shader` section of a native package after its init (hybrid, spec 8.4). A broken section leaves the plugin
/// running without its pack.
pub(crate) fn attach_hybrid(p: &'static Plugin) {
    if !has_shader_section(p) || lock(&PACKS).iter().any(|e| e.tag == p.tag) {
        return;
    }
    if p.perms & crate::PERM_SHADER == 0 {
        log_line(LOG_WARN, &p.m.id, "shader section without the \"shader\" permission: not used");
        return;
    }
    if let Err(e) = register(p) {
        log_line(LOG_ERROR, &p.m.id, &format!("shader section not used: {e}"));
        toast(&p.m.name, &e);
    }
}

fn toast(name: &str, why: &str) {
    show_toast(TOAST_ERROR, TOAST_IMPORTANT, &format!("{name}: shader pack switched off"), why);
}

/// A new look's shaders are being compiled; the picture changes when they are ready.
pub fn toast_preparing() {
    show_toast(TOAST_INFO, 0, "Preparing shaders", "The picture changes when they are ready.");
}

fn show_toast(kind: u32, flags: u32, title: &str, text: &str) {
    if !HOST.get().is_some_and(|h| h.ui()) {
        return;
    }
    let title = cstring(title);
    let text = cstring(&text.chars().take(300).collect::<String>());
    let t = OtmfToast {
        size: std::mem::size_of::<OtmfToast>() as u32,
        kind,
        title: title.as_ptr(),
        text: text.as_ptr(),
        icon: 0,
        duration_ms: 0,
        flags,
    };
    // SAFETY: copied by the toast queue.
    unsafe { crate::ffi::otmf_toast(c"OpenTMF".as_ptr(), &t, 0) };
}

/// `--shader-pack <id>[:<look>[:<level>]]`: switches the package on for this run (the profile stays as it is) with
/// that look. Call after [`crate::start`].
pub fn force(spec: &str) -> Result<(), String> {
    let mut it = spec.splitn(3, ':');
    let id = it.next().unwrap_or("").to_string();
    let look = it.next().filter(|s| !s.is_empty()).map(str::to_string);
    let level = it.next().filter(|s| !s.is_empty()).map(str::to_string);
    lock(&FORCED).push((id.clone(), look, level));
    let Some(h) = HOST.get() else { return Err("plugin host not running (no package in the plugin folder)".into()) };
    let p = lock(&h.plugins).iter().copied().find(|p| p.m.id == id).ok_or_else(|| format!("no package \"{id}\""))?;
    match p.status() {
        Status::On => {
            if let Some(e) = lock(&PACKS).iter_mut().find(|e| e.tag == p.tag) {
                apply_initial_look(p, e);
            }
        }
        _ => {
            p.set_status(Status::Off);
            crate::load(p);
        }
    }
    match p.status() {
        Status::On => Ok(()),
        Status::Failed(w) => Err(w),
        s => Err(format!("{s:?}")),
    }
}

/// The map's mood (0 Sunrise, 1 Day, 2 Sunset, 3 Night): packs whose look follows the mood switch to `per_mood`.
pub fn set_mood(mood: u32) {
    if MOOD.swap(mood, Ordering::Relaxed) == mood {
        return;
    }
    let Some(h) = HOST.get() else { return };
    let plugins = lock(&h.plugins).clone();
    let mut list = lock(&PACKS);
    for e in list.iter_mut().filter(|e| e.auto_look) {
        let Some(p) = plugins.iter().find(|p| p.tag == e.tag) else { continue };
        if let Some(name) = e.pack.mood_look(mood as usize).map(str::to_string) {
            apply_look(&p.m.id, e, &name);
        }
    }
}

/// The running packs and their values when anything changed since the last call (`None`: unchanged).
pub fn take_update() -> Option<Vec<(Arc<Pack>, State)>> {
    let h = HOST.get()?;
    let running: Vec<u64> = lock(&h.plugins).iter().filter(|p| p.is_running()).map(|p| p.tag).collect();
    let list = lock(&PACKS);
    let tags: Vec<u64> = list.iter().filter(|e| running.contains(&e.tag)).map(|e| e.tag).collect();
    let mut sent = lock(&SENT);
    if !DIRTY.swap(false, Ordering::AcqRel) && *sent == tags {
        return None;
    }
    *sent = tags.clone();
    Some(list.iter().filter(|e| tags.contains(&e.tag)).map(|e| (e.pack.clone(), e.state.clone())).collect())
}

/// The running packs with their current values as a file for the video export (`render-bench --shader-packs`).
/// `tmvs`: `tmvs.*` keys the export gets with another value; the running packs keep theirs.
pub fn export_profile(tmvs: &[(&str, f32)]) -> Option<String> {
    let h = HOST.get()?;
    let running: Vec<(u64, std::path::PathBuf)> = lock(&h.plugins).iter().filter(|p| p.is_running()).map(|p| (p.tag, plugin_data(p))).collect();
    let list: Vec<_> = lock(&PACKS)
        .iter()
        .filter_map(|e| {
            let data = &running.iter().find(|r| r.0 == e.tag)?.1;
            let mut state = e.state.clone();
            for (key, v) in tmvs {
                e.pack.set_tmvs(&mut state, key, *v);
            }
            Some((e.pack.clone(), state, data.clone()))
        })
        .collect();
    (!list.is_empty()).then(|| tmf_shaderpack::write_packs(&list))
}

/// The `tmvs.*` values the running packs set, later packs winning; `None` without any.
pub fn tmvs_values() -> Option<tmf_shaderpack::TmvsValues> {
    let h = HOST.get()?;
    let running: Vec<u64> = lock(&h.plugins).iter().filter(|p| p.is_running()).map(|p| p.tag).collect();
    let mut all = tmf_shaderpack::TmvsValues::default();
    for e in lock(&PACKS).iter().filter(|e| running.contains(&e.tag)) {
        all.merge(&e.pack.host_params(&e.state).tmvs);
    }
    all.0.iter().any(Option::is_some).then_some(all)
}

/// The renderer refused a pack (WGSL or pipeline validation): off with a message, never a crash.
pub fn report_failed(id: &str, why: &str) {
    let Some(h) = HOST.get() else { return };
    let Some(p) = lock(&h.plugins).iter().copied().find(|p| p.m.id == id) else { return };
    log_line(LOG_ERROR, id, &format!("shader pack switched off: {why}"));
    lock(&PACKS).retain(|e| e.tag != p.tag);
    DIRTY.store(true, Ordering::Release);
    toast(&p.m.name, why);
    if p.m.kind == "shader" {
        p.set_status(Status::Failed(format!("shader: {}", why.lines().next().unwrap_or(why))));
        if h.ui() {
            // SAFETY: owner created in start.
            unsafe { crate::ffi::otmf_owner_state(p.owner(), 0, 0) };
        }
    }
}

// ------------------------------------------------------------------------------------------------ host API -------

fn with_entry<T>(p: &Plugin, f: impl FnOnce(&mut Entry) -> Result<T, OtmfResult>) -> Result<T, OtmfResult> {
    if !p.has(crate::PERM_SHADER) {
        return Err(ERR_PERMISSION);
    }
    let mut list = lock(&PACKS);
    let e = list.iter_mut().find(|e| e.tag == p.tag).ok_or(ERR_NOT_SUPPORTED)?;
    f(e)
}

fn set_result(r: Result<(), SetError>) -> Result<(), OtmfResult> {
    match r {
        Ok(()) => {
            DIRTY.store(true, Ordering::Release);
            Ok(())
        }
        Err(_) => Err(ERR_INVALID_ARG),
    }
}

fn code(r: Result<(), OtmfResult>) -> OtmfResult {
    r.err().unwrap_or(OK)
}

pub(crate) fn api_set(p: &Plugin, name: &str, v: Value) -> OtmfResult {
    code(with_entry(p, |e| {
        let pack = e.pack.clone();
        set_result(match v {
            Value::Float(f) => pack.set_float(&mut e.state, name, f),
            Value::Int(i) => pack.set_int(&mut e.state, name, i),
            Value::Vec4(x) => pack.set_vec4(&mut e.state, name, x),
        })
    }))
}

pub(crate) fn api_get(p: &Plugin, name: &str) -> Result<Value, OtmfResult> {
    with_entry(p, |e| e.pack.get(&e.state, name).ok_or(ERR_INVALID_ARG))
}

pub(crate) fn api_set_enabled(p: &Plugin, pass: &str, on: bool) -> OtmfResult {
    code(with_entry(p, |e| {
        let k = e.pack.pass_index(pass).ok_or(ERR_INVALID_ARG)?;
        e.state.pass_off[k] = !on;
        DIRTY.store(true, Ordering::Release);
        Ok(())
    }))
}

pub(crate) fn api_load_look(p: &Plugin, look: &str) -> OtmfResult {
    code(with_entry(p, |e| {
        if apply_look(&p.m.id, e, look) {
            e.auto_look = false;
            Ok(())
        } else {
            Err(ERR_INVALID_ARG)
        }
    }))
}

pub(crate) fn api_set_look(p: &Plugin, look: Option<&str>, level: Option<&str>) -> OtmfResult {
    code(with_entry(p, |e| {
        set_look(&p.m.id, e, look, level, MOOD.load(Ordering::Relaxed) as usize)?;
        persist(e, &mut lock(&p.settings));
        Ok(())
    }))
}

pub(crate) fn api_get_look(p: &Plugin) -> Result<(String, String, bool), OtmfResult> {
    with_entry(p, |e| Ok(get_look(e)))
}

/// The look `pack` runs with as long as all of the look's values stand (TMVS `config.preset`, which `lookEdited` turns
/// into "Custom", menu.cpp:3539).
pub fn look_in_effect(pack: &Arc<Pack>) -> Option<String> {
    lock(&PACKS).iter().find(|e| Arc::ptr_eq(&e.pack, pack)).and_then(whole_look)
}

fn whole_look(e: &Entry) -> Option<String> {
    let name = e.look.as_deref()?;
    let mut st = e.state.clone();
    e.pack.load_look(&mut st, &e.pack.look_path(name, e.level.as_deref())?).ok()?;
    (st.values == e.state.values).then(|| name.to_string())
}

/// `photo_set` SPLIT_LOOK: the name of a look of the package, or a look file's text.
pub(crate) fn other_look(p: &Plugin, text: &str) -> Result<crate::photo::OtherLook, OtmfResult> {
    with_entry(p, |e| parse_other(&e.pack, text).ok_or(ERR_INVALID_ARG))
}

fn parse_other(pack: &Pack, text: &str) -> Option<crate::photo::OtherLook> {
    if !text.contains(['\n', '=']) {
        return pack.look_path(text, None).map(|_| crate::photo::OtherLook { name: slug(text).to_string(), text: None });
    }
    let plain = |l: &str| l.is_empty() || l.starts_with([';', '#']) || (l.starts_with('[') && l.ends_with(']')) || l.contains('=');
    if text.len() > OTMF_PHOTO_LOOK_TEXT_MAX || !text.lines().all(|l| plain(l.trim().trim_start_matches('\u{feff}'))) {
        return None;
    }
    let look = tmf_shaderpack::parse_look(text);
    if look.name.is_empty() {
        return None;
    }
    // A key of another version is fine as in a file, a value that cannot be read is not.
    let unknown = pack.apply_look(&mut pack.default_state(), &look);
    let bad = unknown.len() >= look.entries.len() || unknown.iter().any(|u| look.entries.iter().all(|(k, _)| k != u));
    (!bad).then(|| crate::photo::OtherLook { name: look.name.clone(), text: Some(look) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn pack_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("otmf-setlook-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("looks")).unwrap();
        std::fs::write(dir.join("grade.wgsl"), "@group(1) @binding(0) var scene_tex: texture_2d<f32>;\n@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    return textureSampleLevel(scene_tex, samp, in.uv, 0.0) * params.Gain;\n}\n").unwrap();
        for (file, gain) in [("soft-low", 0.1), ("soft-medium", 0.2), ("soft-high", 0.3), ("dusk-low", 1.1), ("dusk-medium", 1.2), ("dusk-high", 1.3), ("vivid-medium", 1.6), ("vivid-high", 1.7)] {
            std::fs::write(dir.join(format!("looks/{file}.ini")), format!("[Look]\nGain={gain}\n")).unwrap();
        }
        std::fs::write(
            dir.join("plugin.json"),
            r#"{"id":"t","name":"t","version":"1.0.0","kind":"shader","abi":1,"games":["opentmf"],"permissions":["shader"],
            "shader":{"slot":"after-scene","passes":[{"name":"grade","shader":"grade.wgsl","inputs":["scene"],"output":"scene"}],
            "params":[{"name":"Gain","type":"float","default":1,"min":0,"max":2}],
            "looks":{"default":"soft","per_mood":{"Night":"dusk"},"levels":["low","medium","high"]}}}"#,
        )
        .unwrap();
        dir
    }

    fn entry(dir: &Path) -> Entry {
        let pack = Pack::load(dir, None).unwrap();
        Entry { tag: 1, state: pack.default_state(), pack: Arc::new(pack), auto_look: true, level: None, look: None }
    }

    fn gain(e: &Entry) -> f32 {
        match e.pack.get(&e.state, "Gain") {
            Some(Value::Float(f)) => f,
            v => panic!("{v:?}"),
        }
    }

    fn snapshot(e: &Entry) -> (String, String, bool, f32) {
        let (l, lv, a) = get_look(e);
        (l, lv, a, gain(e))
    }

    #[test]
    fn a_changed_value_ends_the_look() {
        let dir = pack_dir("whole");
        let mut e = entry(&dir);
        assert_eq!(whole_look(&e), None);
        set_look("t", &mut e, Some("vivid"), Some("high"), DAY).unwrap();
        assert_eq!(whole_look(&e).as_deref(), Some("vivid"));
        let pack = e.pack.clone();
        pack.set_float(&mut e.state, "Gain", 0.7).unwrap();
        assert_eq!(whole_look(&e), None);
        pack.set_float(&mut e.state, "Gain", 1.7).unwrap();
        assert_eq!(whole_look(&e).as_deref(), Some("vivid"), "set back by hand: the look again");
        let _ = std::fs::remove_dir_all(dir);
    }

    const DAY: usize = 1;
    const NIGHT: usize = 3;

    #[test]
    fn auto_explicit_level_and_back_to_auto() {
        let dir = pack_dir("cycle");
        let mut e = entry(&dir);
        init_look("t", &mut e, (None, None), None, DAY);
        assert_eq!(snapshot(&e), ("soft".into(), "medium".into(), true, 0.2), "auto, default level");

        set_look("t", &mut e, Some("vivid"), None, DAY).unwrap();
        assert_eq!(snapshot(&e), ("vivid".into(), "medium".into(), false, 1.6));

        set_look("t", &mut e, Some("vivid"), Some("HIGH"), DAY).unwrap();
        assert_eq!(snapshot(&e), ("vivid".into(), "high".into(), false, 1.7), "level from the pack's list");

        set_look("t", &mut e, Some(""), None, NIGHT).unwrap();
        assert_eq!(snapshot(&e), ("dusk".into(), "high".into(), true, 1.3), "auto picks the mood's look at once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_look_or_level_changes_nothing() {
        let dir = pack_dir("reject");
        let mut e = entry(&dir);
        init_look("t", &mut e, (None, Some("low".into())), None, DAY);
        let before = snapshot(&e);
        assert_eq!(before, ("soft".into(), "low".into(), true, 0.1));
        assert_eq!(set_look("t", &mut e, Some("nope"), None, DAY), Err(ERR_INVALID_ARG));
        assert_eq!(set_look("t", &mut e, Some("vivid"), Some("extreme"), DAY), Err(ERR_INVALID_ARG));
        assert_eq!(set_look("t", &mut e, Some("../soft"), None, DAY), Err(ERR_INVALID_ARG));
        // vivid has no -low file and no plain vivid.ini
        assert_eq!(set_look("t", &mut e, Some("vivid"), None, DAY), Err(ERR_INVALID_ARG));
        assert_eq!(snapshot(&e), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persisted_choice_survives_a_reload() {
        let dir = pack_dir("persist");
        let file = dir.join("settings.json");
        let mut s = SettingsFile::open(&file);
        let mut e = entry(&dir);
        init_look("t", &mut e, (None, None), None, DAY);
        set_look("t", &mut e, Some("vivid.ini"), Some("high"), DAY).unwrap();
        persist(&e, &mut s);
        s.save(true).unwrap();

        let s = SettingsFile::open(&file);
        assert_eq!(s.get_string("shader.look").as_deref(), Some("vivid"));
        assert_eq!(s.get_string("shader.level").as_deref(), Some("high"));
        let mut e = entry(&dir);
        init_look("t", &mut e, (s.get_string("shader.look"), s.get_string("shader.level")), None, NIGHT);
        assert_eq!(snapshot(&e), ("vivid".into(), "high".into(), false, 1.7), "explicit look ignores the mood");

        // back to auto: stored as "", the reload follows the mood again
        let mut s = SettingsFile::open(&file);
        set_look("t", &mut e, None, Some("low"), NIGHT).unwrap();
        persist(&e, &mut s);
        s.save(true).unwrap();
        let s = SettingsFile::open(&file);
        assert_eq!(s.get_string("shader.look").as_deref(), Some(""));
        let mut e = entry(&dir);
        init_look("t", &mut e, (s.get_string("shader.look"), s.get_string("shader.level")), None, DAY);
        assert_eq!(snapshot(&e), ("soft".into(), "low".into(), true, 0.1));

        // --shader-pack still wins at load over what was stored
        let forced: Forced = ("t".into(), Some("dusk".into()), Some("medium".into()));
        let mut e = entry(&dir);
        init_look("t", &mut e, (s.get_string("shader.look"), s.get_string("shader.level")), Some(&forced), DAY);
        assert_eq!(snapshot(&e), ("dusk".into(), "medium".into(), false, 1.2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pack_without_levels_reports_no_level() {
        let dir = pack_dir("nolevels");
        let json = std::fs::read_to_string(dir.join("plugin.json")).unwrap().replace(r#","levels":["low","medium","high"]"#, "");
        std::fs::write(dir.join("plugin.json"), json).unwrap();
        std::fs::write(dir.join("looks/soft.ini"), "[Look]\nGain=0.5\n").unwrap();
        let mut e = entry(&dir);
        init_look("t", &mut e, (None, Some("high".into())), None, DAY);
        assert_eq!(snapshot(&e), ("soft".into(), "".into(), true, 0.5));
        assert_eq!(set_look("t", &mut e, None, Some("high"), DAY), Err(ERR_INVALID_ARG));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
