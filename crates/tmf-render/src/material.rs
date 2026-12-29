//! Material class and texture roles.
//!
//! Preferred: [`MaterialDesc`] read from the material GBX (bitmap roles, shader flags and blend
//! mode, see [`classify_desc`]). Fallback when no description is available: words of the
//! material/bitmap names ([`classify`]); plain names are split into words and matched whole, so
//! "Planet" does not count as "net".

use tmf_scene::{Material, RenderLayer};

/// What the material GBX says about drawing: bitmaps by role and the render state of the shader
/// the original picks on a PC3-class card (`TextureSource::describe_material`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MaterialDesc {
    /// `(role, plain bitmap path)`: the material's own bitmaps first, then the shader's defaults
    /// for roles the material does not set.
    pub bitmaps: Vec<(String, String)>,
    /// How many of `bitmaps` the material sets itself (the rest are shader defaults).
    pub own_bitmaps: usize,
    /// Base material (`Techno2\Media\Material\TDiff_Spec_Nrm TOcc CSpecSoft.Material.Gbx`).
    pub model: String,
    /// Chosen shader file; empty if the material has none.
    pub shader: String,
    /// CPlugShader flag word (chunk 0x09002016, overridden by the material's custom copy in
    /// chunk 0x0903a00d). Bits used here, read off the packs: 0x4 depth bias (`TAdd ZBias`,
    /// `ShadowSkirt`), 0x80 alpha used, 0x100 alpha blended, 0x400 double sided (`… 2Sided`).
    pub shader_flags: u32,
    /// Low byte of chunk 0x09026008 (first field): blend factors as nibbles, low = source,
    /// high = destination. Seen: 0x01 none, 0xa4 alpha blend, 0x21/0x24 additive (dst one),
    /// 0x06 modulate, 0x81 sky.
    pub blend: u32,
    /// Roles the shader maps by world position (`GbxVPositionToTexCoordN`, bitmap apply
    /// coord_index 0x000F9004, terrain shaders `PDiff PDiff PA …`, `PDisp PDiff …`) with the
    /// texture's metres-to-UV scale (CPlugBitmap chunk 0x0901101c, first two floats; the second is
    /// negative for most blend maps: v runs against world z).
    pub pos_scale: Vec<(String, [f32; 2])>,
    /// 2x3 texture transforms of the shader's bitmap applies by role (`[a, b, c, d, tu, tv]`,
    /// `u' = a u + c v + tu`, `v' = b u + d v + tv`; only diagonal ones seen).
    pub uv_transforms: Vec<(String, [f32; 6])>,
    /// `CFuncShaderLayerUV` kind 4 of the shader (chunk 0x0900200e `legacy_a`, after the mood remap) by layer name.
    pub uv_anims: Vec<(String, UvAnim)>,
    /// Texture coordinate set the shader's `PreLightGen` (lightmap) apply reads (chunk 0x09047007 coord_index,
    /// bits 15-19); `None` without such an apply or for generated coordinates.
    pub lightmap_set: Option<usize>,
    /// The shader's own `Fresnel` default, also when the material overrides it.
    pub shader_fresnel: Option<String>,
    /// `MipMapLodBiasDefault` of the diffuse bitmap (`CPlugBitmap` +0x18, fourth word after the flags of its image chunk).
    pub lod_bias: f32,
    /// `TexAddressU` (low two bits) and `TexAddressV` of the diffuse bitmap: 0 wrap, 1 mirror, 2 clamp, 3 border. Bits 25 to 28
    /// of the flags of its image chunk; the sampler takes them over (analysis of the original executable, device analysis of the original executable).
    pub tex_address: u32,
}

/// `CFuncShaderLayerUV` kind 4 (chunk 0x0501500d `[u0, v0, u1, v1, su, sv]`): `uv' = uv * s + lerp(p0, p1, t / period)`.
/// Read off the files [V]: the sky domes' stored 2x3 transform is `[5, 0, 0, 5, x, x]` with the func's scale 5 and an
/// offset between p0 = 0 and p1 = 1 (a snapshot); the moods' ground cloud funcs (scale 0.0005, 342 s) and the sky
/// ceilings (500 s) give wind speeds of 6 to 14 m/s that way.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UvAnim {
    pub period_s: f32,
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub scale: [f32; 2],
}

pub const SHADER_DEPTH_BIAS: u32 = 0x4;
pub const SHADER_ALPHA: u32 = 0x80;
pub const SHADER_ALPHA_BLENDED: u32 = 0x100;
pub const SHADER_DOUBLE_SIDED: u32 = 0x400;

/// Roles that carry the base colour, in order of preference.
const DIFFUSE_ROLES: &[&str] = &[
    "Diffuse", "Advert", "Glow", "Blend1", "SoilFix", "FenceA", "Translucent",
];

