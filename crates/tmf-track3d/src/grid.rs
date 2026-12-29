//! Start places side by side and behind each other for races of several cars in one world.
//!
//! The places are found from the geometry around the start, not from a table per start block: a place needs level
//! ground under the whole car, nothing over it and nothing between it and the original start. When not every car
//! finds one, all keep the common start.

use std::sync::{Arc, Mutex};

use glam::{Quat, Vec3};
use tmf_modes::objects::Spot;
use tmf_scene::*;

use crate::mesh::Collision;
use crate::surface::Surface;

/// Half a car with some air; the cars are about 2 m wide and 4 m long.
const HALF_WIDTH: f32 = 1.25;
const HALF_LENGTH: f32 = 2.4;
/// Between two places in the same column.
const PITCH: f32 = 7.0;
/// Columns and their distance, best first.
const LAYOUTS: [(usize, f32); 7] = [(2, 4.0), (2, 3.0), (3, 4.0), (3, 3.0), (4, 4.0), (4, 3.0), (1, 0.0)];
/// Most a place may be above or below the plane of the start.
const LEVEL: f32 = 0.35;
/// Room over the ground that has to be free.
const HEADROOM: f32 = 2.5;
/// Longest look for the ground under the start.
const DEEPEST: f32 = 4.0;
const RADIUS: f32 = 70.0;

struct Hit {
    way: f32,
    normal: Vec3,
    surface: u8,
}

/// Triangles around the start.
pub struct Surroundings {
    triangles: Vec<([Vec3; 3], u8)>,
}

impl Surroundings {
    fn collect(at: [f32; 3], all: impl Iterator<Item = ([Vec3; 3], u8)>) -> Surroundings {
        let at = Vec3::from_array(at);
        let near = |t: &[Vec3; 3]| {
            let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
            (at.clamp(lo, hi) - at).length() < RADIUS
        };
        // Triangles with unusable corners fail the comparison only partly, so they are sorted out first.
        Surroundings { triangles: all.filter(|(t, _)| t.iter().all(|p| p.is_finite()) && near(t)).collect() }
    }

    pub fn of_scene(scene: &RenderScene, at: [f32; 3]) -> Surroundings {
        let shown = scene.instances.iter().filter(|i| i.visible && i.lod_level == 0 && i.layer == RenderLayer::World);
        let all = shown.filter_map(|i| Some((i, scene.meshes.get(i.mesh as usize)?))).flat_map(|(i, mesh)| {
            let world = glam::Mat4::from_cols_array_2d(&i.transform);
            let surface = scene.materials.get(i.material as usize).map_or(0, |m| m.surface_id);
            mesh.indices.chunks_exact(3).filter_map(move |t| {
                let corner = |k: usize| mesh.vertices.get(t[k] as usize).map(|v| world.transform_point3(Vec3::from_array(v.position)));
                Some(([corner(0)?, corner(1)?, corner(2)?], surface))
            })
        });
        Surroundings::collect(at, all)
    }

    pub fn of_collision(c: &Collision, at: [f32; 3]) -> Surroundings {
        let corner = |i: u32| c.positions.get(i as usize).map(|p| Vec3::from_array(*p));
        let all = c.triangles.iter().zip(&c.surfaces).filter_map(|(t, s)| Some(([corner(t[0])?, corner(t[1])?, corner(t[2])?], *s)));
        Surroundings::collect(at, all)
    }

    /// First triangle, either side, on the straight way between two points; the way as a share of it.
    fn first(&self, from: Vec3, to: Vec3) -> Option<Hit> {
        let d = to - from;
        let mut best: Option<Hit> = None;
        for ([a, b, c], surface) in &self.triangles {
            let (e1, e2) = (b - a, c - a);
            let p = d.cross(e2);
            let det = e1.dot(p);
            if det.abs() < 1e-9 {
                continue;
            }
            let s = from - a;
            let u = s.dot(p) / det;
            let q = s.cross(e1);
            let v = d.dot(q) / det;
            let way = e2.dot(q) / det;
            // The edges belong to both neighbours, so a ray never slips between them.
            let inside = u >= -1e-4 && v >= -1e-4 && u + v <= 1.0 + 1e-4;
            if inside && (0.0..=1.0).contains(&way) && best.as_ref().is_none_or(|h| way < h.way) {
                best = Some(Hit { way, normal: e1.cross(e2).normalize_or_zero(), surface: *surface });
            }
        }
        best
    }
}

