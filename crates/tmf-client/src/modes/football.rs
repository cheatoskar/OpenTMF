//! Car football on the screen: the pitch with its goals, the ball, who plays for whom, the score.

use std::time::{Duration, Instant};

use glam::{Mat4, Quat, Vec3};
use tmf_audio::kart::KartSound;
use tmf_menu::screens::{FootballHud, PositionCard, RaceHudValues};
use tmf_modes::football::bowl::{self, Part};
use tmf_modes::football::{BALL_RADIUS, Feat, Pitch, feel};
use tmf_modes::objects::Course;
use tmf_modes::{CarView, Event, View};
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer};
use tmf_scene::{CarState, Mesh};

use cheer::Cheer;
use view::Film;

use super::face::{Board, Face, Hud, Moment, Noise, Out};
use super::items::fx::Puffs;
use super::keys::Job;
use super::registry::ModeEntry;
use super::start::Start;
use crate::split::MAX_PLAYERS;

mod cheer;
pub mod hud;
pub mod start;
pub mod trial;
pub mod view;
mod wings;

pub static MODE: ModeEntry = ModeEntry {
    begin: Some(begin),
    walls: |course| Pitch::of(&course.objects).map(|p| p.walls()).unwrap_or_default(),
    merge: Some(merge),
    button: Some("|Keys|BOOST"),
    jump: Some("|Keys|JUMP"),
    ..ModeEntry::named("football")
};

fn begin(s: &mut Start) -> Box<dyn Face> {
    let course = s.course;
    s.rules(|g| g.with_football(&course.objects));
    // Without a pitch the cars stay as they are.
    if let Some(p) = Pitch::of(&course.objects) {
        s.beside.iter_mut().for_each(|b| b.push(Box::new(wings::Wings::on(p))));
    }
    face(course)
}

pub(super) fn face(course: &Course) -> Box<dyn Face> {
    Box::new(Football::new(Pitch::of(&course.objects)))
}

fn merge(v: &mut View, new: &View) {
    v.over = v.over.or(new.over);
    v.ball = new.ball;
    if v.cars.len() < new.cars.len() {
        v.cars.resize(new.cars.len(), CarView::default());
    }
    for (a, b) in v.cars.iter_mut().zip(&new.cars) {
        (a.team, a.sits, a.play) = (b.team, b.sits, b.play);
    }
}

pub const TEAMS: [&str; 2] = ["|Modes|Blue", "|Modes|Orange"];
const COLORS: [[f32; 3]; 2] = [[0.10, 0.36, 1.0], [1.0, 0.42, 0.04]];
const LINE: [f32; 4] = [0.92, 0.94, 0.96, 1.0];
const GOAL: [&str; 2] = ["|Modes|Goal for Blue!", "|Modes|Goal for Orange!"];
const CODES: [&str; 2] = ["$6AF", "$F93"];
/// In the order of [`Feat::ALL`].
const PRAISES: [&str; 4] = ["|Modes|Goal!", "|Modes|Assist!", "|Modes|Save!", "|Modes|Shot on goal!"];
const COLUMNS: [&str; 4] = ["|Modes|Goals", "|Modes|Assists", "|Modes|Saves", "|Modes|Shots"];
const PRAISE: Duration = Duration::from_millis(2500);
/// Of neither team.
const CHARGE: [f32; 3] = [0.62, 1.0, 0.22];
/// The sound of thrust is a short one that is played again and again.
const THRUST_AGAIN: Duration = Duration::from_millis(270);

/// Both teams in their colours with their goals.
fn score(goals: [u8; 2], tr: impl Fn(&str) -> String) -> String {
    let [blue, orange] = TEAMS.map(tr);
    format!("{}{blue} $z{} : {} {}{orange}", CODES[0], goals[0], goals[1], CODES[1])
}

/// Height of the glass around the pitch that is drawn; the ball turns back at any height.
const GLASS: f32 = 5.0;

struct Shapes {
    ball: DynamicMeshId,
    cube: DynamicMeshId,
    glass: DynamicMeshId,
    ring: DynamicMeshId,
    plate: DynamicMeshId,
    cell: DynamicMeshId,
    /// Of a pitch with a round foot, in its axes.
    bowl: Option<Bowl>,
}

