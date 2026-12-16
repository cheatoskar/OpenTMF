//! Day-time weather: `CMotionManagerWeathers` with its `CFuncWeather` nodes
//! (`Clouds\MotionManagerWeathers\DayTime.MotionManagerWeathers.Gbx` for Stadium).
//!
//! The light colours are gradient images read along x (512 × 32/64 TGA, rows equal):
//! ambient, sun, moon, two-sided light and fog colour. x is the *remapped* time of day
//! ([`DayCycle::x`]): night 0…0.25, sunrise 0.25…0.5, day 0.5…0.75, sunset 0.75…1. A mood stores
//! x directly (`CGameCtnDecorationMood` chunk 0x0303a001, `RemappedStartDayTime`; the game turns
//! it back into a clock time, see [`DayCycle::time_from_x`]).
//!
//! What the original does with the samples: each
//! gradient is sampled at (x, 0) with wrap-around filtering and becomes the base RGB
//! of a `GxLight` (`GxLight_SetColorFromImage`); the sun direction comes from the site
//! latitude and the time; fog is blended at x with wrap-around.

use tmf_pak::{Located, PackSet};

use crate::archive::{Archive, NodeDump, NodeRef, Value, open_verified};
use crate::image::{Format, decode_image};
use crate::skin::{Remap, locate_near, strip_pack};
use crate::{Error, Result};

/// Weathers file of the Stadium environment.
pub const STADIUM_DAYTIME: &str = r"Clouds\MotionManagerWeathers\DayTime.MotionManagerWeathers.Gbx";

/// `GxFogGlobal` as stored (28 bytes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fog {
    pub rgb: [f32; 3],
    pub linear_start: f32,
    pub linear_end: f32,
    pub exp_density: f32,
    /// Low 4 bits kept by the game (formula/space; meaning not decoded).
    pub flags: u32,
}

