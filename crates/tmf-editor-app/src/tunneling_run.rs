//! What the editor does for the tunnels (`tunneling.rs`): clicks, handles, and the blocks of the track that give way.

use glam::{Mat4, Vec3};
use tmf_editor::catalog::WaypointType;
use tmf_track3d::pieces::tunnel::Tube;
use tmf_track3d::pieces::{GameBlock, Pose};

use crate::pieces::OwnBlocks;
use crate::tunneling::{Act, Mark, Near, Spot, Stage, Whole, Work};
use crate::{App, blockmesh};

/// A handle is hit so far beside it (pixels).
const REACH: f32 = 16.0;
const DRAG: f32 = 4.0;
/// The even side of a block counts so far (m) before what is really there.
const NEAR: f32 = 4.0;
/// How far away the blocks may be that a straight tunnel looks for.
const FAR: f32 = 1000.0;

/// Where a line of sight comes into a box, and how that side looks.
fn side(from: Vec3, d: Vec3, (to, lo, hi): &(Mat4, Vec3, Vec3)) -> Option<(Vec3, Vec3)> {
    let back = to.inverse();
    let (p, d) = (back.transform_point3(from), back.transform_vector3(d));
    let (mut enter, mut leave, mut axis) = (f32::MIN, f32::MAX, 0);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if p[k] < lo[k] || p[k] > hi[k] {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo[k] - p[k]) / d[k], (hi[k] - p[k]) / d[k]);
        if a.min(b) > enter {
            (enter, axis) = (a.min(b), k);
        }
        leave = leave.min(a.max(b));
    }
    let mut n = Vec3::ZERO;
    n[axis] = -d[axis].signum();
    (enter > 0.0 && enter < leave).then(|| (to.transform_point3(p + d * enter), to.transform_vector3(n).normalize_or(Vec3::Y)))
}

impl App {
    /// Buttons of the panel that need more than the own blocks.
    pub(crate) fn tunnel_act(&mut self, act: Act) {
        let revision = self.state.revision;
        let (Some(o), Some(p)) = (self.pieces.as_mut(), &self.placing) else { return };
        o.tunnel_act(act, revision);
        if act == Act::Straight {
            o.tunnel_straight(|o, from, d| o.next_surface(from, d, FAR, &p.placer.world));
        }
        o.generation += 1;
    }

    /// The surface under the pointer, and whether it is one of a block that can be cut.
    fn tunnel_spot(&self) -> Option<Spot> {
        let (o, p) = (self.pieces.as_ref()?, self.placing.as_ref()?);
        let mut h = o.hit?;
        let open = match o.over {
            Some(i) => o.pieces.list.get(i).and_then(|i| o.pieces.models.get(i.model)).is_none_or(|m| m.block().is_none() && m.bore().is_none()),
            None => self.block_there(h.point - h.normal * 0.3).is_none_or(|i| !self.can_be_cut(i)),
        };
        // Struts, rails and ribs of a side are no walls: its even side is meant.
        if !open
            && let Some((point, normal)) = self.pieces_ray().zip(self.tunnel_box(h.point - h.normal * 0.3)).and_then(|((from, d), b)| side(from, d, &b))
            && (point - h.point).dot(normal) < NEAR
        {
            (h.point, h.normal) = (point, normal);
        }
        let ground = p.placer.world.ground(h.point + h.normal.with_y(0.0) * 1.5, 0.5, 60.0).map(|g| g.point.y);
        // Upright things without a block to cut are walls all the same: the tunnel begins before them.
        Some(Spot { point: h.point, normal: h.normal, open: open && h.normal.y > 0.7, ground })
    }

    /// Around the block under the pointer: where it stands, and its corners there.
    fn tunnel_box(&self, inside: Vec3) -> Option<(Mat4, Vec3, Vec3)> {
        let o = self.pieces.as_ref()?;
        if let Some(i) = o.over {
            let p = o.pieces.list.get(i)?;
            let s = o.shapes().get(p.model)?;
            return Some((p.pose.matrix(), s.lo, s.hi));
        }
        let b = &self.state.map.blocks()[self.block_there(inside)?];
        let blockmesh::State::Ready(m) = self.meshes.get(&blockmesh::Key::of(b)) else { return None };
        let points = m.parts.iter().flat_map(|p| p.mesh.vertices.iter().map(|v| p.local.transform_point3(Vec3::from_array(v.position))));
        let (lo, hi) = points.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
        Some((blockmesh::block_transform(&self.state.cat, b, &self.state.map.grid)?, lo, hi))
    }

