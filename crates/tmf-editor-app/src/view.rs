//! Editor camera (orbit around a target point), mouse picking on the block grid and the helper
//! meshes (ground grid, cursor box).

use glam::{Mat4, Vec3, Vec4};
use tmf_editor::catalog::Grid;
use tmf_render::Camera;
use tmf_scene::{Mesh, Vertex};

/// Height of the Stadium ground surface above the bottom of its cell (y = 1 starts at 8 m; the
/// car spawns at 10.21 m on a start block, about 1 m above the road).
pub const GROUND_LIFT: f32 = 1.0;

/// Limits of the original editor camera (`CGameCtnEditorScenePocLink`, the editor's camera zoom): the
/// elevation stays between 9 degrees and straight down, the distance between 50 and 1500 m.
pub const PITCH_MIN: f32 = 0.157_079_63;
pub const PITCH_MAX: f32 = std::f32::consts::FRAC_PI_2 - 0.002;
pub const DIST_MIN: f32 = 50.0;
pub const DIST_MAX: f32 = 1500.0;
/// One press of "raise/lower the camera": 9 degrees.
pub const PITCH_STEP: f32 = 0.157_079_63;
/// Free look: a mouse move across the whole window width turns the view by `2 / 1.3 * pi`, across the whole height
/// the elevation by `2 * pi` (the game's mouse coordinates run from -1 to 1 on both axes).
pub const LOOK_X: f32 = std::f32::consts::PI / 1.3;
pub const LOOK_Y: f32 = std::f32::consts::PI;
/// Turn speed of a quarter turn: 0.003 rad per ms (the camera link's constructor value), so a quarter turn takes about 0.52 s.
pub const TURN_SPEED: f32 = 3.0;
/// Edge scrolling of the advanced editor: in game mouse coordinates (-1..1) the pointer beyond 0.98 on an axis moves the view by 4 cells per second
/// along that axis of the view; scrolling starts 40 ms after the pointer entered the outer area (|x| or |y| > 0.6).
pub const SCROLL_EDGE: f32 = 0.98;
pub const SCROLL_AREA: f32 = 0.6;
pub const SCROLL_CELLS_PER_S: f32 = 4.0;
pub const SCROLL_DELAY_S: f32 = 0.04;

#[derive(Clone, Copy, Debug)]
pub struct OrbitCamera {
    pub target: Vec3,
    /// Radians around +Y; 0 looks along -Z (camera south of the target).
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// [`DIST_MAX`], farther on a large open ground.
    pub dist_max: f32,
    pub fov_y_deg: f32,
    /// Yaw a running quarter turn ends at.
    pub turn_to: Option<f32>,
}

impl OrbitCamera {
    /// Values of the camera link's constructor: 40.5 degrees up, 250 m away.
    pub fn new(target: Vec3) -> OrbitCamera {
        OrbitCamera { target, yaw: 0.0, pitch: 0.706_858_4, distance: 250.0, dist_max: DIST_MAX, fov_y_deg: 60.0, turn_to: None }
    }

    /// Start camera of an editor session from the start parameters (`CreateDefaultParams`, see
    /// [`crate::state::StartView`]). The game's h-angle turns the other way than `yaw`: its camera link puts the
    /// eye at pivot + d * (-cos v sin h, sin v, -cos v cos h) (analysis of the original executable,
    /// analysis of the original executable), so yaw = -h.
    pub fn start(pivot: Vec3, h_angle: f32, v_angle: f32, distance: f32) -> OrbitCamera {
        let mut c = OrbitCamera::new(pivot);
        c.yaw = (-h_angle).rem_euclid(std::f32::consts::TAU);
        c.pitch = v_angle.clamp(PITCH_MIN, PITCH_MAX);
        c.distance = distance;
        c
    }

    pub fn eye(&self) -> Vec3 {
        let (cp, sp) = (self.pitch.cos(), self.pitch.sin());
        self.target + self.distance * Vec3::new(cp * self.yaw.sin(), sp, -cp * self.yaw.cos())
    }

    pub fn camera(&self, aspect: f32) -> Camera {
        Camera::look_at(self.eye(), self.target, self.fov_y_deg.to_radians(), aspect, 1.0, 8000.0 * (self.dist_max / DIST_MAX))
    }