impl MaterialDesc {
    pub fn bitmap(&self, role: &str) -> Option<&str> {
        self.bitmaps
            .iter()
            .find(|(r, _)| r.eq_ignore_ascii_case(role))
            .map(|(_, p)| p.as_str())
    }

    /// The base colour bitmap, the material's own before shader defaults (car glass sets
    /// `Translucent`, its shader's `Diffuse` default is a cube map); else the first bitmap that
    /// is not a helper (cube, fresnel, lightmap, clouds).
    pub fn diffuse(&self) -> Option<&str> {
        let own = &self.bitmaps[..self.own_bitmaps.min(self.bitmaps.len())];
        fn by_role(list: &[(String, String)]) -> Option<&str> {
            DIFFUSE_ROLES.iter().find_map(|r| {
                list.iter()
                    .find(|(x, _)| x.eq_ignore_ascii_case(r))
                    .map(|(_, p)| p.as_str())
            })
        }
        by_role(own).or_else(|| by_role(&self.bitmaps)).or_else(|| {
            self.bitmaps
                .iter()
                .find(|(r, p)| {
                    !matches!(
                        r.as_str(),
                        "Normal"
                            | "Specular"
                            | "Occlusion"
                            | "ReflectSoft"
                            | "Fresnel"
                            | "Lighting"
                            | "PreLightGen"
                            | "Clouds"
                            | "Stripe"
                            | "BlendI"
                            | "Mask"
                            | "CubeSxSySz"
                            | "EnvCubic"
                    ) && !p.is_empty()
                })
                .map(|(_, p)| p.as_str())
        })
    }

    /// `Effects\Media\Shader\Invisible.Shader.Gbx`: drawn by nothing on this device (e.g. night
    /// glows during the day, `TAdd Night`).
    pub fn invisible(&self) -> bool {
        let stem = self.shader.rsplit(['\\', '/']).next().unwrap_or("");
        stem.eq_ignore_ascii_case("Invisible.Shader.Gbx")
    }

    /// Sky domes of the non-Stadium environments (`IslandSkyPC1`, `Techno\SkyPC0` under `SpeedSky`): fixed-function
    /// applies `Clouds` (ceiling, set 0 with a 2x3 transform), `Panorama` (set 1, coord_index 0x8000), vertex colour.
    pub fn sky_panorama(&self) -> bool {
        let stem = self.shader.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
        stem.contains("sky") && self.bitmap("Panorama").is_some() && self.bitmap("Clouds").is_some()
    }

    pub fn uv_transform(&self, role: &str) -> Option<[f32; 6]> {
        self.uv_transforms.iter().find(|(r, _)| r.eq_ignore_ascii_case(role)).map(|(_, t)| *t)
    }

    /// Start lights of the United environments (`IslandTrafficLightPC1`, `SpeedAnimatedTrafficLight`): a `Glow` apply
    /// (apply_flags 3, added) on the first set shows one third of the glow atlas per light phase.
    pub fn traffic_glow(&self) -> bool {
        let stem = self.shader.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
        stem.contains("trafficlight") && self.bitmap("Glow").is_some()
    }

    pub fn uv_anim(&self, role: &str) -> Option<UvAnim> {
        self.uv_anims.iter().find(|(r, _)| r.eq_ignore_ascii_case(role)).map(|(_, a)| *a)
    }

    /// `VDep Fence PC3`: vertical strips with grass blade silhouettes around grass blocks.
    pub fn fence(&self) -> bool {
        self.shader.contains("VDep Fence")
    }

    /// The Techno sea shaders (`SeaTrans*`, `SeaMultiY*`, `SeaPC*`): seas and lakes of all
    /// environments, whose physics material is not always flagged as water.
    pub fn sea(&self) -> bool {
        self.shader_stem_starts("sea")
    }

    /// `RallyWarpLake*` (HLSL `RallyLakeWarpPC3`): the far lakes of Rally, opaque with a fixed
    /// base colour and a flat normal.
    pub fn flat_lake(&self) -> bool {
        self.shader_stem_starts("rallywarplake")
    }

    /// `SeaTransMultiY*`: the Rally sea/lake shader: the bump fades with the reflection's alpha.
    pub fn multi_y(&self) -> bool {
        self.shader_stem_starts("seatransmultiy") || self.shader_stem_starts("seamultiy")
    }

    /// `TDiffG … CSpecL`, `CSpecL_Pixel`: vertex-lit blocks of the non-Stadium environments with a
    /// sun specular term (`Light * Diffuse * 2 * Clouds + SunRGB * Spec * Gloss`).
    pub fn cspec(&self) -> bool {
        let stem = self.shader.rsplit(['\\', '/']).next().unwrap_or("");
        stem.starts_with("TDiffG") && stem.contains("CSpecL")
    }