/// Grounds a car would not be started on when the start itself lies on something else.
fn beside_the_road(surface: u8) -> bool {
    [Surface::GRASS, Surface::SAND, Surface::DIRT].contains(&Surface(surface))
}

/// Height of the car over the ground at the start, and that ground.
fn stance(around: &Surroundings, at: Vec3, up: Vec3) -> Option<(f32, Hit)> {
    let ground = around.first(at + up, at - up * DEEPEST)?;
    Some((ground.way * (1.0 + DEEPEST) - 1.0, ground))
}

/// The first `count` of the places a track names itself, as high over the ground as the start; `None`: it names fewer.
pub fn listed(around: &Surroundings, start: &CarMotion, spots: &[Spot], count: usize) -> Option<Vec<CarMotion>> {
    /// How far the ground may be from the height in the line.
    const REACH: f32 = 1.5;
    let q = Quat::from_array(start.rotation);
    if count == 0 || spots.len() < count || !q.is_finite() || q.length_squared() < 0.5 {
        return None;
    }
    let height = stance(around, Vec3::from_array(start.position), q.normalize() * Vec3::Y)?.0;
    let place = |s: &Spot| {
        let line = Vec3::from_array(s.ground);
        let (from, to) = (line + Vec3::Y * REACH, line - Vec3::Y * REACH);
        let (ground, up) = match around.first(from, to) {
            Some(h) if h.normal.y.abs() > 0.7 => (from.lerp(to, h.way), h.normal * h.normal.y.signum()),
            _ => (line, Vec3::Y),
        };
        let turn = Quat::from_rotation_arc(Vec3::Y, up) * Quat::from_rotation_y(s.heading.to_radians());
        CarMotion { position: (ground + up * height).to_array(), rotation: turn.normalize().to_array(), ..Default::default() }
    };
    Some(spots[..count].iter().map(place).collect())
}

/// A start on the ground under `spot`, as high over it as the common one; without ground there it hangs at `spot`.
pub fn dropped(scene: &RenderScene, start: &CarMotion, spot: &Spot) -> Option<CarMotion> {
    const DOWN: f32 = 40.0;
    let q = Quat::from_array(start.rotation);
    if !q.is_finite() || q.length_squared() < 0.5 {
        return None;
    }
    let height = stance(&Surroundings::of_scene(scene, start.position), Vec3::from_array(start.position), q.normalize() * Vec3::Y)?.0;
    let from = Vec3::from_array(spot.ground);
    let hit = Surroundings::of_scene(scene, spot.ground).first(from, from - Vec3::Y * DOWN);
    let (ground, up) = match hit.filter(|h| h.normal.y.abs() > 0.3) {
        Some(h) => (from - Vec3::Y * (DOWN * h.way), h.normal * h.normal.y.signum()),
        None => (from, Vec3::Y),
    };
    let turn = Quat::from_rotation_arc(Vec3::Y, up) * Quat::from_rotation_y(spot.heading.to_radians());
    Some(CarMotion { position: (ground + up * height).to_array(), rotation: turn.normalize().to_array(), ..Default::default() })
}

/// `count` start places around the start pose of the simulation, the best one first; standing, on the ground.
pub fn places(around: &Surroundings, start: &CarMotion, count: usize) -> Option<Vec<CarMotion>> {
    let q = Quat::from_array(start.rotation);
    if count == 0 || !q.is_finite() || q.length_squared() < 0.5 {
        return None;
    }
    let q = q.normalize();
    let (left, up, forward) = (q * Vec3::X, q * Vec3::Y, q * Vec3::Z);
    let at = Vec3::from_array(start.position);
    let (height, ground) = stance(around, at, up)?;

    let place = |to_left: f32, back: f32| -> Option<CarMotion> {
        let p = at + left * to_left - forward * back;
        // Height of the place over the plane through the ground under the start.
        let level = |p: Vec3| -> Option<f32> {
            let hit = around.first(p + up, p - up * (height + LEVEL))?;
            let over = height - (hit.way * (1.0 + height + LEVEL) - 1.0);
            let same = hit.surface == ground.surface || !beside_the_road(hit.surface);
            (over.abs() <= LEVEL && hit.normal.dot(up).abs() > 0.95 && same).then_some(over)
        };
        let corners = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)].map(|(l, f)| p + left * (l * HALF_WIDTH) + forward * (f * HALF_LENGTH));
        let over = level(p)?;
        for c in corners {
            let floor = c - up * (height - level(c)?);
            if around.first(floor + up * 0.3, floor + up * HEADROOM).is_some() {
                return None;
            }
        }
        // Bumper height, over kerbs and steps of up to `LEVEL`.
        let bumper = |p: Vec3| p + up * (0.6 - height);
        let walled = (0..4).any(|i| around.first(bumper(corners[i]), bumper(corners[(i + 1) % 4])).is_some())
            || around.first(bumper(at), bumper(p)).is_some();
        (!walled).then(|| CarMotion { position: (p + up * over).to_array(), rotation: start.rotation, ..Default::default() })
    };
    LAYOUTS.iter().filter(|(columns, _)| *columns <= count).find_map(|&(columns, distance)| {
        (0..count)
            .map(|k| {
                let (row, column) = (k / columns, k % columns);
                let to_left = ((columns - 1) as f32 * 0.5 - column as f32) * distance;
                place(to_left, PITCH * (row as f32 + column as f32 / columns as f32))
            })
            .collect()
    })
}