    pub fn orbit(&mut self, dyaw: f32, dpitch: f32) {
        self.yaw = (self.yaw + dyaw).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + dpitch).clamp(PITCH_MIN, PITCH_MAX);
    }

    /// Quarter turn to the next (`dir` > 0) or previous multiple of 90 degrees, animated by [`OrbitCamera::tick`].
    pub fn turn_quarter(&mut self, dir: i32) {
        let q = std::f32::consts::FRAC_PI_2;
        let from = self.turn_to.unwrap_or(self.yaw) / q;
        let on_grid = (from - from.round()).abs() < 1e-3;
        let next = match (dir > 0, on_grid) {
            (true, true) => from.round() + 1.0,
            (false, true) => from.round() - 1.0,
            (true, false) => from.ceil(),
            (false, false) => from.floor(),
        };
        self.turn_to = Some(next * q);
    }

    /// Advances a running quarter turn.
    pub fn tick(&mut self, dt: f32) {
        let Some(end) = self.turn_to else { return };
        let step = TURN_SPEED * dt;
        let d = end - self.yaw;
        if d.abs() <= step {
            self.yaw = end.rem_euclid(std::f32::consts::TAU);
            self.turn_to = None;
        } else {
            self.yaw += step * d.signum();
        }
    }

    /// One zoom step of the game: 10 m below 100 m, 25 m up to 300 m, 50 m beyond; at most 1500 m, at least 50 m.
    pub fn zoom_step(&mut self, closer: bool) {
        let r = self.distance;
        let next = if closer {
            if r < 60.0 {
                50.0
            } else if r > DIST_MAX {
                (r - 250.0).max(DIST_MAX)
            } else if r > 300.0 {
                r - 50.0
            } else if r > 100.0 {
                r - 25.0
            } else {
                r - 10.0
            }
        } else if r >= DIST_MAX {
            r + 250.0
        } else if r > 1450.0 {
            1500.0
        } else if r > 275.0 {
            r + 50.0
        } else if r > 90.0 {
            r + 25.0
        } else {
            r + 10.0
        };
        self.distance = next.clamp(DIST_MIN, self.dist_max);
    }

    /// Moves the target by metres in the ground plane, relative to the view direction.
    pub fn shift(&mut self, right: f32, forward: f32) {
        let fwd = Vec3::new(-self.yaw.sin(), 0.0, self.yaw.cos());
        self.target += fwd.cross(Vec3::Y) * right + fwd * forward;
    }

    /// Moves the target in the ground plane, relative to the view direction.
    pub fn pan(&mut self, right: f32, forward: f32) {
        let fwd = Vec3::new(-self.yaw.sin(), 0.0, self.yaw.cos());
        let rgt = fwd.cross(Vec3::Y);
        let scale = self.distance * 0.02;
        self.target += (rgt * right + fwd * forward) * scale;
    }
}

/// Free look as in the game's editor (action `ToggleFreeLook`, default key left
/// Alt; the game's help dialog lists it): with Alt held, the right button looks around and the left button moves
/// around, the wheel zooms. Pressing the right button stores the pointer position and the view angles; while it is
/// held the angles follow the offset of the pointer from that anchor (not its speed), so moving the pointer back
/// restores the view. The view turns about the target at the middle of the cell the cursor is on.
#[derive(Default)]
pub struct CameraDrag {
    look: Option<Anchor>,
    grab: Option<(f64, f64)>,
}

#[derive(Clone, Copy, Debug)]
struct Anchor {
    pos: (f64, f64),
    yaw: f32,
    pitch: f32,
}

impl CameraDrag {
    /// "Look around" starts at the pointer position `pos` (window pixels).
    pub fn begin_look(&mut self, cam: &OrbitCamera, pos: (f64, f64)) {
        self.look = Some(Anchor { pos, yaw: cam.turn_to.unwrap_or(cam.yaw), pitch: cam.pitch });
    }

    /// "Move around": the ground follows the pointer.
    pub fn begin_grab(&mut self, pos: (f64, f64)) {
        self.grab = Some(pos);
    }

    pub fn end_look(&mut self) {
        self.look = None;
    }

    pub fn end_grab(&mut self) {
        self.grab = None;
    }

    pub fn end(&mut self) {
        self.look = None;
        self.grab = None;
    }

    pub fn active(&self) -> bool {
        self.look.is_some() || self.grab.is_some()
    }

    /// Applies a pointer move in a window of `size` pixels; `true` if it moved the camera.
    pub fn moved(&mut self, cam: &mut OrbitCamera, pos: (f64, f64), size: (u32, u32)) -> bool {
        let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
        if let Some(a) = self.look {
            let dx = ((pos.0 - a.pos.0) / w * 2.0) as f32;
            let dy = ((pos.1 - a.pos.1) / h * 2.0) as f32;
            cam.turn_to = None;
            cam.yaw = (a.yaw + dx * LOOK_X).rem_euclid(std::f32::consts::TAU);
            cam.pitch = (a.pitch + dy * LOOK_Y).clamp(PITCH_MIN, PITCH_MAX);
            return true;
        }
        let Some(last) = self.grab else { return false };
        self.grab = Some(pos);
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let c = cam.camera(aspect);
        let at = |p: (f64, f64)| {
            let (o, d) = pixel_ray(&c, [p.0 as f32, p.1 as f32], [size.0 as f32, size.1 as f32]);
            (d.y.abs() > 1e-4).then(|| o + d * ((cam.target.y - o.y) / d.y)).filter(|_| (cam.target.y - o.y) / d.y > 0.0)
        };
        if let (Some(a), Some(b)) = (at(last), at(pos)) {
            cam.target += a - b;
        }
        true
    }
}

/// Cell step of the cursor keys: forward/right relative to the view, snapped to the grid axis nearest to the view
/// direction (forward direction from the current horizontal angle).
pub fn cursor_step(yaw: f32, fwd: i32, right: i32) -> [i32; 2] {
    let (fx, fz) = (-yaw.sin(), yaw.cos());
    let f = if fx.abs() > fz.abs() { [fx.signum() as i32, 0] } else { [0, fz.signum() as i32] };
    let r = [-f[1], f[0]];
    [f[0] * fwd + r[0] * right, f[1] * fwd + r[1] * right]
}