    /// `TDiff_Spec_Nrm TLight CSpecSoft NoLightV PC3`: the night shader of the `… NoLightV` models (stadium roof), which runs the
    /// pixel shader `TDiff_Spec_Nrm TLight CSpecSoft NoAmbient PC3.PHlsl`.
    pub fn no_ambient(&self) -> bool {
        let stem = self.shader.rsplit(['\\', '/']).next().unwrap_or("");
        stem.starts_with("TDiff") && stem.contains("TLight") && stem.contains("NoLightV")
    }

    /// `TDiffG_SelfI CSpecL` (night variant of the `… CSpecL NightSI` models, run in Sunset and Night): adds the
    /// `SelfIllum` bitmap (lit windows) to `Diffuse * Light + Gloss * Specular`.
    pub fn self_illum(&self) -> bool {
        let stem = self.shader.rsplit(['\\', '/']).next().unwrap_or("");
        stem.to_ascii_lowercase().contains("_selfi") && self.cspec() && self.bitmap("SelfIllum").is_some()
    }

    /// A shader that is not `IsDoubleSided`: the `CPlugShader` parameter 0x09002000 holds bit 10 of the
    /// flag word in the original; every `… 2Sided` shader has it, `TDiff PX2 Trans` does not.
    pub fn one_sided(&self) -> bool {
        !self.shader.is_empty() && self.shader_flags & SHADER_DOUBLE_SIDED == 0
    }
    /// `IslandWindowsPC3` (`IslandWindowsMip[Night]PC3`): glass without a diffuse map, colour from the `EnvCubic`
    /// reflection, alpha from the `Fresnel` table (`EnvFresnelGlass`) plus the sun lobe.
    pub fn island_windows(&self) -> bool {
        self.shader_stem_starts("islandwindows")
    }

    /// The vertex-lit `Techno\` shaders of the non-Stadium environments (`TDiff PX2`, `PDiff PDiff PA PX2`,
    /// `PDisp …`, `TDiffG PX2 CSpecL`, `Tex Pos ROutL`): Color0/Color1 from `DGbxVGenCodePC3_Prelight*`, no
    /// lightmap sampler. Self-lit, pre-lit, sea, sky, tunnel and editor shaders are not.
    pub fn vertex_lit(&self) -> bool {
        let p = self.shader.replace('/', "\\").to_ascii_lowercase();
        let stem = p.rsplit('\\').next().unwrap_or("");
        p.starts_with("techno\\")
            && !["tselfi", "prelight", "sea", "sky", "originaltunnel", "editorhelpers"]
                .iter()
                .any(|x| stem.starts_with(x))
    }

    /// Blend factors of a translucent surface, but a base texture marked `Alpha01` (`CPlugBitmap` flag 0x200000): the
    /// original takes the blended bit away again (`ComputeRequireAlphaBlending`, TmForever.analysis of the original executable), draws with
    /// alpha test and depth writes and before everything sorted by distance (0analysis of the original executable).
    pub fn cut_out(&self) -> bool {
        self.blend == 0xa4 && self.shader_flags & (SHADER_ALPHA | SHADER_ALPHA_BLENDED) == SHADER_ALPHA
    }

    /// What passes the alpha test of a [`cut_out`](Self::cut_out) (above 128, `Alpha01ClipRef`) is still blended with its
    /// alpha: `Alpha01BlendEdges`, on by default (analysis of the original executable), for shaders with bit 31. Far away
    /// a grid lets the background through that way.
    pub fn blends_edges(&self) -> bool {
        self.cut_out() && self.shader_flags & 0x8000_0000 != 0
    }

    /// `… 2Sided …`: `DGbxVGenCodePC3_Prelight_NoDot` (foliage).
    pub fn two_sided_light(&self) -> bool {
        self.shader.to_ascii_lowercase().contains("2sided")
    }

    /// The horizon painted on a ring around the map (`IslandSkyPC1`, `Techno\...\SkyPC0`); not the generic dome
    /// `Sky\...\SkyDay` (TMVS engine.cpp:1848 `isPaintedHorizon`).
    pub fn painted_horizon(&self) -> bool {
        let file = self.shader.rsplit(['\\', '/']).next().unwrap_or("");
        file.contains("SkyPC") && !self.shader.contains("\\Sky\\") && !self.shader.contains("\\Menu")
    }

    /// `SoilGen21`, `SoilFix`, `SoilFixToGen21` (Stadium dirt hills and roads).
    pub fn soil(&self) -> bool {
        self.shader_stem_starts("soil")
    }

    fn shader_stem_starts(&self, prefix: &str) -> bool {
        let stem = self.shader.rsplit(['\\', '/']).next().unwrap_or("");
        stem.get(..prefix.len()).is_some_and(|s| s.eq_ignore_ascii_case(prefix))
    }
}

