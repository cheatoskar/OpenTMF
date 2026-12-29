//! Items on the screen: boxes, what flies, rolls and lies there, hits, the star, the item in hand and the warnings. Own
//! design, not in the original; a draft.

pub mod boxes;
pub mod fx;
pub mod hud;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glam::{Mat4, Quat, Vec3};
use tmf_audio::kart::KartSound;
use tmf_menu::screens::{ItemDanger, ItemHud, RaceHudValues};
use tmf_modes::fields::{Tile, TrackBlock};
use tmf_modes::firewater::Element;
use tmf_modes::items::{self, BoxSpot, Flight, Item, ItemSet, Walls};
use tmf_modes::options::Options;
use tmf_modes::{Event, View, rows};
use tmf_mp::modes::rules::{Rows, Wall};
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer};
use tmf_scene::{Mesh, RaceTrigger};

use super::face::{Face, Hud, Moment, Noise, Out};
use super::portal::sim::Shared;
use super::registry::ModeEntry;
use super::start::{Place, Start};
use super::track::Faces;
use crate::mesh_gen;
use crate::split::MAX_PLAYERS;
use fx::Puffs;

pub static MODE: ModeEntry = ModeEntry { begin: Some(begin), merge: Some(merge), button: Some("|Keys|USE THE ITEM"), ..ModeEntry::named("items") };

fn begin(s: &mut Start) -> Box<dyn Face> {
    let placed: Vec<_> = s.course.objects.item_boxes().map(BoxSpot::from).collect();
    let allowed = s.course.items_allowed();
    let dealt = if s.place == Place::Server { allowed } else { s.options.items.on_track(allowed) };
    let bare = placed.is_empty() && !dealt.is_empty();
    // A server that does not know the track asks where a projectile meets a wall.
    let faces = s.faces();
    let mut rows = Vec::new();
    if s.place != Place::Recording {
        hud::prepare();
        rows = faces.as_ref().filter(|_| bare).map(|f| rows_of(s.triggers, s.options, f)).unwrap_or_default();
    }
    let hints = if bare { shown_boxes(s.options, s) } else { Vec::new() };
    if s.place == Place::Here {
        println!("Items: {} boxes on the track, {} across its checkpoints", placed.len(), rows.len());
    }
    let all = if placed.is_empty() { rows.clone() } else { placed.clone() };
    s.rules(|g| g.with_boxes(all, faces.clone().map(|f| f as Arc<dyn Walls>)));
    Box::new(Items { placed, rows, hints, ..Items::new(faces, s.players) })
}

/// The ground of the picture: what the other modes say comes on top of it.
fn merge(v: &mut View, new: &View) {
    *v = View { plates: Vec::new(), joins: Vec::new(), over: None, team_ms: None, ball: None, on: 0, lifts: 0, ..new.clone() };
}

/// Ids of the shapes in the renderer; they end with every (re)load of the track.
struct Shapes {
    cube: DynamicMeshId,
    round: DynamicMeshId,
    ring: DynamicMeshId,
    /// What rolls and lies there, in the order of [`Item::ALL`].
    things: [Option<DynamicMeshId>; Item::ALL.len()],
    /// Glass and core of the item boxes.
    item_box: [DynamicMeshId; 2],
    /// The parts of the cars for the gold of a star: what covers the paint, and what glows over it.
    gold: [HashMap<DynamicMeshId, DynamicMeshId>; 2],
}

const ROPE: [f32; 4] = [1.0, 0.6, 0.15, 1.0];
/// The alpha makes the renderer blend it like a ghost car.
const SHIELD: [f32; 3] = [0.4, 0.8, 1.0];
/// Height of a rolling hubcap above the road.
const SKIM: f32 = 0.06;
/// Farthest road from what rolls or lies on it.
const ROAD_NEAR: f32 = 1.1;

fn shot_color(i: Item) -> [f32; 3] {
    match i {
        Item::Tracer => tmf_kart::models::RED,
        Item::Comet => tmf_kart::models::BLUE,
        Item::Recoil => tmf_kart::models::AMBER,
        _ => tmf_kart::models::GREEN,
    }
}