/// Scrolling at the window border (see [`SCROLL_EDGE`]).
#[derive(Default)]
pub struct EdgeScroll {
    in_area: f32,
}

impl EdgeScroll {
    /// Advances by `dt` seconds with the pointer at `pos` (window pixels, `None` = outside the window); `cell` is the
    /// cell width in metres. Returns `true` if the view moved.
    pub fn step(&mut self, cam: &mut OrbitCamera, pos: Option<(f64, f64)>, size: (u32, u32), cell: f32, dt: f32, simple: bool) -> bool {
        let Some(p) = pos else {
            self.in_area = 0.0;
            return false;
        };
        let m = |v: f64, n: u32| (2.0 * v / f64::from(n.max(1)) - 1.0).clamp(-1.0, 1.0) as f32;
        let (mx, my) = (m(p.0, size.0), m(p.1, size.1));
        if mx.abs() <= SCROLL_AREA && my.abs() <= SCROLL_AREA {
            self.in_area = 0.0;
            return false;
        }
        self.in_area += dt;
        if self.in_area < SCROLL_DELAY_S {
            return false;
        }
        let (r, f) = edge_speed(mx, -my, simple);
        if r == 0.0 && f == 0.0 {
            return false;
        }
        let d = SCROLL_CELLS_PER_S * cell * dt;
        cam.shift(r * d, f * d);
        true
    }
}

/// Scroll speed as a share of [`SCROLL_CELLS_PER_S`] (right, forward) for the pointer at `x`, `y` (-1..1, y up), from
/// the editor's scrolling. The advanced editor moves at full speed beyond [`SCROLL_EDGE`]. The simple editor
/// (mode 6) ramps up from 0.6 to full speed at 0.98, except at the bottom, where its bar is: below -0.65 sideways
/// scrolling needs the very edge, and backwards only moves beyond -0.98.
pub fn edge_speed(x: f32, y: f32, simple: bool) -> (f32, f32) {
    let full = |v: f32| if v >= SCROLL_EDGE { 1.0 } else if v <= -SCROLL_EDGE { -1.0 } else { 0.0 };
    if !simple {
        return (full(x), full(y));
    }
    let ramp = |v: f32| if v.abs() >= SCROLL_AREA { v.signum() * (v.abs() - SCROLL_AREA) / 0.38 } else { 0.0 };
    let r = if y < -0.65 && x.abs() < SCROLL_EDGE { 0.0 } else { ramp(x) };
    let f = if y <= -SCROLL_EDGE { -1.0 } else if y >= SCROLL_AREA { ramp(y) } else { 0.0 };
    (r, f)
}

/// World ray through a window pixel.
pub fn pixel_ray(cam: &Camera, px: [f32; 2], size: [f32; 2]) -> (Vec3, Vec3) {
    let ndc = [2.0 * px[0] / size[0] - 1.0, 1.0 - 2.0 * px[1] / size[1]];
    let inv = (cam.proj * cam.view).inverse();
    let p = |z: f32| {
        let v = inv * Vec4::new(ndc[0], ndc[1], z, 1.0);
        v.truncate() / v.w
    };
    let (near, far) = (p(0.0), p(1.0));
    (near, (far - near).normalize())
}

/// Cell column hit by the ray on the plane of cell height `y`; `None` if the ray misses it.
pub fn pick_cell(grid: &Grid, origin: Vec3, dir: Vec3, y: i32) -> Option<[i32; 2]> {
    let h = y as f32 * grid.square_height + GROUND_LIFT;
    if dir.y.abs() < 1e-6 {
        return None;
    }
    let t = (h - origin.y) / dir.y;
    if t <= 0.0 {
        return None;
    }
    let hit = origin + dir * t;
    Some([(hit.x / grid.square_size).floor() as i32, (hit.z / grid.square_size).floor() as i32])
}

/// First occupied cell along the ray inside the map, and the normal of the face it enters
/// through (the cell in front of that face is where a new block would go).
pub fn pick_block(grid: &Grid, size: [i32; 3], origin: Vec3, dir: Vec3, occupied: impl Fn([i32; 3]) -> bool) -> Option<([i32; 3], [i32; 3])> {
    let scale = Vec3::new(grid.square_size, grid.square_height, grid.square_size);
    let o = origin / scale;
    let d = dir / scale;
    let hi = Vec3::new(size[0] as f32, size[1] as f32, size[2] as f32);
    // Clip to the map box (slab test).
    let (mut t0, mut t1) = (0.0f32, f32::MAX);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if o[k] < 0.0 || o[k] > hi[k] {
                return None;
            }
            continue;
        }
        let (a, b) = ((0.0 - o[k]) / d[k], (hi[k] - o[k]) / d[k]);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    if t0 > t1 {
        return None;
    }
    let p = o + d * (t0 + 1e-4);
    let mut cell = [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
    let step = [d.x.signum() as i32, d.y.signum() as i32, d.z.signum() as i32];
    let mut next = [0.0f32; 3];
    let mut delta = [f32::MAX; 3];
    for k in 0..3 {
        if d[k].abs() > 1e-9 {
            let boundary = if step[k] > 0 { cell[k] as f32 + 1.0 } else { cell[k] as f32 };
            next[k] = t0 + (boundary - p[k]) / d[k];
            delta[k] = 1.0 / d[k].abs();
        } else {
            next[k] = f32::MAX;
        }
    }
    let mut normal = [0; 3];
    for _ in 0..(size[0] + size[1] + size[2]) * 2 {
        if (0..3).any(|k| cell[k] < 0 || cell[k] >= size[k]) {
            return None;
        }
        if occupied(cell) {
            return Some((cell, normal));
        }
        let k = (0..3).min_by(|&a, &b| next[a].total_cmp(&next[b])).unwrap_or(0);
        if next[k] > t1 {
            return None;
        }
        cell[k] += step[k];
        next[k] += delta[k];
        normal = [0; 3];
        normal[k] = -step[k];
    }
    None
}

