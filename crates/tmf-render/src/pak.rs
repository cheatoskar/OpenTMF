//! Texture source backed by the game packs (tmf-pak + tmf-gbx), including the material chain
//! material → base material → shader → bitmap applies.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use tmf_gbx::archive::{Archive, NodeDump, NodeRef, Value, read_archive};
use tmf_gbx::decoration::DecorationMood;
use tmf_gbx::skin::Remap;
use tmf_gbx::{BitmapLoader, Format, Image, PathCatalog};
use tmf_pak::PackSet;

use crate::material::MaterialDesc;
use crate::texture::{TexFormat, TextureError, TextureImage, TextureSource, TweenTrack};
use tmf_mood::MoodParams;

/// Device word of the card the shader choice assumes: the value of ForeverValidator's decoder,
/// which picks the PC3 shaders.
const SUPPORTED_DEVICE: u32 = 0x0003_0004;

#[derive(Debug, Default)]
struct ShaderInfo {
    flags: u32,
    blend: u32,
    bitmaps: Vec<(String, String)>,
    /// Roles mapped by world position (bitmap apply coord_index `POSITION_COORDS`).
    pos_roles: Vec<String>,
    /// 2x3 texture transforms of the bitmap applies (chunk 0x09047007, transform kind 1).
    uv_transforms: Vec<(String, [f32; 6])>,
    /// Plain path of the shader's function (chunk 0x0900200e `legacy_a`, e.g. `SkyCeiling.FuncShader.Gbx`).
    func: Option<String>,
    /// UV set of the `PreLightGen` apply, see [`lightmap_coord_set`].
    lightmap_set: Option<usize>,
}

/// Bitmap apply coord_index of the terrain shaders' position-mapped bitmaps; the scale comes from
/// the texture (`texture_pos_scale`), the apply's own 2x3 transform is the identity there.
const POSITION_COORDS: u32 = 0x000f_9004;

/// Texture coordinate set of a bitmap apply's coord_index (bits 15-19, as `LightMapUpdateMapping` reads it:
/// `(field << 12) >> 27`); 31 marks generated coordinates.
fn lightmap_coord_set(coord_index: u32) -> Option<usize> {
    let set = ((coord_index << 12) >> 27) as usize;
    (set != 31).then_some(set)
}

/// The `PackSet` is leaked on purpose: the loader borrows it and the source is shared across
/// threads. The path catalog (~4 s) is built once and shared by the mood variants.
pub struct PakTextureSource {
    inner: Arc<Inner>,
    /// Image file redirections of the mood (`for_mood`); empty for the plain source.
    remap: Arc<Remap>,
    /// Night mood: materials use their device entry's `shader_b` (TLight blocks, night glows).
    night: bool,
}

struct Inner {
    packs: &'static PackSet,
    loader: BitmapLoader<'static>,
    /// Shared base materials and shaders, by plain path.
    shaders: Mutex<HashMap<String, Option<Arc<ShaderInfo>>>>,
    /// Shader of a base material by (path, night).
    models: Mutex<HashMap<(String, bool), Option<String>>>,
    moods: Mutex<HashMap<String, Arc<Remap>>>,
    solid_lights: Mutex<HashMap<String, Option<Arc<crate::blocklight::SolidLights>>>>,
}

impl PakTextureSource {
    pub fn open(packs_dir: &Path) -> Result<Self, String> {
        let packs = PackSet::open(packs_dir).map_err(|e| format!("open paks: {e}"))?;
        let packs: &'static PackSet = Box::leak(Box::new(packs));
        let catalog = PathCatalog::build(packs);
        Ok(PakTextureSource {
            inner: Arc::new(Inner {
                packs,
                loader: BitmapLoader::with_catalog(packs, catalog),
                shaders: Mutex::new(HashMap::new()),
                models: Mutex::new(HashMap::new()),
                moods: Mutex::new(HashMap::new()),
                solid_lights: Mutex::new(HashMap::new()),
            }),
            remap: Arc::new(Remap::default()),
            night: false,
        })
    }

    /// All CPlugBitmap paths of one pack (plain names where the catalog knows them).
    pub fn bitmap_paths(&self, pack: &str) -> Vec<String> {
        const CPLUG_BITMAP: u32 = 0x0901_1000;
        self.inner
            .packs
            .find_by_class(CPLUG_BITMAP)
            .into_iter()
            .filter(|e| e.pack.eq_ignore_ascii_case(pack))
            .map(|e| {
                self.inner
                    .loader
                    .catalog()
                    .plain_path(e.file_ref)
                    .unwrap_or(e.path)
                    .to_string()
            })
            .collect()
    }

    /// Skin remap of a decoration mood (`<Env>\ConstructionDecorationMood\<Mood>.TMDecorationMood.Gbx`).
    fn mood_remap(&self, decoration: &str) -> Result<Arc<Remap>, String> {
        if let Some(r) = lock(&self.inner.moods).get(decoration) {
            return Ok(Arc::clone(r));
        }
        let packs = self.inner.packs;
        let r = DecorationMood::load(packs, decoration)
            .and_then(|m| m.remap(packs))
            .map(Arc::new)
            .map_err(|e| format!("{decoration}: {e}"))?;
        lock(&self.inner.moods).insert(decoration.to_string(), Arc::clone(&r));
        Ok(r)
    }

    fn read(&self, path: &str) -> Option<Archive> {
        self.inner.read(path)
    }

    fn shader(&self, path: &str) -> Option<Arc<ShaderInfo>> {
        if let Some(s) = lock(&self.inner.shaders).get(path) {
            return s.clone();
        }
        let info = self.read(path).map(|a| Arc::new(read_shader(&a, plain(path))));
        lock(&self.inner.shaders).insert(path.to_string(), info.clone());
        info
    }

    /// Metres-to-UV scale of a texture for position-mapped applies: the first two floats of
    /// CPlugBitmap chunk 0x0901101c (IslandWarpGrass1 0.004, CoastWarpGrass 0.005, Rally
    /// GrassHH1Diff 0.02, the BlendingClouds masks 0.0008).
    fn texture_pos_scale(&self, path: &str) -> Option<[f32; 2]> {
        let a = self.read(path)?;
        let Some(Value::Bytes { preview, .. }) = a.root()?.chunk(0x0901_101c)?.field("data") else {
            return None;
        };
        let f = |i: usize| Some(f32::from_le_bytes(preview.get(i..i + 4)?.try_into().ok()?));
        let s = [f(0)?, f(4)?];
        (s.iter().all(|v| v.is_finite() && *v != 0.0)).then_some(s)
    }

    /// `(MaterialDesc::lod_bias, MaterialDesc::tex_address)` of a bitmap.
    fn texture_sampling(&self, path: &str) -> Option<(f32, u32)> {
        let a = self.read(path)?;
        let root = a.root()?;
        let Value::Bytes { preview, .. } = root.field("params")? else { return None };
        let v = f32::from_le_bytes(preview.get(12..16)?.try_into().ok()?);
        Some((if v.is_finite() { v } else { 0.0 }, root.field("flags")?.as_u32()? >> 25 & 15))
    }