/// How long the pictures run through the field after a box, one of them, and how long a sentence stays.
const ROLL: Duration = Duration::from_millis(700);
const ROLL_STEP: Duration = Duration::from_millis(70);
const HINT: Duration = Duration::from_secs(5);
/// From here on something that comes at a car is shown (m).
const DANGER_REACH: f32 = 120.0;

/// Items this program has explained, per seat of this computer.
static EXPLAINED: Mutex<[ItemSet; MAX_PLAYERS]> = Mutex::new([ItemSet::NONE; MAX_PLAYERS]);

/// Time between two beeps: shorter the nearer it is.
fn beat(near: f32) -> f32 {
    0.45 - 0.33 * near
}

/// The item in a hand, since when, and whether its sentence is due.
#[derive(Clone, Copy)]
struct Hand {
    item: Item,
    since: Instant,
    new: bool,
}

/// A hubcap that seeks a car: where it was last, and how near it has been. Round a bend or in a loop it does not point at the
/// car for a while and still comes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Stalk {
    item: Item,
    at: Vec3,
    nearest: f32,
}

/// What comes at the car at `at` with the turn `q`: the nearest, its side and how near it is.
pub(super) fn danger(shots: &[(Item, [f32; 3], [f32; 3])], at: Vec3, q: Quat, stalk: &mut Option<Stalk>) -> Option<(Item, f32, f32)> {
    let shots = shots.iter().map(|(i, before, now)| (*i, Vec3::from_array(*before), Vec3::from_array(*now)));
    let coming = shots.clone().filter_map(|(i, before, now)| {
        let (to, way) = (at - now, (now - before).try_normalize()?);
        let far = to.length();
        // One's own shot moves away.
        (far < DANGER_REACH && far > 0.1 && way.dot(to / far) > 0.75).then_some((i, now, far))
    });
    let mut found = coming.min_by(|a, b| a.2.total_cmp(&b.2));
    if let (None, Some(s)) = (found, *stalk) {
        // The way of 100 ms, between two pictures of a server. One that has turned away for good went for somebody else.
        let same = shots.filter(|(i, _, now)| *i == s.item && now.distance(s.at) < 14.0).min_by(|a, b| a.2.distance(s.at).total_cmp(&b.2.distance(s.at)));
        found = same.map(|(i, _, now)| (i, now, now.distance(at))).filter(|(.., far)| *far > 0.1 && *far < DANGER_REACH && *far < s.nearest + 30.0);
    }
    *stalk = found.filter(|f| matches!(f.0, Item::Tracer | Item::Comet)).map(|(item, now, far)| Stalk { item, at: now, nearest: stalk.map_or(far, |s| s.nearest.min(far)) });
    let (i, now, far) = found?;
    // The car looks along +Z, its right is -X.
    let from = (q.inverse() * (now - at)).normalize_or_zero();
    Some((i, (-from.x * 1.6).clamp(-1.0, 1.0), 1.0 - far / DANGER_REACH))
}

/// How long a blast is seen.
const BLAST: Duration = Duration::from_millis(1500);
/// And the blow that strikes a car.
const KNOCK: Duration = Duration::from_millis(900);

/// Places on the body of a car that shine with a star: nose, sides, cockpit, wheels, tail. Car axes, metres.
const POLISHED: [Vec3; 9] = [
    Vec3::new(0.0, 0.5, 2.1), Vec3::new(0.95, 0.75, 1.75), Vec3::new(-0.95, 0.75, 1.75), Vec3::new(0.6, 0.65, 0.3), Vec3::new(-0.6, 0.65, 0.3),
    Vec3::new(0.0, 1.0, -0.1), Vec3::new(1.0, 0.75, -1.2), Vec3::new(-1.0, 0.75, -1.2), Vec3::new(0.0, 0.9, -1.8),
];
/// Middles of the wheels on the road.
const WHEELS: [Vec3; 4] = [Vec3::new(0.86, 0.0, 1.78), Vec3::new(-0.86, 0.0, 1.78), Vec3::new(-0.88, 0.0, -1.2), Vec3::new(0.88, 0.0, -1.2)];