/// World box of one cell.
pub fn cell_transform(grid: &Grid, cell: [i32; 3]) -> Mat4 {
    let s = Vec3::new(grid.square_size, grid.square_height, grid.square_size);
    let o = Vec3::new(cell[0] as f32, cell[1] as f32, cell[2] as f32) * s;
    Mat4::from_translation(o) * Mat4::from_scale(s)
}

fn quad(m: &mut Mesh, c: [Vec3; 4], n: Vec3) {
    let base = m.vertices.len() as u32;
    for p in c {
        m.vertices.push(Vertex { position: p.into(), normal: n.into(), color: [1.0; 4], uv0: [0.0; 2] });
    }
    m.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Axis-aligned box from `a` to `b`, outward faces CCW.
fn cuboid(m: &mut Mesh, a: Vec3, b: Vec3) {
    let v = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    quad(m, [v(a.x, b.y, a.z), v(a.x, b.y, b.z), v(b.x, b.y, b.z), v(b.x, b.y, a.z)], Vec3::Y);
    quad(m, [v(a.x, a.y, a.z), v(b.x, a.y, a.z), v(b.x, a.y, b.z), v(a.x, a.y, b.z)], Vec3::NEG_Y);
    quad(m, [v(b.x, a.y, a.z), v(b.x, b.y, a.z), v(b.x, b.y, b.z), v(b.x, a.y, b.z)], Vec3::X);
    quad(m, [v(a.x, a.y, a.z), v(a.x, a.y, b.z), v(a.x, b.y, b.z), v(a.x, b.y, a.z)], Vec3::NEG_X);
    quad(m, [v(a.x, a.y, b.z), v(b.x, a.y, b.z), v(b.x, b.y, b.z), v(a.x, b.y, b.z)], Vec3::Z);
    quad(m, [v(a.x, a.y, a.z), v(a.x, b.y, a.z), v(b.x, b.y, a.z), v(b.x, a.y, a.z)], Vec3::NEG_Z);
}

/// Unit square [0, 1]^2 in the XZ plane, front face up (+Y); the cursor's faces and lines are transforms of it.
pub fn unit_quad() -> Mesh {
    let mut m = Mesh::default();
    let v = |x: f32, z: f32| Vertex { position: [x, 0.0, z], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [x, z] };
    m.vertices = vec![v(0.0, 0.0), v(0.0, 1.0), v(1.0, 1.0), v(1.0, 0.0)];
    m.indices = vec![0, 1, 2, 0, 2, 3];
    m
}

/// The game's arrow model (arrow topology of the indexed-triangle visual): a three-sided shaft of radius
/// `shaft_r` from z = 0 to `shaft_end`, a three-sided head of radius `head_r` from there to the tip at `length`, all
/// along +Z. Vertex colours as `ArrowSet`: the first seven vertices at half the colour.
pub fn arrow_mesh(length: f32, shaft_r: f32, shaft_end: f32, head_r: f32) -> Mesh {
    let ring = |r: f32, z: f32| {
        let h = 3.0f32.sqrt() * 0.5;
        [Vec3::new(-r * h, -0.5 * r, z), Vec3::new(r * h, -0.5 * r, z), Vec3::new(0.0, r, z)]
    };
    let (a, b, c) = (ring(shaft_r, 0.0), ring(shaft_r, shaft_end), ring(head_r, shaft_end));
    let pos = [Vec3::new(0.0, 0.0, length), a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]];
    const IDX: [u32; 48] = [
        1, 3, 2, 1, 4, 3, 3, 4, 6, 1, 2, 5, 1, 5, 4, 2, 3, 6, 2, 6, 5, 4, 5, 8, 4, 8, 7, 6, 9, 8, 6, 8, 5, 9, 6, 4, 9, 4, 7,
        8, 9, 0, 7, 0, 9, 8, 0, 7,
    ];
    let mut m = Mesh::default();
    m.vertices = pos
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let k = if i < 7 { 0.5 } else { 1.0 };
            let n = if i == 0 { Vec3::Z } else { Vec3::new(p.x, p.y, 0.0).normalize_or(Vec3::Y) };
            Vertex { position: p.to_array(), normal: n.to_array(), color: [k, k, k, 1.0], uv0: [0.0, 0.0] }
        })
        .collect();
    // The game's winding is for its left-handed view; turn every triangle outwards (away from the axis or the ends).
    let centre = Vec3::new(0.0, 0.0, shaft_end * 0.5);
    for t in IDX.chunks(3) {
        let [p, q, r] = [pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]];
        let out = (p + q + r) / 3.0 - centre;
        if (q - p).cross(r - p).dot(out) >= 0.0 {
            m.indices.extend_from_slice(t);
        } else {
            m.indices.extend_from_slice(&[t[0], t[2], t[1]]);
        }
    }
    m
}