struct Bowl {
    /// The walls of each half, up to the roof.
    glass: [DynamicMeshId; 2],
    roof: [DynamicMeshId; 2],
    /// Where the foot ends beside each goal.
    ends: [DynamicMeshId; 2],
    /// Over the foot of the wall, to see from everywhere which half this is.
    stripes: [DynamicMeshId; 2],
    rim: DynamicMeshId,
}

/// Faces of the walls as a mesh.
fn mesh_of(s: &bowl::Shell, keep: impl Fn(Part, Vec3) -> bool) -> Mesh {
    let mut m = Mesh::default();
    for (t, part) in &s.triangles {
        let at = t.map(|i| Vec3::from_array(s.points[i as usize]));
        if keep(*part, (at[0] + at[1] + at[2]) / 3.0) {
            for i in t.map(|i| i as usize) {
                m.indices.push(m.vertices.len() as u32);
                m.vertices.push(tmf_scene::Vertex { position: s.points[i], normal: s.normals[i], color: [1.0; 4], uv0: s.flat[i] });
            }
        }
    }
    m
}

/// The render thread's side of the mode.
#[derive(Default)]
struct Football {
    pitch: Option<Pitch>,
    shapes: Option<Shapes>,
    /// The ball rolls by what it travels; nobody else needs to know how it lies.
    turn: Quat,
    shown: Option<Vec3>,
    puffs: Puffs,
    cheer: Option<Cheer>,
    praise: Vec<(usize, Feat, Instant)>,
    thrust: [Option<Instant>; MAX_PLAYERS],
}

/// A flat body with `n` corners: radius 1 at the ground, `top` at height 1.
fn prism(n: usize, top: f32) -> Mesh {
    let mut m = crate::mesh_gen::cube();
    let model = m.vertices[0];
    (m.vertices, m.indices) = (Vec::new(), Vec::new());
    let mut face = |points: &[Vec3]| {
        let first = m.vertices.len() as u32;
        let normal = (points[1] - points[0]).cross(points[2] - points[0]).normalize().to_array();
        m.vertices.extend(points.iter().map(|p| tmf_scene::Vertex { position: p.to_array(), normal, color: [1.0; 4], ..model }));
        m.indices.extend((1..points.len() as u32 - 1).flat_map(|i| [first, first + i, first + i + 1]));
    };
    let at = |i: usize, r: f32, y: f32| {
        let (s, c) = (std::f32::consts::TAU * i as f32 / n as f32).sin_cos();
        Vec3::new(r * s, y, r * c)
    };
    face(&(0..n).map(|i| at(i, top, 1.0)).collect::<Vec<_>>());
    for i in 0..n {
        face(&[at(i, 1.0, 0.0), at(i + 1, 1.0, 0.0), at(i + 1, top, 1.0), at(i, top, 1.0)]);
    }
    m
}