/// The render thread's side of the items.
pub(super) struct Items {
    faces: Option<Arc<Faces>>,
    /// Boxes of the track.
    placed: Vec<BoxSpot>,
    /// Boxes across the checkpoints of a track without boxes of its own ([`rows`]).
    pub(super) rows: Vec<BoxSpot>,
    /// Where those are not known: boxes that only show the checkpoints.
    hints: Vec<Vec3>,
    shapes: Option<Shapes>,
    hands: Vec<Option<Hand>>,
    pub(super) dangers: Vec<Option<(Item, f32, f32)>>,
    stalks: Vec<Option<Stalk>>,
    /// Where bombs went off, and when.
    pub(super) blasts: Vec<(Vec3, Instant)>,
    /// Who was struck, and when.
    pub(super) knocks: Vec<(usize, Instant)>,
    puffs: Puffs,
    /// The last beep for each seat.
    beeped: [Option<Instant>; MAX_PLAYERS],
}

impl Face for Items {
    fn load(&mut self, scene: &mut SceneRenderer) {
        let of_class = |scene: &mut SceneRenderer, m: &Mesh, class| scene.add_dynamic_mesh(m, DynamicMaterial { class, color: [1.0; 4], texture: None });
        let item_box = [of_class(scene, &boxes::shell(), MaterialClass::AlphaBlend), of_class(scene, &boxes::core(), MaterialClass::Opaque)];
        scene.set_vertex_glass(item_box[0]);
        let things = Item::ALL.map(|i| tmf_kart::models::thing(i).map(|s| of_class(scene, &s.mesh(), MaterialClass::Opaque)));
        let gold = [MaterialClass::Opaque, MaterialClass::Additive].map(|c| scene.add_unpolished_cars(c));
        let mut add = |m: &Mesh| of_class(scene, m, MaterialClass::Opaque);
        self.shapes = Some(Shapes { gold, things, cube: add(&mesh_gen::cube()), round: add(&tmf_render::synth::sphere_mesh(24, 48)), ring: add(&tmf_kart::models::ring().mesh()), item_box });
    }

    fn portals(&mut self, all: &Shared) {
        if let Some(f) = &self.faces {
            f.set_portals(all.clone());
        }
    }

    fn look(&mut self, m: &Moment, events: &[Event], out: &mut Out) {
        if events.contains(&Event::Restarted) {
            self.forget();
            return;
        }
        self.find_blasts(m, out);
        self.find_knocks(m, out);
    }

    fn event(&mut self, e: &Event, m: &Moment, out: &mut Out) {
        // The rope of the winch says enough.
        if let Event::Hit { player, item, .. } = e
            && *item != Item::Winch
        {
            self.knock(*player, m, out);
        }
    }

    fn draw(&mut self, m: &Moment, views: &mut [Vec<DynamicObject>], out: &mut Out) {
        self.take_hands(m);
        for (k, (d, stalk)) in self.dangers.iter_mut().zip(&mut self.stalks).enumerate() {
            *d = m.cars.get(k).and_then(|c| danger(&m.view.shots, Vec3::from_array(c.position), Quat::from_array(c.rotation).normalize(), stalk));
        }
        self.warn(m, out);
        let mut puffs = std::mem::take(&mut self.puffs);
        puffs.clear();
        self.shapes_of(m, views, &mut puffs);
        self.puffs = puffs;
    }

    fn puffs(&self) -> Option<&Puffs> {
        Some(&self.puffs)
    }

    fn hud(&self, h: &Hud, v: &mut RaceHudValues) {
        v.item = self.item_hud(h);
    }

    /// Nothing that is gone now went off.
    fn forget(&mut self) {
        self.blasts.clear();
        self.knocks.clear();
    }