/// Class from the shader render state. `None`: the material is not drawn.
/// Race banners, one mesh for both directions: without depth writes the rear one covers the front one, mirrored. The
/// other cut-outs (foliage, grids) stay blended, unlike the original: as cut-outs they cost 0.4 to 0.9 ms of GPU time
/// per frame on an Arc 140V.
fn layered_signs(source_path: &str) -> bool {
    source_path.to_ascii_lowercase().contains("flags")
}

pub fn classify_desc(m: &Material, d: &MaterialDesc, layer: RenderLayer) -> Option<MaterialClass> {
    if d.invisible() {
        return None;
    }
    if d.fence() {
        return Some(MaterialClass::AlphaTest);
    }
    if layer == RenderLayer::Background {
        return Some(MaterialClass::Sky);
    }
    if m.water || d.sea() || d.flat_lake() {
        return Some(MaterialClass::Water);
    }
    // Bay's `BayWarpSeaGround` has blend bitmaps but no shader and lies partly above the sea
    // surface; the sea grounds with a shader (Island, Coast) stay ordinary geometry.
    if d.shader.is_empty() && !d.bitmaps.is_empty() && {
        let p = m.source_path.to_ascii_lowercase();
        p.contains("seaground") || p.contains("undersea") || p.contains("subsea")
    } {
        return Some(MaterialClass::Underwater);
    }
    let f = d.shader_flags;
    let dst = (d.blend >> 4) & 0xf;
    let src = d.blend & 0xf;
    Some(if dst == 2 {
        MaterialClass::Additive
    } else if f & SHADER_DEPTH_BIAS != 0 && f & SHADER_ALPHA != 0 {
        MaterialClass::Decal
    } else if d.cut_out() && layered_signs(&m.source_path) {
        MaterialClass::AlphaTest
    } else if f & SHADER_ALPHA_BLENDED != 0 || dst == 0xa || src == 6 {
        MaterialClass::AlphaBlend
    } else if f & SHADER_ALPHA != 0 {
        MaterialClass::AlphaTest
    } else {
        MaterialClass::Opaque
    })
}

/// Declaration order is the pass order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MaterialClass {
    Opaque,
    /// Cutouts (fences, foliage): alpha test, two-sided, writes depth.
    AlphaTest,
    /// Booster pads, markings: blended with depth bias and no depth writes, as TM draws them
    /// (trackmania-internals, gotchas.md).
    Decal,
    /// Drawn only into the water refraction target (below the water level).
    Underwater,
    /// Background layer: camera rotation only.
    Sky,
    Water,
    /// Sorted back to front.
    AlphaBlend,
    /// Order-independent.
    Additive,
}

impl MaterialClass {
    pub const ALL: [MaterialClass; 8] = [
        MaterialClass::Opaque,
        MaterialClass::AlphaTest,
        MaterialClass::Decal,
        MaterialClass::Underwater,
        MaterialClass::Sky,
        MaterialClass::Water,
        MaterialClass::AlphaBlend,
        MaterialClass::Additive,
    ];

    pub fn is_transparent(self) -> bool {
        matches!(
            self,
            MaterialClass::Water | MaterialClass::AlphaBlend | MaterialClass::Additive
        )
    }

    pub fn needs_sorting(self) -> bool {
        matches!(self, MaterialClass::Water | MaterialClass::AlphaBlend)
    }

    pub fn index(self) -> u32 {
        self as u32
    }

    pub fn debug_color(self) -> [f32; 3] {
        match self {
            MaterialClass::Opaque => [0.75, 0.75, 0.75],
            MaterialClass::AlphaTest => [0.2, 0.85, 0.2],
            MaterialClass::Decal => [1.0, 0.55, 0.1],
            MaterialClass::Sky => [0.4, 0.6, 1.0],
            MaterialClass::Water => [0.1, 0.3, 0.9],
            MaterialClass::AlphaBlend => [0.95, 0.85, 0.1],
            MaterialClass::Additive => [1.0, 0.2, 0.8],
            MaterialClass::Underwater => [0.1, 0.6, 0.6],
        }
    }
}