    fn block_there(&self, p: Vec3) -> Option<usize> {
        let g = &self.state.map.grid;
        let size = Vec3::new(g.square_size, g.square_height, g.square_size);
        self.state.block_at((p / size).floor().as_ivec3().to_array())
    }

    fn can_be_cut(&self, i: usize) -> bool {
        let b = &self.state.map.blocks()[i];
        self.state.cat.get(&b.name).is_some_and(|i| i.waypoint == WaypointType::None && !i.is_terrain() && !i.is_clip()) && !b.is_free()
    }

    /// Before the interface of the frame, after the pointer was looked at.
    pub(crate) fn tunnel_frame(&mut self) {
        let (ray, mouse) = (self.pieces_ray(), self.mouse_px);
        let revision = self.state.revision;
        let ahead = self.cam.target - self.cam.eye();
        let spot = self.tunnel_spot();
        let Some(o) = self.pieces.as_mut() else { return };
        let list = &o.pieces.list;
        if o.tunnel().is_some_and(|w| w.was.1 != revision || w.was.0 != *list) {
            o.cut_escape();
        }
        let Some(w) = o.tunnel_mut() else { return };
        match (w.stage, &spot) {
            (Stage::Start, None) => w.plan.nodes.clear(),
            (Stage::Start, Some(s)) => {
                w.plan.nodes.clear();
                w.put_end(0, s, ahead);
            }
            (Stage::End, None) => w.plan.nodes.truncate(1),
            (Stage::End, Some(s)) => {
                let from = w.plan.nodes[0].at;
                w.put_end(1, s, s.point - from);
                // Nothing to lead to yet.
                if (w.plan.nodes[1].at - from).length() < 1.0 {
                    w.plan.nodes.truncate(1);
                }
            }
            (Stage::Edit, s) => {
                // Only a drag moves a point, not the click that chooses it.
                if w.pressed.zip(mouse).is_some_and(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) > DRAG) {
                    w.pressed = None;
                }
                if let Some(r) = ray.filter(|_| w.pressed.is_none()) {
                    w.drag(s.as_ref(), r);
                }
            }
        }
        if w.poll() {
            o.generation += 1;
        }
        if o.tunnel().is_some_and(Work::due) {
            self.tunnel_start();
        }
        self.tunnel_marks();
    }

    /// Gives the thread the newest numbers and what stands near them.
    fn tunnel_start(&mut self) {
        let Some(w) = self.pieces.as_ref().and_then(OwnBlocks::tunnel) else { return };
        let (from, st) = (w.plan.pose().position, &self.state);
        let points: Vec<Vec3> = w.plan.way().and_then(|w| Tube::of(&w)).map_or(Vec::new(), |t| t.lines().into_iter().flat_map(|l| [l.0 + from, l.1 + from]).collect());
        let lo = points.iter().copied().fold(Vec3::INFINITY, Vec3::min);
        let hi = points.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
        let grid = &st.map.grid;
        let cell = Vec3::new(grid.square_size, grid.square_height, grid.square_size);
        let (mut near, mut others): (Vec<Near>, Vec<Whole>) = (Vec::new(), Vec::new());
        for (number, b) in st.map.blocks().iter().enumerate() {
            let Some(info) = st.cat.get(&b.name).filter(|i| !i.is_clip() && !i.is_terrain()) else { continue };
            let Some(to) = blockmesh::block_transform(&st.cat, b, grid) else { continue };
            let size = info.size(b.is_ground());
            let size = Vec3::from_array(size.map(|v| v as f32)) * cell;
            let ends = [Vec3::ZERO, size].map(|p| to.transform_point3(p));
            // Some reach out of their cells, up above all.
            let (a, z) = (ends[0].min(ends[1]) - cell, ends[0].max(ends[1]) + cell * Vec3::new(1.0, 8.0, 1.0));
            if !(a.cmple(hi).all() && z.cmpge(lo).all()) {
                continue;
            }
            if self.can_be_cut(number) {
                near.push(Near { number, block: GameBlock { environment: self.env.clone(), name: b.name.clone(), variant: b.variant(), ground: b.is_ground() }, to });
            } else {
                let (_, rotation, position) = to.to_scale_rotation_translation();
                others.push((Pose { position, rotation, scale: 1.0 }, Vec3::ZERO.min(size), size.max(Vec3::ZERO)));
            }
        }
        if let Some(w) = self.pieces.as_mut().and_then(OwnBlocks::tunnel_mut) {
            w.start(near, others);
        }
    }

    /// Handles and way as the panel paints them over the picture: the blocks would hide them.
    fn tunnel_marks(&mut self) {
        let Some(w) = self.pieces.as_ref().and_then(OwnBlocks::tunnel) else { return };
        let marks = w.handles().into_iter().filter_map(|(node, grip, at)| Some(Mark { node, grip, at: self.on_screen(at)? })).collect();
        let lines = w.path().into_iter().filter_map(|(a, b)| Some([self.on_screen(a)?, self.on_screen(b)?])).collect();
        if let Some(w) = self.pieces.as_mut().and_then(OwnBlocks::tunnel_mut) {
            (w.marks, w.lines) = (marks, lines);
        }
    }

    /// The left button over the picture; `true`: it was for the tool.
    pub(crate) fn tunnel_click(&mut self, down: bool) -> bool {
        let ray = self.pieces_ray();
        let mouse = self.mouse_px;
        let Some(o) = self.pieces.as_mut().filter(|o| o.tunnel().is_some()) else { return false };
        if !down {
            if let Some(w) = o.tunnel_mut() {
                w.moving = None;
            }
            // Its end is also the end of a camera drag.
            return false;
        }
        if let Some(p) = &self.placing {
            o.point(ray, &p.placer.world);
        }
        // The point under the pointer now, not the one of the last frame.
        self.tunnel_frame();
        let Some(w) = self.pieces.as_mut().and_then(OwnBlocks::tunnel_mut) else { return true };
        match w.stage {
            Stage::Start if w.plan.nodes.len() == 1 => w.stage = Stage::End,
            Stage::End if w.plan.nodes.len() == 2 => (w.stage, w.node) = (Stage::Edit, 1),
            Stage::Edit => {
                let Some(mouse) = mouse else { return true };
                let far = |m: &Mark| (m.at[0] - mouse[0]).hypot(m.at[1] - mouse[1]);
                let near = w.marks.iter().filter(|m| far(m) < REACH).min_by(|a, b| far(a).total_cmp(&far(b))).copied();
                if let Some(m) = near {
                    (w.node, w.moving, w.pressed) = (m.node, Some(m.grip), Some(mouse));
                }
            }
            _ => {}
        }
        true
    }

    /// Cuts what is shown. The blocks of the track go and the free ones come: one step for the player.
    pub(crate) fn tunnel_finish(&mut self) {
        self.note_steps();
        let Some(o) = self.pieces.as_mut() else { return };
        let Some(mut track) = o.tunnel_done() else { return };
        self.state.hidden.clear();
        if track.is_empty() {
            return;
        }
        self.note_steps();
        self.state.checkpoint();
        track.sort_unstable();
        track.iter().rev().for_each(|i| _ = self.state.map.remove(*i));
        self.state.changed();
        self.note_steps();
        self.order.join();
    }

    /// For the script commands.
    pub(crate) fn tunnel_wait(&mut self, longest: std::time::Duration) -> Result<(), String> {
        let end = std::time::Instant::now() + longest;
        while std::time::Instant::now() < end {
            self.tunnel_frame();
            let Some(w) = self.pieces.as_ref().and_then(OwnBlocks::tunnel) else { return Err("no tunnel is being made".into()) };
            if let Some(p) = w.problem.as_ref().filter(|p| p.0 == w.plan) {
                return Err(format!("{:?}", p.1));
            }
            if w.ready() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err("no preview".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_sight_meets_the_side_of_a_turned_box() {
        let to = Mat4::from_translation(Vec3::new(100.0, 8.0, 50.0)) * Mat4::from_rotation_y(90f32.to_radians());
        let b = (to, Vec3::new(-16.0, 0.0, -16.0), Vec3::new(16.0, 8.0, 16.0));
        let (p, n) = side(Vec3::new(100.0, 12.0, 0.0), Vec3::Z, &b).unwrap();
        assert!((p - Vec3::new(100.0, 12.0, 34.0)).length() < 1e-3 && (n - Vec3::NEG_Z).length() < 1e-4, "{p} {n}");
        let (_, n) = side(Vec3::new(100.0, 50.0, 50.0), Vec3::new(0.0, -1.0, 0.1).normalize(), &b).unwrap();
        assert!((n - Vec3::Y).length() < 1e-4);
        assert!(side(Vec3::new(0.0, 50.0, 50.0), Vec3::Z, &b).is_none());
    }
}