/// Surface of a set of cells as the game's outline box builds it: one face for every cell side
/// without a neighbour in the set, and lines along the edges where the surface bends (no line between two faces of
/// one plane).
#[derive(Debug, Default)]
pub struct Outline {
    /// Face corner, the two edge vectors spanning it and the outward normal.
    pub faces: Vec<(Vec3, Vec3, Vec3, Vec3)>,
    /// Line ends and the normals of the two faces meeting there.
    pub edges: Vec<(Vec3, Vec3, Vec3, Vec3)>,
}

pub fn outline(grid: &Grid, cells: &[[i32; 3]]) -> Outline {
    use std::collections::{HashMap, HashSet};
    let set: HashSet<[i32; 3]> = cells.iter().copied().collect();
    let s = Vec3::new(grid.square_size, grid.square_height, grid.square_size);
    let lattice = |p: [i32; 3]| Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) * s;
    let mut out = Outline::default();
    let mut edges: HashMap<([i32; 3], [i32; 3]), Vec<[i32; 3]>> = HashMap::new();
    for &c in &set {
        for k in 0..3 {
            for side in [-1, 1] {
                let mut nb = c;
                nb[k] += side;
                if set.contains(&nb) {
                    continue;
                }
                let mut n = [0; 3];
                n[k] = side;
                let (a, b) = ((k + 1) % 3, (k + 2) % 3);
                let mut corner = c;
                if side > 0 {
                    corner[k] += 1;
                }
                let at = |da: i32, db: i32| {
                    let mut p = corner;
                    p[a] += da;
                    p[b] += db;
                    p
                };
                let quad = [at(0, 0), at(1, 0), at(1, 1), at(0, 1)];
                for i in 0..4 {
                    let (p, q) = (quad[i], quad[(i + 1) % 4]);
                    edges.entry(if p < q { (p, q) } else { (q, p) }).or_default().push(n);
                }
                let (ea, eb) = (lattice(at(1, 0)) - lattice(at(0, 0)), lattice(at(0, 1)) - lattice(at(0, 0)));
                let nv = Vec3::new(n[0] as f32, n[1] as f32, n[2] as f32);
                out.faces.push((lattice(corner), ea, eb, nv));
            }
        }
    }
    for ((p, q), normals) in edges {
        if normals.iter().all(|n| *n == normals[0]) {
            continue;
        }
        let v = |n: [i32; 3]| Vec3::new(n[0] as f32, n[1] as f32, n[2] as f32);
        out.edges.push((lattice(p), lattice(q), v(normals[0]), v(normals[normals.len() - 1])));
    }
    out
}

/// [`outline`] of a whole box of cells, both corners included; a little larger, or it would flicker with the faces of
/// blocks that fill it.
pub fn box_outline(grid: &Grid, lo: [i32; 3], hi: [i32; 3]) -> Outline {
    let s = Vec3::new(grid.square_size, grid.square_height, grid.square_size);
    let of = |c: [i32; 3], up: i32| Vec3::from_array(c.map(|v| (v + up) as f32)) * s;
    let (a, b) = (of(lo, 0) - 0.25, of(hi, 1) + 0.25);
    let axis = |k: usize| [Vec3::X, Vec3::Y, Vec3::Z][k];
    let d = b - a;
    let mut out = Outline::default();
    for k in 0..3 {
        let (u, v) = ((k + 1) % 3, (k + 2) % 3);
        for (far, sign) in [(0.0, -1.0), (1.0, 1.0)] {
            out.faces.push((a + axis(k) * d[k] * far, axis(u) * d[u], axis(v) * d[v], axis(k) * sign));
        }
        for (fu, su) in [(0.0, -1.0), (1.0, 1.0)] {
            for (fv, sv) in [(0.0, -1.0), (1.0, 1.0)] {
                let p = a + axis(u) * d[u] * fu + axis(v) * d[v] * fv;
                out.edges.push((p, p + axis(k) * d[k], axis(u) * su, axis(v) * sv));
            }
        }
    }
    out
}

/// Transform of [`unit_quad`] onto the face with corner `o`, spanned by `ea` and `eb`, facing `n`.
pub fn face_transform(o: Vec3, ea: Vec3, eb: Vec3, n: Vec3) -> Mat4 {
    // The quad's front faces +Y; keep the basis right-handed so the winding stays front-facing.
    let (x, z) = if ea.cross(n).dot(eb) > 0.0 { (ea, eb) } else { (eb, ea) };
    Mat4::from_cols(x.extend(0.0), n.extend(0.0), z.extend(0.0), o.extend(1.0))
}

