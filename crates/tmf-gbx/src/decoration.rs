//! `CGameCtnDecorationMood` (`Stadium\ConstructionDecorationMood\<Mood>.TMDecorationMood.Gbx`):
//! time of day, sun times, skin and remap folder, pack lightmap.

use tmf_pak::PackSet;

use crate::archive::{Value, open_verified};
use crate::skin::{Remap, Skin, strip_pack};
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct DecorationMood {
    pub path: String,
    /// Degrees.
    pub latitude: f32,
    pub longitude: f32,
    pub delta_gmt: f32,
    /// ms since midnight.
    pub time_sun_rise: u32,
    pub time_sun_fall: u32,
    /// Gradient x of the mood (see [`crate::weathers::DayCycle`]): Day 0.65, Sunrise 0.53,
    /// Sunset 0.75, Night 0.15 in Stadium. The game treats x outside (0.25, 0.75] as night.
    pub remapped_start_day_time: f32,
    /// Skin (`Remapping`), plain path.
    pub skin: Option<String>,
    pub remap_folder: Option<String>,
    pub pack_light_map: Option<String>,
    /// Most lights that throw a shadow of a player's car (chunk 0x0303a002).
    pub shadow_count_car: Option<u32>,
    pub shadow_car_intensity: Option<f32>,
    /// `Engines\HmsAmbientOcc\TMOAmbOcc<Mood>.AmbientOcc.Gbx`, plain path.
    pub ambient_occ: Option<String>,
}

impl DecorationMood {
    /// Path as in the pack (plain, e.g. `Stadium\ConstructionDecorationMood\Day.TMDecorationMood.Gbx`).
    pub fn load(packs: &PackSet, path: &str) -> Result<Self> {
        let (_, a) = open_verified(packs, path)?;
        let plain = strip_pack(path);
        let root = a.root().ok_or_else(|| Error::Format(format!("{path}: no root")))?;
        let f = |n: &str| root.field(n).and_then(Value::as_f32);
        let u = |n: &str| root.field(n).and_then(Value::as_u32);
        let p = |n: &str| a.ref_path(plain, root.field(n)?.as_node()?.index()?);
        let missing = |n: &str| Error::Format(format!("{path}: no {n}"));
        Ok(Self {
            path: path.to_string(),
            latitude: f("latitude").ok_or_else(|| missing("latitude"))?,
            longitude: f("longitude").unwrap_or(0.0),
            delta_gmt: f("delta_gmt").unwrap_or(0.0),
            time_sun_rise: u("time_sun_rise").ok_or_else(|| missing("time_sun_rise"))?,
            time_sun_fall: u("time_sun_fall").ok_or_else(|| missing("time_sun_fall"))?,
            remapped_start_day_time: f("remapped_start_day_time")
                .ok_or_else(|| missing("remapped_start_day_time"))?,
            skin: p("remapping"),
            remap_folder: root
                .field("remap_folder")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            pack_light_map: p("pack_light_map"),
            shadow_count_car: u("shadow_count_car_human"),
            shadow_car_intensity: f("shadow_car_intensity"),
            ambient_occ: p("ambient_occlusion"),
        })
    }

    /// `gain` of the mood's `CHmsAmbientOcc` (`None` without the file or on a read error).
    pub fn ambient_occ_gain(&self, packs: &PackSet) -> Option<f32> {
        let path = self.ambient_occ.as_deref()?;
        let (_, a) = open_verified(packs, path).ok()?;
        a.root()?.field("gain").and_then(Value::as_f32)
    }

    /// `IsNight` as the game derives it from [`Self::remapped_start_day_time`].
    pub fn is_night(&self) -> bool {
        !(0.25 < self.remapped_start_day_time && self.remapped_start_day_time <= 0.75)
    }

    /// The skin's files redirected into the remap folder (empty without skin or folder).
    pub fn remap(&self, packs: &PackSet) -> Result<Remap> {
        match (&self.skin, &self.remap_folder) {
            (Some(skin), Some(folder)) => Ok(Skin::load(packs, skin)?.remap(packs, folder)),
            _ => Ok(Remap::default()),
        }
    }
}
