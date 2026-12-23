//! The faces of the current track on the server, for projectiles that fly straight on (`tmf_modes::items::Walls`). A 3D
//! track brings them along. A challenge file only names its blocks, so that needs somebody who has the game data and
//! hands in a [`Scenes`]; without one the shooter's client says where a flight ends (`modes::rules`).

use crate::crypto::Hash;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use tmf_modes::items::Walls;
use tmf_modes::portals::Gate;
use tmf_scene::{RenderLayer, RenderScene};
use tmf_track3d::glam::{Mat4, Vec3};
use tmf_track3d::library::Content;

/// Triangles in a leaf of the tree.
const LEAF: usize = 4;
/// More than this is not kept in memory for a few projectiles.
const MAX_TRIANGLES: usize = 8_000_000;

struct Node {
    lo: Vec3,
    hi: Vec3,
    /// Of a leaf (`count` > 0) its first triangle, otherwise its first child; the second follows it.
    first: u32,
    count: u32,
}

/// Triangles in a tree of boxes.
pub struct Mesh {
    triangles: Vec<[Vec3; 3]>,
    nodes: Vec<Node>,
}

impl std::fmt::Debug for Mesh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Mesh of {} triangles", self.triangles.len())
    }
}

impl Mesh {
    pub fn new(triangles: impl Iterator<Item = [Vec3; 3]>) -> Result<Mesh, String> {
        let all: Vec<[Vec3; 3]> = triangles.filter(|t| t.iter().all(|p| p.is_finite())).take(MAX_TRIANGLES + 1).collect();
        if all.is_empty() || all.len() > MAX_TRIANGLES {
            return Err(format!("{} triangles", if all.is_empty() { "no" } else { "too many" }));
        }
        let middle: Vec<Vec3> = all.iter().map(|[a, b, c]| (*a + *b + *c) / 3.0).collect();
        let mut order: Vec<u32> = (0..all.len() as u32).collect();
        let mut nodes = vec![Node { lo: Vec3::ZERO, hi: Vec3::ZERO, first: 0, count: 0 }];
        let mut open = vec![(0usize, 0usize, all.len())];
        while let Some((i, from, to)) = open.pop() {
            let part = &mut order[from..to];
            let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            let (mut near, mut far) = (lo, hi);
            for t in part.iter().map(|t| *t as usize) {
                all[t].iter().for_each(|p| (lo, hi) = (lo.min(*p), hi.max(*p)));
                (near, far) = (near.min(middle[t]), far.max(middle[t]));
            }
            (nodes[i].lo, nodes[i].hi) = (lo, hi);
            if to - from <= LEAF {
                (nodes[i].first, nodes[i].count) = (from as u32, (to - from) as u32);
                continue;
            }
            let wide = (far - near).to_array();
            let axis = (0..3).fold(0, |a, b| if wide[b] > wide[a] { b } else { a });
            // Halves, so the tree stays shallow whatever the triangles are like.
            let half = part.len() / 2;
            part.select_nth_unstable_by(half, |a, b| middle[*a as usize][axis].total_cmp(&middle[*b as usize][axis]));
            let first = nodes.len();
            nodes[i].first = first as u32;
            (0..2).for_each(|_| nodes.push(Node { lo: Vec3::ZERO, hi: Vec3::ZERO, first: 0, count: 0 }));
            open.extend([(first, from, from + half), (first + 1, from + half, to)]);
        }
        Ok(Mesh { triangles: order.into_iter().map(|t| all[t as usize]).collect(), nodes })
    }

    /// Of a 3D track, as cars drive on it.
    pub fn of_model(path: &Path) -> Result<Mesh, String> {
        let content = Content::open(path)?;
        let model = tmf_track3d::glb::parse(&content.model)?;
        let track = tmf_track3d::Track::build(&model, content.settings)?;
        let c = &track.collision;
        let corner = |i: u32| c.positions.get(i as usize).map(|p| Vec3::from_array(*p));
        Mesh::new(c.triangles.iter().filter_map(|[a, b, d]| Some([corner(*a)?, corner(*b)?, corner(*d)?])))
    }

