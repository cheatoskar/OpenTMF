//! Mood data of the TMF decorations: time of day, directional light, ambient, fog, sky gradient
//! and the lightmap constants, read from the game packs (feature `read`) or built-in defaults.
//!
//! How the original derives the values:
//! - When a decoration loads its scene, the mood's day position (the float of mood chunk
//!   0x0303a001) is mapped to a time of day; the mood's latitude and sunrise/sunset times (chunk
//!   0x0303a000) go to the weather manager.
//! - The weather manager maps the time back to the same `x` and
//!   samples the gradient images of the `CFuncWeather` at `(x, 0)`: ambient, sun, moon, fog colour.
//!   Fog start/end/density blend between the night and the day `GxFog` of chunk 0x0503400e.
//! - Light direction: angle `a` over the day, travel
//!   direction `(cos a, -sin a, 0)` rotated with `RotateX(-latitude)`. For the sun
//!   `a = pi * (t - sunrise) / (sunset - sunrise)`; the moon uses `a = 0` or `pi` (horizontal).
//!   The sun formula is confirmed by a TMVS capture of the original (C15, Sunset): its stored
//!   light vector (0.9914, 0.0839, -0.1000) equals the formula to four digits. The constant
//!   `normalize(0.8, -0.4, 0.8)` is only the initial value.

#[cfg(feature = "read")]
pub mod ident;
#[cfg(feature = "read")]
pub mod read;

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mood {
    Sunrise,
    Day,
    Sunset,
    Night,
}

impl Mood {
    pub const ALL: [Mood; 4] = [Mood::Sunrise, Mood::Day, Mood::Sunset, Mood::Night];

    pub fn name(self) -> &'static str {
        match self {
            Mood::Sunrise => "Sunrise",
            Mood::Day => "Day",
            Mood::Sunset => "Sunset",
            Mood::Night => "Night",
        }
    }

    /// From a decoration id or mood name (`Sunset`, `StadiumSunset`, `AlpineBase32x32Night`, ...).
    ///
    /// Older campaign tracks store a size plus an optional mood suffix (`30x30Sunset`, `20x60`,
    /// `30x30sunrise`); a size alone (`30x30`) and an empty id (StarTrack campaign) are the Day
    /// decoration: `<Env>Base30x30.TMDecoration.Gbx` and the collections' default decoration
    /// (`BayBase32x32Day`, `RallyBase32x32`, ...) all reference `<Env>Day.TMDecorationMood.Gbx`.
    pub fn from_decoration(id: &str) -> Option<Mood> {
        let l = id.trim().to_ascii_lowercase();
        if l.is_empty() || is_size(&l) {
            return Some(Mood::Day);
        }
        if l.contains("sunrise") {
            Some(Mood::Sunrise)
        } else if l.contains("sunset") {
            Some(Mood::Sunset)
        } else if l.contains("night") {
            Some(Mood::Night)
        } else if l.contains("day") {
            Some(Mood::Day)
        } else {
            None
        }
    }
}

/// `30x30`, `20x60`, `10x150`: the map size of an older decoration id without mood.
fn is_size(s: &str) -> bool {
    s.split_once('x').is_some_and(|(a, b)| {
        !a.is_empty() && !b.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit())
    })
}

