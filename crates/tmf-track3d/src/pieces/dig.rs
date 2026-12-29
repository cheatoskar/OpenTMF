//! What a tunnel does to the pieces of a track: every block it meets is cut, its walls become a piece of their own, and
//! where it crosses another tunnel both stay open. The same way back.

use std::sync::Arc;

use super::cut::Cut;
use super::doors::OwnGate;
use super::tunnel::{Bore, MAX_BLOCKS, MAX_CROSSINGS, Place, Tube, Way, seen_from};
use super::{Ground, Kind, ModelFile, Piece, Pieces, Pose, Refusal, build};

/// A tunnel through these pieces.
#[derive(Clone, Debug)]
pub struct Dug {
    /// Its walls; they stand where the tunnel stands.
    pub walls: Arc<ModelFile>,
    /// What becomes of the pieces it meets, by their number.
    pub changed: Vec<(usize, Arc<ModelFile>)>,
    /// From where to where there are walls all around, and how long the way is (m).
    pub whole: [f32; 2],
    pub length: f32,
}

pub const TOO_TIGHT: &str = "The bend is too tight for so wide a tunnel.";
pub const TOO_MANY_BLOCKS: &str = "A tunnel goes through %1 blocks at most.";
pub const TOO_MANY_CROSSINGS: &str = "No more than %1 ways cross one tunnel.";
pub const FULL: &str = "One of the blocks already has %1 openings.";
/// Bends with less room than this are refused, so that rounding never decides whether a track can be read.
pub const LEAST_ROOM: f64 = 0.12;

/// `at`: where the way stands; `stones`: pieces it may meet. `Ok(None)`: it meets none.
pub fn dig(way: &Way, at: &Pose, gates: [Option<OwnGate>; 2], stones: &[(Arc<ModelFile>, Pose)]) -> Result<Option<Dug>, Refusal> {
    let tube = Tube::of(way).filter(|t| t.room() >= LEAST_ROOM).ok_or(Refusal::new(TOO_TIGHT))?;
    let blocks: Vec<_> = stones.iter().filter_map(|(f, _)| f.block()).map(|b| Arc::new(ModelFile::of_block(&b))).collect();
    build::read_blocks(blocks)?;
    let mut bore = Bore { way: way.clone(), gates, blocks: Vec::new(), ways: Vec::new() };
    let mut changed = Vec::new();
    for (n, (file, stands)) in stones.iter().enumerate() {
        let old = build::shape(file)?;
        let seen = seen_from(at, stands);
        if !tube.meets(way.lead, &seen, old.lo, old.hi) {
            continue;
        }
        let new = match file.kind() {
            Kind::Block(block) => ModelFile::of_cut(&Cut { block, openings: Vec::new(), ways: vec![(way.clone(), seen)] }),
            Kind::Cut(mut c) => {
                if c.openings.len() + c.ways.len() >= super::cut::MAX_OPENINGS {
                    return Err(Refusal::with(FULL, super::cut::MAX_OPENINGS));
                }
                c.ways.push((way.clone(), seen));
                ModelFile::of_cut(&c)
            }
            Kind::Tunnel(mut b) => {
                if b.ways.len() >= MAX_CROSSINGS {
                    return Err(Refusal::with(TOO_MANY_CROSSINGS, MAX_CROSSINGS));
                }
                b.ways.push((way.clone(), seen));
                ModelFile::of_bore(&b)
            }
            Kind::Model | Kind::Cube(_) => continue,
        };
        let new = Arc::new(new);
        if build::shape(&new)?.missed > old.missed {
            continue;
        }
        let across = match file.kind() {
            Kind::Cut(c) => c.openings.iter().map(|o| (Way::of_opening(o), seen_from(stands, at))).collect(),
            Kind::Tunnel(b) => vec![(b.way, seen_from(stands, at))],
            _ => Vec::new(),
        };
        // An opening that is met nowhere near its block does not cross.
        let across = across.into_iter().filter(|(w, p)| Tube::of(w).is_some_and(|t| meet(&t, &tube, p)));
        for w in across {
            if bore.ways.len() >= MAX_CROSSINGS {
                return Err(Refusal::with(TOO_MANY_CROSSINGS, MAX_CROSSINGS));
            }
            bore.ways.push(w);
        }
        if let Some(b) = file.block() {
            if bore.blocks.len() >= MAX_BLOCKS {
                return Err(Refusal::with(TOO_MANY_BLOCKS, MAX_BLOCKS));
            }
            bore.blocks.push((b, seen));
        }
        changed.push((n, new));
    }
    if bore.blocks.is_empty() {
        return Ok(None);
    }
    let walls = Arc::new(ModelFile::of_bore(&bore));
    let whole = build::shape(&walls)?.whole;
    Ok(Some(Dug { walls, changed, whole, length: tube.length() as f32 }))
}