    /// Solid surfaces as they are drawn: no water, no backdrop, the finest level of detail.
    pub fn of_scene(scene: &RenderScene) -> Result<Mesh, String> {
        let solid = scene.instances.iter().filter(|i| {
            let wet = scene.materials.get(i.material as usize).is_some_and(|m| m.water);
            i.visible && i.lod_level == 0 && i.layer == RenderLayer::World && !wet
        });
        Mesh::new(solid.filter_map(|i| Some((i, scene.meshes.get(i.mesh as usize)?))).flat_map(|(i, mesh)| {
            let place = Mat4::from_cols_array_2d(&i.transform);
            mesh.indices.chunks_exact(3).filter_map(move |t| {
                let corner = |k: usize| mesh.vertices.get(t[k] as usize).map(|v| place.transform_point3(Vec3::from_array(v.position)));
                Some([corner(0)?, corner(1)?, corner(2)?])
            })
        }))
    }

    /// See [`Walls::face`]. Faces count from both sides.
    pub fn face(&self, from: Vec3, to: Vec3) -> Option<(f32, Vec3)> {
        let way = to - from;
        if !from.is_finite() || way.length_squared() < 1e-12 || !way.is_finite() {
            return None;
        }
        // No zero, so that no box gives NaN.
        let inverse = Vec3::from_array(way.to_array().map(|c| 1.0 / if c.abs() < 1e-12 { 1e-12 } else { c }));
        let mut best: Option<(f32, Vec3)> = None;
        let mut open = vec![0u32];
        while let Some(n) = open.pop() {
            let n = &self.nodes[n as usize];
            let (a, b) = ((n.lo - from) * inverse, (n.hi - from) * inverse);
            let (enter, leave) = (a.min(b).max_element().max(0.0), a.max(b).min_element().min(best.map_or(1.0, |(s, _)| s)));
            // A little room: a flat box has no thickness.
            if enter > leave + 1e-4 {
                continue;
            }
            if n.count == 0 {
                open.extend([n.first, n.first + 1]);
                continue;
            }
            for [a, b, c] in &self.triangles[n.first as usize..(n.first + n.count) as usize] {
                let (e1, e2) = (*b - *a, *c - *a);
                let p = way.cross(e2);
                let det = e1.dot(p);
                if det.abs() < 1e-9 {
                    continue;
                }
                let s = from - *a;
                let u = s.dot(p) / det;
                let q = s.cross(e1);
                let v = way.dot(q) / det;
                let share = e2.dot(q) / det;
                // The edges belong to both neighbours, so nothing slips between them.
                let inside = u >= -1e-4 && v >= -1e-4 && u + v <= 1.0 + 1e-4;
                if inside && (0.0..=1.0).contains(&share) && best.is_none_or(|(b, _)| share < b) {
                    let Some(normal) = e1.cross(e2).try_normalize() else { continue };
                    best = Some((share, if normal.dot(way) > 0.0 { -normal } else { normal }));
                }
            }
        }
        best
    }
}

/// The track of one race: its faces and the portals that stand now.
#[derive(Debug)]
pub struct Solid {
    mesh: Arc<Mesh>,
    gates: Mutex<Vec<[Gate; 2]>>,
}

impl Solid {
    pub fn new(mesh: Arc<Mesh>) -> Solid {
        Solid { mesh, gates: Mutex::default() }
    }

    pub fn set_gates(&self, gates: Vec<[Gate; 2]>) {
        *self.gates.lock().unwrap_or_else(|e| e.into_inner()) = gates;
    }
}

impl Walls for Solid {
    fn face(&self, from: [f32; 3], to: [f32; 3]) -> Option<(f32, [f32; 3])> {
        self.mesh.face(Vec3::from_array(from), Vec3::from_array(to)).map(|(s, n)| (s, n.to_array()))
    }

