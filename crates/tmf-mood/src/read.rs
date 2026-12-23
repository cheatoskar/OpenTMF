//! Reading the mood data from the packs, through the verified readers of `tmf-gbx`.
//!
//! Chain: `<Env>\ConstructionDecorationMood\<Mood>.TMDecorationMood.Gbx` ([`DecorationMood`]: day x,
//! latitude, sun times, skin, remap folder, pack lightmap) -> skin remap into the mood folder ->
//! weathers file ([`tmf_gbx::weathers`]: night/day fog, ambient/sun/moon/two-sided/fog colour
//! gradients, flare sizes) and pack lightmap mood settings ([`tmf_gbx::packlightmap`]).

use tmf_gbx::decoration::DecorationMood;
use tmf_gbx::image::decode_image;
use tmf_gbx::packlightmap;
use tmf_gbx::skin::{Remap, Skin};
use tmf_gbx::weathers::{self, Weather};
use tmf_pak::PackSet;

use crate::{
    light_direction, night_weight, time_from_x, Mood, MoodParams, Source, Val, SKY_ROWS,
};

pub fn mood_file(environment: &str, mood: Mood) -> String {
    if environment.eq_ignore_ascii_case("Stadium") {
        format!("Stadium\\ConstructionDecorationMood\\{}.TMDecorationMood.Gbx", mood.name())
    } else {
        format!(
            "{environment}\\ConstructionDecorationMood\\{environment}{}.TMDecorationMood.Gbx",
            mood.name()
        )
    }
}

/// Weather file per environment, as referenced by every `<Env>Base*.Scene3d.Gbx` of the decorations
/// (pak-tool dump, 06.12.2026): Speed/Alpine/Rally -> SpeedDayTime, Island/Bay/Coast -> IslandDayTime,
/// Stadium -> Clouds DayTime. A table, because tmf-gbx does not read decoration -> Scene3d yet.
pub fn weathers_file(environment: &str) -> &'static str {
    match environment.to_ascii_lowercase().as_str() {
        "speed" | "alpine" | "rally" => "Speed\\MotionManagerWeathers\\SpeedDayTime.MotionManagerWeathers.Gbx",
        "island" | "bay" | "coast" => {
            "Island\\MotionManagerWeathers\\IslandDayTime.MotionManagerWeathers.Gbx"
        }
        _ => weathers::STADIUM_DAYTIME,
    }
}

pub struct Gradient {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl Gradient {
    fn texel(&self, x: i64, y: i64) -> [f32; 4] {
        let x = x.rem_euclid(self.width as i64) as usize;
        let y = y.clamp(0, self.height as i64 - 1) as usize;
        let i = (y * self.width + x) * 4;
        let p = &self.rgba[i..i + 4];
        [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0]
    }

    /// Bilinear, wrapped in u, clamped in v, D3D texel centres (v = 0 is the top row).
    pub fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let fx = u * self.width as f32 - 0.5;
        let fy = v * self.height as f32 - 0.5;
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let mut o = [0.0; 4];
        for (dx, dy, w) in [
            (0, 0, (1.0 - tx) * (1.0 - ty)),
            (1, 0, tx * (1.0 - ty)),
            (0, 1, (1.0 - tx) * ty),
            (1, 1, tx * ty),
        ] {
            let t = self.texel(x0 + dx, y0 + dy);
            for k in 0..4 {
                o[k] += t[k] * w;
            }
        }
        o
    }

    pub fn rgb(&self, u: f32) -> [f32; 3] {
        let c = self.sample(u, 0.0);
        [c[0], c[1], c[2]]
    }
}

pub fn read_image(set: &PackSet, path: &str) -> Result<Gradient, String> {
    let loc = set.locate(path).ok_or_else(|| format!("{path}: not in the packs"))?;
    let bytes = set.read_located(&loc).map_err(|e| format!("{path}: {e}"))?;
    let img = decode_image(&bytes).map_err(|e| format!("{path}: {e}"))?;
    if img.format != tmf_gbx::Format::Rgba8 {
        return Err(format!("{path}: {:?} is not a plain image", img.format));
    }
    Ok(Gradient {
        width: img.width as usize,
        height: img.height as usize,
        rgba: img.mips.into_iter().next().unwrap_or_default(),
    })
}

