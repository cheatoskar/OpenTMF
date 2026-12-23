//! Draws the portals (experiment `portal`): the view through each one first, then the quads for the main image.

use crate::gfx::Gfx;
use crate::portal::{HALF, Portal, through};
use tmf_modes::portals::Board;
use tmf_render::{Camera, DynamicObject, PORTAL_LIT_SLOTS, PORTAL_SLOTS, PortalCamera, PortalLook, PortalQuad, PortalRim, portal_share};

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
}

/// The viewer's camera on the far side of `a`, looking out of `b`.
fn far_side(a: &Portal, b: &Portal, cam: &Camera, v: &View) -> PortalCamera {
    let m = through(a, b).matrix();
    let camera = Camera { view: cam.view * m.inverse(), proj: cam.proj, position: m.transform_point3(cam.position) };
    PortalCamera { camera, plane: b.normal.extend(-b.normal.dot(b.center) - 0.02), shrink: v.shrink, plain: v.plain }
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

/// Share of the screen of a door that leads somewhere, seen from the front; 0: no view.
fn share(d: &Door, cam: &Camera) -> f32 {
    let front = (cam.position - d.at.center).dot(d.at.normal) > LIFT;
    if d.to.is_some() && front { portal_share(cam, &d.quad()) } else { 0.0 }
}

impl Gfx {
    /// Before view `of` is drawn with `cam` ([`tmf_render::SceneRenderer::select_view`]).
    pub(crate) fn draw_portals(&mut self, of: usize, cam: &Camera, dynamic: &[DynamicObject]) {
        if !self.portals.on {
            return;
        }
        let doors = &self.portals.doors;
        let shares: Vec<f32> = doors.iter().map(|d| share(d, cam)).collect();
        let views = plan(&shares, self.portals.aims.len());
        let mut quads = Vec::with_capacity(doors.len() + 1);
        for (i, d) in doors.iter().enumerate() {
            let mut q = d.quad();
            if let (Some(v), Some(to)) = (views.iter().find(|v| v.door == i), d.to)
                && let Some(look) = self.scene.render_portal_view(of, v.slot, cam, &q, &far_side(&d.at, &to, cam, v), dynamic)
            {
                q.look = look;
            }
            quads.push(q);
        }
        if let Some(a) = self.portals.aims.get(of).copied().flatten() {
            let rim = if a.taken { PortalRim::Dashed } else { PortalRim::Plain };
            quads.push(quad(&a.at, a.color, rim, 0, PortalLook::Ring));
        }
        self.scene.set_portals(&quads);
    }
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
            let on_a = a.center + a.right * (x * HALF.x) + a.up * (y * HALF.y);
            let on_b = b.center - b.right * (x * HALF.x) + b.up * (y * HALF.y);
            assert!(ndc(&cam, on_a).distance(ndc(&far.camera, on_b)) < 1e-4);
        }
        assert!(far.plane.dot(far.camera.position.extend(1.0)) < 0.0, "the camera stands behind the exit");
        assert!(far.plane.dot((b.center + b.normal).extend(1.0)) > 0.0);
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