const ADDITIVE: &[&str] = &[
    "additive",
    "add",
    "glow",
    "flare",
    "halo",
    "neon",
    "beam",
    "laser",
    "lensflare",
    "shine",
    "sparkle",
    "spark",
    "lightfx",
    "fxlight",
];
const BLEND: &[&str] = &[
    "glass",
    "window",
    "windows",
    "vitre",
    "verre",
    "transparent",
    "transp",
    "smoke",
    "fog",
    "ghost",
    "blend",
    "fakeshadow",
    "shadow",
    "dust",
    "particle",
    "particles",
    "cloud",
    "clouds",
];
const DECAL: &[&str] = &[
    "decal", "decals", "turbo", "booster", "marking", "markings", "trail", "skid", "skids",
];
/// Shared helper bitmaps (env cubes, fresnel ramps, cloud shadows, `Default*`) say nothing about
/// the material (trackmania-internals, rendering/2006-engine-materials-lights.md, section 2).
const NEUTRAL_BITMAP: &[&str] = &[
    "clouds", "cloud", "default", "fresnel", "cube", "env", "lightmap", "hemi", "render",
];
const ALPHA_TEST: &[&str] = &[
    "fence",
    "grid",
    "grill",
    "grille",
    "tree",
    "trees",
    "leaf",
    "leaves",
    "foliage",
    "palm",
    "palms",
    "bush",
    "bushes",
    "plant",
    "plants",
    "cactus",
    "flower",
    "flowers",
    "herb",
    "herbs",
    "branch",
    "branches",
    "net",
    "netting",
    "chain",
    "wire",
    "wires",
    "flag",
    "flags",
    "banner",
    "crowd",
    "public",
    "spectator",
    "spectators",
    "alphatest",
    "cutout",
    "pine",
    "fir",
    "sapin",
    "reed",
    "reeds",
    "weed",
    "tuft",
    "lattice",
    "mesh",
    "trellis",
];
const SKY: &[&str] = &["sky", "skydome", "skybox", "background", "horizon"];
/// Bitmap words that rule out a diffuse map.
const NOT_DIFFUSE: &[&str] = &[
    "normal",
    "normals",
    "nm",
    "bump",
    "spec",
    "specular",
    "cube",
    "env",
    "reflec",
    "reflect",
    "reflection",
    "refrac",
    "refraction",
    "lightmap",
    "lightfrommap",
    "occ",
    "hemi",
    "render",
    "projector",
    "mask",
    "detail",
    "gloss",
    "height",
    "noise",
];

/// Lower-case words split at separators, camelCase humps and letter/digit switches.
pub fn tokens(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev: Option<char> = None;
    for ch in path.chars() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev = None;
            continue;
        }
        if let Some(p) = prev {
            let camel = p.is_ascii_lowercase() && ch.is_ascii_uppercase();
            let digit_switch = p.is_ascii_digit() != ch.is_ascii_digit();
            if (camel || digit_switch) && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        }
        cur.push(ch.to_ascii_lowercase());
        prev = Some(ch);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn stem(path: &str) -> &str {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.split('.').next().unwrap_or(name)
}