/// Sky gradient of the environments without `SkyGradV` (all but Stadium): their dome shows the mood's
/// `SkyPanoramic.dds` (loose under `GameData\<Env>\Media\Moods\<Mood>\`, top row up, bottom row at the
/// horizon). The rows are band means over the full azimuth, clouds included; derived, not a game value.
fn panorama_rows(set: &PackSet, path: &str) -> Result<[[f32; 4]; SKY_ROWS], String> {
    let loc = set.locate(path).ok_or_else(|| format!("{path}: not found"))?;
    let bytes = set.read_located(&loc).map_err(|e| format!("{path}: {e}"))?;
    let img = decode_image(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let level = (0..img.mip_levels())
        .rev()
        .find(|&l| (img.height >> l) as usize >= SKY_ROWS * 4)
        .unwrap_or(0);
    let (w, h) = ((img.width >> level).max(1) as usize, (img.height >> level).max(1) as usize);
    let data = img.mips.get(level).ok_or_else(|| format!("{path}: mip {level} missing"))?;
    let rgb = decode_rgb(img.format, w, h, data).ok_or_else(|| format!("{path}: {:?} not decodable", img.format))?;
    let mut rows = [[0.0; 4]; SKY_ROWS];
    for (band, row) in rows.iter_mut().enumerate() {
        let (y0, y1) = (band * h / SKY_ROWS, ((band + 1) * h / SKY_ROWS).max(band * h / SKY_ROWS + 1));
        let mut sum = [0.0f64; 3];
        for px in &rgb[y0 * w..y1.min(h) * w] {
            for k in 0..3 {
                sum[k] += f64::from(px[k]);
            }
        }
        let n = ((y1.min(h) - y0) * w).max(1) as f64;
        *row = [(sum[0] / n) as f32, (sum[1] / n) as f32, (sum[2] / n) as f32, 0.0];
    }
    Ok(rows)
}

/// RGB 0..1 of one mip level (plain or BC1-BC3 colour blocks).
fn decode_rgb(format: tmf_gbx::Format, w: usize, h: usize, data: &[u8]) -> Option<Vec<[f32; 3]>> {
    use tmf_gbx::Format;
    if format == Format::Rgba8 {
        let px: Vec<[f32; 3]> =
            data.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0)).collect();
        return (px.len() >= w * h).then_some(px);
    }
    let block = match format {
        Format::Bc1 => 8,
        Format::Bc2 | Format::Bc3 => 16,
        _ => return None,
    };
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    if data.len() < bw * bh * block {
        return None;
    }
    let unpack = |c: u16| [f32::from((c >> 11) & 31) / 31.0, f32::from((c >> 5) & 63) / 63.0, f32::from(c & 31) / 31.0];
    let mut out = vec![[0.0f32; 3]; w * h];
    for by in 0..bh {
        for bx in 0..bw {
            let b = &data[(by * bw + bx) * block + block - 8..][..8];
            let (c0, c1) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
            let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
            let (a, z) = (unpack(c0), unpack(c1));
            let mix = |t: f32| [0, 1, 2].map(|k| a[k] * (1.0 - t) + z[k] * t);
            let pal = if block == 8 && c0 <= c1 {
                [a, z, mix(0.5), [0.0; 3]]
            } else {
                [a, z, mix(1.0 / 3.0), mix(2.0 / 3.0)]
            };
            for k in 0..16 {
                let (x, y) = (bx * 4 + k % 4, by * 4 + k / 4);
                if x < w && y < h {
                    out[y * w + x] = pal[(bits >> (2 * k) & 3) as usize];
                }
            }
        }
    }
    Some(out)
}

/// TMVS engine.cpp:2694. Between the last (sunset) and the first (night) texel of the gradients the sun outshines the
/// moon, so the sun lights the map: the game's log on Island has (0.498, 0.247, 0.133) from (1, 0, 0).
const MIDNIGHT: f32 = 0.0;

/// Reads the mood of `environment` from the packs. Values that cannot be read keep the built-in
/// default (see [`MoodParams::defaults`]); `notes` collects what failed.
pub fn read_mood(set: &PackSet, environment: &str, mood: Mood) -> (MoodParams, Vec<String>) {
    let (mut p, notes) = read_mood_at(set, environment, mood, None);
    // TMVS config.cpp:534 `moodOfDayTime`: up to 0.25 is the night.
    if p.day_x.value > 0.25 {
        let mut m = read_mood_at(set, environment, mood, Some(MIDNIGHT)).0;
        // The renderer's mark for a night, whichever of the two gives the light.
        m.light_is_moon = true;
        p.midnight = Some(Box::new(m));
    }
    (p, notes)
}