    /// How many items this program knows, and the boxes across the checkpoints for a server that does not know the track.
    fn tell(&self) -> Vec<Vec<u8>> {
        let mut all = vec![Wall::known_items().write()];
        if self.placed.is_empty() {
            all.extend(Rows::write(&self.rows));
        }
        all
    }

    fn first_wall(&self, f: &Flight) -> Option<u32> {
        items::first_wall(self.faces.as_deref()?, f)
    }
}

impl Items {
    /// Without any boxes.
    pub(super) fn new(faces: Option<Arc<Faces>>, players: usize) -> Items {
        Items {
            faces,
            placed: Vec::new(),
            rows: Vec::new(),
            hints: Vec::new(),
            shapes: None,
            hands: vec![None; players],
            dangers: vec![None; players],
            stalks: vec![None; players],
            blasts: Vec::new(),
            knocks: Vec::new(),
            puffs: Puffs::default(),
            beeped: [None; MAX_PLAYERS],
        }
    }

    /// Every seat of this computer has beeps of its own, in its own pitch. Alone the side is that of what comes, in split
    /// screen that of the player's view.
    fn warn(&mut self, m: &Moment, out: &mut Out) {
        const TONES: [f32; MAX_PLAYERS] = [1.0, 1.26, 0.84, 1.5];
        for seat in 0..m.seats.min(MAX_PLAYERS) {
            let Some((item, side, near)) = self.dangers.get(m.first + seat).copied().flatten() else {
                self.beeped[seat] = None;
                continue;
            };
            if self.beeped[seat].is_some_and(|t| m.now.saturating_duration_since(t).as_secs_f32() < beat(near)) {
                continue;
            }
            self.beeped[seat] = Some(m.now);
            let sound = if item == Item::Comet { KartSound::WarnFirst } else { KartSound::Warn };
            let pan = if m.seats > 1 { (1.5 * m.columns[seat] + 0.2 * side).clamp(-1.0, 1.0) } else { side * 0.8 };
            out.noise(Noise { seat: Some(seat), sound, gain: 0.35 + 0.35 * near, pan, pitch: TONES[seat] * (1.0 + 0.3 * near) });
        }
    }

    /// A bomb that is no longer there has gone off where it was; over the network nothing else says so.
    fn find_blasts(&mut self, m: &Moment, out: &mut Out) {
        self.blasts.retain(|(_, t)| m.now.saturating_duration_since(*t) < BLAST);
        let bombs = |v: &View| v.shots.iter().filter(|s| s.0 == Item::Bomb).map(|s| Vec3::from_array(s.2)).collect::<Vec<_>>();
        let mut there = bombs(m.view);
        for old in bombs(m.was) {
            // The way of 100 ms, between two pictures of a server, at 500 km/h.
            match there.iter().position(|p| p.distance(old) < 14.0) {
                Some(i) => drop(there.swap_remove(i)),
                None => {
                    self.blasts.push((old, m.now));
                    out.noise(Noise { seat: None, sound: KartSound::Boom, gain: 0.9, pan: 0.0, pitch: 1.0 });
                }
            }
        }
    }

    /// Whoever begins to turn was struck; a recorded race says it only so.
    fn find_knocks(&mut self, m: &Moment, out: &mut Out) {
        self.knocks.retain(|(_, t)| m.now.saturating_duration_since(*t) < KNOCK);
        for k in 0..m.view.cars.len() {
            let (Some(old), new) = (m.was.cars.get(k).copied(), m.view.cars[k]) else { continue };
            if new.spinning && !old.spinning {
                self.knock(k, m, out);
            }
            if new.surge && !old.surge {
                out.noise(Noise { seat: None, sound: KartSound::Star, gain: loud(k, m), pan: 0.0, pitch: 1.0 });
            }
        }
    }