/// White with dark patches like a sewn ball: around the twelve corners of an icosahedron.
fn ball() -> Mesh {
    let g = (1.0 + 5f32.sqrt()) / 2.0;
    let corners: Vec<Vec3> = [-1.0f32, 1.0]
        .into_iter()
        .flat_map(|a| [-g, g].into_iter().flat_map(move |b| [Vec3::new(0.0, a, b), Vec3::new(a, b, 0.0), Vec3::new(b, 0.0, a)]))
        .map(Vec3::normalize)
        .collect();
    let mut m = tmf_render::synth::sphere_mesh(32, 64);
    m.vertices.iter_mut().for_each(|v| v.color = [0.9, 0.9, 0.93, 1.0]);
    // Shapes of their own just over the sphere: colours of its vertices would have edges as coarse as they are.
    let mut patch = |points: Vec<Vec3>, wide: usize, lift: f32, color: f32| {
        let first = m.vertices.len() as u32;
        let model = m.vertices[0];
        m.vertices.extend(points.iter().map(|p| {
            let n = p.normalize();
            tmf_scene::Vertex { position: (n * lift).to_array(), normal: n.to_array(), color: [color, color, color * 1.03, 1.0], ..model }
        }));
        for (r, c) in (0..points.len() / wide - 1).flat_map(|r| (0..wide - 1).map(move |c| (r, c))) {
            let (a, b) = (first + (r * wide + c) as u32, first + ((r + 1) * wide + c) as u32);
            m.indices.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
    };
    // How far a corner of a pentagon is from its middle where three pieces of leather meet.
    const FAR: f32 = 0.366;
    for (k, c) in corners.iter().enumerate() {
        let near: Vec<(usize, &Vec3)> = corners.iter().enumerate().filter(|(_, d)| (0.3..0.6).contains(&c.dot(**d))).collect();
        let u = near[0].1.reject_from(*c).normalize();
        let w = c.cross(u);
        const AROUND: usize = 30;
        let ring = |r: usize| {
            (0..=AROUND).map(move |i| {
                let a = std::f32::consts::TAU * i as f32 / AROUND as f32;
                let part = std::f32::consts::TAU / 5.0;
                let edge = FAR * (part * 0.5).cos() / (a.rem_euclid(part) - part * 0.5).cos();
                *c + (u * a.cos() + w * a.sin()) * edge * r as f32 / 4.0
            })
        };
        patch((0..=4).flat_map(ring).collect(), AROUND + 1, 1.004, 0.03);
        for (_, d) in near.iter().filter(|(i, _)| *i > k) {
            let side = c.cross(**d).normalize() * 0.012;
            let seam = (0..=6).flat_map(|i| {
                let at = c.lerp(**d, 0.3 + 0.4 * i as f32 / 6.0).normalize();
                [at - side, at + side]
            });
            patch(seam.collect(), 2, 1.003, 0.35);
        }
    }
    m
}

impl Face for Football {
    fn load(&mut self, scene: &mut SceneRenderer) {
        self.load(scene, &tmf_kart::models::ring().mesh());
    }

    fn look(&mut self, m: &Moment, events: &[Event], out: &mut Out) {
        self.listen(m.was, m.view, events, |n| out.noise(n));
        for seat in 0..m.seats.min(MAX_PLAYERS) {
            let on = m.view.cars.get(m.first + seat).is_some_and(|c| c.play.boosting);
            let due = self.thrust[seat].is_none_or(|t| m.now >= t + THRUST_AGAIN);
            if on && due {
                self.thrust[seat] = Some(m.now);
                out.noise(Noise { seat: Some(seat), sound: KartSound::Thrust, gain: 0.35, pan: 0.0, pitch: 1.0 });
            }
        }
        self.praise.retain(|(_, _, t)| m.now < *t + PRAISE);
        self.cheer.take_if(|c| !c.look(m.view, m.now));
    }

    fn film(&self) -> Option<Film<'_>> {
        self.pitch.as_ref().map(|pitch| Film { pitch, cheer: self.cheer.as_ref() })
    }

    fn event(&mut self, e: &Event, m: &Moment, out: &mut Out) {
        let seat = |k: usize| k.checked_sub(m.first).filter(|s| *s < m.seats);
        match *e {
            Event::Goal { team, .. } => {
                out.say_all(GOAL[team & 1], m.now);
                self.cheer = m.view.ball.map(|b| Cheer::new(team & 1, Vec3::from_array(b.at), m.now));
            }
            Event::Feat { player, feat } => {
                self.praise.push((player, feat, m.now));
                if let Some(s) = seat(player).filter(|_| feat != Feat::Goal) {
                    out.noise(Noise { seat: Some(s), sound: KartSound::Star, gain: 0.35, pan: 0.0, pitch: 1.3 });
                }
            }
            Event::Filled { player, big } => {
                if let Some(s) = seat(player) {
                    let (gain, pitch) = if big { (0.55, 0.8) } else { (0.35, 1.25) };
                    out.noise(Noise { seat: Some(s), sound: KartSound::Fill, gain, pan: 0.0, pitch });
                }
            }
            _ => {}
        }
    }

    fn draw(&mut self, m: &Moment, views: &mut [Vec<DynamicObject>], _: &mut Out) {
        self.draw(m.view, m.flight, m.first, m.cars, views);
        self.puffs.clear();
        if self.shapes.is_none() {
            return;
        }
        for (car, _) in m.cars.iter().zip(&m.view.cars).filter(|(c, v)| v.play.boosting && c.position != [0.0; 3]) {
            let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            self.puffs.jet(p + q * TAIL, q * Vec3::NEG_Z, m.time);
        }
        if let (Some(p), Some(c)) = (&self.pitch, &self.cheer) {
            c.draw(p, COLORS[c.team], m.now, &mut self.puffs);
        }
        if let (Some(p), Some(b)) = (self.pitch, &m.view.ball) {
            self.pads(&p, b.pads, m, views);
        }
    }

    fn puffs(&self) -> Option<&Puffs> {
        (!self.puffs.is_empty()).then_some(&self.puffs)
    }

    fn hud(&self, h: &Hud, v: &mut RaceHudValues) {
        self.cards(h.view, v, h.tr);
        let Some(c) = h.view.cars.get(h.player).filter(|c| h.view.ball.is_some() && c.team.is_some()) else { return };
        let key = |job: Job, what: &str| {
            Some(((h.tr)(what), super::keys::caps(&(h.key)(job), h.tr))).filter(|(_, c)| !c.is_empty())
        };
        let praise = |(k, f, t): &(usize, Feat, Instant)| (*k == h.player && h.now < *t + PRAISE).then(|| format!("{} +{}", (h.tr)(PRAISES[*f as usize]), feel::points(*f)));
        v.football = Some(FootballHud {
            tank: c.play.tank,
            boosting: c.play.boosting,
            color: COLORS[c.team.map_or(0, |t| usize::from(t & 1))],
            keys: c.play.tank.and_then(|_| key(Job::Item, "|Modes|Boost")).into_iter().chain(key(Job::Jump, "|Modes|Jump")).collect(),
            points: (h.tr)("|Modes|%1 points").replace("%1", &c.play.score.points().to_string()),
            praise: self.praise.iter().filter_map(praise).collect(),
        });
    }

    fn board(&self, v: &View, tr: &dyn Fn(&str) -> String) -> Option<Board> {
        let mut heads = vec![score(v.ball?.goals, tr)];
        heads.extend(COLUMNS.into_iter().chain(["|Modes|Points"]).map(tr));
        let mut rows: Vec<_> = v.cars.iter().enumerate().filter(|(_, c)| c.team.is_some()).map(|(k, c)| (k, c.play.score, usize::from(c.team.unwrap_or(0) & 1))).collect();
        rows.sort_by_key(|(_, s, _)| std::cmp::Reverse(s.points()));
        let cells = |s: &tmf_modes::football::Score| s.0.iter().map(u8::to_string).chain([s.points().to_string()]).collect();
        Some(Board { heads, rows: rows.iter().map(|(k, s, t)| (*k, CODES[*t], cells(s))).collect() })
    }
}

