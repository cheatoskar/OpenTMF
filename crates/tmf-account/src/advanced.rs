//! The options of the original's "Erweiterte Optionen" page as a profile file stores them, read only.
//!
//! Chunk 0x0308C044 of `CGamePlayerProfile` holds `EnableUnlimitedHorns`, 0x0308C059 `AskOpponents`,
//! the skippable 0x0308C063 `EnableAvatars`, `EnableCarSkinGeom`, `AutoConnect`,
//! `EnableChat`, the trail colour (three floats)
//! and three more u32.

use crate::gbx::{Container, u32_le};

const CHUNK_HORNS: u32 = 0x0308_C044;
const CHUNK_ASK_OPPONENTS: u32 = 0x0308_C059;
const CHUNK_ONLINE: u32 = 0x0308_C063;
const PIKS: &[u8; 4] = b"PIKS";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Advanced {
    pub unlimited_horns: Option<bool>,
    pub ask_opponents: Option<bool>,
    pub avatars: Option<bool>,
    pub car_skin_geom: Option<bool>,
    pub auto_connect: Option<bool>,
    pub chat: Option<bool>,
    /// Trail colour, linear RGB 0..1.
    pub trail_rgb: Option<[f32; 3]>,
}

/// The body chunks are not all skippable, so the three are found by id: a chunk id followed by a 0/1 value (or the
/// skippable marker and size for 0x0308C063).
pub fn read(bytes: &[u8]) -> Option<Advanced> {
    let c = Container::parse(bytes)?;
    let body = c.body()?;
    let mut a = Advanced::default();
    let flag = |id: u32| -> Option<bool> {
        let at = find_id(&body, id, |at| u32_le(&body, at + 4).is_some_and(|v| v <= 1))?;
        Some(u32_le(&body, at + 4)? == 1)
    };
    a.unlimited_horns = flag(CHUNK_HORNS);
    a.ask_opponents = flag(CHUNK_ASK_OPPONENTS);
    if let Some(at) = find_id(&body, CHUNK_ONLINE, |at| body.get(at + 4..at + 8) == Some(PIKS) && u32_le(&body, at + 8) == Some(40)) {
        let d = at + 12;
        let b = |k: usize| u32_le(&body, d + 4 * k).map(|v| v != 0);
        let f = |k: usize| u32_le(&body, d + 4 * k).map(f32::from_bits);
        a.avatars = b(0);
        a.car_skin_geom = b(1);
        a.auto_connect = b(2);
        a.chat = b(3);
        if let (Some(r), Some(g), Some(bl)) = (f(4), f(5), f(6)) {
            a.trail_rgb = Some([r, g, bl]);
        }
    }
    Some(a)
}

fn find_id(body: &[u8], id: u32, ok: impl Fn(usize) -> bool) -> Option<usize> {
    let pat = id.to_le_bytes();
    body.windows(4).enumerate().find(|(at, w)| *w == pat && ok(*at)).map(|(at, _)| at)
}

/// Hue (0..1) of an RGB colour, as the trail colour slider shows it (red at 0, through yellow, green, cyan, blue and
/// magenta back to red).
pub fn hue(rgb: [f32; 3]) -> f32 {
    let [r, g, b] = rgb;
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    if d <= f32::EPSILON {
        return 0.0;
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h / 6.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gbx::testing::{file, skippable};

    fn body(horns: u32, ask: u32, online: [u32; 10]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(0x0308_C038u32.to_le_bytes());
        b.extend([0u8; 12]);
        b.extend(CHUNK_HORNS.to_le_bytes());
        b.extend(horns.to_le_bytes());
        b.extend(CHUNK_ASK_OPPONENTS.to_le_bytes());
        b.extend(ask.to_le_bytes());
        let data: Vec<u8> = online.iter().flat_map(|v| v.to_le_bytes()).collect();
        b.extend(skippable(CHUNK_ONLINE, &data));
        b
    }

    #[test]
    fn reads_the_reference_profile_values() {
        let red = [1, 1, 1, 1, 1.0f32.to_bits(), 0, 0, 1, 1, 0];
        let a = read(&file(0x240b_5000, &[], &body(1, 1, red))).unwrap();
        assert_eq!((a.unlimited_horns, a.ask_opponents, a.avatars, a.chat), (Some(true), Some(true), Some(true), Some(true)));
        assert_eq!(a.trail_rgb, Some([1.0, 0.0, 0.0]));
        let a = read(&file(0x240b_5000, &[], &body(0, 0, [0, 1, 0, 0, 0, 0, 1.0f32.to_bits(), 0, 0, 0]))).unwrap();
        assert_eq!((a.unlimited_horns, a.ask_opponents, a.avatars, a.car_skin_geom), (Some(false), Some(false), Some(false), Some(true)));
        assert!((hue(a.trail_rgb.unwrap()) - 2.0 / 3.0).abs() < 1e-6);
    }

    #[test]
    fn hues_around_the_circle() {
        assert_eq!(hue([1.0, 0.0, 0.0]), 0.0);
        assert!((hue([0.0, 1.0, 0.0]) - 1.0 / 3.0).abs() < 1e-6);
        assert!((hue([1.0, 0.0, 1.0]) - 5.0 / 6.0).abs() < 1e-6);
        assert_eq!(hue([0.5, 0.5, 0.5]), 0.0);
    }

    /// The reference profile copy: the original's advanced page shows every switch on and a red trail
    /// (`abgleich/paare/24`).
    #[test]
    #[ignore = "needs the reference profile copy: TMF_REFERENCE_USER_DIR"]
    fn reference_profile_has_every_switch_on() {
        let dir = std::path::PathBuf::from(std::env::var("TMF_REFERENCE_USER_DIR").expect("TMF_REFERENCE_USER_DIR")).join("Profiles");
        let file = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with(".Profile.Gbx")).unwrap();
        let a = read(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!((a.unlimited_horns, a.ask_opponents, a.avatars, a.car_skin_geom, a.chat), (Some(true), Some(true), Some(true), Some(true), Some(true)));
        assert_eq!(a.trail_rgb.map(hue), Some(0.0));
    }

    #[test]
    fn missing_chunks_stay_unknown() {
        let a = read(&file(0x240b_5000, &[], b"\x01\x02")).unwrap();
        assert_eq!(a, Advanced::default());
    }
}
