//! Pictures of the things a player places, for the bar of the "OpenTMF" editor: drawn as in a race, cut out of the sky.
//! `cargo test -p tmf-client --features fv -- --ignored pictures_for_the_bar` writes them to `tmf-editor-app/assets/objects`.

use std::sync::Mutex;

use glam::{Mat4, Vec3};
use tmf_modes::items::BoxSpot;
use tmf_render::{DynamicMaterial, MaterialClass};

use super::items::Items;
use super::portal_tracks::{Recipe, catalog};
use super::shots;
use super::tests::Still;
use super::*;

/// Of a picture as it is drawn, and as it is kept.
const DRAWN: u32 = 900;
const KEPT: u32 = 128;
/// High over the stadium nothing else is in the picture.
const HIGH: f32 = 900.0;

/// Without the switch, whose few marks on the ground are lost in an icon. Key of the tile, its line without place (without one
/// it is drawn another way), the middle over its foot and how much of the world is seen (m).
const THINGS: [(&str, &str, f32, f32); 15] = [
    ("Gatebars", "gate @ 0 8 5 1", 2.5, 10.0),
    ("Gateslide", "gate @ 0 8 5 1 slide", 2.5, 12.0),
    ("Gateroll", "gate @ 0 8 5 1 roll", 2.5, 11.0),
    ("Gateiris", "gate @ 0 8 8 1 iris", 3.4, 13.0),
    ("Plate", "plate @ 0 6 4 1 hold", 0.0, 7.5),
    ("Join", "join @ 0 6 6 1", 0.0, 8.5),
    ("Lift", "lift @ 0 8 8 0 6 0 6 on 1", 0.0, 12.0),
    ("Jump", "jump @ 0 6 5 0 14 5", 0.0, 8.0),
    ("ItemBox", "", 1.4, 4.5),
    ("BoxRow", "", 1.4, 7.6),
    ("Cube", "cube @ 0 5 5 3", 1.4, 7.0),
    ("Tower", "tower @ 215 20 90 14 push", 4.0, 10.8),
    ("Gravity", "gravity @ 0 6 6 7 0.6 0", 3.5, 12.5),
    ("Portal", "", 2.6, 14.0),
    ("Surface", "", 4.0, 11.0),
];

/// Far enough apart that none is behind another.
fn place(i: usize) -> Vec3 {
    Vec3::new(300.0 + 60.0 * i as f32, HIGH, 500.0)
}