pub fn is_hashed(path: &str) -> bool {
    let s = stem(path);
    s.len() >= 24 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn has_any(words: &[String], list: &[&str]) -> bool {
    words.iter().any(|w| list.contains(&w.as_str()))
}

/// File stems of the material and its non-neutral bitmaps; folders and hashed names are ignored.
fn class_words(m: &Material) -> Vec<String> {
    let mut words = Vec::new();
    let mut add = |p: &str| {
        if p.is_empty() || is_hashed(p) {
            return;
        }
        words.extend(tokens(stem(p)));
    };
    add(&m.source_path);
    for b in &m.bitmap_paths {
        if !has_any(&tokens(stem(b)), NEUTRAL_BITMAP) {
            add(b);
        }
    }
    words
}

pub fn classify(m: &Material, layer: RenderLayer) -> MaterialClass {
    if layer == RenderLayer::Background {
        return MaterialClass::Sky;
    }
    let words = class_words(m);
    // The water flag comes from the physics and is reliable.
    if m.water
        || words
            .iter()
            .any(|w| w == "water" || w == "sea" || w == "lake")
    {
        return MaterialClass::Water;
    }
    if has_any(&words, SKY) && !has_any(&words, ALPHA_TEST) {
        // Sky material in the world layer has a world position, so it cannot use the sky pass.
        return MaterialClass::AlphaBlend;
    }
    if has_any(&words, ADDITIVE) {
        return MaterialClass::Additive;
    }
    if has_any(&words, DECAL) {
        return MaterialClass::Decal;
    }
    if has_any(&words, BLEND) {
        return MaterialClass::AlphaBlend;
    }
    if has_any(&words, ALPHA_TEST) {
        return MaterialClass::AlphaTest;
    }
    MaterialClass::Opaque
}

/// Index of the diffuse map. TM suffixes bitmap names (`…D` diffuse, `…N` normal, `…S` specular):
/// prefer a D suffix, else the first that does not look like normal/spec/cube/render target.
pub fn pick_diffuse(bitmap_paths: &[String]) -> Option<usize> {
    if bitmap_paths.is_empty() {
        return None;
    }
    let words: Vec<Vec<String>> = bitmap_paths.iter().map(|p| tokens(stem(p))).collect();
    fn last(w: &[String]) -> &str {
        w.last().map_or("", String::as_str)
    }
    if let Some(i) = words
        .iter()
        .position(|w| matches!(last(w), "d" | "diff" | "diffuse"))
    {
        return Some(i);
    }
    let good = words.iter().zip(bitmap_paths).position(|(w, p)| {
        !p.is_empty()
            && !has_any(w, NOT_DIFFUSE)
            && !has_any(w, NEUTRAL_BITMAP)
            && !matches!(last(w), "n" | "s" | "nm" | "sp" | "spec")
    });
    Some(good.unwrap_or(0))
}

/// Placeholder colour per physics surface id (0 Concrete, 1 Pavement, 2 Grass … 16 Asphalt).
pub fn surface_color(id: u8, water: bool) -> [f32; 3] {
    let c = |r: u8, g: u8, b: u8| {
        [
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
        ]
    };
    if water {
        return c(40, 110, 190);
    }
    match id {
        0 => c(150, 150, 150),
        1 => c(170, 170, 165),
        2 => c(70, 150, 60),
        3 => c(170, 215, 245),
        4 => c(130, 140, 155),
        5 => c(215, 195, 130),
        6 => c(125, 85, 50),
        7 => c(255, 140, 20),
        8 => c(150, 115, 75),
        9 | 10 => c(40, 40, 45),
        12 => c(110, 105, 100),
        13 => c(40, 110, 190),
        14 => c(150, 105, 60),
        15 => c(200, 40, 40),
        16 => c(85, 88, 95),
        _ => c(190, 190, 190),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mat(path: &str, bitmaps: &[&str]) -> Material {
        Material {
            source_path: path.into(),
            bitmap_paths: bitmaps.iter().map(|s| s.to_string()).collect(),
            surface_id: 0,
            water: false,
        }
    }

    fn cls(path: &str) -> MaterialClass {
        classify(&mat(path, &[]), RenderLayer::World)
    }

    #[test]
    fn only_the_night_shader_of_the_roof_has_no_ambient() {
        let of = |s: &str| MaterialDesc { shader: format!(r"Techno2\Media\Shader\{s}.Shader.Gbx"), ..Default::default() }.no_ambient();
        assert!(of("TDiff_Spec_Nrm TLight CSpecSoft NoLightV PC3"));
        assert!(!of("TDiff_Spec_Nrm TLight CSpecSoft PC3"));
        assert!(!of("TDiff_Spec_Nrm TOcc CSpecSoft PC3"));
    }

    #[test]
    fn tokens_split_camel_digits_and_separators() {
        assert_eq!(
            tokens(r"Stadium\Media\Material\RoadTech2Fence.Material.Gbx"),
            [
                "stadium", "media", "material", "road", "tech", "2", "fence", "material", "gbx"
            ]
        );
        assert_eq!(tokens("GlassWindow_01"), ["glass", "window", "01"]);
        assert_eq!(tokens("TREES"), ["trees"]);
    }

    #[test]
    fn classify_by_name() {
        assert_eq!(
            cls(r"Stadium\Media\Material\RoadTech.Material.Gbx"),
            MaterialClass::Opaque
        );
        assert_eq!(
            cls(r"Stadium\Media\Material\StadiumFence.Material.Gbx"),
            MaterialClass::AlphaTest
        );
        assert_eq!(
            cls(r"Speed\Media\Material\PalmTree.Material.Gbx"),
            MaterialClass::AlphaTest
        );
        assert_eq!(
            cls(r"Stadium\Media\Material\WindowGlass.Material.Gbx"),
            MaterialClass::AlphaBlend
        );
        assert_eq!(
            cls(r"Stadium\Media\Material\LightGlow.Material.Gbx"),
            MaterialClass::Additive
        );
        assert_eq!(
            cls(r"Stadium\Media\Material\Water.Material.Gbx"),
            MaterialClass::Water
        );
        assert_eq!(
            cls(r"Speed\Media\Material\Clouds.Material.Gbx"),
            MaterialClass::AlphaBlend
        );
    }

    #[test]
    fn whole_words_only() {
        assert_eq!(cls(r"X\Planet.Material.Gbx"), MaterialClass::Opaque);
        assert_eq!(cls(r"X\Address.Material.Gbx"), MaterialClass::Opaque);
        // folder names do not count
        assert_eq!(
            cls(r"Stadium\Glass\Road.Material.Gbx"),
            MaterialClass::Opaque
        );
    }

    #[test]
    fn hashed_names_fall_back_to_opaque_and_flags() {
        let h = r"Stadium\Media\Material\3220FA43ED24D1200A5B8C5BF48B23FD76";
        assert!(is_hashed(h));
        assert_eq!(cls(h), MaterialClass::Opaque);
        let mut w = mat(h, &[]);
        w.water = true;
        assert_eq!(classify(&w, RenderLayer::World), MaterialClass::Water);
        let f = mat(h, &[r"Stadium\Media\Texture\FenceGrid.Texture.Gbx"]);
        assert_eq!(classify(&f, RenderLayer::World), MaterialClass::AlphaTest);
    }

    #[test]
    fn turbo_is_decal_and_neutral_bitmaps_are_ignored() {
        assert_eq!(
            cls(r"Stadium\Media\Material\StadiumRoadTurbo.Material.Gbx"),
            MaterialClass::Decal
        );
        let road = mat(
            r"Stadium\Media\Material\Road.Material.Gbx",
            &[r"Stadium\Media\Moods\Day\Clouds.Texture.Gbx"],
        );
        assert_eq!(classify(&road, RenderLayer::World), MaterialClass::Opaque);
        assert!(!MaterialClass::Decal.is_transparent());
    }

    #[test]
    fn background_layer_is_sky() {
        assert_eq!(
            classify(&mat(r"X\Road.Material.Gbx", &[]), RenderLayer::Background),
            MaterialClass::Sky
        );
    }

    #[test]
    fn priority_additive_over_blend_over_test() {
        assert_eq!(cls(r"X\GlassFence.Material.Gbx"), MaterialClass::AlphaBlend);
        assert_eq!(cls(r"X\GlowGlass.Material.Gbx"), MaterialClass::Additive);
    }

    #[test]
    fn diffuse_pick_skips_normal_and_cube() {
        let b = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            pick_diffuse(&b(&[r"A\RoadNormal.dds", r"A\Road.dds"])),
            Some(1)
        );
        assert_eq!(
            pick_diffuse(&b(&[r"A\SpecularCube.Texture.Gbx", r"A\Grass.Texture.Gbx"])),
            Some(1)
        );
        assert_eq!(
            pick_diffuse(&b(&[r"A\Road.dds", r"A\RoadNormal.dds"])),
            Some(0)
        );
        assert_eq!(pick_diffuse(&b(&[r"A\Lightmap.dds"])), Some(0));
        assert_eq!(pick_diffuse(&[]), None);
        assert_eq!(
            pick_diffuse(&b(&[
                r"S\StadiumRoadTurboN.dds",
                r"S\StadiumRoadTurboRouletteD.dds"
            ])),
            Some(1)
        );
        assert_eq!(
            pick_diffuse(&b(&[
                r"S\Day\Clouds.Texture.Gbx",
                r"S\RoadS.dds",
                r"S\Road.dds"
            ])),
            Some(2)
        );
    }

    fn desc(shader: &str, flags: u32, blend: u32, bitmaps: &[(&str, &str)], own: usize) -> MaterialDesc {
        MaterialDesc {
            bitmaps: bitmaps.iter().map(|(r, p)| (r.to_string(), p.to_string())).collect(),
            own_bitmaps: own,
            model: String::new(),
            shader: shader.into(),
            shader_flags: flags,
            blend,
            pos_scale: Vec::new(),
            uv_transforms: Vec::new(),
            uv_anims: Vec::new(),
            lightmap_set: None,
            shader_fresnel: None,
            lod_bias: 0.0,
            tex_address: 0,
        }
    }

    #[test]
    fn class_from_shader_state() {
        // flag words and blend bytes as read from the Stadium packs
        let m = mat("X", &[]);
        let w = RenderLayer::World;
        let c = |d: &MaterialDesc| classify_desc(&m, d, w);
        assert_eq!(c(&desc("TOcc PC3", 0xb003_f800, 0x01, &[], 0)), Some(MaterialClass::Opaque));
        assert_eq!(c(&desc("TOcc PC3", 0xb003_f880, 0x01, &[], 0)), Some(MaterialClass::AlphaTest));
        assert_eq!(c(&desc("TOcc PC3", 0xb003_f980, 0x01, &[], 0)), Some(MaterialClass::AlphaBlend));
        assert_eq!(c(&desc("TSelfI Add PC0", 0xb003_8180, 0x21, &[], 0)), Some(MaterialClass::Additive));
        assert_eq!(c(&desc("TAdd ZBias", 0xb003_8b84, 0x24, &[], 0)), Some(MaterialClass::Additive));
        assert_eq!(c(&desc("ShadowSkirtPC1", 0xb003_9384, 0xa4, &[], 0)), Some(MaterialClass::Decal));
        // RallyFlags and foliage (textures Alpha01), CoastGrid
        let cut = desc("TDiff PX2 Trans PC3", 0xb003_9c80, 0xa4, &[], 0);
        let flags = mat(r"Rally\Media\Material\RallyFlags.Material.Gbx", &[]);
        assert_eq!(classify_desc(&flags, &cut, w), Some(MaterialClass::AlphaTest));
        assert_eq!(c(&cut), Some(MaterialClass::AlphaBlend));
        assert_eq!(c(&desc("TDiff PX2 Trans PC3", 0xb003_9980, 0xa4, &[], 0)), Some(MaterialClass::AlphaBlend));
        assert_eq!(c(&desc("SportCarGlassPC3", 0xb003_9980, 0x06, &[], 0)), Some(MaterialClass::AlphaBlend));
        assert_eq!(c(&desc(r"Effects\Media\Shader\Invisible.Shader.Gbx", 0xb003_8800, 0x01, &[], 0)), None);
        let mut water = mat("X", &[]);
        water.water = true;
        assert_eq!(
            classify_desc(&water, &desc("Sea", 0xb003_f800, 0x01, &[], 0), w),
            Some(MaterialClass::Water)
        );
        assert_eq!(
            c(&desc(r"Techno\Media\Shader\SeaTransPC2_2.Shader.Gbx", 0x8193_8000, 0x01, &[], 0)),
            Some(MaterialClass::Water)
        );
        assert_eq!(
            classify_desc(&m, &desc("Sky", 0x94f7_89f8, 0x81, &[], 0), RenderLayer::Background),
            Some(MaterialClass::Sky)
        );
    }

    #[test]
    fn diffuse_role_prefers_own_bitmaps() {
        let glass = desc(
            "SportCarGlassPC3",
            0,
            6,
            &[("Translucent", "own.dds"), ("Diffuse", "shader_cube.dds")],
            1,
        );
        assert_eq!(glass.diffuse(), Some("own.dds"));
        let grass = desc("Grass", 0, 1, &[("Blend1", "g1"), ("Stripe", "s"), ("Clouds", "c")], 3);
        assert_eq!(grass.diffuse(), Some("g1"));
        let helpers = desc("X", 0, 1, &[("Normal", "n"), ("Fresnel", "f"), ("Other", "o")], 3);
        assert_eq!(helpers.diffuse(), Some("o"));
        assert_eq!(helpers.bitmap("normal"), Some("n"));
    }

    #[test]
    fn painted_horizon_is_not_the_generic_dome() {
        let d = |s: &str| MaterialDesc { shader: s.to_string(), ..Default::default() }.painted_horizon();
        assert!(d(r"Island\Media\Shader\IslandSkyPC1.Shader.Gbx"));
        assert!(d(r"Techno\Media\Shader\SkyPC0.Shader.Gbx"));
        assert!(!d(r"Techno\Media\Sky\SkyPC0.Shader.Gbx"));
        assert!(!d(r"Sky\Media\Shader\SkyDayPC2.Shader.Gbx"));
        assert!(!d(r"Techno\Media\MenuSky\SkyPC0.Shader.Gbx"));
    }

    #[test]
    fn sorting_flags() {
        assert!(MaterialClass::AlphaBlend.needs_sorting());
        assert!(MaterialClass::Water.needs_sorting());
        assert!(!MaterialClass::Additive.needs_sorting());
        assert!(MaterialClass::Additive.is_transparent());
        assert!(!MaterialClass::AlphaTest.is_transparent());
        let mut v = MaterialClass::ALL.to_vec();
        v.sort();
        assert!(
            v.iter().position(|c| c.is_transparent()).unwrap()
                > v.iter().rposition(|c| !c.is_transparent()).unwrap()
        );
    }

    #[test]
    fn vertex_lit_shaders_are_the_techno_world_family() {
        let d = |s: &str| MaterialDesc { shader: s.to_string(), ..Default::default() };
        for s in [
            r"Techno\Media\Shader\TDiff PX2 Trans PC3.Shader.Gbx",
            r"Techno\Media\Shader\PDiff PDiff PA TDiffA PX2 PC3.Shader.Gbx",
            r"Techno\Media\Shader\TDiffG PX2 CSpecL PC3.Shader.Gbx",
        ] {
            assert!(d(s).vertex_lit(), "{s}");
        }
        for s in [
            r"Techno\Media\Shader\SkyPC0.Shader.Gbx",
            r"Techno\Media\Shader\TSelfI TDiffA PX2 PC3.Shader.Gbx",
            r"Techno2\Media\Shader\TDiff_Spec TOcc CSpecSoft PC3.Shader.Gbx",
            r"Interface\Media\Shader\EditorHelpers.Shader.Gbx",
            "",
        ] {
            assert!(!d(s).vertex_lit(), "{s}");
        }
        assert!(d(r"Techno\Media\Shader\TDiff PX2 Trans 2Sided PC3.Shader.Gbx").two_sided_light());
        assert!(!d(r"Techno\Media\Shader\TDiff PX2 Trans PC3.Shader.Gbx").two_sided_light());
    }
}
