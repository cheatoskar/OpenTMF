//! Shader packs (`docs/PLUGIN-API.md` 8, schema `docs/plugin-api/plugin.schema.json` `shader`): the `shader` section
//! of a `plugin.json`, the WGSL each pass gets (prelude + generated `struct Params` + the pack's file), the naga
//! check, parameter values with their uniform bytes, looks (TMVS preset format) and `.cube` LUTs.
//!
//! GPU-free: the renderer (`tmf-render`) builds the pipelines, the plugin host (`tmf-plugins`) keeps the values.

mod handover;
mod looks;
mod lut;
mod prelude;
mod tmvs;
mod values;
pub mod weather;

pub use handover::{read_packs, write_packs};
pub use looks::{parse_look, Look};
pub use lut::{parse_cube, Lut};
pub use prelude::{FRAME_FIELDS, PRELUDE, VS_ENTRY};
pub use tmvs::{tmvs_host_index, tmvs_index, TmvsKey, TmvsValues, TMVS_COLORS, TMVS_COUNT, TMVS_KEYS};
pub use values::{HostParams, SetError, State, Value};

use serde_json::Value as Json;
use std::path::{Path, PathBuf};

/// Where a pass runs (spec 8.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    /// Before the host's tone curve, linear light in `Rgba16Float`, values above 1 kept.
    Hdr,
    /// After the tone curve, display-referred 0..1 (an sRGB target read and written as linear).
    AfterScene,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Rgba8Unorm,
    Rgba16Float,
    R16Float,
    R32Float,
    Rg16Float,
}

impl Format {
    /// Whether a linear sampler may read it (`r32float` is not filterable without an extra device feature).
    pub fn filterable(self) -> bool {
        self != Format::R32Float
    }
}

#[derive(Clone, Debug)]
pub struct Target {
    pub name: String,
    pub format: Format,
    pub scale: f32,
    /// Kept between frames (tmvs-needs H5). Only a 1×1 `r32float`: one value can carry no path (TMX, spec 10).
    pub persistent: bool,
}