/// Whether two ways come near each other; `p`: the second seen from the first.
fn meet(a: &Tube, b: &Tube, p: &Pose) -> bool {
    let of = |t: &Tube, p: Option<&Pose>| {
        let points = t.lines().into_iter().flat_map(|l| [l.0, l.1]);
        points.map(|q| p.map_or(q, |p| p.position + p.rotation * (q * p.scale))).fold((glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY), |(lo, hi), q| (lo.min(q), hi.max(q)))
    };
    let ((lo, hi), (from, to)) = (of(a, None), of(b, Some(p)));
    lo.cmple(to).all() && hi.cmpge(from).all()
}

/// Whether a way kept by a piece is the one of this tunnel.
fn same(w: &(Way, Pose), way: &Way, tunnel: &Pose, piece: &Pose, alone: bool) -> bool {
    // Several tunnels alike, after a copy: the one that stands where the cut is.
    let there = seen_from(tunnel, piece);
    w.0 == *way && (alone || (w.1.position - there.position).length() < 0.5)
}

/// Takes a tunnel out of the track again: its walls go, and every piece it went through is closed. `None`: no tunnel.
pub fn fill(p: &Pieces, tunnel: usize) -> Option<Pieces> {
    let walls = *p.list.get(tunnel)?;
    let bore = p.models.get(walls.model)?.bore()?;
    let twins = p.list.iter().filter(|i| p.models.get(i.model).and_then(|m| m.bore()).is_some_and(|b| b.way == bore.way)).count();
    let mut out = Pieces { models: p.models.clone(), list: Vec::new() };
    for (_, piece) in p.list.iter().enumerate().filter(|(n, _)| *n != tunnel) {
        let is = |w: &(Way, Pose)| same(w, &bore.way, &walls.pose, &piece.pose, twins == 1);
        let file = match p.models.get(piece.model)?.kind() {
            Kind::Cut(mut c) if c.ways.iter().any(is) => {
                c.ways.retain(|w| !is(w));
                Some(if c.openings.is_empty() && c.ways.is_empty() { ModelFile::of_block(&c.block) } else { ModelFile::of_cut(&c) })
            }
            Kind::Tunnel(mut b) if b.ways.iter().any(is) => {
                b.ways.retain(|w| !is(w));
                Some(ModelFile::of_bore(&b))
            }
            _ => None,
        };
        let model = file.map_or(piece.model, |f| out.number_of(&Arc::new(f)));
        out.list.push(Piece { model, ..*piece });
    }
    Some(out)
}

/// The number of the tunnel that goes through a piece, or its own.
pub fn tunnel_of(p: &Pieces, piece: usize) -> Option<usize> {
    let at = p.list.get(piece)?;
    let ways = match p.models.get(at.model)?.kind() {
        Kind::Tunnel(_) => return Some(piece),
        Kind::Cut(c) => c.ways,
        _ => return None,
    };
    let (way, seen) = ways.last()?;
    nearest(p, way, seen, &at.pose)
}

