//! Generic node reader against the installed packs. Run with `--ignored`; packs folder from
//! `TMF_PACKS_DIR`. Nothing is written.

use tmf_gbx::archive::{Archive, NodeRef, read_archive};
use tmf_pak::PackSet;

fn packs() -> PackSet {
    let dir = tmf_paths::find_packs(None).expect("game install: set TMF_PACKS");
    PackSet::open(dir).expect("open packs")
}

fn verified_share(set: &PackSet, class: u32) -> (usize, usize) {
    let files = set.find_by_class(class);
    let ok = files
        .iter()
        .filter(|e| read_archive(set.open_stream_ref(e.file_ref).unwrap()).verified())
        .count();
    (ok, files.len())
}

#[test]
#[ignore = "needs game data"]
fn class_rates() {
    let set = packs();
    for (class, min) in [
        (0x0907_9000, 0.95), // CPlugMaterial
        (0x0902_6000, 0.95), // CPlugShaderApply
        (0x0303_8000, 0.95), // CGameCtnDecoration
        (0x0303_a000, 0.95), // CGameCtnDecorationMood
        (0x0908_e000, 0.95), // CPlugSoundEngine
        (0x0905_e000, 0.95), // CPlugSoundSurface
        (0x0900_5000, 0.99), // CPlugSolid
    ] {
        let (ok, n) = verified_share(&set, class);
        assert!(n > 0);
        assert!(ok as f64 >= min * n as f64, "{class:08x}: {ok} of {n}");
    }
}

fn open(set: &PackSet, path: &str) -> Archive {
    let r = set.resolve(path).expect(path);
    let a = read_archive(set.open_stream_ref(r).unwrap());
    assert!(a.verified(), "{path}: {:?}", a.stop.map(|s| s.message));
    a
}

/// The game binds the first name of `body_parts` to the node it pitches during a turbo and the second one to the node
/// the feedback springs turn (analysis of the original executable @007fa52d, analysis of the original executable @007cd3ae).
#[test]
#[ignore = "needs game data"]
fn body_and_driver_of_every_vehicle_struct() {
    let set = packs();
    for file in ["StadiumCar", "TmCars", "TmCarsSunrise"] {
        let a = open(&set, &format!(r"Vehicles\VehicleStructs\{file}.VehicleStruct.Gbx"));
        let lods = a.root().unwrap().field("body_parts").unwrap().as_list().unwrap();
        assert!(!lods.is_empty());
        for (k, lod) in lods.iter().enumerate() {
            let name = |n: &str| lod.as_struct().unwrap().iter().find(|f| f.name == n).unwrap().value.as_str().unwrap_or("").to_string();
            println!("{file} {k}: body {:?}, pilot_head {:?}, shadow {:?}, part_d {:?}", name("body"), name("pilot_head"), name("shadow"), name("part_d"));
            // The coarsest level of the Stadium car has no nodes of its own.
            assert!(k == 2 || name("body") == format!("{}Body", k + 1));
            assert!(matches!(name("pilot_head").trim_start_matches(char::is_numeric), "" | "PilHead"));
        }
    }
}

#[test]
#[ignore = "needs game data"]
fn stadium_road_material() {
    let set = packs();
    let a = open(&set, r"Stadium:Stadium\Media\Material\StadiumRoad.Material.Gbx");
    let custom = a.root().unwrap().field("custom_material").unwrap().as_node().unwrap();
    let NodeRef::Inline(i) = custom else { panic!("{custom:?}") };
    let bitmaps = a.nodes[&i].field("bitmaps").unwrap().as_list().unwrap();
    let diffuse = bitmaps
        .iter()
        .map(|b| b.as_struct().unwrap())
        .find(|b| b.iter().any(|f| f.name == "name" && f.value.as_str() == Some("Diffuse")))
        .unwrap();
    let node = diffuse.iter().find(|f| f.name == "bitmap").unwrap().value.as_node().unwrap();
    assert_eq!(
        a.external_path(node.index().unwrap()).unwrap(),
        r"Stadium\Media\Texture\StadiumRoadD.Texture.gbx"
    );
    let NodeRef::External(m) = a.root().unwrap().field("model").unwrap().as_node().unwrap() else {
        panic!()
    };
    assert!(a.external_path(m).unwrap().ends_with("TDiff_Spec_Nrm TOcc CSpecSoft.Material.Gbx"));
}