/// A gradient image, decoded to RGBA8.
#[derive(Debug, Clone)]
pub struct Gradient {
    /// Plain path of the image actually loaded (after a remap).
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Gradient {
    /// Loads an image file (pack or `GameData`).
    pub fn load(packs: &PackSet, path: &str) -> Result<Self> {
        let loc = packs
            .locate(path)
            .ok_or_else(|| Error::ImageNotFound(path.to_string()))?;
        Self::load_located(packs, path, &loc)
    }

    fn load_located(packs: &PackSet, path: &str, loc: &Located) -> Result<Self> {
        let img = decode_image(&packs.read_located(loc)?)?;
        if img.format != Format::Rgba8 || img.width == 0 || img.height == 0 {
            return Err(Error::Unsupported(format!("{path}: {:?} gradient", img.format)));
        }
        Ok(Self {
            path: path.to_string(),
            width: img.width,
            height: img.height,
            rgba: img.mips.into_iter().next().unwrap_or_default(),
        })
    }

    /// Colour at `x` (0…1, wrapped), linear in x between texel centres, from the top row. RGB
    /// in 0…1 (the game scales bytes by 1/255 as well).
    pub fn sample(&self, x: f32) -> [f32; 3] {
        let w = self.width as i64;
        let fx = x * self.width as f32 - 0.5;
        let x0 = fx.floor();
        let t = fx - x0;
        let texel = |i: i64| {
            let p = (i.rem_euclid(w) as usize) * 4;
            [self.rgba[p], self.rgba[p + 1], self.rgba[p + 2]].map(|c| c as f32 / 255.0)
        };
        let (a, b) = (texel(x0 as i64), texel(x0 as i64 + 1));
        [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
    }
}

/// One `CFuncWeather` (Stadium has a single one, "Sunny").
#[derive(Debug, Clone)]
pub struct Weather {
    pub name: String,
    /// `Fog` (+0x30): night fog.
    pub fog: Option<Fog>,
    /// `DayFog` (+0x4c).
    pub day_fog: Option<Fog>,
    pub light_amb: Option<Gradient>,
    pub light_sun: Option<Gradient>,
    pub light_moon: Option<Gradient>,
    pub light_dbl_sided: Option<Gradient>,
    /// `ImageFogColor` (Stadium: `CloudsMinRGBCloudy.tga`).
    pub fog_color: Option<Gradient>,
    pub sky_grad_v: Option<Gradient>,
    pub sea_color: Option<Gradient>,
    pub flare_sun: Option<String>,
    pub flare_moon: Option<String>,
    pub func_clouds: Option<String>,
    /// Degrees.
    pub flare_angular_size_sun: Option<f32>,
    pub flare_angular_size_moon: Option<f32>,
    pub camera_far_z: Option<f32>,
}

/// Light colours of a [`Weather`] at one x.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LightSample {
    pub ambient: Option<[f32; 3]>,
    pub sun: Option<[f32; 3]>,
    pub moon: Option<[f32; 3]>,
    pub dbl_sided: Option<[f32; 3]>,
    pub fog_color: Option<[f32; 3]>,
}

impl Weather {
    pub fn sample(&self, x: f32) -> LightSample {
        let s = |g: &Option<Gradient>| g.as_ref().map(|g| g.sample(x));
        LightSample {
            ambient: s(&self.light_amb),
            sun: s(&self.light_sun),
            moon: s(&self.light_moon),
            dbl_sided: s(&self.light_dbl_sided),
            fog_color: s(&self.fog_color),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Weathers {
    pub path: String,
    pub weathers: Vec<Weather>,
}

impl Weathers {
    pub fn get(&self, name: &str) -> Option<&Weather> {
        self.weathers.iter().find(|w| w.name.eq_ignore_ascii_case(name))
    }
}

/// Stadium weathers without a mood remap.
pub fn load(packs: &PackSet) -> Result<Weathers> {
    load_with(packs, STADIUM_DAYTIME, &Remap::default())
}

/// Weathers file `path` (plain pack path); referenced images go through `remap` (from
/// [`crate::skin::Skin::remap`] with the mood's remap folder).
pub fn load_with(packs: &PackSet, path: &str, remap: &Remap) -> Result<Weathers> {
    let (file, a) = open_verified(packs, path)?;
    let plain = strip_pack(path);
    let root = a.root().ok_or_else(|| Error::Format(format!("{path}: no root")))?;
    let list = last_field(root, "func_weathers")
        .and_then(Value::as_list)
        .ok_or_else(|| Error::Format(format!("{path}: no func_weathers")))?;
    let mut weathers = Vec::new();
    for v in list {
        match v.as_node() {
            Some(NodeRef::Inline(i) | NodeRef::Backref(i)) => {
                let node = a.nodes.get(&i).ok_or_else(|| Error::Format(format!("{path}: node {i}")))?;
                weathers.push(weather(packs, file, &a, plain, node, remap)?);
            }
            Some(NodeRef::External(i)) => {
                let p = a
                    .ref_path(plain, i)
                    .ok_or_else(|| Error::Format(format!("{path}: reference {i}")))?;
                let (f2, b) = open_verified(packs, &p)?;
                let node = b.root().ok_or_else(|| Error::Format(format!("{p}: no root")))?;
                weathers.push(weather(packs, f2, &b, &p, node, remap)?);
            }
            _ => {}
        }
    }
    Ok(Weathers {
        path: path.to_string(),
        weathers,
    })
}

/// The field from the last chunk that has it (newer chunks follow older ones).
fn last_field<'a>(node: &'a NodeDump, name: &str) -> Option<&'a Value> {
    node.chunks.iter().rev().find_map(|c| c.field(name))
}

fn weather(
    packs: &PackSet,
    file: tmf_pak::FileRef,
    a: &Archive,
    plain: &str,
    node: &NodeDump,
    remap: &Remap,
) -> Result<Weather> {
    let f32_of = |n: &str| last_field(node, n).and_then(Value::as_f32);
    let path_of = |n: &str| {
        let i = last_field(node, n)?.as_node()?.index()?;
        a.ref_path(plain, i)
    };
    let gradient = |n: &str| -> Result<Option<Gradient>> {
        let Some(default) = path_of(n) else {
            return Ok(None);
        };
        let (path, loc) = match remap.get(&default) {
            Some((p, l)) => (p.to_string(), Some(l.clone())),
            None => (default.clone(), locate_near(packs, file, &default)),
        };
        let loc = loc.ok_or_else(|| Error::ImageNotFound(path.clone()))?;
        Gradient::load_located(packs, &path, &loc).map(Some)
    };
    let fogs: Vec<Fog> = last_field(node, "fogs")
        .and_then(Value::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(|v| fog(v.as_struct()?))
        .collect();
    let (fog, day_fog) = match fogs.as_slice() {
        [a, b] => (Some(*a), Some(*b)),
        [a] => (Some(*a), Some(*a)),
        _ => (None, None),
    };
    Ok(Weather {
        name: last_field(node, "name").and_then(Value::as_str).unwrap_or_default().to_string(),
        fog,
        day_fog,
        light_amb: gradient("image_light_amb")?,
        light_sun: gradient("image_light_dir_sun")?,
        light_moon: gradient("image_light_dir_moon")?,
        light_dbl_sided: gradient("image_light_dir_dbl_sided")?,
        fog_color: gradient("image_fog_color")?,
        sky_grad_v: gradient("bitmap_sky_grad_v")?,
        sea_color: gradient("image_sea_color")?,
        flare_sun: path_of("bitmap_flare_sun").map(|p| remap.apply(&p).to_string()),
        flare_moon: path_of("bitmap_flare_moon").map(|p| remap.apply(&p).to_string()),
        func_clouds: path_of("func_clouds").map(|p| remap.apply(&p).to_string()),
        flare_angular_size_sun: f32_of("flare_angular_size_sun"),
        flare_angular_size_moon: f32_of("flare_angular_size_moon"),
        camera_far_z: f32_of("camera_far_z"),
    })
}

fn fog(fields: &[crate::archive::Field]) -> Option<Fog> {
    let get = |n: &str| crate::archive::find_field(fields, n);
    let rgb = get("rgb")?.as_floats()?;
    Some(Fog {
        rgb: [rgb[0], rgb[1], rgb[2]],
        linear_start: get("linear_start")?.as_f32()?,
        linear_end: get("linear_end")?.as_f32()?,
        exp_density: get("exp_density")?.as_f32()?,
        flags: get("flags")?.as_u32()? & 0xf,
    })
}

/// Clock time ↔ gradient x (as the original maps them). Times are fractions of a day (0.5 = noon).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DayCycle {
    /// Start of the day period.
    pub sunrise: f32,
    /// End of the day period.
    pub sunset: f32,
    /// Length of the sunrise and sunset transitions as a share of the day period.
    pub transition: f32,
}

impl Default for DayCycle {
    /// Default values; not stored in the files.
    fn default() -> Self {
        Self {
            sunrise: 0.25,
            sunset: 0.75,
            transition: 1.0 / 24.0,
        }
    }
}

impl DayCycle {
    /// Gradient x for clock time `t`.
    pub fn x(&self, t: f32) -> f32 {
        let (a, b, w) = (self.sunrise, self.sunset, self.transition);
        if t < a || t > b {
            let night = a + 1.0 - b;
            let since_sunset = if t > b { t - b } else { t + 1.0 - b };
            return 0.25 * since_sunset / night;
        }
        let u = ((t - a) / (b - a)).clamp(0.0, 1.0);
        if u < w {
            0.25 + 0.25 * u / w
        } else if u < 1.0 - w {
            // As in the original: divided by 1 - w, not 1 - 2w, so x jumps from ~0.739 to 0.75 at
            // the start of the sunset (the inverse below uses 1 - 2w).
            0.5 + 0.25 * (u - w) / (1.0 - w)
        } else {
            0.75 + 0.25 * (u - 1.0 + w) / w
        }
    }

