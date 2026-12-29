//! Bar icons of the placeable objects: pictures of them as they stand in a race, made by the test `pictures_for_the_bar` of
//! `tmf-client`, and for the others a drawing of the shapes they have in the editor.

use glam::{Mat4, Vec3, Vec4};
use tmf_modes::objects::{Call, GateKind, Object, Press, Spot};
use tmf_modes::portals::{Area, Gate, Look as AreaLook};
use tmf_place::{Boxes, Item, Look, Sizes, Tool, shape};

use crate::icons::Icon;
use crate::placing::{Tile, Tools};

/// Pixels of a side, and samples per pixel and axis.
const SIDE: u32 = 64;
const FINE: u32 = 3;

/// Key of the icon among the bar's textures.
pub fn key(tile: Tile) -> String {
    format!("obj:{:?}{}", tile.tool, tile.kind.map_or("", GateKind::word))
}

pub fn all() -> Vec<(String, Icon)> {
    Tools::ALL.tiles().into_iter().map(|t| (key(t), picture(t).unwrap_or_else(|| draw(t)))).collect()
}

fn picture(Tile { tool, kind }: Tile) -> Option<Icon> {
    macro_rules! png {
        ($name:literal) => {
            include_bytes!(concat!("../assets/objects/", $name, ".png")).as_slice()
        };
    }
    let png = match (tool, kind) {
        (Tool::Gate, Some(GateKind::Slide)) => png!("Gateslide"),
        (Tool::Gate, Some(GateKind::Roll)) => png!("Gateroll"),
        (Tool::Gate, Some(GateKind::Iris)) => png!("Gateiris"),
        (Tool::Gate, _) => png!("Gatebars"),
        (Tool::Plate, _) => png!("Plate"),
        (Tool::Join, _) => png!("Join"),
        (Tool::Lift, _) => png!("Lift"),
        (Tool::Jump, _) => png!("Jump"),
        (Tool::ItemBox, _) => png!("ItemBox"),
        (Tool::BoxRow, _) => png!("BoxRow"),
        (Tool::Cube, _) => png!("Cube"),
        (Tool::Tower, _) => png!("Tower"),
        (Tool::Gravity, _) => png!("Gravity"),
        (Tool::Portal, _) => png!("Portal"),
        (Tool::Surface, _) => png!("Surface"),
        _ => return None,
    };
    let i = image::load_from_memory(png).ok()?.to_rgba8();
    Some(Icon { width: i.width(), height: i.height(), rgba: i.into_raw() })
}

fn items(Tile { tool, kind }: Tile) -> Vec<Item> {
    let spot = Spot { ground: [0.0; 3], heading: 0.0 };
    let row = |x: &[f32]| x.iter().map(|&x| Item::Object(Object::ItemBox { ground: [x, 0.0, 0.0] })).collect();
    match tool {
        Tool::ItemBox => row(&[0.0]),
        Tool::BoxRow => row(&[-3.0, 0.0, 3.0]),
        Tool::Plate => vec![Item::Object(Object::Plate { spot, width: 4.0, depth: 4.0, channel: 1, press: Press::Hold, cars: 1 })],
        Tool::Gate => vec![Item::Object(Object::Gate { spot, width: 8.0, height: 5.0, channel: 1, kind: kind.unwrap_or_default(), fit: None, opens: None })],
        Tool::Switch => vec![Item::Object(Object::Switch { spot, width: 4.0, depth: 4.0, channel: 1, rule: Sizes::default().rule })],
        Tool::Lift => vec![Item::Object(Object::Lift { spot, width: 5.0, depth: 5.0, way: [0.0, 4.0, 0.0], speed: 5.0, call: Call::Channel(1) })],
        Tool::Jump => vec![Item::Object(Object::Jump { spot, width: 5.0, depth: 4.0, push: [0.0, 14.0, 5.0] })],
        Tool::Cube => vec![Item::Object(Object::Cube { spot, width: 5.5, depth: 5.5, size: 3.0, there: true })],
        // Closer than one may look, or nothing of the tower itself is left to see.
        Tool::Tower => vec![Item::Object(Object::Tower { spot, range: 10.0, angle: 90.0, strength: 14.0, slows: false, off: None })],
        Tool::Gravity => vec![Item::Object(Object::Gravity { spot, zone: Some([7.0, 7.0, 8.0]), strength: 0.7, tilt: 0.0 })],
        Tool::Join => vec![Item::Object(Object::Join { spot, width: 4.0, depth: 4.0, channel: 1 })],
        Tool::Portal => vec![Item::Portal(1, Gate { center: [0.0, 3.0, 0.0], normal: [0.0, 0.0, 1.0], up: [0.0, 1.0, 0.0] })],
        // The pale one is lost on the bar.
        Tool::Surface => vec![Item::Area(Area { spot: Spot { heading: 20.0, ..spot }, size: [8.0, 0.5, 6.0], look: AreaLook::Dark })],
        // Smaller than one may be, or its lines are too thin to see.
        Tool::Pitch => vec![Item::Object(Object::Pitch { spot: Spot { heading: 60.0, ..spot }, width: 11.0, length: 14.0, bowl: 0.0 })],
        Tool::Grid => vec![Item::Object(Object::Grid { spot })],
        Tool::Select | Tool::Start | Tool::Finish | Tool::Checkpoint => Vec::new(),
    }
}