/// `at`: another time of day (gradient x) than the mood file's, as TMVS sets it for a map lit at midnight
/// (engine.cpp:2832 `loadSceneDetour`).
fn read_mood_at(set: &PackSet, environment: &str, mood: Mood, at: Option<f32>) -> (MoodParams, Vec<String>) {
    let mut p = MoodParams::defaults(environment, mood);
    let mut notes = Vec::new();
    let src = |path: &str| Source::File(path.to_string());

    let mood_path = mood_file(environment, mood);
    let deco = DecorationMood::load(set, &mood_path).map_err(|e| notes.push(e.to_string())).ok();
    if let Some(m) = &deco {
        p.day_x = Val::new(m.remapped_start_day_time, src(&mood_path));
        p.latitude = Val::new(m.latitude, src(&mood_path));
        let (a, b) = (m.time_sun_rise, m.time_sun_fall);
        if a < b && b <= 86_400_000 {
            p.sunrise = Val::new(a as f32 / 86_400_000.0, src(&mood_path));
            p.sunset = Val::new(b as f32 / 86_400_000.0, src(&mood_path));
        }
        p.remap_folder = m.remap_folder.clone();
        if let Some(g) = m.ambient_occ_gain(set) {
            p.ambient_occ_gain = Val::new(g, Source::File(m.ambient_occ.clone().unwrap_or_default()));
        }
        if let (Some(n), Some(i)) = (m.shadow_count_car, m.shadow_car_intensity) {
            p.shadow_count_car = Val::new(n, src(&mood_path));
            p.shadow_car_intensity = Val::new(i, src(&mood_path));
        }
    }
    if let Some(x) = at {
        p.day_x = Val::new(x, Source::Formula("TMVS GameNight"));
    }
    let x = p.day_x.value;
    let x_src = p.day_x.source.clone();
    p.is_night = !(0.25 < x && x <= 0.75);
    p.time_of_day = Val::new(time_from_x(x, p.sunrise.value, p.sunset.value), x_src.clone());

    // The game redirects the skin's default files into the mood folder (Sunset: LightSun.tga,
    // SkyColor.tga, ...; Sunrise also the lightmap settings), so every loader below gets the remap.
    let remap = match deco.as_ref().map(|m| m.remap(set)).transpose() {
        Ok(r) => r.unwrap_or_default(),
        Err(e) => {
            notes.push(format!("{mood_path}: remap: {e}"));
            Remap::default()
        }
    };
    let skin = match deco.as_ref().and_then(|m| m.skin.as_deref()) {
        Some(path) => Skin::load(set, path).map_err(|e| notes.push(e.to_string())).ok(),
        None => {
            if deco.is_some() {
                notes.push(format!("{mood_path}: no GameSkin"));
            }
            None
        }
    };

    let wpath = weathers_file(environment);
    match weathers::load_with(set, wpath, &remap) {
        Ok(ws) => match ws.weathers.first() {
            Some(w) => apply_weather(&mut p, w, wpath, x, &mut notes),
            None => notes.push(format!("{wpath}: no weather")),
        },
        Err(e) => notes.push(e.to_string()),
    }
    // Like the cloud colours, the fog colour keeps the default gradient (the Sunset remap file is a constant pink):
    // measured against TMVS 404-409, mean error 13.7 -> 12.3 together with the clouds.
    if let Ok(ws) = weathers::load_with(set, wpath, &Remap::default())
        && let Some(g) = ws.weathers.first().and_then(|w| w.fog_color.as_ref())
    {
        p.fog_color = Val::new(g.sample(x), src(&g.path));
    }

    let (dir, is_moon) = light_direction(
        p.sun_color.value,
        p.moon_color.value,
        p.time_of_day.value,
        p.sunrise.value,
        p.sunset.value,
        p.latitude.value,
    );
    p.light_is_moon = is_moon;
    p.light_dir = Val::new(dir, Source::Formula(crate::LIGHT_DIR_SOURCE));
    p.light_color = if is_moon { p.moon_color.clone() } else { p.sun_color.clone() };

    // Skin entries by default file name, as the sky shader binds them (`SkyGradV*`, `CloudsM??RGB*`).
    let find_default = |prefix: &str| -> Option<&str> {
        skin.as_ref()?.entries.iter().filter_map(|e| e.default_path.as_deref()).find(|d| {
            d.rsplit('\\').next().is_some_and(|n| n.to_ascii_lowercase().starts_with(prefix))
        })
    };
    let find = |prefix: &str| -> Option<String> { find_default(prefix).map(|path| remap.apply(path).to_string()) };
    if let Some(path) = find("skygradv") {
        match read_image(set, &path) {
            Ok(g) => {
                let mut rows = [[0.0; 4]; SKY_ROWS];
                for (i, row) in rows.iter_mut().enumerate() {
                    *row = g.sample(x, i as f32 / (SKY_ROWS - 1) as f32);
                }
                p.sky_gradient = Val::new(rows, src(&path));
            }
            Err(e) => notes.push(e),
        }
    } else if let Some(path) = p.remap_folder.as_ref().map(|f| format!("{}\\SkyPanoramic.dds", f.trim_end_matches('\\'))) {
        match panorama_rows(set, &path) {
            Ok(rows) => p.sky_gradient = Val::new(rows, src(&path)),
            Err(e) => notes.push(format!("{environment}: no SkyGradV in the GameSkin, panorama: {e}")),
        }
    } else {
        notes.push(format!("{environment}: no SkyGradV in the GameSkin and no mood folder"));
    }
    for (prefix, target) in [("cloudsminrgb", &mut p.clouds_min), ("cloudsmaxrgb", &mut p.clouds_max)] {
        // The cloud colours do not follow the mood remap: the Sunset folder holds constant pink/orange files, but
        // the TMVS captures 404-409 (Sunset) show the time-of-day gradients of the default files.
        if let Some(path) = find_default(prefix).map(str::to_string) {
            match read_image(set, &path) {
                Ok(g) => *target = Val::new(g.rgb(x), src(&path)),
                Err(e) => notes.push(e),
            }
        }
    }

    // Only the Stadium moods name a pack lightmap; the others store null (chunk 0x0303a004). What the
    // game uses for them is open, TmNations is an assumption.
    let plm = match deco.as_ref().and_then(|m| m.pack_light_map.as_deref()) {
        Some(plm) => plm,
        None => {
            notes.push(format!("{mood_path}: no pack lightmap, {} assumed", packlightmap::TMNATIONS));
            packlightmap::TMNATIONS
        }
    };
    match packlightmap::mood_settings(set, plm, &remap) {
        Ok(s) => p.lightmap_scale_ad_trans_da = Val::new(s.scale_ad_trans_da(), src(&s.path)),
        Err(e) => notes.push(e.to_string()),
    }

    if environment.eq_ignore_ascii_case("Stadium") {
        let dome = "Stadium\\Media\\Solid\\Other\\StadiumSkyDome.Solid.Gbx";
        p.sky_dome = set.locate(dome).map(|_| dome.to_string());
    }
    (p, notes)
}

