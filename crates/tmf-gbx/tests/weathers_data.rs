//! Weathers, skin, decoration moods and pack lightmap against the installed packs. Run with
//! `--ignored`; packs folder from `TMF_PACKS_DIR`. Nothing is written.

use tmf_gbx::decoration::DecorationMood;
use tmf_gbx::packlightmap::{self, PackLightMapMood};
use tmf_gbx::skin::Remap;
use tmf_gbx::weathers::{self, DayCycle};
use tmf_pak::PackSet;

fn packs() -> PackSet {
    let dir = tmf_paths::find_packs(None).expect("game install: set TMF_PACKS");
    PackSet::open(dir).expect("open packs")
}

fn mood(set: &PackSet, name: &str) -> DecorationMood {
    DecorationMood::load(set, &format!(r"Stadium\ConstructionDecorationMood\{name}.TMDecorationMood.Gbx"))
        .unwrap()
}

fn close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol)
}

#[test]
#[ignore = "needs game data"]
fn stadium_weather() {
    let set = packs();
    let w = weathers::load(&set).unwrap();
    assert_eq!(w.weathers.len(), 1);
    let s = w.get("Sunny").unwrap();
    let day = s.day_fog.unwrap();
    assert!(close(day.rgb, [0.776, 0.804, 0.816], 0.002), "{day:?}");
    assert_eq!((day.linear_start, day.linear_end), (100.0, 4000.0));
    assert_eq!(s.fog.unwrap().rgb, [0.0; 3]);
    // Value behind a page start: only right with the CMotionManager/CFunc feedback values.
    assert_eq!(s.camera_far_z, Some(80000.0));
    assert_eq!((s.flare_angular_size_sun, s.flare_angular_size_moon), (Some(18.0), Some(2.25)));
    assert!(s.func_clouds.as_deref().unwrap().ends_with("Default.FuncClouds.Gbx"));
    let sun = s.light_sun.as_ref().unwrap();
    assert!(sun.path.ends_with("LightSunSunny.tga"));
    assert_eq!((sun.width, sun.height), (512, 32));
    let at = |x: f32| s.sample(x);
    assert!(close(at(0.65).sun.unwrap(), [1.0; 3], 0.01));
    assert!(close(at(0.1).sun.unwrap(), [0.0; 3], 0.01));
    assert!(close(at(0.4).sun.unwrap(), [252.0 / 255.0, 203.0 / 255.0, 106.0 / 255.0], 0.01));
    assert!(close(at(0.1).moon.unwrap(), [85.0 / 255.0, 76.0 / 255.0, 111.0 / 255.0], 0.03));
    assert!(at(0.65).ambient.is_some() && at(0.65).dbl_sided.is_some() && at(0.65).fog_color.is_some());
}

#[test]
#[ignore = "needs game data"]
fn all_weathers_files() {
    let set = packs();
    for e in set.find_by_class(0x0805_3000) {
        let path = format!("{}:{}", e.pack, e.path);
        let (_, a) = tmf_gbx::archive::open_verified(&set, &path).unwrap();
        assert!(a.nodes.values().any(|n| n.class_id == 0x0503_4000), "{path}");
    }
}

#[test]
#[ignore = "needs game data"]
fn stadium_moods() {
    let set = packs();
    let day = mood(&set, "Day");
    assert!((day.remapped_start_day_time - 0.65).abs() < 1e-6);
    assert!(!day.is_night());
    assert!(day.skin.as_deref().unwrap().ends_with(r"GameSkin\DayTime.GameSkin.gbx"));
    assert_eq!(day.pack_light_map.as_deref(), Some(packlightmap::TMNATIONS));
    assert!(mood(&set, "Night").is_night());

    let sunrise = mood(&set, "Sunrise");
    assert!((sunrise.remapped_start_day_time - 0.53).abs() < 1e-6);
    assert_eq!(sunrise.latitude, 65.0);
    assert_eq!((sunrise.time_sun_rise, sunrise.time_sun_fall), (36_000_000, 50_400_000));
    let remap = sunrise.remap(&set).unwrap();
    assert!(!remap.is_empty());
    let w = weathers::load_with(&set, weathers::STADIUM_DAYTIME, &remap).unwrap();
    let sun = w.weathers[0].light_sun.as_ref().unwrap();
    assert!(sun.path.ends_with(r"Moods\Sunrise\LightSun.tga"), "{}", sun.path);
    assert_eq!((sun.width, sun.height), (32, 32));
}

#[test]
#[ignore = "needs game data"]
fn lightmap_mood_constants() {
    let set = packs();
    let m = PackLightMapMood::load(&set, r"LightMap\HmsPackLightMapMood\MoodSettings.PackLightMapMood.Gbx")
        .unwrap();
    assert_eq!((m.f0, m.f1, m.amb_min, m.amb_max, m.dir_scale), (0.8, 1.25, 0.5, 1.1, 1.2));
    let c = packlightmap::mood_constants(&set, packlightmap::TMNATIONS, &Remap::default()).unwrap();
    assert!(close([c[0], c[1], c[3]], [0.6, 1.2, 0.5], 1e-6) && c[2] == 0.0, "{c:?}");

    for name in ["Day", "Sunset", "Night"] {
        let md = mood(&set, name);
        let c2 = packlightmap::mood_constants(&set, md.pack_light_map.as_deref().unwrap(), &md.remap(&set).unwrap())
            .unwrap();
        assert_eq!(c2, c, "{name}");
    }
    let sunrise = mood(&set, "Sunrise");
    let s = packlightmap::mood_settings(&set, packlightmap::TMNATIONS, &sunrise.remap(&set).unwrap()).unwrap();
    assert!(s.path.ends_with(r"Moods\Sunrise\LightMapSettings.PackLightMapMood.Gbx"), "{}", s.path);
    let c = s.scale_ad_trans_da();
    assert!(close([c[0], c[1], c[3]], [0.656, 2.0, 0.344], 1e-3), "{c:?}");
}

#[test]
fn day_cycle_of_moods() {
    // Day mood x = 0.65 lies in the day branch.
    let c = DayCycle::default();
    let t = c.time_from_x(0.65);
    assert!(t > 0.25 && t < 0.75);
}