/// Where a ray meets the unit cube on y = 0, and how bright the face is.
fn hit(inverse: &Mat4, place: &Mat4, eye: Vec3, ray: Vec3) -> Option<(f32, f32)> {
    let (o, d) = (inverse.transform_point3(eye) - Vec3::Y * 0.5, inverse.transform_vector3(ray));
    let (mut near, mut far, mut axis) = (f32::MIN, f32::MAX, 0);
    for i in 0..3 {
        if d[i].abs() < 1e-9 {
            if o[i].abs() > 0.5 {
                return None;
            }
            continue;
        }
        let (a, b) = ((-0.5 - o[i]) / d[i], (0.5 - o[i]) / d[i]);
        if a.min(b) > near {
            (near, axis) = (a.min(b), i);
        }
        far = far.min(a.max(b));
    }
    let normal = place.col(axis).truncate().normalize_or_zero();
    let normal = if normal.dot(ray) > 0.0 { -normal } else { normal };
    (near <= far).then(|| (near, 0.55 + 0.45 * normal.dot(Vec3::new(0.35, 0.85, 0.4)).max(0.0)))
}

fn draw(tile: Tile) -> Icon {
    let (mut solid, mut glass) = (Boxes::new(), Boxes::new());
    items(tile).iter().for_each(|i| shape(i, Look::Placed, &mut solid, &mut glass));
    let ray = Vec3::new(-0.55, -0.6, -1.0).normalize();
    let right = ray.cross(Vec3::Y).normalize();
    let up = right.cross(ray);
    let corners: Vec<Vec3> = solid
        .iter()
        .chain(&glass)
        .flat_map(|(m, _)| (0..8).map(|k| m.transform_point3(Vec3::new((k & 1) as f32 - 0.5, (k >> 1 & 1) as f32, (k >> 2) as f32 - 0.5))))
        .collect();
    let span = |axis: Vec3| corners.iter().map(|c| c.dot(axis)).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let ((x0, x1), (y0, y1)) = (span(right), span(up));
    let (middle, size) = (right * (x0 + x1) * 0.5 + up * (y0 + y1) * 0.5, (x1 - x0).max(y1 - y0) * 1.08);
    let faces: Vec<_> = solid.iter().chain(&glass).map(|(m, c)| (m.inverse(), *m, *c)).collect();
    let n = SIDE * FINE;
    let mut sum = vec![Vec4::ZERO; (SIDE * SIDE) as usize];
    for y in 0..n {
        for x in 0..n {
            let at = |v: u32| ((v as f32 + 0.5) / n as f32 - 0.5) * size;
            let eye = middle + right * at(x) - up * at(y) - ray * 100.0;
            let mut hits: Vec<_> = faces.iter().filter_map(|(i, m, c)| hit(i, m, eye, ray).map(|(t, light)| (t, light, *c))).collect();
            hits.sort_by(|a, b| b.0.total_cmp(&a.0));
            // Far to near, premultiplied.
            let colour = hits.iter().fold(Vec4::ZERO, |under, (_, light, c)| {
                let a = c[3];
                Vec4::new(c[0] * light * a, c[1] * light * a, c[2] * light * a, a) + under * (1.0 - a)
            });
            sum[(y / FINE * SIDE + x / FINE) as usize] += colour;
        }
    }
    let rgba = sum.iter().flat_map(|c| {
        let a = c.w.max(1e-6);
        [c.x / a, c.y / a, c.z / a, c.w / (FINE * FINE) as f32].map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
    });
    Icon { width: SIDE, height: SIDE, rgba: rgba.collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_object_has_its_own_icon() {
        let all = all();
        for (i, (name, icon)) in all.iter().enumerate() {
            assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
            let seen = icon.rgba.chunks_exact(4).filter(|p| p[3] > 40).count();
            assert!(seen > 300, "{name}: {seen} pixels");
            assert!(all[..i].iter().all(|(_, o)| o.rgba != icon.rgba), "{name}");
        }
    }

    #[test]
    #[ignore = "writes PNGs to the temp folder"]
    fn dump_object_icons() {
        for (name, i) in all() {
            let p = std::env::temp_dir().join(format!("{}.png", name.replace(':', "-")));
            image::save_buffer(&p, &i.rgba, i.width, i.height, image::ExtendedColorType::Rgba8).unwrap();
            println!("{}", p.display());
        }
    }
}