#[cfg(all(test, feature = "fv"))]
pub(super) fn wings(p: Option<Pitch>) -> Box<dyn super::car::Beside> {
    Box::new(p.map_or_else(wings::Wings::default, wings::Wings::on))
}

/// Where the thrust comes out of a car.
const TAIL: Vec3 = Vec3::new(0.0, 0.45, -2.15);

impl Football {
    fn new(pitch: Option<Pitch>) -> Football {
        Football { pitch, ..Football::default() }
    }

    fn load(&mut self, scene: &mut SceneRenderer, ring: &Mesh) {
        if self.pitch.is_none() {
            return;
        }
        let mut add = |m: &Mesh, class| scene.add_dynamic_mesh(m, DynamicMaterial { class, color: [1.0; 4], texture: None });
        let cube = crate::mesh_gen::cube();
        self.shapes = Some(Shapes {
            ball: add(&ball(), MaterialClass::Opaque),
            cube: add(&cube, MaterialClass::Opaque),
            glass: add(&cube, MaterialClass::AlphaBlend),
            ring: add(ring, MaterialClass::Opaque),
            plate: add(&prism(8, 0.82), MaterialClass::Opaque),
            cell: add(&prism(6, 1.0), MaterialClass::Opaque),
            bowl: self.pitch.filter(|p| p.bowl > 0.0).map(|p| {
                let s = bowl::shell(&p);
                Bowl {
                    glass: [-1.0, 1.0].map(|side| add(&mesh_of(&s, |part, at| matches!(part, Part::Wall | Part::Brow) && at.z * side > 0.0), MaterialClass::AlphaBlend)),
                    roof: [-1.0, 1.0].map(|side| add(&mesh_of(&s, |part, at| part == Part::Roof && at.z * side > 0.0), MaterialClass::AlphaBlend)),
                    ends: [0, 1].map(|t| add(&mesh_of(&s, |part, at| part == Part::Goal(t) && at.z.abs() < p.length * 0.5), MaterialClass::Opaque)),
                    stripes: [-1.0, 1.0].map(|side| add(&mesh_of(&bowl::stripe(&p, 0.7), |_, at| at.z * side > 0.0), MaterialClass::Opaque)),
                    rim: add(&mesh_of(&bowl::rim(&p, 0.35), |_, _| true), MaterialClass::Opaque),
                }
            }),
        });
    }