/// The track with this tunnel; the pieces it meets give way to cut ones, its walls come last. `Ok(None)`: it meets none.
pub fn lay(p: &Pieces, way: &Way, at: &Pose, gates: [Option<OwnGate>; 2]) -> Result<Option<(Pieces, Dug)>, Refusal> {
    let stones: Vec<_> = p.list.iter().filter_map(|i| Some((p.models.get(i.model)?.clone(), i.pose))).collect();
    let Some(d) = dig(way, at, gates, &stones)? else { return Ok(None) };
    let mut out = p.clone();
    for (n, file) in &d.changed {
        out.list[*n].model = out.number_of(file);
    }
    let model = out.number_of(&d.walls);
    out.list.push(Piece { model, pose: *at, ground: Ground::Named });
    Ok(Some((out, d)))
}

/// The tunnels through a piece.
pub fn through(p: &Pieces, piece: usize) -> Vec<(Way, Pose, [Option<OwnGate>; 2])> {
    let Some(at) = p.list.get(piece) else { return Vec::new() };
    let Some(Kind::Cut(c)) = p.models.get(at.model).map(|m| m.kind()) else { return Vec::new() };
    let all = c.ways.iter().filter_map(|(way, seen)| nearest(p, way, seen, &at.pose));
    all.filter_map(|n| Some((p.models[p.list[n].model].bore()?, p.list[n].pose))).map(|(b, pose)| (b.way, pose, b.gates)).collect()
}

/// The walls to a way that is seen like this from a piece there.
fn nearest(p: &Pieces, way: &Way, seen: &Pose, piece: &Pose) -> Option<usize> {
    let of = |i: &Piece| p.models.get(i.model).and_then(|m| m.bore()).is_some_and(|b| b.way == *way);
    let far = |i: &Piece| (seen_from(&i.pose, piece).position - seen.position).length();
    let all = p.list.iter().enumerate().filter(|(_, i)| of(i));
    // A copy of a cut block that stands somewhere else belongs to none.
    all.map(|(n, i)| (n, far(i))).filter(|a| a.1 < 0.5).min_by(|a, b| a.1.total_cmp(&b.1)).map(|a| a.0)
}

/// Takes the grass of the lawn out of the tunnels of a track: its blades are higher than their floor.
pub struct Mower(Vec<(Tube, Place, [glam::Vec3; 2])>);

/// More tunnels keep their grass.
const MAX_MOWN: usize = 64;

/// Where the tunnels of a track are.
pub fn tunnels(p: &Pieces) -> Vec<(Way, Pose)> {
    p.list.iter().filter_map(|i| Some((p.models.get(i.model)?.bore()?.way, i.pose))).take(MAX_MOWN).collect()
}

/// The blades of the lawn, which some blocks bring along.
pub(super) fn is_grass(m: &tmf_scene::Material) -> bool {
    m.source_path.contains("GrassFence")
}

impl Mower {
    pub fn new(tunnels: &[(Way, Pose)]) -> Option<Mower> {
        let of = |(way, at): &(Way, Pose)| {
            let tube = Tube::of(way)?;
            let points = tube.lines().into_iter().flat_map(|l| [l.0, l.1]).map(|q| at.position + at.rotation * (q * at.scale));
            let ends = points.fold([glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY], |[lo, hi], q| [lo.min(q), hi.max(q)]);
            Some((tube, Place::of(&seen_from(at, &Pose::default())), ends))
        };
        let all: Vec<_> = tunnels.iter().filter_map(of).collect();
        (!all.is_empty()).then_some(Mower(all))
    }