    fn portals(&self) -> Vec<[Gate; 2]> {
        self.gates.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// What a challenge file looks like, by somebody who has the game data.
pub type Scenes = Box<dyn FnMut(&Path) -> Result<RenderScene, String> + Send>;

struct Job {
    of: Hash,
    path: PathBuf,
    model: bool,
}

/// Reads tracks beside the server's thread.
pub struct Loader {
    jobs: Sender<Job>,
    done: Receiver<(Hash, Result<Mesh, String>)>,
    challenges: bool,
}

impl Loader {
    pub fn new(scenes: Option<Scenes>) -> std::io::Result<Loader> {
        let challenges = scenes.is_some();
        let (jobs, todo) = channel();
        let (out, done) = channel();
        std::thread::Builder::new().name("walls".into()).spawn(move || work(scenes, &todo, &out))?;
        Ok(Loader { jobs, done, challenges })
    }

    /// `false`: this server cannot know the faces of such a track.
    pub fn load(&self, of: Hash, path: &Path, model: bool) -> bool {
        (model || self.challenges) && self.jobs.send(Job { of, path: path.to_path_buf(), model }).is_ok()
    }

    pub fn poll(&self) -> Option<(Hash, Result<Mesh, String>)> {
        self.done.try_recv().ok()
    }
}

fn work(mut scenes: Option<Scenes>, todo: &Receiver<Job>, out: &Sender<(Hash, Result<Mesh, String>)>) {
    while let Ok(mut job) = todo.recv() {
        // Only the newest track is still wanted.
        while let Ok(newer) = todo.try_recv() {
            job = newer;
        }
        let read = || match &mut scenes {
            _ if job.model => Mesh::of_model(&job.path),
            Some(open) => Mesh::of_scene(&open(&job.path)?),
            None => Err("no game data".into()),
        };
        // An uploaded model is a stranger's file: whatever it does to the reader, the next track is read again.
        let mesh = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).unwrap_or_else(|_| Err("the reader gave up".into()));
        // Admins elsewhere read this too: the name of the file is enough for them.
        let folder = job.path.parent().map(|p| p.display().to_string()).filter(|p| !p.is_empty());
        let mesh = mesh.map_err(|e| folder.map_or(e.clone(), |f| e.replace(&f, "")));
        if out.send((job.of, mesh)).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A floor of many tiles at y = 0 and a wall at z = 50.
    fn hall() -> Mesh {
        let tile = |x: f32, z: f32| {
            let p = |dx: f32, dz: f32| Vec3::new(x + dx, 0.0, z + dz);
            [[p(0.0, 0.0), p(5.0, 0.0), p(5.0, 5.0)], [p(0.0, 0.0), p(5.0, 5.0), p(0.0, 5.0)]]
        };
        let floor = (0..400).flat_map(move |i| tile(-50.0 + (i % 20) as f32 * 5.0, -50.0 + (i / 20) as f32 * 5.0));
        let w = |x: f32, y: f32| Vec3::new(x, y, 50.0);
        let wall = [[w(-50.0, 0.0), w(50.0, 0.0), w(50.0, 20.0)], [w(-50.0, 0.0), w(50.0, 20.0), w(-50.0, 20.0)]];
        Mesh::new(floor.chain(wall)).unwrap()
    }

    #[test]
    fn the_first_face_and_its_side() {
        let m = hall();
        let (share, n) = m.face(Vec3::new(3.0, 2.0, 0.0), Vec3::new(3.0, 2.0, 100.0)).unwrap();
        assert!((share - 0.5).abs() < 1e-4 && (n - Vec3::NEG_Z).length() < 1e-4, "{share} {n}");
        let (_, n) = m.face(Vec3::new(3.0, 2.0, 100.0), Vec3::new(3.0, 2.0, 0.0)).unwrap();
        assert!((n - Vec3::Z).length() < 1e-4, "from behind");
        for i in 0..40 {
            let at = Vec3::new(-48.0 + 2.4 * i as f32, 2.0, 47.0 - 2.3 * i as f32);
            let (share, n) = m.face(at, at - Vec3::Y * 4.0).unwrap();
            assert!((share - 0.5).abs() < 1e-4 && n.y > 0.99, "{at}: {share} {n}");
        }
        assert!(m.face(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.0, 49.0)).is_none());
        assert!(m.face(Vec3::ONE, Vec3::ONE).is_none() && m.face(Vec3::NAN, Vec3::ONE).is_none());
    }

    #[test]
    fn nothing_usable_is_an_error() {
        assert!(Mesh::new(std::iter::empty()).is_err());
        assert!(Mesh::new([[Vec3::NAN; 3]].into_iter()).is_err());
    }

    #[test]
    fn a_3d_track_is_read_and_a_challenge_needs_the_game_data() {
        let (model, settings) = tmf_track3d::circuit::build();
        let c = Content { model: tmf_track3d::glb_write::write(&model).unwrap(), text: settings.to_string(), settings };
        let path = std::env::temp_dir().join(format!("opentmf-walls-{}.otm3d", std::process::id()));
        std::fs::write(&path, c.pack().unwrap()).unwrap();
        let l = Loader::new(None).unwrap();
        assert!(!l.load([1; 32], Path::new("x.Challenge.Gbx"), false));
        assert!(l.load([2; 32], &path, true));
        let (of, mesh) = l.done.recv().unwrap();
        std::fs::remove_file(&path).unwrap();
        let mesh = mesh.unwrap();
        assert_eq!(of, [2; 32]);
        let start = Vec3::from_array(c.settings.start.above(2.0));
        let (_, n) = mesh.face(start, start - Vec3::Y * 10.0).expect("road under the start");
        assert!(n.y > 0.6, "{n}");
    }
}