    fn knock(&mut self, k: usize, m: &Moment, out: &mut Out) {
        // The event and the picture of the same blow.
        if !self.knocks.iter().any(|(j, _)| *j == k) {
            self.knocks.push((k, m.now));
            out.noise(Noise { seat: None, sound: KartSound::Hit, gain: loud(k, m), pan: 0.0, pitch: 1.0 });
        }
    }

    /// Remembers since when each hand holds its item.
    fn take_hands(&mut self, m: &Moment) {
        for (k, (hand, car)) in self.hands.iter_mut().zip(&m.view.cars).enumerate() {
            match car.hand {
                Some(item) if hand.is_none_or(|h| h.item != item) => {
                    // Players of other computers have no seat here.
                    let mut known = EXPLAINED.lock().unwrap_or_else(|e| e.into_inner());
                    let mut new = false;
                    if let Some(s) = known.get_mut(k.wrapping_sub(m.first)) {
                        new = !s.has(item);
                        *s = s.with(item);
                    }
                    *hand = Some(Hand { item, since: m.now, new });
                }
                Some(_) => {}
                None => *hand = None,
            }
        }
    }

    /// The point of the track next to `p` and the way its face looks: below, else to the sides or above (loop, wall). `p` may
    /// lie a little under the face, as the middle of a car does.
    pub(super) fn ground(&self, p: Vec3) -> Option<(Vec3, Vec3)> {
        const UNDER: f32 = 0.3;
        let faces = self.faces.as_ref()?;
        let near = |d: Vec3| {
            let (from, way) = (p - d * UNDER, d * (UNDER + ROAD_NEAR));
            let (share, n) = faces.face(from.to_array(), (from + way).to_array())?;
            let (at, n) = (from + way * share, Vec3::from_array(n));
            Some((at.distance(p), at, if n.dot(d) > 0.0 { -n } else { n }))
        };
        let found = near(Vec3::NEG_Y).filter(|(_, _, n)| n.y > 0.35).or_else(|| {
            let around = (0..27).filter(|k| *k != 13).map(|k| (Vec3::new((k % 3) as f32, (k / 3 % 3) as f32, (k / 9) as f32) - Vec3::ONE).normalize());
            around.filter_map(near).min_by(|a, b| a.0.total_cmp(&b.0))
        });
        let (_, at, n) = found?;
        // The foot of the perpendicular.
        let (_, foot, m) = near(-n).filter(|(.., m)| m.dot(n) > 0.8).unwrap_or((0.0, at, n));
        Some((foot, m))
    }

