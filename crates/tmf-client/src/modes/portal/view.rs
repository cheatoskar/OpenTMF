//! Draws the portals (experiment `portal`): the view through each one first, with the portals in it and the views through
//! the largest of those, then the quads for the main image.

use crate::gfx::Gfx;
use crate::modes::portal::{HALF, Portal, reaches, through};
use crate::modes::portal::sim::{Shared, lock};
use glam::{Mat4, Vec3, Vec4};
use std::ops::Range;
use tmf_modes::portals::Board;
use tmf_scene::{CarMotion, CarState};
use tmf_render::{Camera, DynamicObject, PORTAL_INNER_SLOTS, PORTAL_LIT_SLOTS, PORTAL_SLOTS, PortalCamera, PortalLook, PortalQuad, PortalRim, PortalWindow, SceneRenderer, portal_share};

/// Colours of a player's two portals. The two ends differ in lightness, so that they can be told apart without colour.
const PLAYERS: [[[f32; 3]; 2]; 8] = [
    [[0.04, 0.4, 1.0], [1.0, 0.5, 0.05]],
    [[0.5, 0.1, 1.0], [1.0, 0.85, 0.15]],
    [[0.1, 0.9, 0.3], [1.0, 0.2, 0.6]],
    [[1.0, 0.1, 0.1], [0.2, 0.95, 1.0]],
    [[0.35, 0.2, 0.9], [0.7, 1.0, 0.1]],
    [[0.05, 0.6, 0.55], [1.0, 0.7, 0.5]],
    [[0.9, 0.1, 0.9], [0.6, 1.0, 0.75]],
    [[0.7, 0.35, 0.05], [0.55, 0.8, 1.0]],
];
/// The track's own portals belong to nobody.
const NEUTRAL: [f32; 3] = [0.72, 0.74, 0.76];
/// Distance from the surface, against flicker on uneven road.
const LIFT: f32 = 0.05;
/// How far in front of the other portal its view begins.
const CLIP: f32 = 0.02;
/// The oval is a little larger than the opening a car fits through, so that no car goes through its rim.
const OVAL: f32 = 1.1;
/// Share of the screen below which a portal is a few pixels and shows no view (40 x 40 at 2560 x 1440).
const MIN_SHARE: f32 = 0.0004;
/// Below this share (260 x 140) a view goes without shadow maps of its own.
const LIT_SHARE: f32 = 0.01;
/// Views drawn for each player by the number of players on the screen, and how many of them have shadow maps.
const VIEWS: [(usize, usize); 4] = [(PORTAL_SLOTS, PORTAL_LIT_SLOTS), (5, 2), (4, 1), (4, 1)];
/// Pixels of all views together, in screens of the player. More only comes up when large portals stand behind each other.
const BUDGET: f32 = 1.25;
/// Views inside of views drawn for each player, by the number of players on the screen. The portals in those are closed.
const INNER: [usize; 4] = [PORTAL_INNER_SLOTS, 2, 1, 1];
/// Share of the screen below which a portal in a view shows none (80 x 45 at 2560 x 1440).
const MIN_INNER: f32 = 0.001;
/// From this share on (720 x 405) half the resolution does.
const COARSE_INNER: f32 = 0.08;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Door {
    pub at: Portal,
    pub to: Option<Portal>,
    pub color: [f32; 3],
    pub rim: PortalRim,
    /// Number of the player or of the track's pair, so that nobody has to go by the colour alone.
    pub marks: u8,
}

/// Colours and marks of a player. After eight the colours repeat with other marks.
pub fn player_look(owner: u8) -> ([[f32; 3]; 2], u8) {
    let (k, n) = (usize::from(owner), PLAYERS.len());
    (PLAYERS[(k + k / n) % n], (k % n) as u8 + 1)
}

pub fn doors(b: &Board) -> Vec<Door> {
    let mut out = Vec::new();
    let several = b.placed().count() + b.fixed().len() > 1;
    for (owner, pair) in b.placed() {
        let (colors, marks) = player_look(owner);
        let pair = pair.map(|g| g.map(Portal::from));
        for (i, rim) in [PortalRim::Plain, PortalRim::Double].into_iter().enumerate() {
            out.extend(pair[i].map(|at| Door { at, to: pair[1 - i], color: colors[i], rim, marks: if several { marks } else { 0 } }));
        }
    }
    for (i, pair) in b.fixed().iter().enumerate() {
        let ([a, b], marks) = (pair.map(Portal::from), if several { (i % 8) as u8 + 1 } else { 0 });
        let door = |at, to| Door { at, to: Some(to), color: NEUTRAL, rim: PortalRim::Plain, marks };
        out.extend([door(a, b), door(b, a)]);
    }
    out
}