/// Where a car starts, read at every restart; `None`: the common start.
pub type Place = Arc<Mutex<Option<CarMotion>>>;

/// A player's simulation that starts from an own place instead of the common start.
pub struct Placed {
    inner: Box<dyn Simulation>,
    common: Vec3,
    own: Place,
    respawns: u32,
}

/// Closer than this to the common start after a respawn: it led there and not to a checkpoint.
const AT_START: f32 = 2.0;

impl Placed {
    /// A simulation that cannot be moved comes back as it was, with the reason.
    pub fn put(mut inner: Box<dyn Simulation>, own: CarMotion) -> (Box<dyn Simulation>, Option<SimError>) {
        let s = match inner.snapshot() {
            Ok(s) => s,
            Err(e) => return (inner, Some(e)),
        };
        if let Err(e) = put(&mut *inner, &own) {
            return (inner, Some(e));
        }
        let common = Vec3::from_array(s.car.position);
        (Box::new(Placed { inner, common, own: Arc::new(Mutex::new(Some(own))), respawns: s.respawn_count }), None)
    }

    /// The place may change from race to race, and may not be known yet.
    pub fn later(mut inner: Box<dyn Simulation>, own: Place) -> Result<Placed, (Box<dyn Simulation>, SimError)> {
        let s = match inner.snapshot() {
            Ok(s) => s,
            Err(e) => return Err((inner, e)),
        };
        let first = *own.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(Err(e)) = first.map(|m| put(&mut *inner, &m)) {
            return Err((inner, e));
        }
        Ok(Placed { inner, common: Vec3::from_array(s.car.position), own, respawns: s.respawn_count })
    }