    /// What the ball did since the last picture, as sounds.
    fn listen(&self, was: &View, now: &View, events: &[Event], mut loud: impl FnMut(Noise)) {
        for e in events {
            if let Event::Goal { .. } = e {
                loud(Noise { seat: None, sound: KartSound::Star, gain: 0.9, pan: 0.0, pitch: 0.8 });
            }
        }
        if let (Some(a), Some(b)) = (&was.ball, &now.ball)
            && a.kickoff_ms == 0
            && b.kickoff_ms == 0
        {
            let jolt = Vec3::from_array(a.velocity).distance(Vec3::from_array(b.velocity));
            if jolt > 5.0 {
                loud(Noise { seat: None, sound: KartSound::Hit, gain: (jolt / 45.0).min(0.7), pan: 0.0, pitch: 0.75 });
            }
        }
    }

    /// `alpha`: how far the frame is between the last two ticks. `first`: the player of the first view, by the numbers of `cars`.
    fn draw(&mut self, v: &View, alpha: f32, first: usize, cars: &[&CarState], views: &mut [Vec<DynamicObject>]) {
        let (Some(p), Some(s), b) = (&self.pitch, &self.shapes, v.ball.as_ref()) else { return };
        let mut out = Vec::new();
        field(p, s, &mut out);
        if let Some(b) = b {
            let at = Vec3::from_array(b.before).lerp(Vec3::from_array(b.at), alpha);
            let way = self.shown.replace(at).map_or(Vec3::ZERO, |l| at - l);
            let axis = Vec3::Y.cross(way);
            // Not when it is put back to the middle.
            if way.length() < 5.0 && axis.length() > 1e-5 {
                self.turn = (Quat::from_axis_angle(axis.normalize(), way.length() / BALL_RADIUS) * self.turn).normalize();
            }
            let size = Vec3::splat(BALL_RADIUS);
            out.push(DynamicObject { mesh: s.ball, transform: Mat4::from_scale_rotation_translation(size, self.turn, at), tint: [1.0; 4] });
            // Where it is above the ground, smaller the higher it flies.
            let ground = Vec3::new(at.x, p.spot.ground[1] + 0.05, at.z);
            let r = BALL_RADIUS * (1.15 - 0.6 * ((at.y - ground.y) / 26.0).clamp(0.0, 1.0));
            out.push(DynamicObject { mesh: s.ring, transform: Mat4::from_scale_rotation_translation(Vec3::new(r, 0.5, r), Quat::IDENTITY, ground), tint: LINE });
        }
        for (k, view) in views.iter_mut().enumerate() {
            view.extend_from_slice(&out);
            let own = cars.get(first + k).map_or(Vec3::ZERO, |c| Vec3::from_array(c.position));
            for (j, c) in cars.iter().enumerate().filter(|(j, c)| *j != first + k && c.position != [0.0; 3]) {
                let Some(team) = v.cars.get(j).and_then(|c| c.team) else { continue };
                let [r, g, b] = COLORS[usize::from(team & 1)];
                let at = Vec3::from_array(c.position) + Vec3::Y * 2.6;
                let turn = Quat::from_rotation_arc(Vec3::ONE.normalize(), Vec3::Y);
                // Small beside the own car, where the camera is.
                let size = 0.45 * (own.distance(at) / 25.0).clamp(0.25, 1.0);
                view.push(DynamicObject { mesh: s.cube, transform: Mat4::from_scale_rotation_translation(Vec3::splat(size), turn, at), tint: [r, g, b, 1.0] });
            }
        }
    }