    /// Clock time for a remapped x (`JumpToTimeRemapped`).
    pub fn time_from_x(&self, x: f32) -> f32 {
        let (a, b, w) = (self.sunrise, self.sunset, self.transition);
        let x = x.rem_euclid(1.0);
        let wd = w * (b - a);
        let t = if x < 0.25 {
            x * 4.0 * (a + 1.0 - b) + b
        } else if x < 0.5 {
            (x - 0.25) * 4.0 * wd + a
        } else if x < 0.75 {
            (x - 0.5) * 4.0 * (b - a - 2.0 * wd) + a + wd
        } else {
            (x - 0.75) * 4.0 * wd + b - wd
        };
        t.rem_euclid(1.0)
    }

    /// Weight of the night light at x: 1 at night, 0 by day, linear across sunrise and sunset.
    pub fn night_factor(x: f32) -> f32 {
        let x = x.rem_euclid(1.0);
        if x < 0.25 {
            1.0
        } else if x < 0.5 {
            2.0 - 4.0 * x
        } else if x < 0.75 {
            0.0
        } else {
            4.0 * x - 3.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_cycle_round_trip() {
        let c = DayCycle::default();
        assert_eq!(c.x(0.25), 0.25);
        assert!((c.x(0.5) - 0.625).abs() < 0.01);
        assert!((c.x(0.0) - 0.125).abs() < 1e-6);
        for x in [0.1f32, 0.3, 0.45, 0.6, 0.65, 0.8, 0.95] {
            let t = c.time_from_x(x);
            let back = c.x(t);
            // The midday branches differ slightly (1 - w vs 1 - 2w), see `x`.
            assert!((back - x).abs() < 0.012, "{x} -> {t} -> {back}");
        }
        assert_eq!(DayCycle::night_factor(0.1), 1.0);
        assert_eq!(DayCycle::night_factor(0.6), 0.0);
        assert!((DayCycle::night_factor(0.375) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn gradient_sample_wraps() {
        let g = Gradient {
            path: String::new(),
            width: 2,
            height: 1,
            rgba: vec![0, 0, 0, 255, 255, 255, 255, 255],
        };
        assert_eq!(g.sample(0.25), [0.0; 3]);
        assert_eq!(g.sample(0.75), [1.0; 3]);
        assert_eq!(g.sample(0.5), [0.5; 3]);
        assert_eq!(g.sample(0.0), [0.5; 3]);
    }
}