/// Where a player's next portal would go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    pub at: Portal,
    pub color: [f32; 3],
    /// Another portal is in the way of both.
    pub taken: bool,
}

/// What the coming frame shows of the portals; the default draws nothing.
#[derive(Default)]
pub struct PortalFrame {
    pub on: bool,
    pub doors: Vec<Door>,
    /// Those of recorded runs: drawn faintly, and nothing goes through them.
    pub past: Vec<Door>,
    /// By view.
    pub aims: Vec<Option<Aim>>,
}

fn quad(p: &Portal, color: [f32; 3], rim: PortalRim, marks: u8, look: PortalLook) -> PortalQuad {
    PortalQuad { center: p.center + p.normal * LIFT, right: p.right, up: p.up, half: HALF * OVAL, color, rim, marks, look }
}

impl Door {
    fn quad(&self) -> PortalQuad {
        quad(&self.at, self.color, self.rim, self.marks, PortalLook::Closed)
    }

    fn faint(&self) -> PortalQuad {
        PortalQuad { look: PortalLook::Faint, ..self.quad() }
    }
}

/// The viewer's camera on the far side of `a`, looking out of `b`. What it shows first is where the quad of `a` hangs, or
/// a car in it would have a gap between its halves.
fn far_side(a: &Portal, b: &Portal, cam: &Camera, v: &View) -> PortalCamera {
    let m = Mat4::from_translation(b.normal * (LIFT + CLIP)) * through(a, b).matrix();
    let camera = Camera { view: cam.view * m.inverse(), proj: cam.proj, position: m.transform_point3(cam.position) };
    PortalCamera { camera, plane: b.normal.extend(-b.normal.dot(b.center) - CLIP), shrink: v.shrink, plain: v.plain }
}

/// The doors as seen out of `exit`, behind them those of `past` and where the viewer aims. The exit itself, and what else does
/// not rise above its surface, is not in the picture: it would hang right in front of the camera.
fn seen_out_of(exit: &Portal, doors: &[Door], past: &[Door], aim: Option<PortalQuad>) -> Vec<PortalQuad> {
    let plane = front_of(exit);
    let rises = |q: &PortalQuad| [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)].iter().any(|(x, y)| plane.dot((q.center + q.right * (q.half.x * x) + q.up * (q.half.y * y)).extend(1.0)) > 2.0 * LIFT);
    doors.iter().map(Door::quad).chain(past.iter().map(Door::faint)).chain(aim).map(|q| PortalQuad { look: if rises(&q) { q.look } else { PortalLook::Unseen }, ..q }).collect()
}

/// Entries of a view's objects and the plane they are drawn in front of ([`tmf_render::SceneRenderer::set_cuts`]).
pub type Cuts = Vec<(Range<usize>, Vec4)>;

fn front_of(p: &Portal) -> Vec4 {
    p.normal.extend(-p.normal.dot(p.center))
}

fn ways(portals: &Shared) -> Vec<(Portal, Portal)> {
    lock(portals).pairs().map(|p| p.map(Portal::from)).flat_map(|[a, b]| [(a, b), (b, a)]).collect()
}

/// The pair `car` stands in, the portal on its side first.
pub fn stands_in(portals: &Shared, car: &CarState) -> Option<(Portal, Portal)> {
    reaches(ways(portals), &CarMotion { position: car.position, rotation: car.rotation, ..Default::default() })
}

/// `eye` is less than `far` from `at`, through a portal if need be.
pub fn near(portals: &Shared, eye: Vec3, at: Vec3, far: f32) -> bool {
    eye.distance(at) < far || ways(portals).iter().any(|(a, b)| through(a, b).point(eye).distance(at) < far)
}

