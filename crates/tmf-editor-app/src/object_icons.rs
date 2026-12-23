//! Bar icons of the placeable objects, drawn from the shapes they have on the track.

use glam::{Mat4, Vec3, Vec4};
use tmf_modes::objects::{Object, Press, Spot};
use tmf_modes::portals::Gate;
use tmf_place::{Boxes, Item, Look, Tool, shape};

use crate::icons::Icon;

/// Pixels of a side, and samples per pixel and axis.
const SIDE: u32 = 64;
const FINE: u32 = 3;

pub const TOOLS: [Tool; 7] = [Tool::ItemBox, Tool::BoxRow, Tool::Plate, Tool::Gate, Tool::Join, Tool::Portal, Tool::Grid];

/// Key of the icon among the bar's textures.
pub fn key(tool: Tool) -> String {
    format!("obj:{tool:?}")
}

pub fn all() -> Vec<(String, Icon)> {
    TOOLS.into_iter().map(|t| (key(t), draw(t))).collect()
}

fn items(tool: Tool) -> Vec<Item> {
    let spot = Spot { ground: [0.0; 3], heading: 0.0 };
    let row = |x: &[f32]| x.iter().map(|&x| Item::Object(Object::ItemBox { ground: [x, 0.0, 0.0] })).collect();
    match tool {
        Tool::ItemBox => row(&[0.0]),
        Tool::BoxRow => row(&[-3.0, 0.0, 3.0]),
        Tool::Plate => vec![Item::Object(Object::Plate { spot, width: 4.0, depth: 4.0, channel: 1, press: Press::Hold, cars: 1 })],
        Tool::Gate => vec![Item::Object(Object::Gate { spot, width: 8.0, height: 5.0, channel: 1 })],
        Tool::Join => vec![Item::Object(Object::Join { spot, width: 4.0, depth: 4.0, channel: 1 })],
        Tool::Portal => vec![Item::Portal(1, Gate { center: [0.0, 3.0, 0.0], normal: [0.0, 0.0, 1.0], up: [0.0, 1.0, 0.0] })],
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

fn draw(tool: Tool) -> Icon {
    let (mut solid, mut glass) = (Boxes::new(), Boxes::new());
    items(tool).iter().for_each(|i| shape(i, Look::Placed, &mut solid, &mut glass));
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
            assert_eq!(icon.rgba.len(), (SIDE * SIDE * 4) as usize);
            let seen = icon.rgba.chunks_exact(4).filter(|p| p[3] > 40).count();
            assert!(seen > 300, "{name}: {seen} pixels");
            assert!(all[..i].iter().all(|(_, o)| o.rgba != icon.rgba), "{name}");
        }
    }

    #[test]
    fn every_tool_of_the_addons_has_an_icon() {
        let tools = crate::placing::Tools::ALL;
        assert!(tools.objects().iter().all(|t| TOOLS.contains(t)));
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