    /// Shader path of a base material (cached).
    fn model_shader(&self, path: &str) -> Option<String> {
        let key = (path.to_string(), self.night);
        if let Some(s) = lock(&self.inner.models).get(&key) {
            return s.clone();
        }
        let shader = self
            .read(path)
            .and_then(|a| pick_shader(&a, plain(path), a.root()?, self.night));
        lock(&self.inner.models).insert(key, shader.clone());
        shader
    }
}

impl Inner {
    /// Like `read`, but keeps the bytes of skipped blocks (sprite vertices).
    fn read_keep(&self, path: &str) -> Option<Archive> {
        let r = self.packs.resolve(path)?;
        let a = tmf_gbx::archive::read_archive_with(
            self.packs.open_stream_ref(r).ok()?,
            &tmf_gbx::archive::Options { keep_skipped: true, ..Default::default() },
        );
        a.root().is_some().then_some(a)
    }

    fn read(&self, path: &str) -> Option<Archive> {
        let r = self.packs.resolve(path)?;
        let a = read_archive(self.packs.open_stream_ref(r).ok()?);
        a.root().is_some().then_some(a)
    }

    /// `CPlugTreeLight` spot and ball lights with `GxLight` flag `DoLighting` (bit 0, as the original filters
    /// interactive lights) and the visuals of a solid.
    fn read_solid_lights(&self, solid: &str) -> Option<crate::blocklight::SolidLights> {
        use crate::blocklight::{SolidFlare, SolidLight, SolidLights, chain};
        let a = self.read(solid)?;
        let tree = inline_node(&a, a.root()?.chunk(0x0900_5011)?.field("tree"))?;
        let mut found = Vec::new();
        walk_lights(&a, solid, tree, &mut Vec::new(), &mut found);
        if found.is_empty() {
            return Some(SolidLights::default());
        }
        let mut lights = Vec::new();
        let mut flares = Vec::new();
        for (locations, path) in found {
            let Some(path) = self.light_path(solid, &path) else { continue };
            let Ok(l) = tmf_gbx::light::read_plug_light(self.packs, &path) else { continue };
            if std::env::var_os("TMF_LIGHTDUMP").is_some() {
                eprintln!("LIGHT {solid} | {path} | {:?} flags {:#x} plug {:#x} params {:?} flare {} {} ball_mode {} ball {:?} spot {:?} color {:?}",
                    l.shape, l.gx_flags, l.flags, l.params, l.flare_size, l.flare_bias_z, l.ball_mode, l.ball, l.spot, l.color);
            }
            // The original keeps light kinds 3 (ball) and 5 (spot), for the prelight and for the flares
            // (`LensFlaresFindVisible` 00959730 walks the same two kinds).
            let ball = l.shape == tmf_gbx::light::LightShape::Ball;
            if !(ball || l.shape == tmf_gbx::light::LightShape::Spot) {
                continue;
            }
            // `LensFlareAdd` 00959260 accepts a flare only with `GxLight` flag 0x10 (HasLensFlare) and a peak
            // intensity `+0x50 · +0x24` above 0.01; without them it never shows.
            let intensity = l.params[5] * l.params[0];
            if let Some(texture) = l
                .flare_bitmap
                .clone()
                .filter(|_| l.flare_size > 0.0 && l.gx_flags & 0x10 != 0 && intensity > 0.01)
            {
                flares.push(SolidFlare {
                    local: chain(&locations),
                    size: l.flare_size,
                    radius: l.ball[3],
                    bias_z: l.flare_bias_z,
                    color: l.color,
                    intensity,
                    // spot cone: inner, outer, flare angle, exponent
                    cone_deg: l.spot.map_or(360.0, |s| s[2]),
                    texture,
                    night_only: l.night_only(),
                });
            }
            if l.gx_flags & 1 == 0 {
                continue;
            }
            // A ball with negative intensity darkens the vertex alpha instead; not modelled.
            // Positive balls add att·I·emissive + att·max(N·L, 0)·diffuse; the emissive term is 0 in every
            // positive ball of the packs, so only the diffuse part is kept.
            if ball && l.params[0] <= 0.0 {
                continue;
            }
            let spot = match l.spot {
                Some(s) => s,
                None if ball => [0.0; 4],
                None => continue,
            };
            let k = l.params[0] * l.params[1];
            lights.push(SolidLight {
                local: chain(&locations),
                diffuse: l.color.map(|c| c * k),
                radius: l.ball[0],
                k1: l.ball[5],
                k2: l.ball[6],
                one_minus_d2: l.ball_mode & 0x38 != 0,
                cone_deg: [spot[0], spot[1]],
                falloff: spot[3],
                ball,
                night_only: l.night_only(),
                source_size: l.ball[4],
                shadow: if l.gx_flags & 4 != 0 { l.params[0] * l.params[4] * l.color.into_iter().fold(0.0, f32::max) } else { 0.0 },
                shadow_range: l.ball[2],
                surface: crate::blocklight::is_surface_light(&path),
            });
        }
        if lights.is_empty() && flares.is_empty() {
            return Some(SolidLights::default());
        }
        let visuals = tmf_gbx::solid::solid_parts_with_mips(self.packs, solid)
            .into_iter()
            .filter_map(|p| {
                let first = *p.mesh.positions.first()?;
                let locations: Vec<[f32; 12]> = p.trees.iter().map(|t| t.location).collect();
                Some((p.mesh.positions.len(), first, chain(&locations)))
            })
            .collect();
        Some(SolidLights { lights, visuals, flares })
    }
}

impl Inner {
    /// The block solids sit under hashed names (`Island\Media\Solid\<hash>`), so their relative references cannot
    /// be resolved from the solid's path; the lights are found under `<env>\Media\` (`Light\X` and `Island\Light\X`
    /// both as `Island\Media\Light\X`, checked with pak-tool).
    fn light_path(&self, solid: &str, declared: &str) -> Option<String> {
        let env = solid.split('\\').next().unwrap_or("");
        let rel = declared.strip_prefix(env).and_then(|r| r.strip_prefix('\\')).unwrap_or(declared);
        [declared.to_string(), format!("{env}\\Media\\{rel}")].into_iter().find(|p| self.packs.resolve(p).is_some())
    }
}