    fn shapes_of(&self, m: &Moment, views: &mut [Vec<DynamicObject>], puffs: &mut Puffs) {
        let Some(s) = &self.shapes else { return };
        let mut out = Vec::new();
        let (t, cars) = (m.time, m.cars);
        let turn = Quat::from_rotation_y(t * 1.5);
        // A cube on its corner.
        let tilt = Quat::from_rotation_arc(Vec3::ONE.normalize(), Vec3::Y);
        // On a server the rules may have other boxes than this computer found, or none; then the checkpoints are shown.
        let across = self.rows.iter().copied().filter(|_| self.rows.len() == m.view.boxes.len());
        let placed = self.placed.iter().copied().chain(across).zip(&m.view.boxes).filter(|(_, there)| **there);
        let placed = placed.map(|(b, _)| (Vec3::from_array(b.ground) + Vec3::from_array(b.up) * 1.1, Vec3::from_array(b.up)));
        let hints = self.hints.iter().filter(|_| m.view.boxes.is_empty()).map(|p| (*p, Vec3::Y));
        for (i, (p, up)) in hints.chain(placed).enumerate() {
            // Neighbours are not in step.
            let a = 0.8 * t + 0.9 * i as f32;
            let p = p + up * (0.35 + 0.12 * (2.2 * a).sin());
            let upright = Quat::from_rotation_arc(Vec3::Y, up);
            let turns = [Quat::from_rotation_y(a) * Quat::from_rotation_z(0.35 * (0.7 * a).sin()) * tilt, Quat::from_rotation_y(-1.6 * a)];
            for (mesh, turn) in s.item_box.into_iter().zip(turns) {
                out.push(DynamicObject { mesh, transform: Mat4::from_rotation_translation(upright * turn, p), tint: [1.0; 4] });
            }
        }
        for (item, p) in &m.view.traps {
            // The car's middle is above the road.
            let at = Vec3::from_array(*p);
            let (at, up) = self.ground(at).unwrap_or((at - Vec3::Y * 0.7, Vec3::Y));
            if let Some(mesh) = s.things[*item as usize] {
                let turn = Quat::from_rotation_arc(Vec3::Y, up) * Quat::from_rotation_y(at.x + at.z);
                puffs.shadow(at, up, 0.95, 0.5);
                let size = if *item == Item::Oil { 1.1 } else { 1.3 };
                out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(Vec3::splat(size), turn, at), tint: [1.0; 4] });
            }
        }
        for (item, before, at) in &m.view.shots {
            let (before, at) = (Vec3::from_array(*before), Vec3::from_array(*at));
            let p = before.lerp(at, m.flight.clamp(0.0, 1.0));
            let ahead = (at - before).normalize_or(Vec3::Z);
            let Some(mesh) = s.things[*item as usize] else { continue };
            // On the road like a disc; in the air it keeps lying the way it goes.
            let side = ahead.cross(Vec3::Y).normalize_or(Vec3::X);
            let (p, up) = self.ground(p).unwrap_or((p - Vec3::Y * 0.5, side.cross(ahead)));
            let turn = Quat::from_rotation_arc(Vec3::Y, up.normalize_or(Vec3::Y));
            if *item == Item::Bomb {
                // Rolls along, and swells while its time runs out.
                let q = Quat::from_axis_angle(side, -p.dot(ahead) / 0.7);
                let size = 0.7 + 0.05 * (30.0 * t).sin();
                let middle = p + up * size;
                let transform = Mat4::from_translation(middle) * Mat4::from_scale_rotation_translation(Vec3::splat(size), q, q * Vec3::Y * -size);
                out.push(DynamicObject { mesh, transform, tint: [1.0; 4] });
                puffs.shadow(p, up, 0.8 * size, 0.75);
                puffs.ball(middle, size);
                puffs.fuse(transform.transform_point3(tmf_kart::models::FUSE_END), t);
                continue;
            }
            let size = if *item == Item::Volley { 0.48 } else { 0.6 };
            out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(Vec3::splat(size), turn * Quat::from_rotation_y(-16.0 * t), p + up * SKIM), tint: [1.0; 4] });
            puffs.shadow(p, up, size, 0.8);
            puffs.rim(p + up * SKIM, up, size);
            let [r, g, b] = shot_color(*item);
            puffs.rolling(p, ahead, up, size, [r, g, b], t);
        }
        for (car, _) in cars.iter().zip(&m.view.cars).filter(|(_, c)| c.shield) {
            let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            // Three thin rings around the car and only a breath of a dome, so that the car stays in sight.
            let [r, g, b] = SHIELD;
            let mut part = |mesh, scale: Vec3, up: f32, a: f32| {
                out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(scale, q, p + q * Vec3::Y * up), tint: [r, g, b, a] });
            };
            part(s.round, Vec3::new(1.8, 1.3, 2.9), 0.2, 0.07);
            for (share, up) in [(1.0, 0.2), (0.92, 0.2 + 0.39 * 1.3), (0.7, 0.2 + 0.71 * 1.3)] {
                part(s.ring, Vec3::new(1.8 * share, 1.0, 2.9 * share), up, 0.75);
            }
        }
        for (k, since) in &self.knocks {
            let Some(car) = cars.get(*k) else { continue };
            let (p, up) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize() * Vec3::Y);
            puffs.knock(p, up, m.now.saturating_duration_since(*since).as_secs_f32().min(KNOCK.as_secs_f32()), KNOCK.as_secs_f32());
        }
        for (k, (car, _)) in cars.iter().zip(&m.view.cars).enumerate().filter(|(_, (_, c))| c.spinning) {
            let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            for (i, w) in WHEELS.into_iter().enumerate() {
                puffs.skid(p + q * w, q * Vec3::Y, (4 * k + i) as u32, t);
            }
        }
        for (at, since) in &self.blasts {
            let age = m.now.saturating_duration_since(*since).as_secs_f32().min(BLAST.as_secs_f32());
            let (at, up) = self.ground(*at).unwrap_or((*at, Vec3::Y));
            puffs.blast(at, up, age, BLAST.as_secs_f32(), items::BOMB_REACH);
        }
        // Barriers side by side, and a rope of links.
        for [a, b] in &m.view.fences {
            let (a, b) = (Vec3::from_array(*a) - Vec3::Y * 0.7, Vec3::from_array(*b) - Vec3::Y * 0.7);
            let Some(mesh) = s.things[Item::Fence as usize] else { continue };
            let turn = Quat::from_rotation_arc(Vec3::X, (b - a).normalize_or(Vec3::X));
            // One is two units wide.
            let n = (a.distance(b) / 2.4).round().clamp(1.0, 20.0);
            let size = a.distance(b) / n / 2.0;
            for i in 0..n as u32 {
                out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(Vec3::splat(size), turn, a.lerp(b, (i as f32 + 0.5) / n)), tint: [1.0; 4] });
            }
        }
        for (a, b) in &m.view.tows {
            let (Some(a), Some(b)) = (cars.get(*a), cars.get(*b)) else { continue };
            let (a, b) = (Vec3::from_array(a.position) + Vec3::Y * 0.6, Vec3::from_array(b.position) + Vec3::Y * 0.6);
            let links = (a.distance(b) / 2.0).clamp(2.0, 60.0) as u32;
            for i in 1..links {
                out.push(DynamicObject { mesh: s.cube, transform: Mat4::from_scale_rotation_translation(Vec3::splat(0.22), turn * tilt, a.lerp(b, i as f32 / links as f32)), tint: ROPE });
            }
        }
        // Six stars around the car, up and down in turn.
        for (car, _) in cars.iter().zip(&m.view.cars).filter(|(_, c)| c.surge) {
            let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            // The sky in the bonnet and in the wing.
            for (at, wide) in [(Vec3::new(0.0, 0.62, 1.35), 0.75), (Vec3::new(0.0, 0.95, -1.85), 1.5), (Vec3::new(0.0, 0.95, -0.7), 0.7)] {
                puffs.sheen(p + q * at, q * Vec3::X, wide, 0.75 + 0.25 * (4.0 * t + at.z).sin());
            }
            puffs.glitter(p, q * Vec3::Y, q * Vec3::NEG_Z, POLISHED.into_iter().map(|at| p + q * at), t);
            let Some(star) = s.things[Item::Surge as usize] else { continue };
            for i in 0..6 {
                let a = 7.0 * t + i as f32 * std::f32::consts::FRAC_PI_3;
                let at = p + q * Vec3::new(1.9 * a.cos(), 0.7 + 0.5 * (3.0 * a).sin(), 3.0 * a.sin());
                out.push(DynamicObject { mesh: star, transform: Mat4::from_scale_rotation_translation(Vec3::splat(0.4), Quat::from_rotation_y(2.0 * a), at), tint: [1.0; 4] });
            }
        }
        for v in views {
            // The car itself shines: its parts once more, a hair larger, in gold, and light that runs from the nose to the tail.
            for (car, _) in cars.iter().zip(&m.view.cars).filter(|(_, c)| c.surge) {
                let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
                for i in 0..v.len() {
                    let part = v[i];
                    let from = part.transform.w_axis.truncate() - p;
                    let [Some(cover), Some(glow)] = [&s.gold[0], &s.gold[1]].map(|g| g.get(&part.mesh).copied()) else { continue };
                    if part.tint != [1.0; 4] || from.length() > 2.5 {
                        continue;
                    }
                    let shine = (0.5 + 0.5 * (9.0 * t + from.dot(q * Vec3::Z)).sin()).powi(3);
                    let larger = |by: f32| Mat4::from_translation(p) * Mat4::from_scale(Vec3::splat(by)) * Mat4::from_translation(-p) * part.transform;
                    v.push(DynamicObject { mesh: cover, transform: larger(1.01), tint: [1.0, 0.74, 0.1, 0.98] });
                    v.push(DynamicObject { mesh: glow, transform: larger(1.014), tint: [0.74 + 0.26 * shine, 0.52 + 0.28 * shine, 0.06 + 0.2 * shine, 1.0] });
                }
            }
            v.extend_from_slice(&out);
        }
    }

    fn item_hud(&self, h: &Hud) -> Option<ItemHud> {
        let danger = self.dangers.get(h.player).copied().flatten().map(|(i, side, near)| {
            // Faster the nearer it is.
            let beat = beat(near);
            let lit = h.now.duration_since(h.began).as_secs_f32() % beat < beat * 0.6;
            ItemDanger { picture: i as usize, side, near, lit }
        });
        let mut out = ItemHud { danger, ..Default::default() };
        if let Some(hand) = self.hands.get(h.player).copied().flatten() {
            let age = h.now.saturating_duration_since(hand.since);
            if age < ROLL {
                let all: Vec<Item> = ItemSet::USUAL.iter().collect();
                let from = hand.since.saturating_duration_since(h.began).as_millis() + 3 * (age.as_millis() / ROLL_STEP.as_millis());
                (out.picture, out.size) = (Some(all[from as usize % all.len()] as usize), 0.8);
            } else {
                // Lands a little larger.
                let pop = 1.0 - ((age - ROLL).as_secs_f32() / 0.2).min(1.0);
                (out.picture, out.size) = (Some(hand.item as usize), 1.0 + 0.25 * pop);
                out.key = super::keys::in_words(&(h.key)(super::keys::Job::Item), h.tr);
                out.name = hud::own_name(hand.item).map_or_else(|| (h.tr)(hand.item.name()), String::from);
                out.hint = (hand.new && age < ROLL + HINT).then(|| (h.tr)(hand.item.about()));
            }
        }
        (out.picture.is_some() || out.danger.is_some()).then_some(out)
    }
}