    /// Plates in the ground. A loaded one shines and has its charge over it, a tall one if it fills all of the tank; an empty
    /// one is a dark hole.
    fn pads(&mut self, p: &Pitch, loaded: u32, m: &Moment, views: &mut [Vec<DynamicObject>]) {
        let Some(s) = &self.shapes else { return };
        let turn = Quat::from_rotation_y(p.spot.heading.to_radians());
        let ground = Vec3::from_array(p.spot.ground);
        let mut out = Vec::new();
        for (i, pad) in p.pads().iter().enumerate() {
            let at = ground + turn * Vec3::new(pad.at[0], 0.0, pad.at[1]);
            let on = loaded >> i & 1 == 1;
            let r = if pad.big { 2.3 } else { 1.25 };
            let mut part = |mesh, y: f32, size: [f32; 3], turn: Quat, [r, g, b]: [f32; 3]| {
                out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(Vec3::from_array(size), turn, at + Vec3::Y * y), tint: [r, g, b, 1.0] });
            };
            part(s.plate, 0.0, [r, 0.09, r], turn, [0.16, 0.18, 0.21]);
            let core = 0.62 * r;
            part(s.plate, 0.05, [core, 0.07, core], turn, if on { CHARGE } else { [0.03, 0.03, 0.035] });
            if !on {
                continue;
            }
            self.puffs.lamp(at + Vec3::Y * 0.1, 1.5 * r, CHARGE, 0.30 + 0.05 * (3.0 * m.time + i as f32).sin());
            let spin = Quat::from_rotation_y(1.4 * m.time + i as f32);
            let y = 0.75 + 0.1 * (2.0 * m.time + 0.7 * i as f32).sin();
            if pad.big {
                part(s.cell, y, [0.62, 1.25, 0.62], spin, CHARGE);
                for cap in [y - 0.14, y + 1.25] {
                    part(s.cell, cap, [0.74, 0.14, 0.74], spin, [0.88, 0.9, 0.94]);
                }
            } else {
                part(s.cell, y - 0.2, [0.3, 0.42, 0.3], spin, CHARGE);
            }
        }
        views.iter_mut().for_each(|v| v.extend_from_slice(&out));
    }

    fn cards(&self, view: &View, v: &mut RaceHudValues, tr: &dyn Fn(&str) -> String) {
        let mut card = |name: String, score: String, active: bool| v.positions.push(PositionCard { name, score, active, medal: None, icon: None });
        let Some(b) = &view.ball else {
            // On a server it comes with the start.
            if self.pitch.is_none() {
                card(tr("|Modes|No pitch on this track"), String::new(), false);
            }
            return;
        };
        // One card: the time of its own would lie under the cards in split screen.
        let s = b.clock_ms.div_ceil(1000);
        let below = if b.golden {
            tr("|Modes|The next goal wins")
        } else if b.clock_ms > 0 {
            format!("{}:{:02}", s / 60, s % 60)
        } else {
            String::new()
        };
        card(score(b.goals, tr), below, true);
    }
}

