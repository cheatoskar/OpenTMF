//! `CHmsPackLightMap` (`LightMap\HmsPackLightMap\TmNations.PackLightMap.Gbx`) and its mood
//! settings `CHmsPackLightMapMood` (`MoodSettings.PackLightMapMood.Gbx`; Sunrise replaces it via
//! the skin entry `LightMapSettings` with `Stadium\Media\Moods\Sunrise\LightMapSettings...`).

use tmf_pak::PackSet;

use crate::archive::{Value, open_verified};
use crate::skin::{Remap, strip_pack};
use crate::{Error, Result};

/// Pack lightmap referenced by every Stadium decoration mood (chunk 0x0303a004).
pub const TMNATIONS: &str = r"LightMap\HmsPackLightMap\TmNations.PackLightMap.Gbx";

/// `LightGenP_ScaleAD_TransDA` when the mood flag +0x28 is set (RGB lightmaps).
pub const RGB_SCALE_AD_TRANS_DA: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// Chunk 0x06023000 (five floats at +0x14…+0x24). Names of the last three from their use in
/// the original's GPU global-constants update; `f0`/`f1` are not used there.
#[derive(Debug, Clone, PartialEq)]
pub struct PackLightMapMood {
    pub path: String,
    pub f0: f32,
    pub f1: f32,
    pub amb_min: f32,
    pub amb_max: f32,
    pub dir_scale: f32,
}

impl PackLightMapMood {
    pub fn load(packs: &PackSet, path: &str) -> Result<Self> {
        let (_, a) = open_verified(packs, path)?;
        let root = a.root().ok_or_else(|| Error::Format(format!("{path}: no root")))?;
        let f = |n: &str| {
            root.field(n)
                .and_then(Value::as_f32)
                .ok_or_else(|| Error::Format(format!("{path}: no {n}")))
        };
        Ok(Self {
            path: path.to_string(),
            f0: f("f0")?,
            f1: f("f1")?,
            amb_min: f("amb_min")?,
            amb_max: f("amb_max")?,
            dir_scale: f("dir_scale")?,
        })
    }

    /// `LightGenP_ScaleAD_TransDA = (amb_max − amb_min, dir_scale, 0, amb_min)` for RG
    /// lightmaps: `r' = amb_min + r · (amb_max − amb_min)`, `g' = g · dir_scale`. With the
    /// runtime flag +0x28 (not in the file) the game uses [`RGB_SCALE_AD_TRANS_DA`].
    pub fn scale_ad_trans_da(&self) -> [f32; 4] {
        [self.amb_max - self.amb_min, self.dir_scale, 0.0, self.amb_min]
    }
}

/// Chunks 0x06021000…004. Paths are plain pack paths.
#[derive(Debug, Clone, PartialEq)]
pub struct PackLightMap {
    pub path: String,
    pub mood: Option<String>,
    pub points_in_sphere: Option<String>,
    pub light_from_map: Option<String>,
    pub pre_light_gen: Option<String>,
    pub cube_ambient: Option<String>,
}

impl PackLightMap {
    pub fn load(packs: &PackSet, path: &str) -> Result<Self> {
        let (_, a) = open_verified(packs, path)?;
        let plain = strip_pack(path);
        let root = a.root().ok_or_else(|| Error::Format(format!("{path}: no root")))?;
        let p = |n: &str| {
            let i = root.field(n)?.as_node()?.index()?;
            a.ref_path(plain, i)
        };
        Ok(Self {
            path: path.to_string(),
            mood: p("mood"),
            points_in_sphere: p("points_in_sphere"),
            light_from_map: p("light_from_map"),
            pre_light_gen: p("pre_light_gen"),
            cube_ambient: p("cube_ambient"),
        })
    }
}

/// Mood settings of the pack lightmap `pack_light_map` (plain path, usually [`TMNATIONS`]) after
/// a mood's remap ([`crate::skin::Skin::remap`]; empty for Day/Sunset/Night in Stadium).
pub fn mood_settings(packs: &PackSet, pack_light_map: &str, remap: &Remap) -> Result<PackLightMapMood> {
    let plm = PackLightMap::load(packs, pack_light_map)?;
    let default = plm
        .mood
        .ok_or_else(|| Error::Format(format!("{pack_light_map}: no mood")))?;
    PackLightMapMood::load(packs, remap.apply(&default))
}

/// `LightGenP_ScaleAD_TransDA` for a mood: [`mood_settings`] →
/// [`PackLightMapMood::scale_ad_trans_da`].
pub fn mood_constants(packs: &PackSet, pack_light_map: &str, remap: &Remap) -> Result<[f32; 4]> {
    mood_settings(packs, pack_light_map, remap).map(|m| m.scale_ad_trans_da())
}