/// Transform of [`unit_quad`] into a band of `width` metres along `p`..`q`, turned towards `eye`.
pub fn line_transform(p: Vec3, q: Vec3, eye: Vec3, width: f32) -> Mat4 {
    let a = q - p;
    let d = a.normalize_or_zero();
    let to_eye = eye - (p + q) * 0.5;
    let n = (to_eye - d * to_eye.dot(d)).normalize_or(Vec3::Y);
    let w = d.cross(n) * width;
    Mat4::from_cols(a.extend(0.0), n.extend(0.0), w.extend(0.0), (p - w * 0.5).extend(1.0))
}

/// Unit cube [0, 1]^3.
pub fn unit_cube() -> Mesh {
    let mut m = Mesh::default();
    cuboid(&mut m, Vec3::ZERO, Vec3::ONE);
    m
}

/// Lines of the block grid on the ground surface of cell height `y`, plus the map border.
pub fn ground_grid(grid: &Grid, y: i32) -> Mesh {
    let mut m = Mesh::default();
    let h = y as f32 * grid.square_height + GROUND_LIFT + 0.05;
    let (nx, nz) = (grid.size[0] as f32, grid.size[2] as f32);
    let (sx, sz) = (nx * grid.square_size, nz * grid.square_size);
    let w = 0.25;
    for i in 0..=grid.size[0] {
        let x = i as f32 * grid.square_size;
        cuboid(&mut m, Vec3::new(x - w, h, 0.0), Vec3::new(x + w, h + 0.05, sz));
    }
    for i in 0..=grid.size[2] {
        let z = i as f32 * grid.square_size;
        cuboid(&mut m, Vec3::new(0.0, h, z - w), Vec3::new(sx, h + 0.05, z + w));
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_ground_can_be_seen_from_farther() {
        let mut c = OrbitCamera::new(Vec3::ZERO);
        c.dist_max = 6000.0;
        (0..100).for_each(|_| c.zoom_step(false));
        assert_eq!(c.distance, 6000.0);
        while c.distance > DIST_MAX {
            c.zoom_step(true);
        }
        assert_eq!(c.distance, DIST_MAX);
        c.zoom_step(true);
        assert_eq!(c.distance, 1450.0);
    }

    #[test]
    fn start_h_angle_turns_like_the_game() {
        // h = pi/2 (simple editor) puts the eye on the -x side: pivot - d * cos v * sin h.
        let c = OrbitCamera::start(Vec3::ZERO, std::f32::consts::FRAC_PI_2, 0.706_858_4, 200.0);
        let e = c.eye();
        assert!(e.x < -150.0 && e.z.abs() < 1e-3 && e.y > 100.0, "{e:?}");
    }

    fn stadium() -> Grid {
        Grid::for_environment("Stadium")
    }

    #[test]
    fn picking_the_pixel_under_the_camera_target() {
        let grid = stadium();
        let mut cam = OrbitCamera::new(Vec3::new(16.5 * 32.0, 9.0, 4.5 * 32.0));
        for yaw in [0.0f32, 1.0, 2.5, 4.0] {
            cam.yaw = yaw;
            let c = cam.camera(16.0 / 9.0);
            let (o, d) = pixel_ray(&c, [800.0, 450.0], [1600.0, 900.0]);
            assert_eq!(pick_cell(&grid, o, d, 1), Some([16, 4]), "yaw {yaw}");
        }
    }

    #[test]
    fn pixel_ray_points_into_the_view() {
        let cam = OrbitCamera::new(Vec3::ZERO);
        let c = cam.camera(1.0);
        let (o, d) = pixel_ray(&c, [50.0, 50.0], [100.0, 100.0]);
        assert!((o - cam.eye()).length() < 2.0);
        assert!(d.dot((cam.target - cam.eye()).normalize()) > 0.999);
    }

    #[test]
    fn orbit_and_zoom_limits() {
        let mut cam = OrbitCamera::new(Vec3::ZERO);
        cam.orbit(0.0, 10.0);
        assert!(cam.pitch <= PITCH_MAX);
        cam.orbit(0.0, -10.0);
        assert_eq!(cam.pitch, PITCH_MIN);
        for _ in 0..200 {
            cam.zoom_step(false);
        }
        assert_eq!(cam.distance, DIST_MAX);
        for _ in 0..200 {
            cam.zoom_step(true);
        }
        assert_eq!(cam.distance, DIST_MIN);
        cam.pan(0.0, 1.0);
        assert!(cam.target.y.abs() < 1e-6);
    }

    #[test]
    fn zoom_steps_follow_the_game() {
        let mut cam = OrbitCamera::new(Vec3::ZERO);
        cam.distance = 250.0;
        cam.zoom_step(true);
        assert_eq!(cam.distance, 225.0);
        cam.distance = 400.0;
        cam.zoom_step(true);
        assert_eq!(cam.distance, 350.0);
        cam.distance = 80.0;
        cam.zoom_step(false);
        assert_eq!(cam.distance, 90.0);
        cam.distance = 1460.0;
        cam.zoom_step(false);
        assert_eq!(cam.distance, 1500.0);
    }

    #[test]
    fn free_look_follows_the_offset_from_the_anchor() {
        let mut cam = OrbitCamera::new(Vec3::ZERO);
        let (yaw0, pitch0) = (cam.yaw, cam.pitch);
        let mut d = CameraDrag::default();
        assert!(!d.moved(&mut cam, (10.0, 10.0), (1600, 900)), "no anchor, no turn");
        d.begin_look(&cam, (800.0, 450.0));
        // A full window width is 2 / 1.3 * pi.
        d.moved(&mut cam, (1600.0, 450.0), (1600, 900));
        let turned = (cam.yaw - yaw0).rem_euclid(std::f32::consts::TAU);
        assert!((turned - LOOK_X).abs() < 1e-4, "{turned}");
        assert_eq!(cam.pitch, pitch0);
        // Back at the anchor: the view is as it was, however the pointer got there.
        d.moved(&mut cam, (200.0, 900.0), (1600, 900));
        d.moved(&mut cam, (800.0, 450.0), (1600, 900));
        assert!((cam.yaw - yaw0).abs() < 1e-4 && (cam.pitch - pitch0).abs() < 1e-5);
        // Downwards raises the camera up to the limit.
        d.moved(&mut cam, (800.0, 900.0), (1600, 900));
        assert_eq!(cam.pitch, PITCH_MAX);
        d.moved(&mut cam, (800.0, 0.0), (1600, 900));
        assert_eq!(cam.pitch, PITCH_MIN);
        d.end_look();
        assert!(!d.moved(&mut cam, (900.0, 450.0), (1600, 900)), "released: no turn");
    }

    #[test]
    fn moving_around_keeps_the_ground_under_the_pointer() {
        let mut cam = OrbitCamera::new(Vec3::new(500.0, 9.0, 500.0));
        let size = (1600u32, 900u32);
        let ground = |cam: &OrbitCamera, p: [f32; 2]| {
            let (o, d) = pixel_ray(&cam.camera(16.0 / 9.0), p, [1600.0, 900.0]);
            o + d * ((cam.target.y - o.y) / d.y)
        };
        let before = ground(&cam, [1000.0, 300.0]);
        let mut d = CameraDrag::default();
        d.begin_grab((1000.0, 300.0));
        assert!(d.moved(&mut cam, (900.0, 350.0), size));
        let after = ground(&cam, [900.0, 350.0]);
        assert!((before - after).length() < 0.05, "{before} {after}");
        assert!(cam.target.x != 500.0 || cam.target.z != 500.0);
    }

    #[test]
    fn a_quarter_turn_takes_the_games_time() {
        let mut cam = OrbitCamera::new(Vec3::ZERO);
        cam.yaw = 0.0;
        cam.turn_quarter(1);
        let mut t = 0.0;
        while cam.turn_to.is_some() && t < 2.0 {
            cam.tick(0.001);
            t += 0.001;
        }
        // pi / 2 at 0.003 rad per ms
        assert!((t - std::f32::consts::FRAC_PI_2 / 3.0).abs() < 0.002, "{t}");
    }

    #[test]
    fn outline_of_cells() {
        let g = stadium();
        let one = outline(&g, &[[3, 1, 3]]);
        assert_eq!((one.faces.len(), one.edges.len()), (6, 12));
        // Two cells in a row: the shared side has no face and no line runs across the long faces.
        let two = outline(&g, &[[3, 1, 3], [4, 1, 3]]);
        assert_eq!((two.faces.len(), two.edges.len()), (10, 20 - 4));
        // An L of three cells: 28 cell edges, 6 of them between faces of one plane.
        let l = outline(&g, &[[0, 1, 0], [1, 1, 0], [0, 1, 1]]);
        assert_eq!(l.faces.len(), 14);
        assert_eq!(l.edges.len(), 22);
        for (o, ea, eb, n) in &one.faces {
            let m = face_transform(*o, *ea, *eb, *n);
            // The quad's front (+Y) becomes the outward normal, its corners stay on the cell.
            assert!(m.transform_vector3(Vec3::Y).dot(*n) > 0.0);
            assert!(m.x_axis.truncate().cross(m.y_axis.truncate()).dot(m.z_axis.truncate()) > 0.0);
        }
    }

    #[test]
    fn line_bands_face_the_eye() {
        let (p, q, eye) = (Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(5.0, 10.0, 10.0));
        let m = line_transform(p, q, eye, 0.5);
        let n = m.transform_vector3(Vec3::Y).normalize();
        assert!(n.dot((eye - Vec3::new(5.0, 0.0, 0.0)).normalize()) > 0.99);
        assert!((m.transform_vector3(Vec3::Z).length() - 0.5).abs() < 1e-5);
        assert!((m.transform_point3(Vec3::new(1.0, 0.0, 0.5)) - q).length() < 1e-4);
    }

    #[test]
    fn cursor_keys_follow_the_view() {
        // yaw 0 looks along +Z: up = +Z, right = -X.
        assert_eq!(cursor_step(0.0, 1, 0), [0, 1]);
        assert_eq!(cursor_step(0.0, 0, 1), [-1, 0]);
        // A quarter turn later the view looks along -X.
        let q = std::f32::consts::FRAC_PI_2;
        assert_eq!(cursor_step(q, 1, 0), [-1, 0]);
        assert_eq!(cursor_step(q + 0.3, 0, -1), [0, 1]);
    }

    #[test]
    fn edge_scrolling_needs_the_border_and_the_delay() {
        let mut cam = OrbitCamera::new(Vec3::new(500.0, 9.0, 500.0));
        cam.yaw = 0.0;
        let size = (1000, 500);
        let mut e = EdgeScroll::default();
        // Inside the outer area but not at the border: nothing moves.
        assert!(!e.step(&mut cam, Some((850.0, 250.0)), size, 32.0, 0.1, false));
        let mut e = EdgeScroll::default();
        assert!(!e.step(&mut cam, Some((999.0, 250.0)), size, 32.0, 0.03, false), "before the delay");
        assert!(e.step(&mut cam, Some((999.0, 250.0)), size, 32.0, 0.5, false));
        // 4 cells per second to the right of the view (yaw 0: -X).
        assert!((cam.target.x - (500.0 - 64.0)).abs() < 1e-3, "{}", cam.target);
        assert!(!e.step(&mut cam, None, size, 32.0, 0.5, false), "pointer outside the window");
        let mut e = EdgeScroll::default();
        e.step(&mut cam, Some((500.0, 0.0)), size, 32.0, 0.05, false);
        assert!(cam.target.z > 500.0, "top border moves forward");
    }

    #[test]
    fn arrow_has_the_games_topology_facing_out() {
        let m = arrow_mesh(32.0, 1.28, 25.6, 6.4);
        assert_eq!((m.vertices.len(), m.indices.len()), (10, 48));
        assert_eq!(m.vertices[0].position, [0.0, 0.0, 32.0]);
        assert!((Vec3::from_array(m.vertices[9].position) - Vec3::new(0.0, 6.4, 25.6)).length() < 1e-4);
        for t in m.indices.chunks(3) {
            let p: Vec<Vec3> = t.iter().map(|&i| Vec3::from_array(m.vertices[i as usize].position)).collect();
            let out = (p[0] + p[1] + p[2]) / 3.0 - Vec3::new(0.0, 0.0, 12.8);
            assert!((p[1] - p[0]).cross(p[2] - p[0]).dot(out) >= 0.0);
        }
    }

    #[test]
    fn simple_editor_scrolling_ramps_and_spares_the_bar() {
        assert_eq!(edge_speed(0.79, 0.0, true), (0.5, 0.0));
        assert_eq!(edge_speed(0.79, 0.0, false), (0.0, 0.0));
        assert_eq!(edge_speed(0.0, -0.9, true), (0.0, 0.0), "above the bottom edge");
        assert_eq!(edge_speed(0.0, -0.99, true), (0.0, -1.0));
        assert_eq!(edge_speed(0.9, -0.7, true), (0.0, 0.0), "sideways over the bar only at the very edge");
        assert!(edge_speed(-0.99, -0.7, true).0 < -1.0);
        assert!((edge_speed(0.0, 0.98, true).1 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn quarter_turns_end_on_multiples_of_90_degrees() {
        let mut cam = OrbitCamera::new(Vec3::ZERO);
        cam.yaw = 0.6;
        cam.turn_quarter(1);
        for _ in 0..100 {
            cam.tick(0.016);
        }
        assert!((cam.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4 && cam.turn_to.is_none());
        cam.turn_quarter(-1);
        cam.turn_quarter(-1);
        for _ in 0..100 {
            cam.tick(0.016);
        }
        assert!((cam.yaw - (std::f32::consts::TAU - std::f32::consts::FRAC_PI_2)).abs() < 1e-3, "{}", cam.yaw);
    }

    #[test]
    fn meshes_are_closed_boxes() {
        let c = unit_cube();
        assert_eq!((c.vertices.len(), c.indices.len()), (24, 36));
        let g = ground_grid(&stadium(), 1);
        assert_eq!(g.indices.len(), 66 * 36);
    }

    #[test]
    fn pick_block_hits_top_and_side_faces() {
        let g = Grid::for_environment("Stadium");
        let size = [32, 32, 32];
        let occ = |c: [i32; 3]| c == [5, 1, 5];
        // From straight above: enters through the top face.
        let o = Vec3::new(5.5 * 32.0, 200.0, 5.5 * 32.0);
        assert_eq!(pick_block(&g, size, o, Vec3::NEG_Y, occ), Some(([5, 1, 5], [0, 1, 0])));
        // From the west at the block's height: enters through the -X face.
        let o = Vec3::new(-50.0, 12.0, 5.5 * 32.0);
        assert_eq!(pick_block(&g, size, o, Vec3::X, occ), Some(([5, 1, 5], [-1, 0, 0])));
        // Missing ray.
        let o = Vec3::new(-50.0, 12.0, 9.5 * 32.0);
        assert_eq!(pick_block(&g, size, o, Vec3::X, occ), None);
    }
}
