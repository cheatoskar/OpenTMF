//! The walls of a car football pitch (`tmf_modes::football::bowl`) as faces to drive on, and their round foot in the
//! picture: the floor of the player's own game, bent upwards.

use std::sync::Mutex;

use glam::Vec3;
use tmf_modes::football::Pitch;
use tmf_modes::football::bowl::{self, Part};
use tmf_modes::objects::Course;
use tmf_physics::addition::Addition;
use tmf_scene::{Instance, Material, Mesh, RenderLayer, Vertex};

use super::GameBlock;
use crate::mesh::{self, Collision};
use crate::surface::Surface;

/// The block the ground of a pitch is made of.
pub const GROUND: &str = "StadiumCircuitBase";
const PILLAR: &str = "StadiumTubePillar";

/// The pitch of a track or replay, if it has walls of its own.
pub fn of_file(file: &[u8]) -> Option<Pitch> {
    let text = tmf_editor::mode_chunk::read(file).ok().flatten()?;
    Pitch::of(&Course::parse(&text).ok()?.objects).filter(|p| p.bowl > 0.0)
}

pub fn collision(p: &Pitch) -> Collision {
    let s = bowl::shell(p);
    let mut c = Collision { positions: s.points.iter().map(|q| p.world(*q)).collect(), lowest: p.spot.ground[1], ..Default::default() };
    for (t, part) in &s.triangles {
        c.triangles.push(*t);
        c.surfaces.push(if *part == Part::Foot { Surface::ASPHALT } else { Surface::CONCRETE }.0);
    }
    mesh::chunk(&mut c);
    c
}

/// A material of the game and how much of its picture a metre takes.
type Paint = (Material, f32);

/// The material with the largest face among those of `block` that `wanted` takes.
fn paint_of(block: &str, wanted: impl Fn(&Material, [f32; 3]) -> bool) -> Option<Paint> {
    let block = GameBlock { environment: "Stadium".into(), name: block.into(), variant: 0, ground: true };
    let p = super::probe::blocks(&[block]).inspect_err(|e| eprintln!("The walls of the pitch have no picture: {e}")).ok()?.pop()?;
    let faces = p.instances.iter().filter_map(|i| {
        let (m, material) = (p.meshes.get(i.mesh as usize)?, p.materials.get(i.material as usize)?);
        let (mut metres, mut picture) = (0.0, 0.0);
        for t in m.indices.chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|k| m.vertices[k as usize]);
            if wanted(material, a.normal) {
                let side = |v: Vertex| Vec3::from_array(v.position) - Vec3::from_array(a.position);
                metres += side(b).cross(side(c)).length();
                let uv = |v: Vertex| [v.uv0[0] - a.uv0[0], v.uv0[1] - a.uv0[1]];
                picture += (uv(b)[0] * uv(c)[1] - uv(b)[1] * uv(c)[0]).abs();
            }
        }
        (metres > 1.0 && picture > 0.0).then(|| (metres, (material.clone(), (picture / metres).sqrt())))
    });
    faces.max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, m)| m)
}

/// The game's floor, and its pillars. `None`: only the walls to hit.
fn paints() -> [Option<Paint>; 2] {
    static KNOWN: Mutex<Option<[Option<Paint>; 2]>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if known.is_none() {
        let floor = paint_of(GROUND, |_, normal| normal[1] > 0.99);
        // A game that could not be read may be there the next time.
        if floor.is_none() {
            return [None, None];
        }
        *known = Some([floor, paint_of(PILLAR, |m, _| m.source_path.contains("StadiumPillar."))]);
    }
    known.clone().unwrap_or_default()
}

fn foot(p: &Pitch, per_metre: f32) -> Mesh {
    let s = bowl::shell(p);
    let mut m = Mesh::default();
    let mut at = vec![u32::MAX; s.points.len()];
    for (t, _) in s.triangles.iter().filter(|(_, part)| *part == Part::Foot) {
        for i in t.map(|i| i as usize) {
            if at[i] == u32::MAX {
                at[i] = m.vertices.len() as u32;
                m.vertices.push(Vertex { position: p.world(s.points[i]), normal: p.turned(s.normals[i]), color: [1.0; 4], uv0: s.flat[i].map(|v| v * per_metre) });
            }
            m.indices.push(at[i]);
        }
    }
    m
}