#[test]
#[ignore = "needs a GPU and the installed game; writes into the crate of the editor"]
fn pictures_for_the_bar() {
    let cat = catalog(&tmf_paths::find_packs(None).unwrap());
    let mut text = String::from("name Bar\nuid OpenTMF_Bar\nmood Day\ntext needs machines\nblock StadiumRoadMainStartLine 16 1 3 N\nblock StadiumRoadMainFinishLine 16 1 18 N\n");
    for (i, (_, line, _, _)) in THINGS.iter().enumerate().filter(|(_, t)| !t.1.is_empty()) {
        let p = place(i);
        text += &format!("text {}\n", line.replace('@', &format!("{} {} {}", p.x, p.y, p.z)));
    }
    let file = std::env::temp_dir().join("opentmf-bar.Challenge.Gbx");
    let bytes = Recipe::parse(&text).build(&cat);
    std::fs::write(&file, &bytes).unwrap();
    let mut stage = shots::Stage::new(&file);
    stage.scene.resize(DRAWN, DRAWN);
    let mut things = stage.machines(None, false);

    let at = |key: &str| place(THINGS.iter().position(|t| t.0 == key).unwrap());
    // Across the view of the camera.
    let row = Vec3::new(-0.85, 0.0, 0.53) * 2.3;
    let boxes = [at("ItemBox"), at("BoxRow") - row, at("BoxRow"), at("BoxRow") + row];
    let hub = Arc::new(Still(Mutex::new(View { boxes: vec![true; boxes.len()], ..Default::default() })));
    let mut face = Items::new(None, 1);
    face.rows = boxes.map(|b| BoxSpot { ground: b.to_array(), up: [0.0, 1.0, 0.0] }).to_vec();
    let mut modes = Modes::new(vec![(&items::MODE, Box::new(face))], hub, 0, 1, &Arc::default(), false);
    modes.load_shapes(&mut stage.scene);
    let mut out = vec![Vec::new()];
    let car = stage.start_car().0;
    modes.frame(Instant::now(), 1.0, &[&car.car], &mut out);
    things.append(&mut out[0]);

    let course = tmf_editor::mode_chunk::read(&bytes).unwrap().unwrap();
    let course = tmf_modes::objects::Course::parse(&course).unwrap();
    let (none, faces) = (View::default(), stage.start_car().1);
    let mut devices = super::devices::shown(&course, Some(faces), 0, true);
    devices.load(&mut stage.scene);
    let m = Moment { now: Instant::now(), time: 0.0, view: &none, was: &none, alpha: 0.0, flight: 0.0, cars: &[], first: 0, seats: 1, columns: &[0.0; crate::split::MAX_PLAYERS] };
    let mut out = [Vec::new()];
    devices.draw(&m, &mut out, &mut Out::default());
    things.append(&mut out[0]);

    let panel = DynamicMaterial { class: MaterialClass::Opaque, color: [1.0; 4], texture: Some("opentmf-portal/panel".into()) };
    let (steel, grey) = (crate::mesh_gen::cube(), DynamicMaterial { class: MaterialClass::Opaque, color: [0.3, 0.33, 0.35, 1.0], texture: None });
    let turned = Mat4::from_rotation_translation(glam::Quat::from_rotation_y(200f32.to_radians()), at("Surface"));
    let plate = stage.scene.add_dynamic_mesh(&plate(), panel);
    things.push(DynamicObject { mesh: plate, transform: turned, tint: [1.0; 4] });
    let steel = stage.scene.add_dynamic_mesh(&steel, grey);
    things.push(DynamicObject { mesh: steel, transform: turned * Mat4::from_scale_rotation_translation(Vec3::new(8.0, 8.0, 0.8), glam::Quat::IDENTITY, Vec3::NEG_Z * 0.42), tint: [1.0; 4] });

    let door = |side: f32, color| {
        let across = Vec3::new(-0.85, 0.0, 0.53);
        let at = at("Portal") + across * side + Vec3::Y * portal::HALF.y;
        portal::view::Door { at: portal::Portal::new(at, Vec3::new(-0.53, 0.0, -0.85).normalize(), Vec3::Y), to: None, color, rim: tmf_render::PortalRim::Plain, marks: 0 }
    };
    let [one, two] = portal::view::player_look(0).0;
    let doors = portal::view::PortalFrame { on: true, doors: vec![door(-3.2, one), door(3.2, two)], aims: vec![None], past: Vec::new() };

    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmf-editor-app/assets/objects");
    std::fs::create_dir_all(&to).unwrap();
    for (i, (key, _, middle, wide)) in THINGS.iter().enumerate() {
        let at = place(i) + Vec3::Y * *middle;
        // From far away with a small angle, so that nothing is distorted.
        let far = wide * 6.0;
        let eye = at + Vec3::new(-0.62, 0.55, -1.0).normalize() * far;
        let camera = tmf_render::Camera::look_at(eye, at, 2.0 * (0.5 * wide / far).atan(), 1.0, 0.1, 5000.0);
        let without = stage.picture(&camera, &[]);
        if *key == "Portal" {
            portal::view::draw(&mut stage.scene, &doors, 0, &camera, &[]);
        }
        let with = stage.picture(&camera, &things);
        stage.scene.set_portals(&[]);
        let cut: Vec<u8> = with.chunks_exact(4).zip(without.chunks_exact(4)).flat_map(|(a, b)| {
            let differs = (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap() > 6;
            if differs { [a[0], a[1], a[2], 255] } else { [0; 4] }
        }).collect();
        let seen = cut.chunks_exact(4).filter(|p| p[3] > 0).count() as f32 / (DRAWN * DRAWN) as f32;
        println!("{key}: {:.0} % of the picture", seen * 100.0);
        let small = shrink(&cut);
        image::save_buffer(to.join(format!("{key}.png")), &small, KEPT, KEPT, image::ExtendedColorType::Rgba8).unwrap();
        assert!(seen > 0.05, "{key} is not there");
    }
}

/// The front of a panel, 8 m wide and high, on its foot.
fn plate() -> tmf_scene::Mesh {
    let corner = |x: f32, y: f32| tmf_scene::Vertex { position: [8.0 * x - 4.0, 8.0 * y, 0.0], normal: [0.0, 0.0, 1.0], color: [1.0; 4], uv0: [x, 1.0 - y] };
    tmf_scene::Mesh { vertices: vec![corner(0.0, 0.0), corner(1.0, 0.0), corner(1.0, 1.0), corner(0.0, 1.0)], indices: vec![0, 1, 2, 0, 2, 3] }
}

/// Averages over each target pixel, colours by what is there of them.
fn shrink(cut: &[u8]) -> Vec<u8> {
    let step = DRAWN as f32 / KEPT as f32;
    let mut out = Vec::with_capacity((KEPT * KEPT * 4) as usize);
    for y in 0..KEPT {
        for x in 0..KEPT {
            let range = |v: u32| (v as f32 * step) as u32..((v + 1) as f32 * step) as u32;
            let (mut sum, mut n, mut there) = ([0u32; 3], 0, 0);
            for (v, u) in range(y).flat_map(|v| range(x).map(move |u| (v, u))) {
                let p = &cut[((v * DRAWN + u) * 4) as usize..][..4];
                n += 1;
                if p[3] > 0 {
                    there += 1;
                    (0..3).for_each(|k| sum[k] += u32::from(p[k]));
                }
            }
            out.extend(sum.map(|s| (s / there.max(1)) as u8));
            out.push((there * 255 / n) as u8);
        }
    }
    out
}