impl Target {
    /// Pixel size for a view of `w`×`h`, rounded up (TMVS halves with `(w + 1) / 2`).
    pub fn size(&self, w: u32, h: u32) -> (u32, u32) {
        if self.persistent {
            return (1, 1);
        }
        let s = f64::from(self.scale);
        (((f64::from(w) * s).ceil() as u32).max(1), ((f64::from(h) * s).ceil() as u32).max(1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Scene,
    /// Single-sample `R32Float` copy of the reversed-Z depth.
    Depth,
    /// The visible final image of the previous frame.
    History,
    /// The host's glow pyramid (hdr slot only; black without the improved look).
    Bloom,
    /// The TMVS material mask (hdr slot only; TMVS's s13 of PS_Final, pipeline.cpp:4332): r lamps, g car 1 / glass
    /// 0.5 / grass 0.25 / dirt 0.3 / neon 0 / else 0.11, b water, a added light 1 / booster pad 0.5 (0.75 with added
    /// light). Black while the host's TMVS chain runs without GameMaterials or does not run.
    Materials,
    /// TMVS's lamp pyramid (hdr slot only; `m_lampUp[0]` as TMVS binds it in s10 to PS_Final, pipeline.cpp:4343):
    /// an eighth of the frame, rgb the lamp glare, a the lamp haze, at Floodlights 1 and before lampScale. Black
    /// while the host's TMVS chain does not run it.
    Lamps,
    /// TMVS's focus distance (hdr slot only; `m_focus`, pipeline.cpp:4117-4127): 1x1 `R32Float`, metres along the view
    /// axis, eased. 0 while the host's TMVS chain does not run.
    Focus,
    Target(usize),
    Texture(usize),
    Lut(usize),
    /// `lut:@Param`: the LUT the `lut` param picks (tmvs-needs H4); index into [`Pack::luts`].
    LutParam(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Scene,
    Target(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Replace,
    Add,
    Alpha,
}

#[derive(Clone, Debug)]
pub struct Pass {
    pub name: String,
    pub slot: Slot,
    /// Index into [`Pack::modules`].
    pub module: usize,
    pub entry: String,
    pub inputs: Vec<Input>,
    pub output: Output,
    /// A bool param that switches the pass.
    pub enabled_by: Option<usize>,
    pub blend: Blend,
    /// The host does not run the pass while any of these holds (docs/PLUGIN-API.md 8.7).
    pub skip_if: Vec<SkipIf>,
    /// The input that later readers of the output read while the pass is skipped (index into `inputs`); `None`: the
    /// output keeps its content (scene, persistent targets, blended passes) or nothing reads it while it is skipped.
    pub skip_forward: Option<usize>,
}

/// A `skip_if` condition (docs/PLUGIN-API.md 8.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipIf {
    /// `frame.mode.y` (1), `.z` (2) or `.w` (3) against an integer.
    Mode(usize, Cmp, i64),
    /// `param:<name>` (a bool or int param) with `==` or `!=`.
    Param(usize, Cmp, i64),
    /// `param:<name>` of a float param with any comparison; the number as `f32` bits so the condition stays `Eq`.
    ParamF(usize, Cmp, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Cmp {
    pub fn test<T: PartialOrd>(self, a: T, b: T) -> bool {
        match self {
            Cmp::Eq => a == b,
            Cmp::Ne => a != b,
            Cmp::Lt => a < b,
            Cmp::Le => a <= b,
            Cmp::Gt => a > b,
            Cmp::Ge => a >= b,
        }
    }
}

fn parse_skip(term: &str, params: &[Param]) -> Result<SkipIf, String> {
    let t: String = term.chars().filter(|c| !c.is_whitespace()).collect();
    let ops = [("==", Cmp::Eq), ("!=", Cmp::Ne), ("<=", Cmp::Le), (">=", Cmp::Ge), ("<", Cmp::Lt), (">", Cmp::Gt)];
    let (at, len, cmp) = ops
        .iter()
        .filter_map(|(o, c)| t.find(o).map(|i| (i, o.len(), *c)))
        .min_by_key(|&(i, l, _)| (i, std::cmp::Reverse(l)))
        .ok_or_else(|| format!("skip_if \"{term}\": no comparison (==, !=, <, <=, >, >=)"))?;
    let (lhs, rhs) = (&t[..at], &t[at + len..]);
    if let Some(name) = lhs.strip_prefix("param:")
        && let Some(k) = params.iter().position(|p| p.name == name && p.ty == ParamType::Float)
    {
        let x: f32 = rhs.parse().ok().filter(|x: &f32| x.is_finite()).ok_or_else(|| format!("skip_if \"{term}\": \"{rhs}\" is not a number"))?;
        return Ok(SkipIf::ParamF(k, cmp, x.to_bits()));
    }
    let n: i64 = rhs.parse().map_err(|_| format!("skip_if \"{term}\": \"{rhs}\" is not an integer"))?;
    match lhs {
        "frame.mode.y" => Ok(SkipIf::Mode(1, cmp, n)),
        "frame.mode.z" => Ok(SkipIf::Mode(2, cmp, n)),
        "frame.mode.w" => Ok(SkipIf::Mode(3, cmp, n)),
        _ if lhs.starts_with("param:") => {
            let name = &lhs[6..];
            let k = params.iter().position(|p| p.name == name).ok_or_else(|| format!("skip_if \"{term}\": no param {name}"))?;
            if !matches!(params[k].ty, ParamType::Bool | ParamType::Int) {
                return Err(format!("skip_if \"{term}\": param {name} is not bool, int or float"));
            }
            if !matches!(cmp, Cmp::Eq | Cmp::Ne) {
                return Err(format!("skip_if \"{term}\": a param compares with == or != only"));
            }
            Ok(SkipIf::Param(k, cmp, n))
        }
        _ => Err(format!("skip_if \"{term}\": unknown term \"{lhs}\" (frame.mode.y, .z, .w or param:<name>)")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamType {
    Bool,
    Int,
    Float,
    Color,
    Vec4,
    Enum,
    Lut,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub label: String,
    pub group: String,
    pub ty: ParamType,
    pub default: Value,
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub options: Vec<String>,
    /// A host effect it also drives (`improved.shafts`, ..., `tmvs.<Key>`).
    pub host: Option<String>,
    /// Byte offset in the uniform buffer.
    pub offset: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrap {
    Clamp,
    Repeat,
    Mirror,
}

#[derive(Clone, Debug)]
pub struct Texture {
    pub name: String,
    /// PNG bytes, decoded by the renderer.
    pub png: Vec<u8>,
    pub srgb: bool,
    pub linear_filter: bool,
    pub wrap: Wrap,
}

/// A WGSL file of the pack with the prelude added.
#[derive(Clone, Debug)]
pub struct Module {
    pub file: String,
    /// The pack's file first (so naga's line numbers are the file's), then the prelude and `struct Params`.
    pub source: String,
}

#[derive(Clone, Debug, Default)]
pub struct Looks {
    pub folder: PathBuf,
    /// `<data>/plugins/data/<id>/looks` when `user_folder` is on.
    pub user_folder: Option<PathBuf>,
    pub default: Option<String>,
    /// Sunrise, Day, Sunset, Night.
    pub per_mood: [Option<String>; 4],
    /// Intensity levels (tmvs-needs H6): `<slug>-<level>.ini`.
    pub levels: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub version: String,
    pub dir: PathBuf,
    pub order: i32,
    pub needs_depth: bool,
    pub needs_history: bool,
    pub targets: Vec<Target>,
    /// Pack LUTs in manifest order, then the player's from `<data>/plugins/data/<id>/luts/` by name.
    pub luts: Vec<Lut>,
    pub textures: Vec<Texture>,
    pub modules: Vec<Module>,
    /// In run order: every hdr pass, then every after-scene pass, each in manifest order.
    pub passes: Vec<Pass>,
    /// Where the host runs its own steps between the pack's passes (`{ "host": "taa" }` in `passes`).
    pub host_steps: Vec<HostStepAt>,
    pub params: Vec<Param>,
    pub uniform_size: u32,
    pub looks: Looks,
    /// Lines for the plugin log: unknown host params and the like.
    pub warnings: Vec<String>,
}

/// A host step a pack places between its passes (docs/PLUGIN-API.md 8.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostStep {
    /// TMVS's TAA on the display image (after-scene only); without a placement it runs before every after-scene pass.
    Taa,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostStepAt {
    pub step: HostStep,
    pub slot: Slot,
    /// Runs before the slot's pass with this index (counted inside the slot); the slot's pass count: after its last.
    pub before: usize,
    /// Reads and writes `scene` (`None`, the default) or a full-size target into another one. With the step off, the
    /// output target reads as the input.
    pub io: Option<(usize, usize)>,
}

/// Load-time rules of `skip_if` (docs/PLUGIN-API.md 8.7); sets the implicit `skip_forward`.
fn check_skips(passes: &mut [Pass], targets: &[Target], host_steps: &[HostStepAt]) -> Result<(), String> {
    let hdr_count = passes.iter().filter(|p| p.slot == Slot::Hdr).count();
    let host_at = |h: &HostStepAt| if h.slot == Slot::AfterScene { hdr_count + h.before } else { h.before };
    // Format and scale of what an input or output holds; `None`: nothing a target could stand for.
    let shape = |slot: Slot, i: Input| -> Option<(Format, f32)> {
        match i {
            Input::Scene if slot == Slot::Hdr => Some((Format::Rgba16Float, 1.0)),
            Input::Scene => Some((Format::Rgba8Unorm, 1.0)),
            Input::Target(t) if !targets[t].persistent => Some((targets[t].format, targets[t].scale)),
            _ => None,
        }
    };
    for pi in 0..passes.len() {
        let p = &passes[pi];
        if p.skip_if.is_empty() {
            continue;
        }
        let name = &p.name;
        let kept = p.blend != Blend::Replace || matches!(p.output, Output::Target(t) if targets[t].persistent);
        if kept {
            if p.skip_forward.is_some() {
                return Err(format!("pass {name}: skip_forward on a blended pass or a persistent output (it keeps its content)"));
            }
            continue;
        }
        let out_shape = match p.output {
            Output::Scene => shape(p.slot, Input::Scene),
            Output::Target(t) => shape(p.slot, Input::Target(t)),
        };
        let fits = |i: usize| match (p.output, p.inputs[i]) {
            (Output::Scene, inp) => inp == Input::Scene,
            (Output::Target(_), inp) => shape(p.slot, inp).is_some() && shape(p.slot, inp) == out_shape,
        };
        let forward = match p.skip_forward {
            Some(i) if fits(i) => Some(i),
            Some(_) => {
                return Err(format!(
                    "pass {name}: skip_forward must name an input of the output's size and format (scene for a pass that writes scene)"
                ));
            }
            None => match p.output {
                Output::Scene => p.inputs.iter().position(|i| *i == Input::Scene),
                Output::Target(_) => (p.inputs.len() == 1 && fits(0)).then_some(0),
            },
        };
        if forward.is_none() {
            let Output::Target(t) = p.output else {
                return Err(format!("pass {name}: skip_if on a pass that writes scene needs scene among its inputs"));
            };
            // Nothing forwarded: everything that reads the output before the next write must be skipped with it.
            let next_write = (pi + 1..passes.len()).find(|&q| passes[q].output == Output::Target(t) && passes[q].blend == Blend::Replace);
            for r in &passes[pi + 1..=next_write.unwrap_or(passes.len() - 1).max(pi)] {
                if r.inputs.contains(&Input::Target(t)) && !p.skip_if.iter().all(|c| r.skip_if.contains(c)) {
                    return Err(format!(
                        "pass {name}: skip_if: pass {} reads its output and is not skipped with it; name the input to forward with skip_forward",
                        r.name
                    ));
                }
            }
            if host_steps.iter().any(|h| h.io.is_some_and(|(i, _)| i == t) && host_at(h) > pi && host_at(h) <= next_write.unwrap_or(passes.len())) {
                return Err(format!("pass {name}: skip_if: a host step reads its output; name the input to forward with skip_forward"));
            }
        }
        passes[pi].skip_forward = forward;
    }
    Ok(())
}

const RESERVED: [&str; 4] = ["scene", "depth", "history", "bloom"];
pub const HOST_PARAMS: [&str; 4] = ["improved.shafts", "improved.shaft_decay", "improved.ao", "improved.glow"];

/// A param's `"host"` drives something in this host.
pub fn host_key_known(key: &str) -> bool {
    HOST_PARAMS.contains(&key) || tmvs_host_index(key).is_some()
}

fn valid_rel_path(p: &str) -> bool {
    !p.is_empty()
        && !p.contains(['\\', ':'])
        && !p.starts_with('/')
        && p.split('/').all(|c| !c.is_empty() && c != ".." && c != ".")
}

fn read_in(dir: &Path, rel: &str) -> Result<Vec<u8>, String> {
    if !valid_rel_path(rel) {
        return Err(format!("\"{rel}\": not a path inside the package"));
    }
    std::fs::read(dir.join(rel)).map_err(|e| format!("{rel}: {e}"))
}

fn num(v: &Json) -> Option<f32> {
    v.as_f64().map(|f| f as f32)
}

impl Pack {
    /// Reads `<dir>/plugin.json` and everything its `shader` section names. `user_data`: the plugin's data folder
    /// (`<data>/plugins/data/<id>`) for the player's looks and LUTs.
    pub fn load(dir: &Path, user_data: Option<&Path>) -> Result<Pack, String> {
        let text = std::fs::read_to_string(dir.join("plugin.json")).map_err(|e| format!("plugin.json: {e}"))?;
        let v: Json = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("plugin.json: {e}"))?;
        Self::from_json(dir, &v, user_data)
    }

    pub fn from_json(dir: &Path, v: &Json, user_data: Option<&Path>) -> Result<Pack, String> {
        let s = |k: &str| v.get(k).and_then(Json::as_str).unwrap_or("").to_string();
        let sh = v.get("shader").filter(|s| s.is_object()).ok_or("plugin.json has no shader section")?;
        let mut warnings = Vec::new();
        let slot_of = |x: Option<&Json>, fallback: Slot| -> Result<Slot, String> {
            match x.and_then(Json::as_str) {
                None => Ok(fallback),
                Some("hdr") => Ok(Slot::Hdr),
                Some("after-scene") => Ok(Slot::AfterScene),
                Some(o) => Err(format!("shader slot \"{o}\" unknown")),
            }
        };
        let slot = slot_of(sh.get("slot"), Slot::AfterScene)?;
        let arr = |k: &str| sh.get(k).and_then(Json::as_array).cloned().unwrap_or_default();
        let needs: Vec<String> = arr("needs").iter().filter_map(Json::as_str).map(str::to_string).collect();

        // Params first: passes name them (enabled_by, lut:@).
        let mut params = Vec::new();
        for p in arr("params") {
            params.push(parse_param(&p)?);
        }
        for (i, p) in params.iter().enumerate() {
            if params[..i].iter().any(|q| q.name == p.name) {
                return Err(format!("param \"{}\" twice", p.name));
            }
            if let Some(h) = &p.host
                && !host_key_known(h)
            {
                warnings.push(format!("param {}: host effect \"{h}\" unknown, only the uniform is set", p.name));
            }
        }
        let uniform_size = values::layout(&mut params);

        let mut targets = Vec::new();
        for t in arr("targets") {
            let name = t.get("name").and_then(Json::as_str).ok_or("target without name")?.to_string();
            if RESERVED.contains(&name.as_str()) || targets.iter().any(|x: &Target| x.name == name) {
                return Err(format!("target name \"{name}\" reserved or twice"));
            }
            let format = match t.get("format").and_then(Json::as_str).unwrap_or("rgba16float") {
                "rgba8unorm" => Format::Rgba8Unorm,
                "rgba16float" => Format::Rgba16Float,
                "r16float" => Format::R16Float,
                "r32float" => Format::R32Float,
                "rg16float" => Format::Rg16Float,
                o => return Err(format!("target {name}: format \"{o}\" unknown")),
            };
            let scale = t.get("scale").and_then(num).unwrap_or(1.0);
            if !(scale > 0.0 && scale <= 1.0) {
                return Err(format!("target {name}: scale {scale} outside (0, 1]"));
            }
            let persistent = t.get("persistent").and_then(Json::as_bool).unwrap_or(false);
            if persistent && format != Format::R32Float {
                return Err(format!("target {name}: only a 1x1 r32float target may be persistent"));
            }
            targets.push(Target { name, format, scale, persistent });
        }

        let mut luts = Vec::new();
        let mut lut_names = Vec::new();
        for l in arr("luts") {
            let name = l.get("name").and_then(Json::as_str).ok_or("lut without name")?.to_string();
            let file = l.get("file").and_then(Json::as_str).ok_or("lut without file")?;
            let bytes = read_in(dir, file)?;
            let lut = parse_cube(&String::from_utf8_lossy(&bytes)).map_err(|e| format!("{file}: {e}"))?;
            lut_names.push(name.clone());
            luts.push(Lut { name, ..lut });
        }
        if let Some(ud) = user_data {
            let mut files: Vec<PathBuf> = std::fs::read_dir(ud.join("luts"))
                .map(|rd| rd.flatten().map(|e| e.path()).collect())
                .unwrap_or_default();
            files.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cube")));
            files.sort();
            for f in files {
                let name = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                match std::fs::read_to_string(&f).map_err(|e| e.to_string()).and_then(|t| parse_cube(&t)) {
                    Ok(l) => luts.push(Lut { name, ..l }),
                    Err(e) => warnings.push(format!("player LUT {}: {e}", f.display())),
                }
            }
        }

        let mut textures = Vec::new();
        for t in arr("textures") {
            let name = t.get("name").and_then(Json::as_str).ok_or("texture without name")?.to_string();
            let file = t.get("file").and_then(Json::as_str).ok_or("texture without file")?;
            textures.push(Texture {
                png: read_in(dir, file)?,
                srgb: t.get("srgb").and_then(Json::as_bool).unwrap_or(true),
                linear_filter: t.get("filter").and_then(Json::as_str) != Some("nearest"),
                wrap: match t.get("wrap").and_then(Json::as_str) {
                    Some("repeat") => Wrap::Repeat,
                    Some("mirror") => Wrap::Mirror,
                    _ => Wrap::Clamp,
                },
                name,
            });
        }

        let params_wgsl = prelude::params_struct(&params);
        let mut modules: Vec<Module> = Vec::new();
        let mut raw = Vec::new();
        let mut host_steps = Vec::new();
        for p in arr("passes") {
            if let Some(h) = p.get("host") {
                let step = match h.as_str() {
                    Some("taa") => HostStep::Taa,
                    _ => return Err(format!("host step {h}: unknown")),
                };
                let hslot = slot_of(p.get("slot"), Slot::AfterScene)?;
                if step == HostStep::Taa && hslot != Slot::AfterScene {
                    return Err("host step taa: after-scene slot only".into());
                }
                if host_steps.iter().any(|s: &HostStepAt| s.step == step) {
                    return Err(format!("host step {h}: placed twice"));
                }
                let target = |k: &str| -> Result<Option<usize>, String> {
                    match p.get(k).and_then(Json::as_str).unwrap_or("scene") {
                        "scene" => Ok(None),
                        n => {
                            let t = targets.iter().position(|t| t.name == n).ok_or_else(|| format!("host step {h}: {k} \"{n}\" unknown"))?;
                            let tt = &targets[t];
                            if tt.persistent || tt.scale != 1.0 || !matches!(tt.format, Format::Rgba8Unorm | Format::Rgba16Float) {
                                return Err(format!("host step {h}: {k} \"{n}\" must be a full-size rgba8unorm or rgba16float target"));
                            }
                            Ok(Some(t))
                        }
                    }
                };
                let io = match (target("input")?, target("output")?) {
                    (None, None) => None,
                    (Some(i), Some(o)) if i != o => Some((i, o)),
                    _ => return Err(format!("host step {h}: input and output are both scene or two different targets")),
                };
                let before = raw.iter().filter(|r: &&(Json, String, usize, Slot)| r.3 == hslot).count();
                host_steps.push(HostStepAt { step, slot: hslot, before, io });
                continue;
            }
            let name = p.get("name").and_then(Json::as_str).ok_or("pass without name")?.to_string();
            let file = p.get("shader").and_then(Json::as_str).ok_or_else(|| format!("pass {name}: no shader"))?.to_string();
            let module = match modules.iter().position(|m| m.file == file) {
                Some(i) => i,
                None => {
                    let src = String::from_utf8(read_in(dir, &file)?).map_err(|_| format!("{file}: not UTF-8"))?;
                    modules.push(Module { source: prelude::assemble(&src, &params_wgsl), file: file.clone() });
                    modules.len() - 1
                }
            };
            let pslot = slot_of(p.get("slot"), slot)?;
            raw.push((p, name, module, pslot));
        }
        if raw.is_empty() {
            return Err("shader section without passes".into());
        }
        // Run order: hdr before after-scene, manifest order inside a slot.
        raw.sort_by_key(|r| r.3);
        let param_of = |n: &str| params.iter().position(|q| q.name == n);
        let mut written: Vec<bool> = targets.iter().map(|t| t.persistent).collect();
        let mut passes = Vec::new();
        let mut in_slot = (Slot::Hdr, 0usize);
        let host_io = |slot: Slot, k: usize, written: &mut [bool]| -> Result<(), String> {
            for h in host_steps.iter().filter(|h| h.slot == slot && h.before == k) {
                if let Some((i, o)) = h.io {
                    if !written[i] {
                        return Err(format!("host step {:?}: target {} is read before a pass writes it", h.step, targets[i].name));
                    }
                    written[o] = true;
                }
            }
            Ok(())
        };
        let slot_count = |s: Slot| raw.iter().filter(|r| r.3 == s).count();
        let counts = [slot_count(Slot::Hdr), slot_count(Slot::AfterScene)];
        for (p, name, module, pslot) in raw {
            if pslot != in_slot.0 {
                host_io(in_slot.0, counts[0], &mut written)?;
                in_slot = (pslot, 0);
            }
            host_io(pslot, in_slot.1, &mut written)?;
            in_slot.1 += 1;
            let mut inputs = Vec::new();
            for i in p.get("inputs").and_then(Json::as_array).cloned().unwrap_or_default() {
                let i = i.as_str().ok_or_else(|| format!("pass {name}: input not a string"))?;
                let inp = match i {
                    "scene" => Input::Scene,
                    "depth" => Input::Depth,
                    "history" => Input::History,
                    "bloom" if pslot == Slot::Hdr => Input::Bloom,
                    "bloom" => return Err(format!("pass {name}: bloom is an input of the hdr slot only")),
                    "materials" if pslot == Slot::Hdr => Input::Materials,
                    "materials" => return Err(format!("pass {name}: materials is an input of the hdr slot only")),
                    "lamps" if pslot == Slot::Hdr => Input::Lamps,
                    "lamps" => return Err(format!("pass {name}: lamps is an input of the hdr slot only")),
                    "focus" if pslot == Slot::Hdr => Input::Focus,
                    "focus" => return Err(format!("pass {name}: focus is an input of the hdr slot only")),
                    _ if i.starts_with("texture:") => Input::Texture(
                        textures.iter().position(|t| t.name == i[8..]).ok_or_else(|| format!("pass {name}: {i} not declared"))?,
                    ),
                    _ if i.starts_with("lut:@") => {
                        let k = param_of(&i[5..]).ok_or_else(|| format!("pass {name}: {i}: no such param"))?;
                        if params[k].ty != ParamType::Lut {
                            return Err(format!("pass {name}: {i}: param is not of type lut"));
                        }
                        Input::LutParam(k)
                    }
                    _ if i.starts_with("lut:") => {
                        Input::Lut(lut_names.iter().position(|n| *n == i[4..]).ok_or_else(|| format!("pass {name}: {i} not declared"))?)
                    }
                    _ => {
                        let k = targets.iter().position(|t| t.name == i).ok_or_else(|| format!("pass {name}: input \"{i}\" unknown"))?;
                        if !written[k] {
                            return Err(format!("pass {name}: target {i} is read before a pass writes it"));
                        }
                        Input::Target(k)
                    }
                };
                inputs.push(inp);
            }
            let out = p.get("output").and_then(Json::as_str).ok_or_else(|| format!("pass {name}: no output"))?;
            let output = if out == "scene" {
                Output::Scene
            } else {
                let k = targets.iter().position(|t| t.name == out).ok_or_else(|| format!("pass {name}: output \"{out}\" unknown"))?;
                written[k] = true;
                Output::Target(k)
            };
            let enabled_by = match p.get("enabled_by").and_then(Json::as_str) {
                None => None,
                Some(n) => {
                    let k = param_of(n).ok_or_else(|| format!("pass {name}: enabled_by {n}: no such param"))?;
                    if params[k].ty != ParamType::Bool {
                        return Err(format!("pass {name}: enabled_by {n} is not a bool param"));
                    }
                    Some(k)
                }
            };
            let blend = match p.get("blend").and_then(Json::as_str).unwrap_or("replace") {
                "replace" => Blend::Replace,
                "add" => Blend::Add,
                "alpha" => Blend::Alpha,
                o => return Err(format!("pass {name}: blend \"{o}\" unknown")),
            };
            let entry = p.get("entry").and_then(Json::as_str).unwrap_or("fs_main").to_string();
            let skip_if = match p.get("skip_if") {
                None => Vec::new(),
                Some(v) => v
                    .as_array()
                    .ok_or_else(|| format!("pass {name}: skip_if is not a list"))?
                    .iter()
                    .map(|t| t.as_str().ok_or_else(|| format!("pass {name}: skip_if term not a string")).and_then(|t| parse_skip(t, &params)))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| if e.starts_with("pass ") { e } else { format!("pass {name}: {e}") })?,
            };
            let names: Vec<&str> = p.get("inputs").and_then(Json::as_array).map(|a| a.iter().filter_map(Json::as_str).collect()).unwrap_or_default();
            let skip_forward = match p.get("skip_forward") {
                None => None,
                Some(_) if skip_if.is_empty() => return Err(format!("pass {name}: skip_forward without skip_if")),
                Some(v) => {
                    let f = v.as_str().ok_or_else(|| format!("pass {name}: skip_forward is not a string"))?;
                    Some(names.iter().position(|n| *n == f).ok_or_else(|| format!("pass {name}: skip_forward \"{f}\" is not one of its inputs"))?)
                }
            };
            passes.push(Pass { name, slot: pslot, module, entry, inputs, output, enabled_by, blend, skip_if, skip_forward });
        }
        check_skips(&mut passes, &targets, &host_steps)?;
        if in_slot.0 == Slot::Hdr {
            host_io(Slot::Hdr, counts[0], &mut written)?;
        }
        host_io(Slot::AfterScene, counts[1], &mut written)?;

        let looks_v = sh.get("looks");
        let lk = |k: &str| looks_v.and_then(|l| l.get(k));
        let folder = lk("folder").and_then(Json::as_str).unwrap_or("looks");
        if !valid_rel_path(folder) {
            return Err(format!("looks folder \"{folder}\": not a path inside the package"));
        }
        let mut per_mood: [Option<String>; 4] = Default::default();
        for (k, m) in ["Sunrise", "Day", "Sunset", "Night"].iter().enumerate() {
            per_mood[k] = lk("per_mood").and_then(|p| p.get(*m)).and_then(Json::as_str).map(str::to_string);
        }
        let looks = Looks {
            folder: dir.join(folder),
            user_folder: user_data.filter(|_| lk("user_folder").and_then(Json::as_bool).unwrap_or(true)).map(|d| d.join("looks")),
            default: lk("default").and_then(Json::as_str).map(str::to_string),
            per_mood,
            levels: lk("levels")
                .and_then(Json::as_array)
                .map(|a| a.iter().filter_map(Json::as_str).map(str::to_string).collect())
                .unwrap_or_default(),
        };

        let pack = Pack {
            id: s("id"),
            name: s("name"),
            version: s("version"),
            dir: dir.to_path_buf(),
            order: sh.get("order").and_then(Json::as_i64).unwrap_or(100) as i32,
            needs_depth: needs.iter().any(|n| n == "depth") || passes.iter().any(|p| p.inputs.contains(&Input::Depth)),
            needs_history: needs.iter().any(|n| n == "history") || passes.iter().any(|p| p.inputs.contains(&Input::History)),
            targets,
            luts,
            textures,
            modules,
            passes,
            host_steps,
            params,
            uniform_size,
            looks,
            warnings,
        };
        pack.validate()?;
        Ok(pack)
    }

    /// naga: every module parses and validates, every pass entry is a fragment entry point, and nothing outside the
    /// rules of spec 8.3 (storage buffers and textures, atomics, immediates, other bind groups).
    pub fn validate(&self) -> Result<(), String> {
        for (mi, m) in self.modules.iter().enumerate() {
            let module = prelude::check(&m.source).map_err(|e| format!("{}: {e}", m.file))?;
            for p in self.passes.iter().filter(|p| p.module == mi) {
                let ok = module
                    .entry_points
                    .iter()
                    .any(|e| e.name == p.entry && e.stage == naga::ShaderStage::Fragment);
                if !ok {
                    return Err(format!("{}: pass {}: no fragment entry point \"{}\"", m.file, p.name, p.entry));
                }
            }
        }
        Ok(())
    }

    pub fn param_index(&self, name: &str) -> Option<usize> {
        self.params.iter().position(|p| p.name == name)
    }

    pub fn pass_index(&self, name: &str) -> Option<usize> {
        self.passes.iter().position(|p| p.name == name)
    }

    pub fn has_slot(&self, slot: Slot) -> bool {
        self.passes.iter().any(|p| p.slot == slot)
    }
}

fn parse_param(p: &Json) -> Result<Param, String> {
    let name = p.get("name").and_then(Json::as_str).ok_or("param without name")?.to_string();
    let ok = name.len() <= 64
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err(format!("param name \"{name}\" invalid"));
    }
    let ty = match p.get("type").and_then(Json::as_str).unwrap_or("float") {
        "bool" => ParamType::Bool,
        "int" => ParamType::Int,
        "float" => ParamType::Float,
        "color" => ParamType::Color,
        "vec4" => ParamType::Vec4,
        "enum" => ParamType::Enum,
        "lut" => ParamType::Lut,
        o => return Err(format!("param {name}: type \"{o}\" unknown")),
    };
    let d = p.get("default");
    let default = match ty {
        ParamType::Bool => Value::Int(i32::from(match d {
            Some(Json::Bool(b)) => *b,
            Some(x) => x.as_f64().is_some_and(|f| f != 0.0),
            None => false,
        })),
        ParamType::Int | ParamType::Enum => Value::Int(d.and_then(Json::as_f64).unwrap_or(0.0) as i32),
        ParamType::Lut => Value::Int(d.and_then(Json::as_f64).unwrap_or(-1.0) as i32),
        ParamType::Float => Value::Float(d.and_then(num).unwrap_or(0.0)),
        ParamType::Color | ParamType::Vec4 => {
            let mut v = [0.0, 0.0, 0.0, 1.0];
            if let Some(a) = d.and_then(Json::as_array) {
                for (k, x) in a.iter().take(4).enumerate() {
                    v[k] = num(x).unwrap_or(v[k]);
                }
            }
            Value::Vec4(v)
        }
    };
    let st = |k: &str| p.get(k).and_then(Json::as_str).unwrap_or("").to_string();
    Ok(Param {
        label: if st("label").is_empty() { name.clone() } else { st("label") },
        group: st("group"),
        ty,
        default,
        min: p.get("min").and_then(num),
        max: p.get("max").and_then(num),
        options: p
            .get("options")
            .and_then(Json::as_array)
            .map(|a| a.iter().filter_map(Json::as_str).map(str::to_string).collect())
            .unwrap_or_default(),
        host: p.get("host").and_then(Json::as_str).map(str::to_string),
        offset: 0,
        name,
    })
}

#[cfg(test)]
mod tests;