impl fmt::Display for Mood {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Where a value came from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Read from this pack file.
    File(String),
    /// Formula reproducing the original's behaviour (noted in the text).
    Formula(&'static str),
    /// Built-in value (reason in the text).
    Default(&'static str),
}

impl Source {
    pub fn is_read(&self) -> bool {
        !matches!(self, Source::Default(_))
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::File(p) => write!(f, "read: {p}"),
            Source::Formula(s) => write!(f, "formula: {s}"),
            Source::Default(s) => write!(f, "default: {s}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Val<T> {
    pub value: T,
    pub source: Source,
}

impl<T> Val<T> {
    pub fn new(value: T, source: Source) -> Self {
        Val { value, source }
    }
    pub fn default(value: T, why: &'static str) -> Self {
        Val {
            value,
            source: Source::Default(why),
        }
    }
}

/// Rows of the sky gradient handed to the renderer (zenith first, horizon last).
pub const SKY_ROWS: usize = 16;

/// Colours are 0..1 as the game uses them (no gamma conversion anywhere in the original).
#[derive(Clone, Debug, PartialEq)]
pub struct MoodParams {
    pub environment: String,
    pub mood: Mood,
    /// x coordinate of the gradient images (night 0..0.25, sunrise ..0.5, day ..0.75, sunset ..1).
    pub day_x: Val<f32>,
    /// Time of day 0..1 (0.5 = noon) the weather timer runs at.
    pub time_of_day: Val<f32>,
    /// `!(0.25 < x <= 0.75)`, as the game checks it when the mood node loads.
    pub is_night: bool,
    /// Mood latitude in degrees: tilt of the sun path (noon elevation = 90 - latitude).
    pub latitude: Val<f32>,
    /// Sunrise and sunset of the mood as day fractions (chunk 0x0303a000, ms / 86 400 000).
    pub sunrise: Val<f32>,
    pub sunset: Val<f32>,
    /// Normalised direction towards the directional light (sun, or moon at night). Y up.
    pub light_dir: Val<[f32; 3]>,
    pub light_color: Val<[f32; 3]>,
    pub light_is_moon: bool,
    pub sun_color: Val<[f32; 3]>,
    pub moon_color: Val<[f32; 3]>,
    /// `GbxLightAmbient`.
    pub ambient: Val<[f32; 3]>,
    /// `GbxLightDirRgbDblSided0` (two-sided materials).
    pub dbl_sided: Val<[f32; 3]>,
    pub fog_color: Val<[f32; 3]>,
    pub fog_start: Val<f32>,
    pub fog_end: Val<f32>,
    pub fog_density: Val<f32>,
    /// Column of `SkyGradV*` at `day_x`, zenith first; alpha = star visibility.
    pub sky_gradient: Val<[[f32; 4]; SKY_ROWS]>,
    pub clouds_min: Val<[f32; 3]>,
    pub clouds_max: Val<[f32; 3]>,
    /// `FlareAngularSizeSun` / `FlareAngularSizeMoon` (degrees).
    pub sun_flare_size: Val<f32>,
    pub moon_flare_size: Val<f32>,
    /// Lightmap constant `LightGenP_ScaleAD_TransDA`: `r' = r * x + w`, `g' = g * y + z`.
    pub lightmap_scale_ad_trans_da: Val<[f32; 4]>,
    /// `gain` of the mood's `CHmsAmbientOcc` (`TMOAmbOcc<Mood>.AmbientOcc.Gbx`): Day 1.5, Sunrise 1.6, Sunset 2.0.
    pub ambient_occ_gain: Val<f32>,
    /// `ShadowCountCarHuman`: most lights that throw a shadow of a player's car, and `ShadowCarIntensity`
    /// (chunk 0x0303a002).
    pub shadow_count_car: Val<u32>,
    pub shadow_car_intensity: Val<f32>,
    /// Pack file of the sky dome mesh (not loaded here).
    pub sky_dome: Option<String>,
    /// Remap folder of the mood (`Stadium\Media\Moods\Day\`).
    pub remap_folder: Option<String>,
    /// `BitmapFlareSun` / `BitmapFlareMoon` of the weather (plain pack paths).
    pub flare_sun: Option<String>,
    pub flare_moon: Option<String>,
    /// `CameraFarZ` of the weather (Stadium 80000 m): far plane of the original camera, `R` of the cloud grid.
    pub camera_far_z: Option<f32>,
    /// The same mood file with its time of day at midnight (gradient x 0), for TMVS GameNight; `None` for a night mood.
    pub midnight: Option<Box<MoodParams>>,
}

pub const LIGHT_DIR_SOURCE: &str =
    "sun angle over the day, rotated by -latitude, or the weather manager's fixed moon";

/// Direction towards the moon: the constructor of `CMotionManagerWeathers` fixes its travel direction to
/// (0.8, -0.4, 0.8), normalised, for every environment and hour.
pub const MOON_DIR: [f32; 3] = [-2.0 / 3.0, 1.0 / 3.0, -2.0 / 3.0];

const WHY_BUILTIN: &str = "Stadium value from the packs, built in";

/// Transition length of the weather manager as a fraction of the day length.
pub const WEATHER_TRANSITION: f32 = 1.0 / 24.0;

/// Gradient x -> time of day, given sunrise and sunset.
pub fn time_from_x(x: f32, sunrise: f32, sunset: f32) -> f32 {
    let (a, b, c) = (sunrise, sunset, WEATHER_TRANSITION);
    let day = b - a;
    let tr = c * day;
    let mid = day - 2.0 * tr;
    let mut r = x;
    while r < -0.001 {
        r += 1.0;
    }
    while r >= 1.001 {
        r -= 1.0;
    }
    let t = if r <= 0.25 {
        b + r * 4.0 * (1.0 - day)
    } else if r <= 0.5 {
        a + (r - 0.25) * 4.0 * tr
    } else if r <= 0.75 {
        a + tr + (r - 0.5) * 4.0 * mid
    } else {
        b - tr + (r - 0.75) * 4.0 * tr
    };
    if t > 1.0 { t - 1.0 } else { t }
}

/// Night weight of the fog blend in `UpdateAsync`: 1 at night, 0 by day, linear in the
/// sunrise/sunset quarters.
pub fn night_weight(x: f32) -> f32 {
    if x <= 0.25 {
        1.0
    } else if x <= 0.5 {
        (2.0 - 4.0 * x).clamp(0.0, 1.0)
    } else if x <= 0.75 {
        0.0
    } else {
        (4.0 * x - 3.0).clamp(0.0, 1.0)
    }
}

pub fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    [v[0] / l, v[1] / l, v[2] / l]
}

/// Direction towards the light and whether it is the moon (the brighter one wins, analysis of the original executable).
pub fn light_direction(
    sun: [f32; 3],
    moon: [f32; 3],
    time: f32,
    sunrise: f32,
    sunset: f32,
    latitude_deg: f32,
) -> ([f32; 3], bool) {
    use std::f32::consts::PI;
    let e = |c: [f32; 3]| c[0] * c[0] + c[1] * c[1] + c[2] * c[2];
    let is_moon = e(moon) > e(sun);
    if is_moon {
        return (MOON_DIR, true);
    }
    let a = PI * ((time - sunrise) / (sunset - sunrise).max(1e-6)).clamp(0.0, 1.0);
    let (sl, cl) = latitude_deg.to_radians().sin_cos();
    let travel = [a.cos(), -a.sin() * cl, a.sin() * sl];
    (normalize([-travel[0], -travel[1], -travel[2]]), false)
}

fn rgb(c: [u8; 3]) -> [f32; 3] {
    [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0]
}

/// Stadium values sampled from the packs on 05.12.2026 (used when the packs are unavailable).
struct Builtin {
    x: f32,
    latitude: f32,
    hours: (f32, f32),
    sun: [u8; 3],
    moon: [u8; 3],
    ambient: [u8; 3],
    dbl: [u8; 3],
    fog: [u8; 3],
    clouds_max: [u8; 3],
    sky_top: [u8; 3],
    sky_horizon: [u8; 3],
    lm: [f32; 4],
}

fn builtin(mood: Mood) -> Builtin {
    match mood {
        Mood::Day => Builtin {
            x: 0.65,
            latitude: 48.0,
            hours: (6.0, 18.0),
            sun: [255, 255, 255],
            moon: [0, 0, 0],
            ambient: [94, 95, 108],
            dbl: [255, 255, 255],
            fog: [196, 209, 218],
            clouds_max: [252, 254, 254],
            sky_top: [72, 120, 165],
            sky_horizon: [200, 219, 233],
            lm: [0.6, 1.2, 0.0, 0.5],
        },
        Mood::Sunrise => Builtin {
            x: 0.53,
            latitude: 65.0,
            hours: (10.0, 14.0),
            sun: [252, 203, 106],
            moon: [0, 0, 0],
            ambient: [98, 107, 116],
            dbl: [100, 82, 52],
            fog: [201, 216, 223],
            clouds_max: [226, 231, 231],
            sky_top: [63, 110, 155],
            sky_horizon: [196, 215, 227],
            lm: [0.656, 2.0, 0.0, 0.344],
        },
        Mood::Sunset => Builtin {
            x: 0.75,
            latitude: 50.0,
            hours: (10.0, 14.0),
            sun: [255, 126, 68],
            moon: [0, 0, 0],
            ambient: [84, 80, 94],
            dbl: [100, 74, 62],
            fog: [184, 194, 208],
            clouds_max: [225, 200, 152],
            sky_top: [73, 107, 134],
            sky_horizon: [221, 202, 151],
            lm: [0.6, 1.2, 0.0, 0.5],
        },
        Mood::Night => Builtin {
            x: 0.15,
            latitude: 48.0,
            hours: (6.0, 18.0),
            sun: [0, 0, 0],
            moon: [85, 76, 111],
            ambient: [53, 53, 54],
            dbl: [36, 37, 51],
            fog: [33, 33, 34],
            clouds_max: [44, 44, 45],
            sky_top: [0, 0, 0],
            sky_horizon: [0, 0, 0],
            lm: [0.6, 1.2, 0.0, 0.5],
        },
    }
}

impl MoodParams {
    /// Light direction for the own lightmap bake. Its Night table was fitted with the moon lying on the horizon
    ///, so it keeps that one until it is fitted again.
    pub fn bake_light_dir(&self) -> [f32; 3] {
        if self.light_is_moon && self.light_dir.value == MOON_DIR { [-1.0, 0.0, 0.0] } else { self.light_dir.value }
    }

    /// Built-in values (Stadium) for any environment, every value marked as default.
    pub fn defaults(environment: &str, mood: Mood) -> Self {
        let b = builtin(mood);
        let (rise, set) = (b.hours.0 / 24.0, b.hours.1 / 24.0);
        let time = time_from_x(b.x, rise, set);
        let (dir, is_moon) = light_direction(rgb(b.sun), rgb(b.moon), time, rise, set, b.latitude);
        let w = night_weight(b.x);
        let mut sky = [[0.0; 4]; SKY_ROWS];
        for (i, row) in sky.iter_mut().enumerate() {
            let t = i as f32 / (SKY_ROWS - 1) as f32;
            for (k, v) in row.iter_mut().take(3).enumerate() {
                *v = (b.sky_top[k] as f32 * (1.0 - t) + b.sky_horizon[k] as f32 * t) / 255.0;
            }
            row[3] = if mood == Mood::Night { 1.0 - t } else { 0.0 };
        }
        fn d<T>(v: T) -> Val<T> {
            Val::default(v, WHY_BUILTIN)
        }
        MoodParams {
            environment: environment.to_string(),
            mood,
            day_x: d(b.x),
            time_of_day: d(time),
            is_night: !(0.25 < b.x && b.x <= 0.75),
            latitude: d(b.latitude),
            sunrise: d(rise),
            sunset: d(set),
            light_dir: Val::new(dir, Source::Formula(LIGHT_DIR_SOURCE)),
            light_color: d(if is_moon { rgb(b.moon) } else { rgb(b.sun) }),
            light_is_moon: is_moon,
            sun_color: d(rgb(b.sun)),
            moon_color: d(rgb(b.moon)),
            ambient: d(rgb(b.ambient)),
            dbl_sided: d(rgb(b.dbl)),
            fog_color: d(rgb(b.fog)),
            fog_start: d(100.0 * (1.0 - w)),
            fog_end: d(4000.0),
            fog_density: d(1.0),
            sky_gradient: d(sky),
            clouds_min: d(rgb(b.fog)),
            clouds_max: d(rgb(b.clouds_max)),
            sun_flare_size: d(18.0),
            moon_flare_size: d(2.25),
            lightmap_scale_ad_trans_da: d(b.lm),
            ambient_occ_gain: d(match mood {
                Mood::Day => 1.5,
                Mood::Sunrise => 1.6,
                Mood::Sunset => 2.0,
                Mood::Night => 1.0,
            }),
            shadow_count_car: d(if matches!(mood, Mood::Sunset | Mood::Night) { 4 } else { 1 }),
            shadow_car_intensity: d(match mood {
                Mood::Sunrise => 0.75,
                Mood::Sunset => 0.5,
                _ => 1.0,
            }),
            sky_dome: None,
            remap_folder: None,
            flare_sun: None,
            flare_moon: None,
            camera_far_z: None,
            midnight: None,
        }
    }

    /// One line per value for reports: (name, value, source).
    pub fn table(&self) -> Vec<(&'static str, String, &Source)> {
        let c = |v: &[f32; 3]| format!("({:.3}, {:.3}, {:.3})", v[0], v[1], v[2]);
        let s = &self.sky_gradient.value;
        vec![
            ("day_x", format!("{:.3}", self.day_x.value), &self.day_x.source),
            ("time_of_day", format!("{:.4}", self.time_of_day.value), &self.time_of_day.source),
            ("latitude", format!("{:.1}", self.latitude.value), &self.latitude.source),
            (
                "sunrise/sunset",
                format!("{:.4} / {:.4}", self.sunrise.value, self.sunset.value),
                &self.sunrise.source,
            ),
            (
                "light_dir",
                format!("{} ({})", c(&self.light_dir.value), if self.light_is_moon { "moon" } else { "sun" }),
                &self.light_dir.source,
            ),
            ("light_color", c(&self.light_color.value), &self.light_color.source),
            ("sun_color", c(&self.sun_color.value), &self.sun_color.source),
            ("moon_color", c(&self.moon_color.value), &self.moon_color.source),
            ("ambient", c(&self.ambient.value), &self.ambient.source),
            ("dbl_sided", c(&self.dbl_sided.value), &self.dbl_sided.source),
            ("fog_color", c(&self.fog_color.value), &self.fog_color.source),
            ("fog_start", format!("{:.1}", self.fog_start.value), &self.fog_start.source),
            ("fog_end", format!("{:.1}", self.fog_end.value), &self.fog_end.source),
            ("fog_density", format!("{:.3}", self.fog_density.value), &self.fog_density.source),
            (
                "sky_zenith/horizon",
                format!(
                    "{} a={:.2} / {} a={:.2}",
                    c(&[s[0][0], s[0][1], s[0][2]]),
                    s[0][3],
                    c(&[s[SKY_ROWS - 1][0], s[SKY_ROWS - 1][1], s[SKY_ROWS - 1][2]]),
                    s[SKY_ROWS - 1][3]
                ),
                &self.sky_gradient.source,
            ),
            ("clouds_min", c(&self.clouds_min.value), &self.clouds_min.source),
            ("clouds_max", c(&self.clouds_max.value), &self.clouds_max.source),
            ("sun_flare_size", format!("{:.2}", self.sun_flare_size.value), &self.sun_flare_size.source),
            ("moon_flare_size", format!("{:.2}", self.moon_flare_size.value), &self.moon_flare_size.source),
            (
                "lightmap ScaleAD_TransDA",
                format!("{:?}", self.lightmap_scale_ad_trans_da.value),
                &self.lightmap_scale_ad_trans_da.source,
            ),
            ("ambient_occ_gain", format!("{:.2}", self.ambient_occ_gain.value), &self.ambient_occ_gain.source),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_roundtrip_matches_update_async() {
        // UpdateAsync maps t back to x; check the segments with the constructor defaults.
        for &(x, t) in &[(0.15f32, 0.05f32), (0.65, 0.25 + 0.5 / 24.0 + 0.15 * 4.0 * (0.5 - 1.0 / 24.0))] {
            assert!((time_from_x(x, 0.25, 0.75) - t).abs() < 1e-5, "{x}");
        }
        assert!((time_from_x(0.25, 0.25, 0.75) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn sun_and_moon() {
        // Sun vector stored in the TMVS capture of C15 (Stadium Sunset, x 0.75, 10-14 h, 50 deg).
        let (rise, set) = (10.0 / 24.0, 14.0 / 24.0);
        let t = time_from_x(0.75, rise, set);
        let (d, moon) = light_direction([1.0, 0.5, 0.3], [0.0; 3], t, rise, set, 50.0);
        assert!(!moon);
        for (a, b) in d.iter().zip([0.9914, 0.0839, -0.1000]) {
            assert!((a - b).abs() < 2e-4, "{d:?}");
        }
        let (d, moon) = light_direction([0.0; 3], [0.3; 3], 0.05, 0.25, 0.75, 48.0);
        assert!(moon && d == MOON_DIR);
        let l = normalize([-0.8, 0.4, -0.8]);
        assert!(l.iter().zip(MOON_DIR).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    #[test]
    fn night_detection_and_defaults() {
        for m in Mood::ALL {
            let p = MoodParams::defaults("Stadium", m);
            assert_eq!(p.is_night, m == Mood::Night);
            assert_eq!(p.light_is_moon, m == Mood::Night);
        }
        assert_eq!(Mood::from_decoration("StadiumBase32x32Sunset"), Some(Mood::Sunset));
    }

    #[test]
    fn older_campaign_decorations() {
        let cases = [
            ("30x30", Mood::Day),
            ("20x60", Mood::Day),
            ("30x30Sunset", Mood::Sunset),
            ("30x30sunrise", Mood::Sunrise),
            ("20x60Sunrise", Mood::Sunrise),
            ("Sunrise ", Mood::Sunrise),
            ("", Mood::Day),
            ("Night", Mood::Night),
        ];
        for (id, mood) in cases {
            assert_eq!(Mood::from_decoration(id), Some(mood), "{id:?}");
        }
        assert_eq!(Mood::from_decoration("Foo"), None);
    }
}