/// `out[first..]` is (a part of) `car`: if that stands in a portal, what is through it is drawn on the other side.
pub fn draw_halves(portals: &Shared, car: &CarState, first: usize, out: &mut Vec<DynamicObject>, cuts: &mut Cuts) {
    let Some((a, b)) = stands_in(portals, car) else { return };
    let (m, end) = (through(&a, &b).matrix(), out.len());
    out.extend_from_within(first..);
    for o in &mut out[end..] {
        o.transform = m * o.transform;
    }
    cuts.extend([(first..end, front_of(&a)), (end..out.len(), front_of(&b))]);
}

/// How a door's view is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    door: usize,
    slot: usize,
    shrink: u32,
    plain: bool,
}

/// Which doors show a view, by the share of the screen they take: all that can be made out, up to the number for this
/// many `players` on the screen, the largest first. If they are too many pixels together, the smaller ones get coarser
/// before anything else happens.
fn plan(shares: &[f32], players: usize) -> Vec<View> {
    let (most, lit) = VIEWS[players.clamp(1, VIEWS.len()) - 1];
    let mut all: Vec<usize> = (0..shares.len()).filter(|i| shares[*i] >= MIN_SHARE).collect();
    all.sort_by(|a, b| shares[*b].total_cmp(&shares[*a]));
    all.truncate(most);
    let mut shrink = vec![1u32; all.len()];
    let pixels = |shrink: &[u32]| all.iter().zip(shrink).map(|(i, s)| shares[*i] / (s * s) as f32).sum::<f32>();
    for coarser in [2, 4] {
        for k in (0..all.len()).rev() {
            if pixels(&shrink) > BUDGET {
                shrink[k] = coarser;
            }
        }
    }
    let mut views: Vec<View> = all
        .iter()
        .enumerate()
        .map(|(k, i)| View { door: *i, slot: 0, shrink: shrink[k], plain: k >= lit || shares[*i] < LIT_SHARE })
        .collect();
    // By door, so that a door keeps its slot and what is cached there while the choice stays the same.
    views.sort_by_key(|v| v.door);
    let mut next = [0, PORTAL_LIT_SLOTS];
    for v in &mut views {
        let n = &mut next[usize::from(v.plain)];
        // More than the slots without shadows: those for shadows can do without.
        if v.plain && *n >= PORTAL_SLOTS {
            v.slot = next[0];
            next[0] += 1;
        } else {
            v.slot = *n;
            *n += 1;
        }
    }
    views
}

/// A view inside of the view `outer`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Inner {
    outer: usize,
    view: View,
}

/// Which doors in views show a view themselves, by `(view, door, share of the screen)`: the largest.
fn plan_inner(mut seen: Vec<(usize, usize, f32)>, players: usize) -> Vec<Inner> {
    seen.retain(|s| s.2 >= MIN_INNER);
    seen.sort_by(|a, b| b.2.total_cmp(&a.2));
    seen.truncate(INNER[players.clamp(1, INNER.len()) - 1]);
    seen.sort_by_key(|s| (s.0, s.1));
    let view = |k, door, share| View { door, slot: PORTAL_SLOTS + k, shrink: if share >= COARSE_INNER { 2 } else { 1 }, plain: true };
    seen.iter().enumerate().map(|(k, &(outer, door, share))| Inner { outer, view: view(k, door, share) }).collect()
}

fn leads_on(d: &Door, eye: Vec3) -> bool {
    d.to.is_some() && (eye - d.at.center).dot(d.at.normal) > LIFT
}

/// Share of the screen of a door that leads somewhere, seen from the front; 0: no view.
fn share(d: &Door, cam: &Camera) -> f32 {
    if leads_on(d, cam.position) { portal_share(cam, &d.quad()) } else { 0.0 }
}

impl Gfx {
    /// Before view `of` is drawn with `cam` ([`tmf_render::SceneRenderer::select_view`]).
    pub(crate) fn draw_portals(&mut self, of: usize, cam: &Camera, dynamic: &[DynamicObject]) {
        draw(&mut self.scene, &self.portals, of, cam, dynamic);
    }
}