/// `at` and `size` in the pitch: across, up, along; a cube stands on its bottom.
fn field(p: &Pitch, s: &Shapes, out: &mut Vec<DynamicObject>) {
    let turn = Quat::from_rotation_y(p.spot.heading.to_radians());
    let ground = Vec3::from_array(p.spot.ground);
    let mut part = |mesh: DynamicMeshId, at: [f32; 3], size: [f32; 3], tint: [f32; 4]| {
        out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(Vec3::from_array(size), turn, ground + turn * Vec3::from_array(at)), tint });
    };
    let (w, l, g) = (p.width, p.length, p.goal_width());
    let (goal_height, goal_depth) = (p.goal_height(), p.goal_depth());
    const T: f32 = 0.35;
    const H: f32 = 0.05;
    // Lines: around, the middle, and an area in front of each goal.
    match &s.bowl {
        Some(b) => {
            part(b.rim, [0.0; 3], [1.0; 3], LINE);
            for (t, [r, g, b_]) in COLORS.into_iter().enumerate() {
                part(b.ends[t], [0.0; 3], [1.0; 3], [r, g, b_, 1.0]);
                part(b.stripes[t], [0.0; 3], [1.0; 3], [r, g, b_, 1.0]);
                part(b.glass[t], [0.0; 3], [1.0; 3], [r, g, b_, 0.10]);
                part(b.roof[t], [0.0; 3], [1.0; 3], [r, g, b_, 0.10]);
            }
            // The middle line on the roof too: against the sky alone nobody sees where they are.
            part(s.cube, [0.0, p.ceiling() - H, 0.0], [w - 2.0 * p.brow(), H, T], LINE);
        }
        None => {
            for side in [-0.5, 0.5] {
                part(s.cube, [side * (w - T), 0.0, 0.0], [T, H, l], LINE);
                part(s.cube, [0.0, 0.0, side * (l - T)], [w, H, T], LINE);
            }
        }
    }
    part(s.cube, [0.0, 0.0, 0.0], [w - 2.0 * p.bowl, H, T], LINE);
    const ROUND: usize = 96;
    let radius = (0.16 * w).clamp(6.0, 12.0);
    for i in 0..ROUND {
        let a = std::f32::consts::TAU * i as f32 / ROUND as f32;
        let step = std::f32::consts::TAU * radius / ROUND as f32 * 1.02;
        let at = ground + turn * Vec3::new(radius * a.sin(), 0.0, radius * a.cos());
        let look = turn * Quat::from_rotation_y(a);
        out.push(DynamicObject { mesh: s.cube, transform: Mat4::from_scale_rotation_translation(Vec3::new(step, H, T), look, at), tint: LINE });
    }
    let mut part = |mesh: DynamicMeshId, at: [f32; 3], size: [f32; 3], tint: [f32; 4]| {
        out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(Vec3::from_array(size), turn, ground + turn * Vec3::from_array(at)), tint });
    };
    for (t, side) in [(0, -1.0), (1, 1.0)] {
        let [r, gr, b] = COLORS[t];
        let (color, glass) = ([r, gr, b, 1.0], [r, gr, b, 0.20]);
        let line = side * l * 0.5;
        let area = (0.12 * l).clamp(6.0, 18.0);
        part(s.cube, [0.0, 0.0, line - side * area], [g + 8.0, H, T], LINE);
        for x in [-0.5, 0.5] {
            part(s.cube, [x * (g + 8.0), 0.0, line - side * area * 0.5], [T, H, area], LINE);
            // Posts, and the boards beside the goal.
            part(s.cube, [x * (g + 0.5), 0.0, line], [0.5, goal_height + 0.5, 0.5], color);
            if s.bowl.is_none() {
                let beside = (w - g) * 0.5;
                let at = x * (g + beside);
                part(s.cube, [at, 0.0, line + side * 0.2], [beside, 0.35, 0.3], color);
                part(s.glass, [at, 0.35, line + side * 0.2], [beside, GLASS, 0.08], glass);
                // The sides of this half.
                part(s.cube, [x * (w + 0.4), 0.0, side * l * 0.25], [0.3, 0.35, l * 0.5], color);
                part(s.glass, [x * (w + 0.4), 0.35, side * l * 0.25], [0.08, GLASS, l * 0.5], glass);
            }
            part(s.glass, [x * g, 0.0, line + side * goal_depth * 0.5], [0.08, goal_height, goal_depth], glass);
        }
        part(s.cube, [0.0, goal_height, line], [g + 1.0, 0.5, 0.5], color);
        part(s.glass, [0.0, goal_height, line + side * goal_depth * 0.5], [g, 0.08, goal_depth], glass);
        part(s.glass, [0.0, 0.0, line + side * goal_depth], [g, goal_height, 0.08], glass);
        part(s.cube, [0.0, 0.0, line + side * goal_depth * 0.5], [g, H * 0.6, goal_depth], [r * 0.35, gr * 0.35, b * 0.35, 1.0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_modes::football::BallView;

    /// The same on a server, in split screen and alone: a face only knows what the rules say.
    #[test]
    fn a_goal_is_cheered_until_the_next_kickoff() {
        let p = Pitch { spot: tmf_modes::objects::Spot { ground: [512.0, 9.0, 512.0], heading: 90.0 }, width: 160.0, length: 240.0, bowl: 8.0 };
        for (team, side, seats) in [(0usize, 1.0f32, 1usize), (1, -1.0, 2)] {
            let mut f = Football::new(Some(p));
            let mut out = Out { noises: Vec::new(), notes: vec![None; seats] };
            let start = Instant::now();
            let at = |z: f32| p.world([4.0, 3.0, side * z]);
            let view = |z: f32, kickoff_ms: u32| View { ball: Some(BallView { at: at(z), before: at(z), kickoff_ms, ..Default::default() }), ..Default::default() };
            let mut was = view(100.0, 0);
            let mut shown = 0;
            for t in 0..400u64 {
                let now = view(if t < 250 { 122.0 + 0.02 * t as f32 } else { 0.0 }, if t < 250 { 0 } else { 2000 });
                let m = Moment { now: start + Duration::from_millis(10 * t), time: 0.01 * t as f32, view: &now, was: &was, alpha: 1.0, flight: 1.0, cars: &[], first: 0, seats, columns: &[0.0; MAX_PLAYERS] };
                let events = if t == 0 { vec![Event::Goal { team, by: None }] } else { Vec::new() };
                Face::look(&mut f, &m, &events, &mut out);
                events.iter().for_each(|e| f.event(e, &m, &mut out));
                assert_eq!(f.film().unwrap().cheer.is_some(), f.cheer.is_some());
                let Some(c) = &f.cheer else { continue };
                shown += 1;
                assert_eq!(c.team, team);
                let (eye, look, share) = c.camera(&p, m.now);
                let local = Vec3::from_array(p.spot.local(eye.to_array()));
                assert!(p.face(local.to_array()).is_none_or(|(gap, _)| gap > 2.0) && local.z.abs() < 110.0 && local.z * side > 80.0, "{local}");
                assert!(look.distance(Vec3::from_array(at(122.0 + 0.02 * t as f32))) < 0.01 && (t < 50 || share == 1.0));
                f.puffs.clear();
                c.draw(&p, COLORS[team], m.now, &mut f.puffs);
                assert!(t > 240 || !f.puffs.is_empty(), "{t}");
                was = now;
            }
            assert_eq!(shown, 250, "until the ball is back in the middle");
        }
    }

    #[test]
    fn a_plate_faces_outwards() {
        for m in [prism(8, 0.82), prism(6, 1.0)] {
            for t in m.indices.chunks(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from_array(m.vertices[i as usize].position));
                assert!((b - a).cross(c - a).dot((a + b + c) / 3.0) > 0.0, "{a} {b} {c}");
            }
        }
    }

    #[test]
    fn the_leather_faces_outwards_and_lies_on_the_ball() {
        let m = ball();
        for t in m.indices.chunks(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from_array(m.vertices[i as usize].position));
            let n = (b - a).cross(c - a);
            assert!(n.length() < 1e-6 || n.dot(a + b + c) > 0.0, "{a} {b} {c}");
            assert!([a, b, c].iter().all(|p| (0.99..1.01).contains(&p.length())));
        }
        assert!(m.vertices.len() < 6000);
    }
}
