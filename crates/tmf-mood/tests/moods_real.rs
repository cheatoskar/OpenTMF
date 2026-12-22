//! Reads every mood of every environment from the installed packs and prints all values with their
//! sources (`cargo test -p tmf-mood --test moods_real -- --ignored --nocapture`). With
//! `TMF_MOOD_SNAPSHOT=<file>` the dump is also written there, for before/after comparisons.

#![cfg(feature = "read")]

use std::fmt::Write as _;

use tmf_mood::read::read_mood;
use tmf_mood::{Mood, MoodParams, Source};
use tmf_pak::PackSet;

const ENVIRONMENTS: [&str; 7] = ["Stadium", "Speed", "Alpine", "Rally", "Island", "Bay", "Coast"];

fn dump(p: &MoodParams, notes: &[String], out: &mut String) {
    let _ = writeln!(out, "== {} {}", p.environment, p.mood);
    macro_rules! v {
        ($($f:ident),*) => {$(
            let _ = writeln!(out, "  {:<26} {:?}  [{}]", stringify!($f), p.$f.value, p.$f.source);
        )*};
    }
    v!(day_x, time_of_day, latitude, sunrise, sunset, light_dir, light_color, sun_color, moon_color, ambient,
        dbl_sided, fog_color, fog_start, fog_end, fog_density, sky_gradient, clouds_min, clouds_max,
        sun_flare_size, moon_flare_size, lightmap_scale_ad_trans_da);
    let _ = writeln!(out, "  is_night {} light_is_moon {}", p.is_night, p.light_is_moon);
    let _ = writeln!(out, "  sky_dome {:?} remap_folder {:?}", p.sky_dome, p.remap_folder);
    for n in notes {
        let _ = writeln!(out, "  ! {n}");
    }
}

#[test]
#[ignore = "needs the installed game packs"]
fn all_moods_from_packs() {
    let set = PackSet::open(tmf_paths::find_packs(None).expect("packs folder")).expect("packs");
    let mut out = String::new();
    for env in ENVIRONMENTS {
        for mood in Mood::ALL {
            let (p, notes) = read_mood(&set, env, mood);
            dump(&p, &notes, &mut out);
            if env == "Stadium" {
                for (name, _, source) in p.table() {
                    assert!(source.is_read(), "Stadium {mood}: {name} not read ({source})");
                }
                assert!(notes.is_empty(), "Stadium {mood}: {notes:?}");
                let lm = if mood == Mood::Sunrise { [0.656, 2.0, 0.0, 0.344] } else { [0.6, 1.2, 0.0, 0.5] };
                let got = p.lightmap_scale_ad_trans_da.value;
                assert!(got.iter().zip(lm).all(|(a, b)| (a - b).abs() < 1e-5), "Stadium {mood}: lightmap {got:?}");
                assert!(matches!(p.lightmap_scale_ad_trans_da.source, Source::File(_)));
            }
        }
    }
    print!("{out}");
    if let Ok(path) = std::env::var("TMF_MOOD_SNAPSHOT") {
        std::fs::write(path, &out).expect("write snapshot");
    }
}

/// TMVS GameNight: every mood but the night has its own midnight, a night with the light along (-1, 0, 0).
#[test]
#[ignore = "needs the installed game packs"]
fn midnight_has_the_games_light() {
    let set = PackSet::open(tmf_paths::find_packs(None).expect("packs folder")).expect("packs");
    for env in ENVIRONMENTS {
        for mood in Mood::ALL {
            let (p, _) = read_mood(&set, env, mood);
            assert_eq!(p.midnight.is_none(), mood == Mood::Night, "{env} {mood}");
            if let Some(m) = &p.midnight {
                assert!(m.light_is_moon && m.is_night, "{env} {mood}");
                if env == "Island" && mood == Mood::Day {
                    // The game's log: SetBaseRGB at time of day 0, whole bytes.
                    let c = m.light_color.value;
                    assert!([0.498, 0.247, 0.133].iter().zip(c).all(|(a, b)| (a - b).abs() < 1.0 / 255.0), "{c:?}");
                }
                // engine.cpp:611: A01 lit at midnight, the light travels along (-1, 0, 0).
                assert!((m.light_dir.value[0] - 1.0).abs() < 1e-3, "{env} {mood}: {:?}", m.light_dir.value);
            }
        }
    }
}