/// Collects (tree chain, light path) of every `CPlugTreeLight` (0x09062000, light in chunk 0x09062004) below `tree`.
fn walk_lights(a: &Archive, src: &str, tree: &NodeDump, chain: &mut Vec<[f32; 12]>, out: &mut Vec<(Vec<[f32; 12]>, String)>) {
    let location = tree
        .chunk(0x0904_f01a)
        .and_then(|c| c.field("location"))
        .and_then(Value::as_floats)
        .and_then(|l| <[f32; 12]>::try_from(l).ok())
        .unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    chain.push(location);
    if tree.class_id == 0x0906_2000
        && let Some(path) = tree.chunk(0x0906_2004).and_then(|c| ext_path(a, src, c.field("light")))
    {
        out.push((chain.clone(), path));
    }
    for ch in tree.chunk(0x0904_f006).and_then(|c| c.field("children")).and_then(Value::as_list).unwrap_or(&[]) {
        if let Some(n) = inline_node(a, Some(ch)) {
            walk_lights(a, src, n, chain, out);
        }
    }
    chain.pop();
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Without the `Pack:` prefix.
fn plain(path: &str) -> &str {
    path.split_once(':').map_or(path, |(_, p)| p)
}

/// Plain path of an external node: resolved from this file's path, else as declared (the
/// declared path is absolute for most pack files).
fn ext_path(a: &Archive, src: &str, v: Option<&Value>) -> Option<String> {
    let NodeRef::External(i) = v?.as_node()? else {
        return None;
    };
    a.ref_path(src, i)
        .or_else(|| a.external_path(i))
        .filter(|p| !p.is_empty())
}

fn inline_node<'a>(a: &'a Archive, v: Option<&Value>) -> Option<&'a NodeDump> {
    match v?.as_node()? {
        NodeRef::Inline(i) | NodeRef::Backref(i) | NodeRef::Embedded(i) => a.nodes.get(&i),
        _ => None,
    }
}

fn field<'a>(s: &'a [tmf_gbx::archive::Field], name: &str) -> Option<&'a Value> {
    s.iter().find(|f| f.name == name).map(|f| &f.value)
}

/// `ushort(+2) << 16 | byte(+1)` of the device entry, compared as in the original: last entry the card supports.
fn device_word(d: u32) -> u32 {
    (d & 0xffff_0000) | ((d >> 8) & 0xff)
}

/// Moods that run the materials' `shader_b`. Sunset is not `is_night`, but the TMVS captures of
/// C15 (Sunset) show the night glows (`StadiumWarpSpotsGlow`, Invisible by day) lit; Sunset and
/// Night are also the moods with RGB lightmaps, which TLight reads.
fn lights_on(mood: &tmf_mood::MoodParams) -> bool {
    mood.is_night || mood.mood == tmf_mood::Mood::Sunset
}

/// `shader_b` of a device entry is its night variant (`TDiff_Spec_Nrm TOcc CSpecSoft`: PC3 TOcc
/// by day, TLight at night; `TAdd Night ZBias`: Invisible by day, `TAdd ZBias` at night).
fn pick_shader(a: &Archive, src: &str, node: &NodeDump, night: bool) -> Option<String> {
    let list = node.field("device_mats")?.as_list()?;
    list.iter().rev().find_map(|item| {
        let s = item.as_struct()?;
        let dev = field(s, "device").and_then(Value::as_u32).unwrap_or(0);
        let shader = night
            .then(|| ext_path(a, src, field(s, "shader_b")))
            .flatten()
            .or_else(|| ext_path(a, src, field(s, "shader")));
        // `VDep Fence` (grass blades) sits on device 0x03000003, which the word compare ranks above
        // PC3; the original card class runs it, the fallback entry is `Invisible`.
        if device_word(dev) > SUPPORTED_DEVICE && !shader.as_deref().is_some_and(|p| p.contains("VDep Fence")) {
            return None;
        }
        shader
    })
}

fn read_shader(a: &Archive, src: &str) -> ShaderInfo {
    let Some(root) = a.root() else {
        return ShaderInfo::default();
    };
    let flags = root
        .chunk(0x0900_2016)
        .and_then(|c| c.field("requirements_a"))
        .and_then(Value::as_u32)
        .unwrap_or(0);
    let blend = root
        .field("apply_field_a")
        .and_then(Value::as_u32)
        .map_or(1, |v| v & 0xff);
    let mut bitmaps = Vec::new();
    let mut pos_roles = Vec::new();
    let mut uv_transforms = Vec::new();
    let mut lightmap_set = None;
    for v in root
        .field("bitmap_applies")
        .and_then(Value::as_list)
        .unwrap_or(&[])
    {
        let Some(n) = inline_node(a, Some(v)) else {
            continue;
        };
        let name = n.field("name").and_then(Value::as_str).unwrap_or("");
        if let Some(p) = ext_path(a, src, n.field("bitmap")) {
            bitmaps.push((name.to_string(), p));
        }
        let coord_index = n.field("coord_index").and_then(Value::as_u32);
        if coord_index == Some(POSITION_COORDS) {
            pos_roles.push(name.to_string());
        }
        if name == "PreLightGen" {
            lightmap_set = coord_index.and_then(lightmap_coord_set);
        }
        if let Some(t) = n.field("transform").and_then(Value::as_floats).filter(|t| t.len() == 6) {
            uv_transforms.push((name.to_string(), [t[0], t[1], t[2], t[3], t[4], t[5]]));
        }
    }
    let func = root.chunk(0x0900_200e).and_then(|c| ext_path(a, src, c.field("legacy_a")));
    ShaderInfo {
        flags,
        blend,
        bitmaps,
        pos_roles,
        uv_transforms,
        func,
        lightmap_set,
    }
}

/// `CFuncShaderLayerUV` of kind 4 (scale and linear translation over the period), with its layer name.
fn read_uv_anim(a: &Archive) -> Option<(String, crate::material::UvAnim)> {
    let root = a.root()?;
    let kind = root.chunk(0x0501_5005)?;
    if root.class_id != 0x0501_5000 || kind.field("kind").and_then(Value::as_u32) != Some(4) {
        return None;
    }
    let name = kind.field("name").and_then(Value::as_str)?.to_string();
    let period_s = root.chunk(0x0500_b005)?.field("period").and_then(Value::as_f32)?;
    let p = root.chunk(0x0501_500d)?.field("params").and_then(Value::as_floats)?;
    (p.len() == 6 && period_s > 0.0).then(|| {
        (name, crate::material::UvAnim { period_s, from: [p[0], p[1]], to: [p[2], p[3]], scale: [p[4], p[5]] })
    })
}

pub fn convert(img: Image) -> TextureImage {
    let format = match img.format {
        Format::Bc1 => TexFormat::Bc1,
        Format::Bc2 => TexFormat::Bc2,
        Format::Bc3 => TexFormat::Bc3,
        Format::Bc4 => TexFormat::Bc4,
        Format::Bc5 => TexFormat::Bc5,
        Format::Rgba8 => TexFormat::Rgba8,
    };
    TextureImage {
        format,
        width: img.width,
        height: img.height,
        mips: img.mips,
        cube: img.cube,
    }
}