/// Fog blended between the night and day `GxFog` by [`night_weight`]; light colours sampled at `x`.
fn apply_weather(p: &mut MoodParams, w: &Weather, wpath: &str, x: f32, notes: &mut Vec<String>) {
    let src = |path: &str| Source::File(path.to_string());
    if let (Some(night), Some(day)) = (w.fog, w.day_fog) {
        let k = night_weight(x);
        let mix = |a: f32, b: f32| a * k + b * (1.0 - k);
        p.fog_start = Val::new(mix(night.linear_start, day.linear_start), src(wpath));
        p.fog_end = Val::new(mix(night.linear_end, day.linear_end), src(wpath));
        p.fog_density = Val::new(mix(night.exp_density, day.exp_density), src(wpath));
        p.fog_color = Val::new([0, 1, 2].map(|i| mix(night.rgb[i], day.rgb[i])), src(wpath));
    } else {
        notes.push(format!("{wpath}: no fog"));
    }
    for (g, target) in [
        (&w.light_amb, &mut p.ambient),
        (&w.light_sun, &mut p.sun_color),
        (&w.light_moon, &mut p.moon_color),
        (&w.light_dbl_sided, &mut p.dbl_sided),
        (&w.fog_color, &mut p.fog_color),
    ] {
        if let Some(g) = g {
            *target = Val::new(g.sample(x), src(&g.path));
        }
    }
    p.flare_sun = w.flare_sun.clone();
    p.flare_moon = w.flare_moon.clone();
    p.camera_far_z = w.camera_far_z;
    if let Some(s) = w.flare_angular_size_sun {
        p.sun_flare_size = Val::new(s, src(wpath));
    }
    if let Some(s) = w.flare_angular_size_moon {
        p.moon_flare_size = Val::new(s, src(wpath));
    }
}

/// Reads environment + decoration from a challenge or replay and then the mood.
pub fn read_mood_for_file(
    set: &PackSet,
    challenge_or_replay: &[u8],
) -> Result<(crate::ident::MapIdent, MoodParams, Vec<String>), String> {
    let id = crate::ident::ident_of_file(challenge_or_replay)?;
    let mood = Mood::from_decoration(&id.decoration)
        .ok_or_else(|| format!("unknown decoration {:?}", id.decoration))?;
    let (p, notes) = read_mood(set, &id.environment, mood);
    Ok((id, p, notes))
}

#[cfg(test)]
mod tests {
    use super::decode_rgb;
    use tmf_gbx::Format;

    #[test]
    fn bc1_block_palette() {
        let mut block = vec![0x00, 0xf8, 0x1f, 0x00];
        block.extend_from_slice(&0x5555_5555u32.to_le_bytes());
        let px = decode_rgb(Format::Bc1, 4, 4, &block).expect("bc1");
        assert_eq!(px[0], [0.0, 0.0, 1.0]);
        let mut red = vec![0x00, 0xf8, 0x1f, 0x00, 0, 0, 0, 0];
        red.splice(0..0, [0u8; 8]);
        let px = decode_rgb(Format::Bc3, 4, 4, &red).expect("bc3");
        assert_eq!(px[15], [1.0, 0.0, 0.0]);
    }
}
