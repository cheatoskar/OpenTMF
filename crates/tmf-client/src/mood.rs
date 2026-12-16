//! Mood (time of day) of the loaded track, read from the packs: sun, ambient, fog, sky gradient and
//! the lightmap channel constants. Runs on the loader thread.

use std::path::Path;
use tmf_mood::MoodParams;
use tmf_render::LightmapEncoding;

/// The mood of a challenge or replay, plus one log line.
pub fn load(track: &Path, set: &tmf_pak::PackSet) -> Result<(MoodParams, String), String> {
    let bytes = std::fs::read(track).map_err(|e| format!("{}: {e}", track.display()))?;
    let (id, p, notes) = tmf_mood::read::read_mood_for_file(set, &bytes)?;
    let table = p.table();
    let read = table.iter().filter(|(_, _, s)| s.is_read()).count();
    let mut line = format!("Mood: {} {} ({read}/{} values from the paks)", id.environment, p.mood.name(), table.len());
    if !notes.is_empty() {
        line.push_str(&format!("; {}", notes.join("; ")));
    }
    Ok((p, line))
}

/// RG lightmap (Day/Sunrise) from `LightGenP_ScaleAD_TransDA` = (x, y, z, w): ambient `r * x + w`,
/// sun visibility `g * y + z`. The renderer has no sun offset, so `z` is dropped (0 in the moods seen).
pub fn ambient_sun(m: &MoodParams) -> LightmapEncoding {
    let [x, y, _z, w] = m.lightmap_scale_ad_trans_da.value;
    LightmapEncoding::AmbientSun { amb_min: w, amb_max: x + w, dir_scale: y }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_mood::Mood;

    #[test]
    fn day_constants_match_the_old_estimate() {
        let mut p = MoodParams::defaults("Stadium", Mood::Day);
        p.lightmap_scale_ad_trans_da.value = [0.6, 1.2, 0.0, 0.5];
        let LightmapEncoding::AmbientSun { amb_min, amb_max, dir_scale } = ambient_sun(&p) else { panic!() };
        let LightmapEncoding::AmbientSun { amb_min: a, amb_max: b, dir_scale: c } = tmf_render::lightmap::DAY_AMBIENT_SUN
        else {
            panic!()
        };
        assert!((amb_min - a).abs() < 1e-6 && (amb_max - b).abs() < 1e-6 && (dir_scale - c).abs() < 1e-6);
    }
}