fn frame(p: &Pitch, per_metre: f32) -> Mesh {
    let mut m = Mesh::default();
    for b in bowl::beams(p) {
        let (from, to) = (Vec3::from_array(p.world(b.from)), Vec3::from_array(p.world(b.to)));
        let along = (to - from).normalize_or_zero();
        let up = if along.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
        let x = along.cross(up).normalize_or_zero();
        let y = x.cross(along);
        let (h, long) = (b.thick * 0.5, (to - from).length());
        // Two neighbours of a bent rail overlap instead of leaving a gap.
        let (from, to) = if along.y.abs() > 0.9 { (from, to) } else { (from - along * 0.05, to + along * 0.05) };
        for (n, side) in [(x, y), (y, -x), (-x, -y), (-y, x)] {
            let first = m.vertices.len() as u32;
            for (end, s) in [(0, -1.0), (0, 1.0), (1, 1.0), (1, -1.0)] {
                let at = [from, to][end] + n * h + side * (h * s);
                m.vertices.push(Vertex { position: at.into(), normal: n.into(), color: [1.0; 4], uv0: [(s + 1.0) * h * per_metre, end as f32 * long * per_metre] });
            }
            // Counter-clockwise from outside.
            let [a, c, d] = [0, 1, 2].map(|i| Vec3::from_array(m.vertices[first as usize + i].position));
            let order: [u32; 6] = if (c - a).cross(d - a).dot(n) > 0.0 { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
            m.indices.extend(order.map(|i| first + i));
        }
    }
    m
}

/// Behind the own blocks of the track.
pub fn add_to(a: &mut Addition, p: &Pitch) {
    let c = collision(p);
    let (points, faces) = (a.mesh.positions.len() as u32, a.mesh.triangles.len() as u32);
    a.mesh.positions.extend(c.positions);
    a.mesh.triangles.extend(c.triangles.iter().map(|t| t.map(|i| i + points)));
    a.mesh.surfaces.extend(c.surfaces);
    a.mesh.chunk_ends.extend(c.chunk_ends.iter().map(|e| e + faces));
    let one = std::array::from_fn(|i| std::array::from_fn(|k| if i == k { 1.0 } else { 0.0 }));
    let [floor, pillar] = paints();
    let shapes = [floor.map(|(m, s)| (m, foot(p, s))), pillar.map(|(m, s)| (m, frame(p, s)))];
    for (material, mesh) in shapes.into_iter().flatten() {
        a.scene.instances.push(Instance { mesh: a.scene.meshes.len() as u32, material: a.scene.materials.len() as u32, transform: one, layer: RenderLayer::World, visible: true, lod_level: 0, lod_far_distance: 0.0 });
        a.scene.materials.push(material);
        a.scene.meshes.push(mesh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_modes::objects::Spot;

    /// What the blocks of the game are painted with. `TMF_BLOCKS=a,b cargo test … -- --ignored --nocapture materials`
    #[test]
    #[ignore = "needs the installed game"]
    fn materials_of_blocks() {
        let packs = tmf_paths::find_packs(None).unwrap();
        super::super::probe::set_packs(&packs);
        let all = tmf_editor::catalog::BlockCatalog::load(&tmf_pak::PackSet::open(&packs).unwrap(), Some("Stadium")).unwrap();
        println!("{:?}", all.blocks.keys().collect::<Vec<_>>());
        for name in std::env::var("TMF_BLOCKS").unwrap_or_else(|_| GROUND.into()).split(',') {
            let block = GameBlock { environment: "Stadium".into(), name: name.into(), variant: 0, ground: true };
            match super::super::probe::blocks(&[block]) {
                Ok(p) => p.iter().flat_map(|p| p.materials.iter()).for_each(|m| println!("{name}: {} | {:?} | {}", m.source_path, m.bitmap_paths, m.surface_id)),
                Err(e) => println!("{name}: {e}"),
            }
        }
        println!("{:?}", paints());
    }

    #[test]
    fn the_frame_stands_outside_of_the_glass() {
        let p = Pitch { spot: Spot { ground: [0.0; 3], heading: 0.0 }, width: 208.0, length: 304.0, bowl: 8.0 };
        let m = frame(&p, 0.1);
        assert!(!m.vertices.is_empty() && m.indices.len() < 20_000, "{}", m.indices.len());
        for v in &m.vertices {
            // Beside the round foot the way to it is no measure.
            let [x, y, z] = v.position;
            let out = p.face([x, y.max(10.0), z]).map_or(0.0, |f| f.0);
            assert!(out < 0.2 && out > -2.0 && y > -0.5, "{:?} is {out} m inside", v.position);
        }
    }

    #[test]
    fn the_physics_takes_the_walls() {
        let p = Pitch { spot: Spot { ground: [1024.0, 9.0, 1024.0], heading: 90.0 }, width: 176.0, length: 256.0, bowl: 8.0 };
        let c = collision(&p);
        assert!(c.triangles.len() < 20_000 && c.triangles.len() == c.surfaces.len(), "{}", c.triangles.len());
        assert_eq!(c.chunk_ends.last().copied(), Some(c.triangles.len() as u32));
        let along = c.positions.iter().map(|q| (q[0] - 1024.0).abs()).fold(0.0, f32::max);
        assert!((along - 128.0 - p.goal_depth()).abs() < 1e-2, "turned with the pitch: {along}");
    }
}