    /// What is left of blades that stand like this; `None`: all, or it is something else.
    pub fn mow(&self, material: &tmf_scene::Material, mesh: &tmf_scene::Mesh, at: &glam::Mat4) -> Option<tmf_scene::Mesh> {
        if !is_grass(material) {
            return None;
        }
        let there = |p: [f32; 3]| at.transform_point3(glam::Vec3::from_array(p));
        let (lo, hi) = mesh.vertices.iter().map(|v| there(v.position)).fold((glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
        let mut out: Option<tmf_scene::Mesh> = None;
        for (tube, place, [from, to]) in &self.0 {
            if !(lo.cmple(*to).all() && hi.cmpge(*from).all()) {
                continue;
            }
            let mut m = out.clone().unwrap_or_else(|| mesh.clone());
            let lost = super::cut::cut_mesh(&mut m, (&mut None, &mut Vec::new()), |p| place.point(there(p).to_array()), |t| tube.outside(t));
            if lost.gone > 1e-6 {
                out = Some(m);
            }
        }
        out
    }
}

/// Whether a tunnel is only partly among these pieces. Its walls and the blocks around it go together or not at all.
pub fn parted(p: &Pieces, some: &[usize]) -> bool {
    p.list.iter().enumerate().any(|(n, piece)| {
        let ways = match p.models.get(piece.model).map(|m| m.kind()) {
            Some(Kind::Cut(c)) => c.ways,
            Some(Kind::Tunnel(b)) => b.ways,
            _ => return false,
        };
        ways.iter().filter_map(|(way, seen)| nearest(p, way, seen, &piece.pose)).any(|t| some.contains(&t) != some.contains(&n))
    })
}

/// These tunnels are made anew: after a piece was cut elsewhere, or another one changed.
pub fn again(p: &Pieces, tunnels: &[(Way, Pose, [Option<OwnGate>; 2])]) -> Result<Pieces, Refusal> {
    let mut out = p.clone();
    for (way, at, gates) in tunnels {
        let n = out.list.iter().position(|i| i.pose == *at && out.models.get(i.model).and_then(|m| m.bore()).is_some_and(|b| b.way == *way));
        let Some(bare) = n.and_then(|n| fill(&out, n)) else { continue };
        out = lay(&bare, way, at, *gates)?.map_or(bare, |l| l.0);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat4, Vec3};
    use tmf_scene::{Material, Mesh, Vertex};

    #[test]
    fn grass_is_mown_only_in_the_tunnel() {
        let node = |z: f32| super::super::tunnel::Node { at: Vec3::new(0.0, 0.0, z), ..Default::default() };
        let way = Way { nodes: vec![node(0.0), node(40.0)], ..Default::default() };
        let at = Pose { position: Vec3::new(100.0, 9.02, 200.0), ..Pose::default() };
        let mower = Mower::new(&[(way, at)]).unwrap();
        let blades = Material { source_path: "Stadium/StadiumGrassFence.Material.Gbx".into(), ..Default::default() };
        // A strip across the way, 0.5 m high, wider than the tunnel.
        let corner = |x: f32, y: f32| Vertex { position: [x, y, 0.0], ..Default::default() };
        let strip = Mesh { vertices: vec![corner(-16.0, 0.0), corner(16.0, 0.0), corner(16.0, 0.5), corner(-16.0, 0.5)], indices: vec![0, 1, 2, 0, 2, 3] };
        let place = |x: f32, z: f32| Mat4::from_translation(Vec3::new(x, 9.0, z));
        let left = mower.mow(&blades, &strip, &place(100.0, 220.0)).expect("it is cut");
        let mut width = 0.0;
        for t in left.indices.chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from_array(left.vertices[i as usize].position));
            width += (b - a).cross(c - a).length() * 0.5 / 0.5;
            let m = (a + b + c) / 3.0;
            assert!(m.x.abs() > 5.99 || m.y < 0.021, "grass inside at {m}");
        }
        // 12 of 32 m are gone, but for the 2 cm below the floor.
        assert!((width - 20.48).abs() < 0.05, "{width}");
        assert!(mower.mow(&blades, &strip, &place(100.0, 300.0)).is_none(), "behind its end");
        assert!(mower.mow(&blades, &strip, &place(160.0, 220.0)).is_none(), "beside it");
        assert!(mower.mow(&Material::default(), &strip, &place(100.0, 220.0)).is_none(), "something else than grass");
        assert!(Mower::new(&[]).is_none());
    }
}