/// Flare of the light file `light` hung at `at` (car space); `None` for lights without one.
fn lamp(packs: &PackSet, light: &str, at: &glam::Mat4) -> Option<crate::CarLamp> {
    let light = tmf_gbx::light::read_plug_light(packs, light).ok()?;
    let texture = light.flare_bitmap.clone().filter(|_| light.flare_size > 0.0)?;
    Some(crate::CarLamp {
        position: at.w_axis.truncate().to_array(),
        dir: at.z_axis.truncate().to_array(),
        size: light.flare_size,
        bias_z: light.flare_bias_z,
        color: light.color,
        cone_deg: light.spot.map_or([180.0; 2], |s| [s[0], s[1]]),
        texture,
        night_only: light.night_only(),
    })
}

/// Flares of a car with a skin's own body, from its light helpers (name and place in the car). `NewApplyGeomSkin`
/// gives each helper a light of the vehicle's collector (+0x88 .. +0x98); all seven collectors name the same
/// files for the front, small front and rear lights.
pub fn skin_lamps(packs: &PackSet, helpers: &[(String, glam::Mat4)]) -> Vec<crate::CarLamp> {
    helpers
        .iter()
        .filter_map(|(name, at)| {
            let file = match name.as_str() {
                "FRLight1" | "FLLight1" => "CarFrontLight",
                "FRLight2" | "FLLight2" | "FRLight3" | "FLLight3" => "CarFrontLightSmall",
                "RRLight" | "RLLight" => "CarRearLight",
                _ => return None,
            };
            lamp(packs, &format!(r"Vehicles\Media\Light\{file}.Light.Gbx"), at)
        })
        .collect()
}