/// Players of other computers are heard only faintly.
fn loud(player: usize, m: &Moment) -> f32 {
    if (m.first..m.first + m.seats).contains(&player) { 0.8 } else { 0.2 }
}

fn rows_of(triggers: &[RaceTrigger], o: &Options, faces: &Faces) -> Vec<BoxSpot> {
    rows::of_track(triggers, u32::from(o.items.checkpoints), faces)
}

/// None if not every checkpoint gives an item: which one is next depends on the player.
fn shown_boxes(o: &Options, s: &Start) -> Vec<Vec3> {
    if o.items.checkpoints > 1 {
        return Vec::new();
    }
    let (environment, blocks) = s.blocks();
    checkpoint_boxes(&environment, &blocks)
}

/// Boxes that show where an item comes from: three across a flat checkpoint, one in the middle of the others.
fn checkpoint_boxes(environment: &str, blocks: &[TrackBlock]) -> Vec<Vec3> {
    const FLAT: [&str; 4] = ["StadiumRoadMainCheckpoint", "StadiumRoadDirtCheckpoint", "StadiumPlatformCheckpoint", "StadiumGrassCheckpoint"];
    let mut out = Vec::new();
    for b in blocks.iter().filter(|b| environment == "Stadium" && b.name.contains("Checkpoint")) {
        let row: &[f32] = if FLAT.contains(&b.name.as_str()) { &[-6.0, 0.0, 6.0] } else { &[0.0] };
        let tile = Tile { field: 0, cell: b.cell, along_x: b.dir & 1 == 1, low: Element::Fire };
        out.extend(row.iter().map(|&across| Vec3::from_array(tile.point(16.0, across)) + Vec3::Y * 2.8));
    }
    out
}