pub(crate) fn draw(scene: &mut SceneRenderer, portals: &PortalFrame, of: usize, cam: &Camera, dynamic: &[DynamicObject]) {
    if !portals.on {
        // Those of the race before.
        scene.set_portals(&[]);
        return;
    }
    let doors = &portals.doors;
    let shares: Vec<f32> = doors.iter().map(|d| share(d, cam)).collect();
    let views = plan(&shares, portals.aims.len());
    let aim = portals.aims.get(of).copied().flatten().map(|a| quad(&a.at, a.color, if a.taken { PortalRim::Dashed } else { PortalRim::Plain }, 0, PortalLook::Ring));
    let window = scene.portal_window(cam);
    let mut quads: Vec<PortalQuad> = doors.iter().map(Door::quad).collect();
    // What each view shows: its image, the way there and the doors in it.
    let mut shown: Vec<(View, PortalCamera, PortalWindow, Vec<PortalQuad>)> = Vec::with_capacity(views.len());
    for v in views {
        let Some(to) = doors[v.door].to else { continue };
        let far = far_side(&doors[v.door].at, &to, cam, &v);
        if let Some(w) = window.behind(&quads[v.door], &far) {
            shown.push((v, far, w, seen_out_of(&to, doors, &portals.past, aim)));
        }
    }
    let mut seen = Vec::new();
    for (k, (_, _, w, inside)) in shown.iter().enumerate() {
        let there = doors.iter().zip(inside).enumerate().filter(|(_, (d, q))| q.look != PortalLook::Unseen && leads_on(d, w.camera.position));
        seen.extend(there.map(|(i, (_, q))| (k, i, w.share(q))));
    }
    let inner = plan_inner(seen, portals.aims.len());
    for (k, (v, far, w, mut inside)) in shown.into_iter().enumerate() {
        for Inner { view, .. } in inner.iter().filter(|i| i.outer == k) {
            let Some(to) = doors[view.door].to else { continue };
            let farther = far_side(&doors[view.door].at, &to, &far.camera, view);
            if let Some(look) = scene.render_portal_view(of, view.slot, &w, &inside[view.door], &farther, &seen_out_of(&to, doors, &portals.past, aim), dynamic) {
                inside[view.door].look = look;
            }
        }
        if let Some(look) = scene.render_portal_view(of, v.slot, &window, &quads[v.door], &far, &inside, dynamic) {
            quads[v.door].look = look;
        }
    }
    quads.extend(portals.past.iter().map(Door::faint));
    quads.extend(aim);
    scene.set_portals(&quads);
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use tmf_modes::portals::Change;
    use glam::camera::rh::{proj::directx::perspective, view::look_to_mat4};

    fn camera(position: Vec3, dir: Vec3) -> Camera {
        Camera { view: look_to_mat4(position, dir, Vec3::Y), proj: perspective(1.3, 1.6, 0.2, 30_000.0), position }
    }

    #[test]
    fn the_edge_of_one_portal_meets_the_edge_of_the_other_on_the_screen() {
        let a = Portal::new(Vec3::new(0.0, 2.5, 50.0), Vec3::NEG_Z, Vec3::Y);
        let b = Portal::new(Vec3::new(40.0, 7.0, -3.0), Vec3::X, Vec3::Y);
        let cam = camera(Vec3::new(1.0, 2.0, 35.0), Vec3::new(0.1, 0.0, 1.0).normalize());
        let far = far_side(&a, &b, &cam, &View { door: 0, slot: 0, shrink: 1, plain: false });
        let ndc = |c: &Camera, p: Vec3| (c.proj * c.view).project_point3(p);
        for (x, y) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (0.3, 0.2)] {
            let on_a = a.center + a.right * (x * HALF.x) + a.up * (y * HALF.y) + a.normal * LIFT;
            let on_b = b.center - b.right * (x * HALF.x) + b.up * (y * HALF.y) + b.normal * CLIP;
            assert!(ndc(&cam, on_a).distance(ndc(&far.camera, on_b)) < 1e-4);
        }
        assert!(far.plane.dot(far.camera.position.extend(1.0)) < 0.0, "the camera stands behind the exit");
        assert!(far.plane.dot((b.center + b.normal).extend(1.0)) > 0.0);
    }

    #[test]
    fn a_car_in_a_portal_is_drawn_in_two_halves() {
        let (a, b) = (Portal::new(Vec3::new(0.0, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y), Portal::new(Vec3::new(40.0, HALF.y, 0.0), Vec3::X, Vec3::Y));
        let board = Shared::default();
        *lock(&board) = Board::new(vec![[a.gate(), b.gate()]]);
        let mut car = CarState { position: [0.0, 0.0, 49.0], rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let part = |p: Vec3| DynamicObject { mesh: tmf_render::DynamicMeshId(0), transform: glam::Mat4::from_translation(p), tint: [1.0; 4] };
        let (mut out, mut cuts) = (vec![part(Vec3::ZERO), part(Vec3::new(0.0, 1.0, 48.0)), part(Vec3::new(0.0, 1.0, 51.0))], Cuts::new());
        draw_halves(&board, &car, 1, &mut out, &mut cuts);
        assert_eq!((out.len(), &cuts[0].0, &cuts[1].0), (5, &(1..3), &(3..5)));
        let before = |i: usize| cuts.iter().find(|(r, _)| r.contains(&i)).map(|(_, p)| p.dot(out[i].transform.w_axis) > 0.0);
        assert_eq!([0, 1, 2, 3, 4].map(before), [None, Some(true), Some(false), Some(false), Some(true)]);
        assert!(out[4].transform.w_axis.truncate().distance(Vec3::new(41.0, 1.0, 0.0)) < 1e-3);
        assert!(near(&board, Vec3::new(41.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 49.0), 3.0) && !near(&board, Vec3::ZERO, Vec3::new(0.0, 1.0, 49.0), 3.0));
        car.position = [0.0, 0.0, 40.0];
        draw_halves(&board, &car, 1, &mut out, &mut cuts);
        assert_eq!((out.len(), cuts.len()), (5, 2));
    }

    #[test]
    fn every_player_has_an_own_pair_and_the_track_a_neutral_one() {
        let at = |z: f32| Portal::new(Vec3::new(0.0, 2.5, z), Vec3::NEG_Z, Vec3::Y);
        let mut b = Board::default();
        for (tick, (owner, slot)) in (1..).zip([(0, 0), (0, 1), (1, 0)]) {
            b.apply(&Change { owner, slot, tick, gate: Some(at(10.0 * tick as f32).gate()) }, None);
        }
        let d = doors(&b);
        assert_eq!(d.iter().map(|d| (d.marks, d.rim, d.to)).collect::<Vec<_>>(), [(1, PortalRim::Plain, Some(at(20.0))), (1, PortalRim::Double, Some(at(10.0))), (2, PortalRim::Plain, None)]);
        assert!(d[0].color != d[1].color && d[1].color != d[2].color);
        let fixed = doors(&Board::new(vec![[at(1.0).gate(), at(2.0).gate()], [at(3.0).gate(), at(4.0).gate()]]));
        assert!(fixed.iter().all(|d| d.color == NEUTRAL && d.to.is_some()));
        assert_eq!(fixed.iter().map(|d| d.marks).collect::<Vec<_>>(), [1, 1, 2, 2]);
    }

    #[test]
    fn no_two_players_look_alike() {
        let looks: Vec<_> = (0..tmf_modes::portals::MAX_OWNERS as u8).map(player_look).collect();
        for (i, a) in looks.iter().enumerate() {
            assert!((1..=8).contains(&a.1) && looks[..i].iter().all(|b| a != b));
        }
        // Lightness alone (Rec. 709 weights, linear) tells the two ends of a pair apart.
        let light = |c: [f32; 3]| c.iter().zip([0.2126, 0.7152, 0.0722]).map(|(v, k)| v.powf(2.2) * k).sum::<f32>().cbrt();
        for [a, b] in PLAYERS {
            assert!((light(a) - light(b)).abs() > 0.15, "{a:?} {b:?}");
        }
    }

    #[test]
    fn everything_large_enough_shows_a_view() {
        let v = plan(&[0.02, 0.0, 0.1, 0.0003, 0.005], 1);
        assert_eq!(v.iter().map(|v| (v.door, v.slot, v.shrink, v.plain)).collect::<Vec<_>>(), [(0, 0, 1, false), (2, 1, 1, false), (4, 3, 1, true)]);
        assert_eq!(plan(&[0.05; 4], 2).len(), 4, "two players' portals for each of two");
        for players in 0..6 {
            let v = plan(&[0.001; 64], players);
            let mut slots: Vec<_> = v.iter().map(|v| v.slot).collect();
            slots.sort_unstable();
            slots.dedup();
            assert_eq!(slots.len(), v.len(), "no slot twice");
            assert!(v.iter().all(|v| v.slot < PORTAL_SLOTS && v.plain));
        }
    }

    #[test]
    fn small_ones_get_coarser_first_and_none_is_closed_for_its_pixels() {
        assert_eq!(plan(&[1.0], 1)[0].shrink, 1, "right in front of it nothing is lost");
        let v = plan(&[0.9, 0.3, 0.4], 1);
        assert_eq!(v.iter().map(|v| v.shrink).collect::<Vec<_>>(), [1, 2, 2]);
        let v = plan(&[1.0; 8], 1);
        assert!(v.len() == 8 && v.iter().map(|v| 1.0 / (v.shrink * v.shrink) as f32).sum::<f32>() <= BUDGET + 0.25);
    }

    #[test]
    fn the_exit_is_not_in_its_own_picture_but_the_portal_opposite_is() {
        let door = |at, to| Door { at, to: Some(to), color: NEUTRAL, rim: PortalRim::Plain, marks: 0 };
        let a = Portal::new(Vec3::new(0.0, 2.5, 0.0), Vec3::Z, Vec3::Y);
        let b = Portal::new(Vec3::new(0.0, 2.5, 30.0), Vec3::NEG_Z, Vec3::Y);
        let beside = Portal::new(b.center + Vec3::X * 6.0, b.normal, Vec3::Y);
        let floor = Portal::new(Vec3::new(0.0, 0.0, 15.0), Vec3::Y, Vec3::Z);
        let looks: Vec<_> = seen_out_of(&b, &[door(a, b), door(b, a), door(beside, a), door(floor, a)], &[door(floor, a), door(b, a)], None).iter().map(|q| q.look).collect();
        assert_eq!(looks, [PortalLook::Closed, PortalLook::Unseen, PortalLook::Unseen, PortalLook::Closed, PortalLook::Faint, PortalLook::Unseen]);
        // The second time through, the camera is as far behind again.
        let cam = camera(Vec3::new(0.0, 2.5, 10.0), Vec3::NEG_Z);
        let v = View { door: 0, slot: 0, shrink: 1, plain: true };
        let once = far_side(&a, &b, &cam, &v).camera;
        let twice = far_side(&a, &b, &once, &v).camera;
        assert!((once.position.z - 40.0).abs() < 0.1 && (twice.position.z - 70.0).abs() < 0.2, "{} {}", once.position, twice.position);
        assert!(leads_on(&door(a, b), once.position) && !leads_on(&door(b, a), once.position));
    }

    #[test]
    fn the_largest_portals_in_views_show_views() {
        let all = vec![(0, 1, 0.02), (0, 2, 0.0005), (1, 0, 0.2), (1, 1, 0.005), (2, 3, 0.01), (2, 0, 0.004)];
        let picks = |players| plan_inner(all.clone(), players).iter().map(|i| (i.outer, i.view.door, i.view.slot - PORTAL_SLOTS, i.view.shrink)).collect::<Vec<_>>();
        assert_eq!(picks(1), [(0, 1, 0, 1), (1, 0, 1, 2), (1, 1, 2, 1), (2, 3, 3, 1)]);
        assert_eq!(picks(2), [(0, 1, 0, 1), (1, 0, 1, 2)]);
        assert_eq!((picks(4).len(), plan_inner(Vec::new(), 1).len()), (1, 0));
    }

    #[test]
    fn a_portal_behind_the_viewer_or_seen_from_behind_costs_no_view() {
        let at = Portal::new(Vec3::new(0.0, 2.5, 50.0), Vec3::NEG_Z, Vec3::Y);
        let d = Door { at, to: Some(at), color: NEUTRAL, rim: PortalRim::Plain, marks: 1 };
        let seen = |d: &Door, z: f32, dir: Vec3| share(d, &camera(Vec3::new(0.0, 2.0, z), dir)) >= MIN_SHARE;
        assert!(seen(&d, 30.0, Vec3::Z));
        assert!(!seen(&d, 30.0, Vec3::NEG_Z));
        assert!(!seen(&d, 60.0, Vec3::NEG_Z));
        assert!(!seen(&d, -450.0, Vec3::Z));
        assert!(!seen(&Door { to: None, ..d }, 30.0, Vec3::Z));
    }
}