impl TextureSource for PakTextureSource {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        let load = || -> tmf_gbx::Result<(Image, bool)> {
            let mood_path = self.remap.apply(path);
            let r = match self.inner.loader.resolve(mood_path) {
                Err(_) if mood_path != path => self.inner.loader.resolve(path)?,
                r => r?,
            };
            let decode = |l| tmf_gbx::image::decode_image(&self.inner.packs.read_located(l)?);
            // a broken mood image falls back to the default one instead of to white
            let img = match self.remap.get(&r.image_plain_path) {
                Some((_, l)) => decode(l).or_else(|_| decode(&r.image)),
                None => decode(&r.image),
            }?;
            Ok((img, r.image_plain_path.to_ascii_lowercase().ends_with("seaheightpc3.tga")))
        };
        match load() {
            Ok((img, true)) => Ok(crate::texture::sea_normal_map(convert(img))),
            Ok((img, false)) => Ok(convert(img)),
            Err(e @ (tmf_gbx::Error::NoImage(_) | tmf_gbx::Error::Unsupported(_))) => {
                Err(TextureError::NoImage(e.to_string()))
            }
            Err(e) => Err(TextureError::Failed(e.to_string())),
        }
    }

    fn video(&self, path: &str) -> Option<Vec<u8>> {
        let mood_path = self.remap.apply(path);
        let r = self.inner.loader.resolve(mood_path).or_else(|_| self.inner.loader.resolve(path)).ok()?;
        tmf_bink::is_bink_path(&r.image_plain_path).then(|| self.inner.packs.read_located(&r.image).ok())?
    }

    fn for_mood(&self, mood: &MoodParams) -> Option<Arc<dyn TextureSource>> {
        let decoration = tmf_mood::read::mood_file(&mood.environment, mood.mood);
        match self.mood_remap(&decoration) {
            Ok(remap) => Some(Arc::new(PakTextureSource {
                inner: Arc::clone(&self.inner),
                remap,
                night: lights_on(mood),
            })),
            Err(e) => {
                eprintln!("Mood textures: {e}");
                None
            }
        }
    }

    fn headlight(&self, environment: &str) -> Option<crate::Headlight> {
        let solid = tmf_gbx::light::vehicle_solid_path(environment)?;
        let lights = tmf_gbx::light::vehicle_lights(self.inner.packs, solid).ok()?;
        let node = lights.iter().find(|l| l.name.ends_with("LightFProj"))?;
        let light = tmf_gbx::light::read_plug_light(self.inner.packs, node.light.as_deref()?).ok()?;
        let [tx, ty] = light.frustum_tangents()?;
        Some(crate::Headlight {
            // Row-major like every `GmIso4`; only the Bay projector is not the identity
            // (pitched 2.7° down).
            local: crate::linked::iso4(&node.location),
            tan: [tx, ty],
            range: light.frustum_far.unwrap_or(crate::renderer::HEADLIGHT_RANGE),
            fade_start: crate::renderer::HEADLIGHT_FADE_START,
            color: light.color,
            night_only: light.night_only(),
            texture: light.projector_bitmap?,
        })
    }

    fn car_lamps(&self, environment: &str) -> Vec<crate::CarLamp> {
        let Some(solid) = tmf_gbx::light::vehicle_solid_path(environment) else { return Vec::new() };
        let Ok(nodes) = tmf_gbx::light::vehicle_lights(self.inner.packs, solid) else { return Vec::new() };
        // The leading digit groups the lights (Stadium: 1RRLight, 2RRLight, 3RRLight at one spot, like 1ProjShad to
        // 3ProjShad); taken as detail levels, group 1 kept [V].
        nodes
            .iter()
            .filter(|n| n.name.starts_with('1'))
            .filter_map(|n| lamp(self.inner.packs, n.light.as_deref()?, &crate::linked::iso4(&n.location)))
            .collect()
    }

    fn linked_model(&self, solid_path: &str, block_name: &str) -> Option<Arc<crate::linked::LinkedModel>> {
        use crate::linked::{LinkedModel, LinkedPart, Spin, iso4};
        let solid = plain(solid_path);
        let env = solid.split(['\\', '/']).next()?;
        let link = iso4(&tmf_gbx::solid::link_location(self.inner.packs, env, block_name, solid)?);
        let parts: Vec<LinkedPart> = tmf_gbx::solid::solid_parts(self.inner.packs, solid)
            .into_iter()
            .filter_map(|p| {
                let (own, above) = p.trees.split_last()?;
                let m = &p.mesh;
                let vertices = (0..m.positions.len())
                    .map(|i| tmf_scene::Vertex { position: m.positions[i], normal: m.normals[i], color: m.colors[i], uv0: m.uvs[i] })
                    .collect();
                Some(LinkedPart {
                    mesh: tmf_scene::Mesh { vertices, indices: m.indices.clone() },
                    material: p.material,
                    parent: above.iter().fold(glam::Mat4::IDENTITY, |acc, t| acc * iso4(&t.location)),
                    own: iso4(&own.location),
                    spin: own.rotate.as_ref().map(|r| Spin {
                        axis: glam::Vec3::from_array(r.axis),
                        period_s: r.period_s,
                        phase: r.phase,
                        angle_from: r.angle_from,
                        angle_to: r.angle_to,
                    }),
                })
            })
            .collect();
        (!parts.is_empty()).then(|| Arc::new(LinkedModel { link, parts }))
    }

    fn solid_lights(&self, solid_path: &str) -> Option<Arc<crate::blocklight::SolidLights>> {
        let solid = plain(solid_path);
        if let Some(v) = lock(&self.inner.solid_lights).get(solid) {
            return v.clone();
        }
        let v = self.inner.read_solid_lights(solid).map(Arc::new);
        lock(&self.inner.solid_lights).insert(solid.to_string(), v.clone());
        v
    }

    fn prelight(&self, environment: &str) -> Option<[f32; 2]> {
        match tmf_gbx::collection::vertex_lighting(self.inner.packs, environment) {
            Ok(v) => Some(v.prelight_scale_trans()),
            Err(e) => {
                eprintln!("Vertexlicht {environment}: {e}");
                None
            }
        }
    }

    fn clouds(&self, environment: &str) -> Option<crate::clouds::CloudData> {
        if environment != "Stadium" {
            return None;
        }
        let path = r"Stadium\Media\Moods\Day\Clouds.FuncClouds.Gbx";
        let f = self.read(path)?;
        let root = f.root()?;
        let stops: Vec<[f32; 2]> = root
            .chunk(0x0503_a002)?
            .field("record_units")?
            .as_list()?
            .iter()
            .filter_map(|u| {
                let v = u.as_struct()?.iter().find(|x| x.name == "value")?.value.as_floats()?;
                (v.len() >= 2).then(|| [v[0], v[1]])
            })
            .collect();
        let main = root.chunk(0x0503_a004)?;
        let real = |name: &str| main.field(name).and_then(|v| v.as_f32());
        let mut data = crate::clouds::CloudData {
            profile: stops,
            start_height: real("real_3c")?,
            end_height: real("real_4c")?,
            wind: real("real_50")?,
            ..Default::default()
        };
        for img in main.field("images")?.as_list()? {
            let solid = ext_path(&f, plain(path), img.as_struct()?.iter().find(|x| x.name == "image").map(|x| &x.value))?;
            let sa = self.inner.read_keep(&solid)?;
            if data.texture.is_empty()
                && let Some(mat) = (1..16).filter_map(|i| sa.ref_path(&solid, i).or_else(|| sa.external_path(i))).find(|p| p.contains("Material"))
                && let Some(d) = self.describe_material(&mat)
            {
                data.texture = d.bitmap("Diffuse").or_else(|| d.bitmaps.first().map(|b| b.1.as_str())).unwrap_or("").to_string();
            }
            let mut visuals = Vec::new();
            for n in sa.nodes.values().filter(|n| n.class_id == 0x0901_0000) {
                let bbox = n.chunk(0x0900_600e).and_then(|c| c.field("bounding_box")).and_then(Value::as_floats);
                let Some(Value::Bytes { preview, len }) = n.chunk(0x0902_c004).and_then(|c| c.field("vertices")) else { continue };
                let Some(bbox) = bbox.filter(|b| b.len() == 6) else { continue };
                if preview.len() != *len || len % 24 != 0 {
                    continue;
                }
                let f32_at = |b: &[u8], o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
                visuals.push(crate::clouds::CloudVisual {
                    lo: [bbox[0], bbox[1], bbox[2]],
                    hi: [bbox[3], bbox[4], bbox[5]],
                    sprites: preview
                        .chunks_exact(24)
                        .map(|b| crate::clouds::CloudSprite {
                            pos: [f32_at(b, 0), f32_at(b, 4), f32_at(b, 8)],
                            size: f32_at(b, 12),
                            frame: u32::from_le_bytes(b[16..20].try_into().unwrap()),
                        })
                        .collect(),
                });
            }
            data.clusters.push(visuals);
        }
        Some(data)
    }

    fn tween_tracks(&self, material_path: &str) -> Vec<TweenTrack> {
        // Stadium\Media\Material\StadiumWarpFlagA... -> Stadium\Media\Solid\Other\StadiumWarpFlags.Solid.Gbx
        let p = plain(material_path);
        let Some((env, _)) = p.split_once('\\') else {
            return Vec::new();
        };
        if !p.contains("WarpFlag") {
            return Vec::new();
        }
        let solid = format!("{env}\\Media\\Solid\\Other\\{env}WarpFlags.Solid.Gbx");
        let Some(a) = self.read(&solid) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for n in a.nodes.values().filter(|n| n.class_id == 0x0503_1000) {
            let plug = n.chunk(0x0500_b005).and_then(|c| c.field("plug")).and_then(Value::as_floats);
            let keys = inline_node(&a, n.field("keys"));
            let times = keys.and_then(|k| k.chunk(0x0500_2001)).and_then(|c| c.field("x")).and_then(Value::as_floats);
            let frames = keys.and_then(|k| k.chunk(0x0503_0000)).and_then(|c| c.field("x")).and_then(Value::as_floats);
            if let (Some(plug), Some(times), Some(frames)) = (plug, times, frames)
                && plug.len() >= 2
            {
                out.push(TweenTrack {
                    period_s: plug[0],
                    phase: plug[1],
                    key_times: times.to_vec(),
                    // CFuncKeysNatural stores integers; the dump shows them as float bit patterns
                    frames: frames.iter().map(|f| f.to_bits()).collect(),
                });
            }
        }
        out
    }

    fn describe_material(&self, source_path: &str) -> Option<MaterialDesc> {
        let src = plain(source_path);
        let a = self.read(source_path)?;
        let root = a.root()?;
        let mut d = MaterialDesc::default();
        let mut own_flags = None;
        if let Some(custom) = inline_node(&a, root.field("custom_material")) {
            for b in custom
                .field("bitmaps")
                .and_then(Value::as_list)
                .unwrap_or(&[])
            {
                let Some(s) = b.as_struct() else { continue };
                let role = field(s, "name").and_then(Value::as_str).unwrap_or("");
                if let Some(p) = ext_path(&a, src, field(s, "bitmap")) {
                    d.bitmaps.push((role.to_string(), p));
                }
            }
            own_flags = custom.field("shader_apply_flags").and_then(Value::as_u32);
        }
        d.own_bitmaps = d.bitmaps.len();
        match ext_path(&a, src, root.field("model")) {
            Some(model) => {
                d.shader = self.model_shader(&model).unwrap_or_default();
                d.model = model;
            }
            None => {
                d.model = src.to_string();
                d.shader = pick_shader(&a, src, root, self.night).unwrap_or_default();
            }
        }
        if let Some(sh) = (!d.shader.is_empty())
            .then(|| self.shader(&d.shader))
            .flatten()
        {
            d.shader_flags = sh.flags;
            d.blend = sh.blend;
            d.shader_fresnel = sh.bitmaps.iter().find(|(r, _)| r.eq_ignore_ascii_case("Fresnel")).map(|(_, p)| p.clone());
            for (role, p) in &sh.bitmaps {
                if d.bitmap(role).is_none() {
                    d.bitmaps.push((role.clone(), p.clone()));
                }
            }
            for role in &sh.pos_roles {
                if let Some(s) = d.bitmap(role).and_then(|p| self.texture_pos_scale(p)) {
                    d.pos_scale.push((role.clone(), s));
                }
            }
            d.uv_transforms.clone_from(&sh.uv_transforms);
            d.lightmap_set = sh.lightmap_set;
            if let Some(f) = &sh.func
                && let Some(anim) = self.read(self.remap.apply(f)).or_else(|| self.read(f)).as_ref().and_then(read_uv_anim)
            {
                d.uv_anims.push(anim);
            }
        } else {
            d.blend = 1;
        }
        if let Some(f) = own_flags {
            d.shader_flags = f;
        }
        (d.lod_bias, d.tex_address) = d.diffuse().and_then(|p| self.texture_sampling(p)).unwrap_or_default();
        Some(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_word_picks_pc3_and_skips_unsupported() {
        // Entries of `TDiff_Spec_Nrm TOcc CSpecSoft.Material.Gbx` and `VDep Fence.Material.Gbx`.
        assert!(device_word(0x0000_0003) <= SUPPORTED_DEVICE);
        assert!(device_word(0x0001_0002) <= SUPPORTED_DEVICE);
        assert!(device_word(0x0004_0002) > SUPPORTED_DEVICE);
        assert!(device_word(0x0300_0003) > SUPPORTED_DEVICE);
    }

    fn source() -> Option<PakTextureSource> {
        let dir = std::env::var_os("TMF_PACKS_DIR")
            .map(std::path::PathBuf::from)
            .or_else(|| tmf_paths::find_packs(None))?;
        PakTextureSource::open(&dir).ok()
    }

    /// The small mips of the Bay grid are solid, so it closes a level too early without its bias. Crowns of the Coast trees
    /// reach over the edge of their atlas.
    #[test]
    #[ignore = "needs the game packs"]
    fn bitmaps_bring_their_mip_bias_and_edges() {
        let s = source().expect("packs");
        let bias = |m: &str| s.describe_material(m).expect("material").lod_bias;
        assert_eq!(bias(r"Bay\Media\Material\BayPlatformFloor.Material.Gbx"), -1.0);
        assert_eq!(bias(r"Bay\Media\Material\BayConcrete.Material.Gbx"), 0.0);
        let address = |m: &str| s.describe_material(m).expect("material").tex_address;
        assert_eq!(address(r"Coast\Media\Material\CoastVegetation.Material.Gbx"), 0b1010);
        assert_eq!(address(r"Bay\Media\Material\BayPlatformFloor.Material.Gbx"), 0);
    }

    /// Every backdrop solid that casts no shadow is in the packs under its packed name.
    #[test]
    #[ignore = "needs game data"]
    fn backdrop_solids_exist() {
        let s = source().expect("packs");
        for p in crate::tie::BACKDROPS {
            let r = s.inner.packs.resolve(p).unwrap_or_else(|| panic!("{p}"));
            assert_eq!(tmf_pak::paths::hash_pack_path(p).as_deref(), Some(s.inner.packs.desc(r).path.as_str()));
        }
    }

    /// The saved flag words of the materials agree with the rule that makes them: blended unless the base texture is `Alpha01`.
    #[test]
    #[ignore = "needs game data"]
    fn cut_outs_have_alpha01_textures() {
        use crate::material::{SHADER_ALPHA, SHADER_ALPHA_BLENDED};
        let s = source().expect("packs");
        let (mut cut, mut blended, mut odd) = (0, 0, 0);
        for e in s.inner.packs.find_by_class(0x0907_9000) {
            let path = s.inner.loader.catalog().plain_path(e.file_ref).unwrap_or(e.path).to_string();
            let Some(d) = s.describe_material(&path) else { continue };
            if d.blend != 0xa4 || d.shader_flags & SHADER_ALPHA == 0 {
                continue;
            }
            let Some(b) = d.diffuse().and_then(|b| s.read(b)) else { continue };
            let Some(flags) = b.root().and_then(|r| r.field("flags")).and_then(Value::as_u32) else { continue };
            let alpha01 = flags & 0x20_0000 != 0;
            if alpha01 { cut += 1 } else { blended += 1 }
            if alpha01 != (d.shader_flags & SHADER_ALPHA_BLENDED == 0) {
                odd += 1;
                println!("ODD {path} {} flags {:08x} texture {:?} {flags:08x}", d.shader, d.shader_flags, d.diffuse());
            }
        }
        println!("{cut} cut out, {blended} blended");
        assert!(odd == 0 && cut > 20 && blended > 20);
    }

    #[test]
    #[ignore = "needs game data"]
    fn car_lamps_read() {
        let s = source().expect("packs");
        let island = s.car_lamps("Island");
        let rear: Vec<_> = island.iter().filter(|l| l.color == [1.0, 0.0, 0.0]).collect();
        assert_eq!(rear.len(), 2);
        assert!(rear.iter().all(|l| l.size == 1.0 && l.bias_z == 0.5 && !l.night_only && l.dir[2] < -0.99));
        assert!(island.iter().filter(|l| l.color == [1.0; 3]).all(|l| l.night_only && l.dir[2] > 0.99));
        assert!(island.iter().all(|l| l.texture.ends_with("VehicleFXFlare.Texture.gbx")));
        assert_eq!(s.car_lamps("Stadium").len(), 1);
        let desert = s.car_lamps("Speed");
        assert!(desert.iter().any(|l| l.color == [1.0, 0.0, 0.0] && (glam::Vec3::from_array(l.position) - glam::Vec3::new(0.6, 0.9, -2.3)).length() < 1e-3), "{desert:?}");
        let at = glam::Mat4::from_translation(glam::Vec3::new(0.7, 0.6, -2.3));
        let helpers = ["RRLight", "FLLight1", "FLLight3", "LightFProj"].map(|n| (n.to_string(), at));
        let lamps = skin_lamps(s.inner.packs, &helpers);
        assert_eq!(lamps.iter().map(|l| l.color).collect::<Vec<_>>(), [[1.0, 0.0, 0.0], [1.0; 3], [1.0; 3]]);
        assert!(lamps.iter().all(|l| l.position == [0.7, 0.6, -2.3]));
    }

    #[test]
    #[ignore = "needs game data"]
    fn sky_domes_read_clouds_transform() {
        let s = source().expect("packs");
        for (p, offset) in [
            (r"Island\Media\Material\IslandSky.Material.Gbx", 0.465_164),
            (r"Speed\Media\Material\SpeedSky.Material.Gbx", 0.181_662),
        ] {
            let d = s.describe_material(p).expect(p);
            assert!(d.sky_panorama(), "{p}: {}", d.shader);
            let t = d.uv_transform("Clouds").expect("Clouds transform");
            assert_eq!(t[..4], [5.0, 0.0, 0.0, 5.0], "{p}");
            assert!((t[4] - offset).abs() < 1e-5 && (t[5] - offset).abs() < 1e-5, "{p}: {t:?}");
            assert!(d.diffuse().is_some_and(|b| b.contains("Sky")), "{p}: {:?}", d.diffuse());
            let a = d.uv_anim("Clouds").expect("SkyCeiling func");
            assert_eq!((a.period_s, a.from, a.to, a.scale), (500.0, [0.0; 2], [1.0; 2], [5.0; 2]), "{p}");
        }
        let d = s.describe_material(r"Sky\Media\Material\SkyDay.Material.Gbx").expect("SkyDay");
        assert!(!d.sky_panorama());
    }

    #[test]
    #[ignore = "needs game data"]
    fn stadium_materials_from_packs() {
        use crate::material::{MaterialClass, classify_desc};
        let s = source().expect("packs");
        let m = |p: &str| tmf_scene::Material {
            source_path: p.into(),
            ..Default::default()
        };
        let class = |p: &str| {
            let d = s.describe_material(p).expect(p);
            (classify_desc(&m(p), &d, tmf_scene::RenderLayer::World), d)
        };

        let (c, d) = class(r"Stadium\Media\Material\StadiumRoad.Material.Gbx");
        assert_eq!(c, Some(MaterialClass::Opaque));
        assert_eq!(d.diffuse(), Some(r"Stadium\Media\Texture\StadiumRoadD.Texture.gbx"));
        for role in ["Normal", "Occlusion", "Specular", "ReflectSoft", "Fresnel", "Lighting", "PreLightGen"] {
            assert!(d.bitmap(role).is_some(), "{role}");
        }
        // shader defaults fill roles the material does not set
        assert!(d.bitmap("Clouds").is_some_and(|p| p.ends_with("DefaultClouds.Texture.Gbx")));
        assert!(d.shader.ends_with(r"TDiff_Spec_Nrm TOcc CSpecSoft PC3.Shader.Gbx"), "{}", d.shader);

        let (c, _) = class(r"Stadium\Media\Material\StadiumWarpAuventAlpha.Material.Gbx");
        assert_eq!(c, Some(MaterialClass::AlphaTest));
        let (c, _) = class(r"Stadium\Media\Material\StadiumWarpGlass.Material.Gbx");
        assert_eq!(c, Some(MaterialClass::AlphaBlend));
        let (c, _) = class(r"Stadium\Media\Material\StadiumStartSignGlow.Material.Gbx");
        assert_eq!(c, Some(MaterialClass::Additive));
        // night-only glow: the day shader is `Invisible`
        let (c, _) = class(r"Stadium\Media\Material\StadiumWarpSpotsGlowBack.Material.Gbx");
        assert_eq!(c, None);
        let (c, d) = class(r"Stadium\Media\Material\StadiumGrass.Material.Gbx");
        assert_eq!(c, Some(MaterialClass::Opaque));
        assert_eq!(d.diffuse(), Some(r"Stadium\Media\Texture\StadiumGrass1.Texture.gbx"));
        let (c, _) = class(r"Stadium\Media\Material\StadiumRoadTurbo.Material.Gbx");
        assert_eq!(c, Some(MaterialClass::Opaque));
    }

    #[test]
    #[ignore = "needs game data"]
    fn night_mood_picks_shader_b() {
        use crate::material::{MaterialClass, classify_desc};
        let s = source().expect("packs");
        let night = s
            .for_mood(&tmf_mood::MoodParams {
                is_night: true,
                ..tmf_mood::MoodParams::defaults("Stadium", tmf_mood::Mood::Night)
            })
            .expect("night source");
        let m = |p: &str| tmf_scene::Material {
            source_path: p.into(),
            ..Default::default()
        };
        let glow = r"Stadium\Media\Material\StadiumWarpSpotsGlowBack.Material.Gbx";
        let d = night.describe_material(glow).expect("glow");
        assert_eq!(
            classify_desc(&m(glow), &d, tmf_scene::RenderLayer::World),
            Some(MaterialClass::Additive),
            "{}",
            d.shader
        );
        let road = r"Stadium\Media\Material\StadiumRoad.Material.Gbx";
        let d = night.describe_material(road).expect("road");
        assert!(d.shader.ends_with(r"TDiff_Spec_Nrm TLight CSpecSoft PC3.Shader.Gbx"), "{}", d.shader);
        let glass = r"Stadium\Media\Material\StadiumWarpGlass.Material.Gbx";
        let (d, day) = (night.describe_material(glass).expect("glass"), s.describe_material(glass).expect("glass"));
        assert!(d.no_ambient() && !day.no_ambient(), "{} / {}", d.shader, day.shader);
        // the day source keeps its own cache entries
        let d = s.describe_material(road).expect("road");
        assert!(d.shader.ends_with(r"TDiff_Spec_Nrm TOcc CSpecSoft PC3.Shader.Gbx"), "{}", d.shader);
    }

    /// No cut-out that casts brings its own alpha reference (`CPlugMaterialCustom` 0x0903a00d, `CPlugShaderApply` 0x09026008), so
    /// `CASTER_ALPHA` in shader.wgsl holds for all of them. The grass strips have one but cast nothing.
    #[test]
    #[ignore = "needs game data"]
    fn cut_outs_cast_with_the_common_alpha_reference() {
        use crate::material::{MaterialClass, classify_desc};
        let s = source().expect("packs");
        let mut paths: Vec<String> = s
            .inner
            .packs
            .find_by_class(0x0907_9000)
            .into_iter()
            .map(|e| s.inner.loader.catalog().plain_path(e.file_ref).unwrap_or(e.path).to_string())
            .collect();
        paths.sort();
        paths.dedup();
        let (mut cuts, mut own) = (0, Vec::new());
        for p in &paths {
            let Some(d) = s.describe_material(p) else { continue };
            let m = tmf_scene::Material { source_path: p.clone(), ..Default::default() };
            let cut = d.cut_out() || classify_desc(&m, &d, tmf_scene::RenderLayer::World) == Some(MaterialClass::AlphaTest);
            if !cut || d.fence() || d.shader.starts_with("Menu") {
                continue;
            }
            cuts += 1;
            if let Some(f) = s.read(p).as_ref().and_then(|a| inline_node(a, a.root()?.field("custom_material"))?.chunk(0x0903_a00d)?.field("flags")?.as_u32())
                && f & 0x100 != 0
            {
                own.push(format!("{p}: {f:08x}"));
            }
            if let Some(f) = s.read(&d.shader).as_ref().and_then(|a| a.root()?.field("apply_field_a")?.as_u32())
                && f >> 24 & 7 != 6
            {
                own.push(format!("{}: {f:08x}", d.shader));
            }
        }
        assert!(cuts > 40, "{cuts}");
        assert!(own.is_empty(), "{own:#?}");
    }

    #[test]
    #[ignore = "needs game data"]
    fn mood_redirects() {
        let s = source().expect("packs");
        for mood in tmf_mood::Mood::ALL {
            let r = s
                .mood_remap(&tmf_mood::read::mood_file("Stadium", mood))
                .expect("remap");
            let mut v: Vec<_> = r.iter().collect();
            v.sort();
            for (d, p) in v {
                println!("{mood:?}: {d} -> {p}");
            }
        }
    }

    /// Average colour of each face's smallest mip of the block shader cubes, default vs mood.
    #[test]
    #[ignore = "needs game data"]
    fn mood_cube_colours() {
        let s = source().expect("packs");
        let d = s
            .describe_material(r"Stadium\Media\Material\StadiumRoad.Material.Gbx")
            .expect("road");
        let mut p = tmf_mood::MoodParams::defaults("Stadium", tmf_mood::Mood::Sunset);
        for role in ["CubeAmbient", "ReflectSoft", "Fresnel"] {
            let path = d.bitmap(role).expect(role);
            for mood in [None, Some(tmf_mood::Mood::Day), Some(tmf_mood::Mood::Sunset), Some(tmf_mood::Mood::Night)] {
                let src: Arc<dyn TextureSource> = match mood {
                    None => Arc::new(PakTextureSource { inner: Arc::clone(&s.inner), remap: Arc::clone(&s.remap), night: false }),
                    Some(m) => {
                        p.mood = m;
                        s.for_mood(&p).expect("mood")
                    }
                };
                let img = src.load(path).expect(path);
                let faces = if img.cube { 6 } else { 1 };
                let levels = img.mips.len() / faces;
                let mut out = Vec::new();
                for f in 0..faces {
                    let face = crate::texture::TextureImage {
                        format: img.format,
                        width: img.width,
                        height: img.height,
                        mips: img.mips[f * levels..(f + 1) * levels].to_vec(),
                        cube: false,
                    };
                    let pf = crate::texture::prepare(face, false, crate::texture::TextureQuality::Full).expect("prep");
                    let m = pf.mips.last().expect("mip");
                    let n = (m.len() / 4).max(1) as f32;
                    let avg: Vec<u32> = (0..4)
                        .map(|c| (m.iter().skip(c).step_by(4).map(|&v| f32::from(v)).sum::<f32>() / n) as u32)
                        .collect();
                    out.push(avg);
                }
                println!("{role} {mood:?} {}x{} {:?}: {out:?}", img.width, img.height, img.format);
            }
        }
    }

    /// Writes shading tables and maps per mood (first mip as PPM) to `TMF_DUMP_DIR` and prints
    /// their mean colours, for checking orientations and scales against the captures.
    #[test]
    #[ignore = "needs game data"]
    fn dump_mood_textures() {
        let Some(dir) = std::env::var_os("TMF_DUMP_DIR") else { return };
        let s = source().expect("packs");
        for (env, m) in [
            ("Island", r"Island\Media\Material\IslandSea"),
            ("Island", r"Island\Media\Material\IslandWarpSea"),
            ("Island", r"Island\Media\Material\IslandSeaGround"),
            ("Bay", r"Bay\Media\Material\BaySea"),
            ("Coast", r"Coast\Media\Material\CoastSea"),
            ("Coast", r"Coast\Media\Material\CoastWarpSea"),
            ("Rally", r"Rally\Media\Material\RallyWater"),
            ("Rally", r"Rally\Media\Material\RallyWarpLake"),
            ("Speed", r"Speed\Media\Material\SpeedWater"),
            ("Stadium", r"Stadium\Media\Material\StadiumWater"),
            ("Stadium", r"Sky\Media\Material\SkyDay"),
            ("Stadium", r"Sky\Media\Material\SkySunset"),
        ] {
            let src = s.for_mood(&tmf_mood::MoodParams::defaults(env, tmf_mood::Mood::Day)).expect("mood");
            println!("{m}: {:?}", src.describe_material(&format!("{m}.Material.Gbx")));
        }
        for m in [tmf_mood::Mood::Day, tmf_mood::Mood::Sunset, tmf_mood::Mood::Night] {
            let src = s.for_mood(&tmf_mood::MoodParams::defaults("Stadium", m)).expect("mood");
            for (name, path) in [
                ("clouds", r"Techno\Media\Texture\DefaultClouds.Texture.Gbx"),
                ("roadL", r"Stadium\Media\Texture\StadiumRoadL.Texture.gbx"),
                ("fresnelspec", r"Techno2\Media\Texture\FresnelSpec.Texture.gbx"),
                ("roadS", r"Stadium\Media\Texture\StadiumRoadS.Texture.gbx"),
                ("stripe", r"Stadium\Media\Texture\StadiumGrassStripe.Texture.Gbx"),
                ("grassfresnel", r"Techno2\Media\Texture\GrassFresnel.Texture.Gbx"),
                ("roadN", r"Stadium\Media\Texture\StadiumRoadN.Texture.gbx"),
                ("envfresnel", r"Effects\Media\Texture\EnvFresnelPC3.Texture.gbx"),
                ("grass1", r"Stadium\Media\Texture\StadiumGrass1.Texture.gbx"),
                ("spotsglow", r"Stadium\Media\Texture\StadiumWarpSpotsGlow.Texture.gbx"),
                ("spotsL", r"Stadium\Media\Texture\StadiumWarpL.Texture.gbx"),
                ("startsignD", r"Stadium\Media\Texture\StadiumStartSignD.Texture.gbx"),
                ("cloudshorizon", r"Sky\Media\Texture\CloudsHorizonSunny.Texture.Gbx"),
                ("seanormal", r"Techno\Media\Texture\SeaSxSySzPC3.Texture.Gbx"),
                ("seafresnel", r"Techno\Media\Texture\SeaFresnel2dPC2.Texture.gbx"),
                ("seafresnel1", r"Techno\Media\Texture\SeaFresnel2dPC1.Texture.gbx"),
                ("seadudv", r"Techno\Media\Texture\SeaDuDvPC2_4.Texture.Gbx"),
                ("waternormal", r"Rally\Media\Texture\WaterSxSySzPC3.Texture.Gbx"),
            ] {
                let img = src.load(path).expect(path);
                let p = crate::texture::prepare(img, false, crate::texture::TextureQuality::Full).expect("prep");
                let (w, h) = (p.width, p.height);
                let px = &p.mips[0];
                let mut f = std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}-{m:?}.ppm"))).expect("file");
                use std::io::Write;
                writeln!(f, "P6 {w} {h} 255").expect("hdr");
                let rgb: Vec<u8> = px.chunks(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
                f.write_all(&rgb).expect("write");
                let mut fa = std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}-{m:?}-a.pgm"))).expect("file");
                writeln!(fa, "P5 {w} {h} 255").expect("hdr");
                let a: Vec<u8> = px.chunks(4).map(|c| c[3]).collect();
                fa.write_all(&a).expect("write");
                let n = (px.len() / 4) as f32;
                let avg: Vec<f32> = (0..4).map(|c| px.iter().skip(c).step_by(4).map(|&v| f32::from(v)).sum::<f32>() / n).collect();
                println!("{name} {m:?} {w}x{h} avg {avg:?}");
            }
        }
    }
}
