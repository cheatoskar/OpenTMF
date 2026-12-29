//! The light of a Stadium track without computed shadows, as the terms of the bake with nothing in the way.
//!
//! The original lights such a track with the same lightmap, only without shadows
//! (analysis of the original executable clears the shadow switch +0x310 for the pass), so
//! open ground looks the same before and after "Compute shadows".

use crate::bake::{BakeLight, BakeParams, Encoding, lamp_gain};

/// `texel = rows[0] + rows[1] + rows[2] * n_dot_sun + rows[3] * lamps`: base, open sky, sun, lamps.
pub type Rows = [[f32; 3]; 4];

#[derive(Clone, Debug, PartialEq)]
pub struct FreeLight {
    /// Day and Sunrise: R is the sky and G the sun, else the texel is the light itself.
    pub sky_and_sun: bool,
    /// The sun term falls with the angle; at Sunset it does not.
    pub sun_cosine: bool,
    pub general: Rows,
    /// Per material asked for, where it differs from `general`.
    pub materials: Vec<Option<Rows>>,
    sunset: bool,
}

impl FreeLight {
    /// `None` outside the Stadium: the original has no lightmap there.
    pub fn new<'a>(environment: &str, decoration: &str, materials: impl IntoIterator<Item = &'a str>) -> Option<FreeLight> {
        if !environment.eq_ignore_ascii_case("stadium") {
            return None;
        }
        let mut p = BakeParams::new(environment, decoration, [0.0, 1.0, 0.0]);
        // The rows with lamps hold only where there are lamps; the empty stadium has forty.
        p.lights = vec![BakeLight { pos: [0.0; 3], dir: [0.0, -1.0, 0.0], color: [0.0; 3], radius: 1.0, cos_inner: 1.0, cos_outer: 0.0, source_size: 0.0 }];
        let p = if p.uses_lights() { p.with_scaled_lamps().unwrap_or(p) } else { p };
        let table = |m: &str| p.material_table.as_deref().and_then(|t| crate::material_encoding::encoding(t, m)).map(|e| rows(&e));
        // Black, but by day the sun of the shell comes from the shadow buffer, not from G: keep that term.
        let mut shell = [[0.0; 3]; 4];
        if let Encoding::AmbDirOcc { g, .. } = &p.encoding {
            shell[0][1] = g[0] + g[1];
        }
        let of = |m: &str| crate::bake::shell_stays_black(m).then_some(shell).or_else(|| table(m));
        Some(FreeLight {
            sky_and_sun: p.encoding.amb_dir_occ(),
            sun_cosine: p.sun_cosine,
            general: rows(&p.encoding),
            materials: materials.into_iter().map(of).collect(),
            sunset: decoration.eq_ignore_ascii_case("sunset"),
        })
    }

    /// Factor on a lamp's colour, as in the bake.
    pub fn lamp_gain(&self, radius: f32) -> f32 {
        lamp_gain(self.sunset, radius)
    }
}

fn rows(e: &Encoding) -> Rows {
    match e {
        Encoding::AmbDirOcc { r, g } => [[r[0] + r[1], g[0] + g[1], 0.0], [0.0; 3], [0.0; 3], [0.0; 3]],
        Encoding::Rgb { bias, sun, sky, light } => [*bias, *sky, *sun, *light],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_ground_keeps_the_terms_of_the_bake() {
        let grass = "Stadium\\Media\\Material\\StadiumGrass.Material.Gbx";
        assert_eq!(FreeLight::new("Bay", "Night", [grass]), None);
        let day = FreeLight::new("Stadium", "Day", [grass]).unwrap();
        assert!(day.sky_and_sun && day.materials == [None] && day.general[0][0] > 0.9 && day.general[0][1] == 1.0);
        for mood in ["Night", "Sunset"] {
            let l = FreeLight::new("Stadium", mood, [grass, "Unknown.Material.Gbx"]).unwrap();
            let g = l.materials[0].expect("grass has rows of its own");
            assert!(!l.sky_and_sun && l.materials[1].is_none() && g[3].iter().all(|v| *v > 0.5), "{mood}: the lamps light the grass");
            assert!(l.lamp_gain(2000.0) > 1.0);
        }
        let shell = ["StadiumWarpStands", "StadiumWarpAuvent2", "StadiumWarpGrassPreLightGen", "StadiumWarpGrass"].map(|m| format!("Stadium\\Media\\Material\\{m}.Material.Gbx"));
        for mood in ["Day", "Sunrise", "Sunset", "Night"] {
            let l = FreeLight::new("Stadium", mood, shell.iter().map(String::as_str)).unwrap();
            let sun = if l.sky_and_sun { 1.0 } else { 0.0 };
            let black = Some([[0.0, sun, 0.0], [0.0; 3], [0.0; 3], [0.0; 3]]);
            assert_eq!(l.materials.iter().map(|m| *m == black).collect::<Vec<_>>(), [true, true, false, false], "{mood}");
        }
    }
}