/// Sun light of the Stadium moods: all page starts decode cleanly only with the measured feedback.
#[test]
#[ignore = "needs game data"]
fn stadium_sun_lights() {
    let set = packs();
    for (path, elevation) in [
        (r"Stadium:Stadium\Media\Moods\Sunset\Directional.SceneLight.Gbx", 4.0),
        (r"Stadium:Stadium\Media\Moods\Sunrise\Directional.SceneLight.Gbx", 10.0),
    ] {
        let a = open(&set, path);
        let light = a.nodes.values().find(|n| n.class_id == 0x0400_7000).unwrap();
        let params = light.field("params").unwrap().as_floats().unwrap();
        assert_eq!(params, [1.0, 1.0, 1.0, 1.0, 0.4, 1.0, 1.0, 1.0, 1.0], "{path}");
        assert_eq!(light.field("angles_deg").unwrap().as_floats().unwrap(), [elevation, 18.0]);
    }
}

#[test]
#[ignore = "needs game data"]
fn stadium_mood_and_decoration() {
    let set = packs();
    let a = open(&set, r"Stadium:Stadium\ConstructionDecorationMood\Day.TMDecorationMood.Gbx");
    let root = a.root().unwrap();
    assert_eq!(root.field("remap_folder").unwrap().as_str(), Some(r"Stadium\Media\Moods\Day\"));
    let d = open(&set, r"Stadium:Stadium\ConstructionDecoration\StadiumBase32x32Day.TMDecoration.Gbx");
    let NodeRef::External(m) = d.root().unwrap().field("mood").unwrap().as_node().unwrap() else {
        panic!()
    };
    assert_eq!(
        d.external_path(m).unwrap(),
        r"Stadium\ConstructionDecorationMood\Day.TMDecorationMood.Gbx"
    );
}

/// Parent-class feedback for classes added for the menus (CPlugSound -> CPlugAudio, ...): every
/// file of the class decodes completely, and so do the files with such nodes inline.
#[test]
#[ignore = "needs game data"]
fn menu_plug_classes_decode() {
    let set = packs();
    for class in [0x0901_a000, 0x0501_e000, 0x0909_e000] {
        let files = set.find_by_class(class);
        let big = files.iter().filter(|e| e.desc.is_encrypted() && e.size > 256).count();
        let bad: Vec<_> = files
            .iter()
            .filter(|e| !read_archive(set.open_stream_ref(e.file_ref).unwrap()).verified())
            .map(|e| e.path.to_string())
            .collect();
        println!("{class:08x}: {} files, {big} encrypted above one page, {} not verified", files.len(), bad.len());
        assert!(bad.is_empty(), "{class:08x}: {bad:?}");
    }
}

#[test]
#[ignore = "needs game data"]
fn menu_background_scene() {
    let set = packs();
    let path = r"Menu\Scene3d\BackgroundNationsForever.Scene3d.Gbx";
    let a = open(&set, path);
    assert!(a.verified(), "{:?}", a.stop);
    let s = tmf_gbx::archive::scene::scene3d(&a, path);
    let cam = s.camera.expect("camera");
    // Vertical half angle 15 degrees, near 200, far 5000.
    assert!((cam.tan_max[1] - 15f32.to_radians().tan()).abs() < 1e-4);
    assert_eq!((cam.near, cam.far), (200.0, 5000.0));
    let solids: Vec<_> = s.mobils.iter().filter_map(|m| m.solid.as_deref()).collect();
    assert_eq!(solids, [r"MenuForever\Media\Solid\Planete.Solid.Gbx", r"MenuForever\Media\Solid\BackgroundUnderlay.Solid.Gbx"]);
    assert_eq!(s.lights.len(), 2);
    assert_eq!(s.lights[0].color, [0.35; 3]);
    for p in ["Garage", "Interface"] {
        let f = set.find_by_class(0x0a00_3000).into_iter().find(|e| e.path.starts_with(p)).expect(p);
        assert!(read_archive(set.open_stream_ref(f.file_ref).unwrap()).verified(), "{p}");
    }
}