    fn own(&self) -> Option<CarMotion> {
        *self.own.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn put(sim: &mut dyn Simulation, own: &CarMotion) -> SimResult<()> {
    // The physics sets its cameras up anew only for a long move: with the detour they never glide to the place.
    let far = CarMotion { position: (Vec3::from_array(own.position) + Vec3::Y * 20.0).to_array(), ..*own };
    sim.set_motion(&far)?;
    sim.set_motion(own)
}

impl Simulation for Placed {
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let mut last = None;
        for _ in 0..ticks {
            let s = self.inner.step(1)?;
            let respawned = std::mem::replace(&mut self.respawns, s.respawn_count) != s.respawn_count;
            let back = respawned && Vec3::from_array(s.car.position).distance(self.common) < AT_START;
            last = match self.own().filter(|_| back) {
                Some(own) => {
                    put(&mut *self.inner, &own)?;
                    Some(self.inner.snapshot()?)
                }
                None => Some(s),
            };
        }
        last.map_or_else(|| self.inner.snapshot(), Ok)
    }
    fn restart(&mut self) -> SimResult<SimSnapshot> {
        self.respawns = self.inner.restart()?.respawn_count;
        if let Some(own) = self.own() {
            put(&mut *self.inner, &own)?;
        }
        self.inner.snapshot()
    }
    fn render_scene(&self) -> SimResult<RenderScene> {
        self.inner.render_scene()
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn snapshot(&self) -> SimResult<SimSnapshot> {
        self.inner.snapshot()
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        self.inner.push_input(input)
    }
    fn car_model(&self) -> SimResult<Option<CarModel>> {
        self.inner.car_model()
    }
    fn wheel_states(&self) -> Option<[WheelState; 4]> {
        self.inner.wheel_states()
    }
    fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
        self.inner.wheel_ground()
    }
    fn wheel_slip(&self) -> Option<[WheelSlip; 4]> {
        self.inner.wheel_slip()
    }
    fn body_tilt(&self) -> Option<BodyTilt> {
        self.inner.body_tilt()
    }
    fn turbo_type(&self) -> Option<u8> {
        self.inner.turbo_type()
    }
    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        self.inner.race_camera(which)
    }
    fn render_scene_extras(&self) -> SimResult<Option<RenderSceneExtras>> {
        self.inner.render_scene_extras()
    }
    fn instance_block_names(&self) -> SimResult<Option<Vec<String>>> {
        self.inner.instance_block_names()
    }
    fn motion(&self) -> Option<CarMotion> {
        self.inner.motion()
    }
    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        self.inner.set_motion(motion)
    }
    fn set_portals(&mut self, portals: &[tmf_scene::PortalHole]) -> bool {
        self.inner.set_portals(portals)
    }
    fn set_lifts(&mut self, lifts: &[tmf_scene::LiftBox]) -> bool {
        self.inner.set_lifts(lifts)
    }
    fn portal_inside(&self) -> Option<usize> {
        self.inner.portal_inside()
    }
    fn car_body(&self) -> Option<CarBody> {
        self.inner.car_body()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Level road `half` to each side and `behind` metres back; the car floats 0.5 m over it.
    struct Site {
        triangles: Vec<([Vec3; 3], u8)>,
    }

    impl Site {
        fn quad(&mut self, c: [[f32; 3]; 4], surface: u8) {
            let c = c.map(Vec3::from_array);
            self.triangles.extend([([c[0], c[1], c[2]], surface), ([c[0], c[2], c[3]], surface)]);
        }

        fn road(half: f32, behind: f32) -> Site {
            let mut s = Site { triangles: Vec::new() };
            s.quad([[-half, 0.0, -behind], [-half, 0.0, 16.0], [half, 0.0, 16.0], [half, 0.0, -behind]], 16);
            s
        }

        fn places(self, count: usize) -> Option<Vec<[f32; 3]>> {
            self.turned(Quat::IDENTITY, count)
        }

        /// The whole site and the start turned by `q`; the places come back in the site's own axes.
        fn turned(self, q: Quat, count: usize) -> Option<Vec<[f32; 3]>> {
            let away = Vec3::new(200.0, 30.0, -80.0);
            let all = self.triangles.into_iter().map(|(t, s)| (t.map(|p| q * p + away), s));
            let start = CarMotion { position: (q * Vec3::new(0.0, 0.5, 0.0) + away).to_array(), rotation: q.to_array(), ..Default::default() };
            let got = places(&Surroundings::collect(start.position, all), &start, count)?;
            assert!(got.iter().all(|m| m.velocity == [0.0; 3] && m.rotation == start.rotation));
            Some(got.iter().map(|m| (q.inverse() * (Vec3::from_array(m.position) - away)).to_array()).collect())
        }
    }

    fn check(places: &[[f32; 3]]) {
        for (i, a) in places.iter().enumerate() {
            assert!((a[1] - 0.5).abs() < 1e-3 && a[2] <= 1e-3, "{a:?}: on the ground, never before the start");
            for b in &places[i + 1..] {
                assert!((a[0] - b[0]).abs() > 2.0 * HALF_WIDTH || (a[2] - b[2]).abs() > 2.0 * HALF_LENGTH, "{a:?} touches {b:?}");
            }
        }
    }

    #[test]
    fn a_wide_road_takes_two_staggered_columns() {
        for count in [1, 2, 3, 4, 12] {
            let p = Site::road(8.0, 50.0).places(count).unwrap();
            assert_eq!(p.len(), count);
            check(&p);
        }
        let p = Site::road(8.0, 50.0).places(3).unwrap();
        assert_eq!(p.iter().map(|p| [p[0].round(), (p[2] * 2.0).round()]).collect::<Vec<_>>(), [[2.0, 0.0], [-2.0, -7.0], [2.0, -14.0]]);
    }

    #[test]
    fn less_length_takes_more_columns_and_too_little_room_none() {
        let p = Site::road(8.0, 10.0).places(4).unwrap();
        check(&p);
        assert!(p.iter().all(|p| p[2] > -7.1), "{p:?}");
        let one = Site::road(2.0, 40.0).places(4).unwrap();
        assert!(one.iter().all(|p| p[0].abs() < 1e-3), "a narrow road: one behind the other");
        assert!(Site::road(2.0, 10.0).places(4).is_none());
        assert!(Site { triangles: Vec::new() }.places(2).is_none(), "no ground");
    }

    #[test]
    fn named_places_stand_on_the_ground_and_lean_with_it() {
        let mut s = Site::road(8.0, 10.0);
        // Rises by 1 : 4 towards +Z.
        s.quad([[-8.0, 0.0, 20.0], [-8.0, 5.0, 40.0], [8.0, 5.0, 40.0], [8.0, 0.0, 20.0]], 16);
        let around = Surroundings::collect([0.0; 3], s.triangles.into_iter());
        let start = CarMotion { position: [0.0, 0.5, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let spots = [([1.0, 0.2, 2.0], 90.0), ([0.0, 2.0, 30.0], 0.0), ([500.0, 7.0, 0.0], 180.0)].map(|(ground, heading)| Spot { ground, heading });
        assert!(listed(&around, &start, &spots, 4).is_none(), "fewer than cars");
        let p = listed(&around, &start, &spots, 3).unwrap();
        let near = |a: [f32; 3], b: [f32; 3]| assert!(Vec3::from_array(a).distance(Vec3::from_array(b)) < 1e-3, "{a:?}, not {b:?}");
        near(p[0].position, [1.0, 0.5, 2.0]);
        near((Quat::from_array(p[0].rotation) * Vec3::Z).to_array(), [1.0, 0.0, 0.0]);
        near((Quat::from_array(p[1].rotation) * Vec3::Z).to_array(), Vec3::new(0.0, 1.0, 4.0).normalize().to_array());
        near(p[1].position, (Vec3::new(0.0, 2.5, 30.0) + Vec3::new(0.0, 4.0, -1.0).normalize() * 0.5).to_array());
        near(p[2].position, [500.0, 7.5, 0.0]);
    }

    #[test]
    fn a_car_is_dropped_onto_what_lies_under_the_place() {
        let mesh = Mesh {
            vertices: [[-16.0, -16.0], [-16.0, 16.0], [16.0, 16.0], [16.0, -16.0]].map(|[x, z]| Vertex { position: [x, 0.0, z], ..Default::default() }).to_vec(),
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        let at = |x: f32, y: f32| {
            let transform = glam::Mat4::from_translation(Vec3::new(x, y, 0.0)).to_cols_array_2d();
            Instance { mesh: 0, material: 0, transform, layer: RenderLayer::World, visible: true, lod_level: 0, lod_far_distance: 0.0 }
        };
        // Beyond the reach of what is looked at around the start.
        let scene = RenderScene { map_name: String::new(), meshes: vec![mesh], materials: vec![Material::default()], instances: vec![at(0.0, 0.0), at(300.0, 24.0), at(300.0, 8.0)] };
        let start = CarMotion { position: [0.0, 0.5, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let to = |x: f32, y: f32| dropped(&scene, &start, &Spot { ground: [x, y, 1.0], heading: 270.0 }).unwrap();
        let near = |m: CarMotion, y: f32| assert!((m.position[1] - y).abs() < 1e-3, "{:?}, not {y}", m.position);
        near(to(300.0, 26.0), 24.5);
        near(to(300.0, 18.0), 8.5);
        near(to(600.0, 26.0), 26.5);
        let ahead = Quat::from_array(to(300.0, 18.0).rotation) * Vec3::Z;
        assert!(ahead.distance(Vec3::NEG_X) < 1e-3, "{ahead}");
    }

    #[test]
    fn turned_and_tilted_starts_work_alike() {
        for q in [Quat::from_rotation_y(2.0), Quat::from_rotation_y(-0.7) * Quat::from_rotation_x(0.2)] {
            check(&Site::road(8.0, 50.0).turned(q, 12).unwrap());
        }
    }

    #[test]
    fn walls_roofs_steps_and_grass_are_no_place() {
        let blocked = |edit: fn(&mut Site)| {
            let mut s = Site::road(3.6, 8.0);
            edit(&mut s);
            s.places(2).is_none()
        };
        assert!(!blocked(|_| {}));
        assert!(blocked(|s| s.quad([[0.0, 0.0, -5.0], [0.0, 3.0, -5.0], [0.0, 3.0, 5.0], [0.0, 0.0, 5.0]], 16)), "wall between");
        assert!(blocked(|s| s.quad([[-4.0, 1.5, -5.0], [-4.0, 1.5, -1.0], [4.0, 1.5, -1.0], [4.0, 1.5, -5.0]], 16)), "low roof");
        assert!(!blocked(|s| s.quad([[-4.0, 4.0, -5.0], [-4.0, 4.0, 5.0], [4.0, 4.0, 5.0], [4.0, 4.0, -5.0]], 16)), "high roof");
        let mut s = Site::road(1.5, 5.0);
        s.quad([[-9.0, -0.01, -60.0], [-9.0, -0.01, 9.0], [9.0, -0.01, 9.0], [9.0, -0.01, -60.0]], 2);
        assert!(s.places(4).is_none(), "grass beside the road");
        let mut s = Site::road(1.5, 5.0);
        s.quad([[-9.0, -1.0, -60.0], [-9.0, -1.0, 9.0], [9.0, -1.0, 9.0], [9.0, -1.0, -60.0]], 16);
        assert!(s.places(4).is_none(), "a deeper road");
    }

    /// Rolls 0.1 m per tick; a respawn leads to the start or, from 5 m on, to a checkpoint there.
    struct Rolling {
        s: SimSnapshot,
        fixed: bool,
        pressed: bool,
    }

    fn rolling(fixed: bool) -> Box<Rolling> {
        Box::new(Rolling { s: SimSnapshot::default(), fixed, pressed: false })
    }

    impl Simulation for Rolling {
        fn render_scene(&self) -> SimResult<RenderScene> {
            Ok(RenderScene::default())
        }
        fn mode(&self) -> Mode {
            Mode::Live
        }
        fn step(&mut self, _: u32) -> SimResult<SimSnapshot> {
            self.s.tick += 1;
            self.s.race_time_ms += 10;
            self.s.car.position[2] += 0.1;
            if std::mem::take(&mut self.pressed) {
                self.s.car.position = [0.0, 0.0, if self.s.car.position[2] > 5.0 { 5.0 } else { 0.0 }];
                self.s.respawn_count += 1;
            }
            self.snapshot()
        }
        fn snapshot(&self) -> SimResult<SimSnapshot> {
            Ok(self.s.clone())
        }
        fn push_input(&mut self, _: Input) -> SimResult<()> {
            self.pressed = true;
            Ok(())
        }
        fn restart(&mut self) -> SimResult<SimSnapshot> {
            self.s = SimSnapshot::default();
            self.snapshot()
        }
        fn set_motion(&mut self, m: &CarMotion) -> SimResult<()> {
            if self.fixed {
                return Err(SimError("fixed".into()));
            }
            self.s.car.position = m.position;
            Ok(())
        }
    }

    const OWN: [f32; 3] = [2.0, 0.0, -3.5];

    #[test]
    fn the_own_place_holds_for_start_restart_and_respawn_at_the_start() {
        let own = CarMotion { position: OWN, rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let (mut sim, error) = Placed::put(rolling(false), own);
        assert!(error.is_none());
        let s = sim.snapshot().unwrap();
        assert_eq!((s.car.position, s.tick, s.race_time_ms), (OWN, 0, 0), "the race time has not begun");
        let press = Input::Switch { action: InputAction::Respawn, pressed: true };
        assert_eq!(sim.step(10).unwrap().race_time_ms, 100);
        sim.push_input(press).unwrap();
        let s = sim.step(1).unwrap();
        assert_eq!((s.car.position, s.respawn_count, s.race_time_ms), (OWN, 1, 110));
        sim.step(100).unwrap();
        sim.push_input(press).unwrap();
        assert_eq!(sim.step(1).unwrap().car.position, [0.0, 0.0, 5.0], "a checkpoint is no start");
        let s = sim.restart().unwrap();
        assert_eq!((s.car.position, s.tick, s.respawn_count), (OWN, 0, 0));
        sim.step(5).unwrap();
        sim.push_input(press).unwrap();
        assert_eq!(sim.step(1).unwrap().car.position, OWN);
    }

    #[test]
    fn a_simulation_that_cannot_move_stays_as_it_was() {
        let (sim, error) = Placed::put(rolling(true), CarMotion { position: OWN, ..Default::default() });
        assert_eq!(error.map(|e| e.0).as_deref(), Some("fixed"));
        assert_eq!(sim.snapshot().unwrap().car.position, [0.0; 3]);
    }
}
