//! The tool that drives a tunnel through the blocks of the track (`tmf_track3d::pieces::dig`), part of the own blocks. The
//! player clicks where it goes in and where it comes out, then moves its points by their handles or by numbers. A thread
//! cuts, always for the newest numbers, and what it made is shown in the place of the blocks. Input and picture are in
//! `tunneling_run.rs`, the panel is in `tunneling_ui.rs`.

use std::sync::{Arc, mpsc};

use glam::{Mat4, Vec3};
use tmf_modes::doorway::{ANY_CAR, MOST_ROOM, Opens};
use tmf_modes::objects::GateKind;
use tmf_modes::rule::{Rule, Stay};
use tmf_place::Text;
use tmf_track3d::pieces::cut::Form;
use tmf_track3d::pieces::doors::{self, OwnGate, Seat, suggested};
use tmf_track3d::pieces::tunnel::{MAX_NODES, Node, Tube, Way};
use tmf_track3d::pieces::{GameBlock, Ground, Kind, ModelFile, Piece, Pieces, Pose, Refusal, Shape, build, dig};

use crate::cutting::Cutting;
use crate::pieces::{Axis, OwnBlocks, told};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Takes the tool, or lays it down.
    Tool,
    /// Changes the tunnel the chosen piece belongs to.
    Change,
    /// Takes it off the track; the blocks are whole again.
    Close,
    Form(Form),
    /// Straight on from its beginning to where the blocks end.
    Straight,
    Point(usize),
    /// Another point behind the chosen one; takes the chosen one away.
    More,
    Less,
    /// The gate at its beginning (0) or its end (1).
    Gate(usize, Option<GateKind>),
}

/// What the player chose, in metres of the world.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub form: Form,
    pub width: f32,
    pub height: f32,
    pub round: f32,
    /// The middle of its foot at every point.
    pub nodes: Vec<Node>,
    /// How the walls look it begins and ends in; `None`: the leads stay as they are.
    pub walls: [Option<Vec3>; 2],
    pub leads: [f32; 2],
    pub gates: [Option<OwnGate>; 2],
}

impl Default for Plan {
    fn default() -> Plan {
        Plan { form: Form::Square, width: 12.0, height: 6.0, round: 1.0, nodes: Vec::new(), walls: [None; 2], leads: [1.0; 2], gates: [None; 2] }
    }
}

/// So low over the ground (m) a tunnel begins on it.
const LOW: f32 = 1.5;
/// Above the lawn, which also lies under free blocks.
const ABOVE: f32 = 0.02;
/// What a gate needs of the walls behind it (m).
const ROOM: f32 = 0.6;
/// So wide (m) one block may stand from the next on the way of a straight tunnel.
const GAP: f32 = 40.0;

fn round(v: f32) -> f32 {
    (v * 100.0).round() / 100.0 + 0.0
}

impl Plan {
    pub fn pose(&self) -> Pose {
        let at = self.nodes.first().map_or(Vec3::ZERO, |n| n.at);
        Pose { position: Vec3::from_array(at.to_array().map(round)), ..Default::default() }
    }

    /// Seen from [`Plan::pose`].
    pub fn way(&self) -> Option<Way> {
        let from = self.pose().position;
        let nodes = self.nodes.iter().map(|n| Node { at: Vec3::from_array((n.at - from).to_array().map(round)), ..*n }).collect();
        Way { form: self.form, width: self.width, height: self.height, round: self.round, lead: [self.lead(0), self.lead(1)], nodes }.cleaned()
    }

    /// How far it goes on out of the wall, so that the whole outline is outside also where it leaves aslant.
    fn lead(&self, end: usize) -> f32 {
        let node = if end == 0 { self.nodes.first() } else { self.nodes.last() };
        let (Some(wall), Some(n)) = (self.walls[end], node) else { return self.leads[end] };
        let out = n.along() * if end == 0 { -1.0 } else { 1.0 };
        let steep = out.dot(wall).max(0.25);
        let [across, up] = across_up(n);
        let corners = [-0.5, 0.5].into_iter().flat_map(|s| [-0.5, 0.5].map(|h| across * (s * self.width) + up * (h * self.height)));
        round(corners.map(|c| -c.dot(wall) / steep).fold(0.0, f32::max) + 1.0)
    }

    /// The middle of the outline at a point.
    pub fn middle(&self, i: usize) -> Vec3 {
        self.nodes.get(i).map_or(Vec3::ZERO, |n| n.at + across_up(n)[1] * (0.5 * self.height))
    }

    fn set_middle(&mut self, i: usize, to: Vec3) {
        let by = to - self.middle(i);
        if let Some(n) = self.nodes.get_mut(i) {
            n.at = Vec3::from_array((n.at + by).to_array().map(round));
        }
    }

    fn set_form(&mut self, form: Form) {
        for g in self.gates.iter_mut().flatten().filter(|g| g.kind == suggested(self.form)) {
            g.kind = suggested(form);
        }
        self.form = form;
    }

    fn set_gate(&mut self, end: usize, kind: Option<GateKind>) {
        let width = self.width;
        let new = |kind| {
            let area = [Opens::AREA[0].max((1.5 * width).round().min(MOST_ROOM)), Opens::AREA[1], Opens::AREA[2]];
            let opens = Rule::new(false, Stay::For(0), &[ANY_CAR]).ok().map(|rule| Opens { area, rule });
            OwnGate { kind, seat: Seat::default(), at: 0.0, channel: 1, opens }
        };
        if let Some(g) = self.gates.get_mut(end) {
            *g = kind.map(|kind| g.map_or_else(|| new(kind), |g| OwnGate { kind, ..g }));
        }
    }

    /// Where it begins (0) or ends (1) after a click on this surface. `ground`: height of the ground before it. `ahead`: where
    /// the way is heading there, for a surface that looks up.
    pub fn end_at(&self, end: usize, hit: &Spot, ahead: Vec3) -> Node {
        let sign = if end == 0 { -1.0 } else { 1.0 };
        let ahead = ahead.with_y(0.0).try_normalize().unwrap_or(Vec3::Z);
        let mut n = Node { at: hit.point, ..Default::default() };
        if hit.open {
            // On the ground beside the blocks: level, along the way.
            n = n.towards(ahead);
            n.at.y += ABOVE - self.sunk();
        } else {
            // Out of a wall straight, through a roof aslant.
            let out = if hit.normal.y.abs() > 0.7 { ahead * sign + Vec3::Y * (0.7 * hit.normal.y.signum()) } else { hit.normal.with_y(0.0) };
            n = n.towards(out * sign);
            n.at -= across_up(&n)[1] * (0.5 * self.height);
            if let Some(g) = hit.ground.filter(|g| hit.normal.y.abs() <= 0.7 && n.at.y < g + LOW) {
                n.at.y = g + ABOVE - self.sunk();
            }
        }
        n.at = Vec3::from_array(n.at.to_array().map(round));
        n
    }

    /// A round one lies a little lower, or its sides are a kerb.
    fn sunk(&self) -> f32 {
        if self.form == Form::Round { 0.15 * self.height } else { 0.0 }
    }

    /// Another point behind this one.
    fn split(&mut self, i: usize) -> Option<usize> {
        let (way, from) = (self.way()?, self.pose().position);
        let i = i.min(self.nodes.len().checked_sub(2)?);
        if self.nodes.len() >= MAX_NODES {
            return None;
        }
        let tube = Tube::of(&way)?;
        let place = |n: &Node| {
            let rings = tube.rings.iter().map(|r| ((r.at.as_vec3() + from - n.at).length(), r.way));
            rings.min_by(|a, b| a.0.total_cmp(&b.0)).map_or(0.0, |r| r.1)
        };
        let (a, b) = (self.nodes[i], self.nodes[i + 1]);
        let (at, [_, _, along]) = tube.at(0.5 * (place(&a) + place(&b)));
        let new = Node { at: Vec3::from_array((at.as_vec3() + from).to_array().map(round)), roll: round(0.5 * (a.roll + b.roll)), ..Default::default() };
        self.nodes.insert(i + 1, new.towards(along.as_vec3()));
        Some(i + 1)
    }
}

/// Across and up at a point, without its roll.
fn across_up(n: &Node) -> [Vec3; 2] {
    let along = n.along();
    let (s, c) = n.turn.to_radians().sin_cos();
    let across = Vec3::new(c, 0.0, -s);
    [across, along.cross(across)]
}

/// What was clicked.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub point: Vec3,
    pub normal: Vec3,
    /// Not a block that can be cut: the ground beside them.
    pub open: bool,
    pub ground: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The next click says where it begins.
    Start,
    /// Where it ends.
    End,
    /// Its points are moved.
    Edit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    Middle,
    High,
    Turn,
}

/// A handle in window pixels.
#[derive(Clone, Copy, Debug)]
pub struct Mark {
    pub node: usize,
    pub grip: Grip,
    pub at: [f32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Size,
    Point,
    Gates,
}

/// A block of the track it may go through: its number, and where its corner stands.
pub struct Near {
    pub number: usize,
    pub block: GameBlock,
    pub to: Mat4,
}

/// Things that stay whole: where they stand and how large they are.
pub type Whole = (Pose, Vec3, Vec3);

pub struct Done {
    pub plan: Plan,
    /// The own blocks with it.
    pub pieces: Pieces,
    /// The blocks of the track that became free ones, by their number.
    pub track: Vec<usize>,
    /// What is new among the pieces.
    pub new: Vec<(Arc<Shape>, Pose)>,
    /// The pieces of before that are not there any more.
    pub gone: Vec<usize>,
    /// From where to where there are walls all around, and its length (m).
    pub whole: [f32; 2],
    pub length: f32,
    pub blocks: usize,
    /// Things in its way that stay as they are.
    pub in_the_way: usize,
}

pub struct Work {
    pub stage: Stage,
    pub plan: Plan,
    /// The point that is changed.
    pub node: usize,
    pub moving: Option<Grip>,
    /// Where the button went down, until the pointer is dragged from there.
    pub pressed: Option<[f32; 2]>,
    /// The pieces without this tunnel.
    pub base: Pieces,
    /// The pieces and blocks as they were when the tool was taken.
    pub was: (Vec<Piece>, u64),
    pub change: bool,
    pub made: Option<Done>,
    pub job: Option<(Plan, mpsc::Receiver<Result<Done, Refusal>>)>,
    /// Why there is no tunnel with these numbers, and for which ones.
    pub problem: Option<(Plan, Text)>,
    /// Handles and lines in window pixels, for the panel to paint.
    pub marks: Vec<Mark>,
    pub lines: Vec<[[f32; 2]; 2]>,
    pub part: Option<Part>,
    /// Whose gate the panel shows.
    pub end: usize,
}

pub const NOTHING: &str = "The tunnel meets no block.";
pub const FAILED: &str = "The tunnel could not be cut.";
pub const NO_GATE: &str = "A gate needs a tunnel 3 to 48 m wide and high.";
pub const NO_WALLS: &str = "The tunnel is too short in the blocks for a gate.";
pub const GOES_ON: &str = "a tunnel goes on outside the area";
pub const PART_OF: &str = "This belongs to a tunnel. Change the tunnel or close it first.";

impl Work {
    fn new(plan: Plan, base: Pieces, was: (Vec<Piece>, u64), change: bool) -> Work {
        let stage = if change { Stage::Edit } else { Stage::Start };
        Work { stage, plan, node: 0, moving: None, pressed: None, base, was, change, made: None, job: None, problem: None, marks: Vec::new(), lines: Vec::new(), part: Some(Part::Size), end: 0 }
    }

    /// What is shown is what is wanted.
    pub fn ready(&self) -> bool {
        self.made.as_ref().is_some_and(|m| m.plan == self.plan)
    }

    pub fn hint(&self) -> Text {
        Text::new(match self.stage {
            Stage::Start => "Click where the tunnel goes in. Esc: cancel.",
            Stage::End => "Click where it comes out again, also around a corner or further up. Esc: cancel.",
            Stage::Edit => "Drag a point: ball moves it, knob above lifts it, tip turns it. Enter: cut. Esc: cancel.",
        })
    }

    /// `true`: a new job is due.
    pub fn due(&self) -> bool {
        self.stage == Stage::Edit && self.job.is_none() && !self.ready() && self.problem.as_ref().is_none_or(|p| p.0 != self.plan)
    }

    /// `true`: something new is shown.
    pub fn poll(&mut self) -> bool {
        let Some((plan, rx)) = &self.job else { return false };
        let answer = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err(Refusal::new(FAILED)),
            Ok(a) => a,
        };
        let plan = plan.clone();
        self.job = None;
        match answer {
            Ok(d) => {
                self.problem = None;
                self.made = Some(d);
            }
            Err(why) => {
                self.problem = Some((plan, told(&why)));
                self.made = None;
            }
        }
        true
    }

    pub fn start(&mut self, near: Vec<Near>, others: Vec<Whole>) {
        let (tx, rx) = mpsc::channel();
        let (plan, base, old) = (self.plan.clone(), self.base.clone(), self.was.0.clone());
        std::thread::spawn(move || tx.send(make(plan, &base, &old, near, &others)));
        self.job = Some((self.plan.clone(), rx));
    }

    pub fn turn(&mut self, axis: Axis, degrees: f32) {
        let around = |v: f32| (v + 180.0).rem_euclid(360.0) - 180.0;
        let Some(n) = self.plan.nodes.get_mut(self.node).filter(|_| self.stage == Stage::Edit) else { return };
        match axis {
            Axis::Turn => n.turn = around(n.turn + degrees),
            Axis::Tilt => n.tilt = (n.tilt - degrees).clamp(-90.0, 90.0),
            Axis::Roll => n.roll = around(n.roll + degrees),
        }
    }

    pub fn raise(&mut self, metres: f32) {
        if let Some(n) = self.plan.nodes.get_mut(self.node).filter(|_| self.stage == Stage::Edit) {
            n.at.y = round(n.at.y + metres);
        }
    }

    pub fn resize(&mut self, factor: f32) {
        let limits = tmf_track3d::pieces::cut::SIZES;
        let to = |v: f32| round((v * factor).clamp(*limits.start(), *limits.end()));
        (self.plan.width, self.plan.height) = (to(self.plan.width), to(self.plan.height));
    }

    /// The first point, or the last one, on a surface.
    pub fn put_end(&mut self, end: usize, spot: &Spot, ahead: Vec3) {
        let n = self.plan.end_at(end, spot, ahead);
        self.plan.walls[end] = (!spot.open).then_some(spot.normal);
        self.plan.leads[end] = 1.0;
        let last = self.plan.nodes.len().saturating_sub(1);
        match (end, self.plan.nodes.is_empty()) {
            (_, true) => self.plan.nodes.push(n),
            (0, _) => self.plan.nodes[0] = n,
            (_, _) if last == 0 => self.plan.nodes.push(n),
            _ => self.plan.nodes[last] = n,
        }
    }

    /// The chosen point follows the pointer; `spot`: the surface under it, `ray`: its line of sight.
    pub fn drag(&mut self, spot: Option<&Spot>, (from, d): (Vec3, Vec3)) {
        let (Some(grip), i) = (self.moving, self.node) else { return };
        let last = self.plan.nodes.len() - 1;
        let middle = self.plan.middle(i);
        let on_level = |y: f32| (d.y.abs() > 1e-3).then(|| (y - from.y) / d.y).filter(|s| *s > 0.0 && *s < 3000.0).map(|s| from + d * s);
        match grip {
            Grip::Middle if i == 0 || i == last => {
                let Some(s) = spot else { return };
                let end = usize::from(i == last);
                let old = self.plan.nodes[i];
                let same = self.plan.walls[end].is_some_and(|w| w.dot(s.normal) > 0.995) || s.open && self.plan.walls[end].is_none();
                self.put_end(end, s, old.along());
                if same {
                    // On the same wall the direction the player chose stays.
                    let new = self.plan.middle(i);
                    let n = &mut self.plan.nodes[i];
                    let foot = n.at.y;
                    (n.turn, n.tilt, n.roll) = (old.turn, old.tilt, old.roll);
                    self.plan.set_middle(i, new);
                    if old.tilt == 0.0 {
                        self.plan.nodes[i].at.y = foot;
                    }
                }
            }
            Grip::Middle => {
                if let Some(p) = on_level(middle.y) {
                    self.plan.set_middle(i, p);
                }
            }
            Grip::High => {
                // The place on the upright line through the point that is nearest to the line of sight.
                let level = d.with_y(0.0).length_squared();
                if level > 1e-4 {
                    let to = (middle - from).with_y(0.0);
                    let s = to.dot(d.with_y(0.0)) / level;
                    let y = from.y + d.y * s - self.knob();
                    self.plan.set_middle(i, middle.with_y((y * 4.0).round() * 0.25));
                }
            }
            Grip::Turn => {
                if let Some(p) = on_level(middle.y) {
                    let to = (p - middle).with_y(0.0) * if i == 0 { -1.0 } else { 1.0 };
                    if to.length() > 0.5 {
                        self.plan.nodes[i].turn = to.x.atan2(to.z).to_degrees().round();
                    }
                }
            }
        }
    }

    /// How far the knob for the height stands above the middle.
    pub fn knob(&self) -> f32 {
        0.5 * self.plan.height + 2.0
    }

    /// The handles in the world.
    pub fn handles(&self) -> Vec<(usize, Grip, Vec3)> {
        if self.stage != Stage::Edit {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (i, n) in self.plan.nodes.iter().enumerate() {
            let middle = self.plan.middle(i);
            if i == self.node {
                let away = n.along().with_y(0.0).normalize_or(Vec3::Z) * if i == 0 { -1.0 } else { 1.0 };
                out.push((i, Grip::Turn, middle + away * (0.5 * self.plan.width + 3.0)));
                out.push((i, Grip::High, middle + Vec3::Y * self.knob()));
            }
            out.push((i, Grip::Middle, middle));
        }
        out
    }

    /// Where it goes, in the world; without room for a bend only from point to point.
    pub fn path(&self) -> Vec<(Vec3, Vec3)> {
        let from = self.plan.pose().position;
        let tube = self.plan.way().and_then(|w| Tube::of(&w));
        tube.map_or_else(
            || (1..self.plan.nodes.len()).map(|i| (self.plan.middle(i - 1), self.plan.middle(i))).collect(),
            |t| t.lines().into_iter().map(|(a, b)| (a + from, b + from)).collect(),
        )
    }
}

/// The work of the thread.
fn make(plan: Plan, base: &Pieces, old: &[Piece], near: Vec<Near>, others: &[Whole]) -> Result<Done, Refusal> {
    let way = plan.way().ok_or(Refusal::new(dig::TOO_TIGHT))?;
    let tube = Tube::of(&way).filter(|t| t.room() >= dig::LEAST_ROOM).ok_or(Refusal::new(dig::TOO_TIGHT))?;
    let at = plan.pose();
    let mut stones: Vec<(Arc<ModelFile>, Pose)> = base.list.iter().map(|p| (base.models[p.model].clone(), p.pose)).collect();
    let files: Vec<_> = near.iter().map(|n| Arc::new(ModelFile::of_block(&n.block))).collect();
    // All in one go; if one of them has no shape, one by one.
    let _ = build::shapes(&Pieces { models: files.clone(), list: Vec::new() });
    let mut in_the_way = 0;
    let mut numbers = Vec::new();
    for (n, file) in near.iter().zip(files) {
        // Only the shape knows how the block lies in its cells.
        let Ok(shape) = build::shape(&file) else { continue };
        let (_, rotation, corner) = n.to.to_scale_rotation_translation();
        stones.push((file, Pose { position: corner - rotation * shape.corner().unwrap_or_default(), rotation, scale: 1.0 }));
        numbers.push(n.number);
    }
    let meets = |p: &Pose, lo: Vec3, hi: Vec3| tube.meets(way.lead, &tmf_track3d::pieces::tunnel::seen_from(&at, p), lo, hi);
    in_the_way += others.iter().filter(|(p, lo, hi)| meets(p, *lo, *hi)).count();
    for (file, pose) in &stones {
        if matches!(file.kind(), Kind::Model | Kind::Cube(_)) && build::shape(file).is_ok_and(|s| meets(pose, s.lo, s.hi)) {
            in_the_way += 1;
        }
    }
    let d = dig::dig(&way, &at, plan.gates, &stones)?.ok_or(Refusal::new(NOTHING))?;
    let walls = match plan.gates.iter().any(Option::is_some) {
        false => d.walls.clone(),
        true => {
            if !doors::takes(plan.width, plan.height) {
                return Err(Refusal::new(NO_GATE));
            }
            if d.whole[1] - d.whole[0] < 4.0 * ROOM {
                return Err(Refusal::new(NO_WALLS));
            }
            let mut b = d.walls.bore().ok_or(Refusal::new(FAILED))?;
            let seats = [d.whole[0] + ROOM, d.length - d.whole[1] + ROOM];
            b.gates.iter_mut().zip(seats).for_each(|(g, s)| *g = g.map(|g| OwnGate { at: round(s), ..g }));
            Arc::new(ModelFile::of_bore(&b))
        }
    };
    let mut out = base.clone();
    let mut track = Vec::new();
    for (i, file) in &d.changed {
        let model = out.number_of(file);
        match base.list.len() {
            n if *i < n => out.list[*i].model = model,
            n => {
                track.push(numbers[*i - n]);
                out.list.push(Piece { model, pose: stones[*i].1, ground: Ground::Named });
            }
        }
    }
    let model = out.number_of(&walls);
    out.list.push(Piece { model, pose: at, ground: Ground::Named });
    // The models of before keep their numbers, so the same piece is equal.
    let new = out.list.iter().filter(|p| !old.contains(p)).map(|p| Ok((build::shape(&out.models[p.model])?, p.pose)));
    let new = new.collect::<Result<Vec<_>, Refusal>>()?;
    let gone = (0..old.len()).filter(|i| !out.list.contains(&old[*i])).collect();
    Ok(Done { plan, track, new, gone, whole: d.whole, length: d.length, blocks: d.changed.len(), in_the_way, pieces: out })
}

impl OwnBlocks {
    pub fn tunnel(&self) -> Option<&Work> {
        if let Cutting::Tunnel(w) = &self.cutting { Some(w) } else { None }
    }

    pub fn tunnel_mut(&mut self) -> Option<&mut Work> {
        if let Cutting::Tunnel(w) = &mut self.cutting { Some(w) } else { None }
    }

    /// The tunnel the chosen piece belongs to.
    pub fn chosen_tunnel(&self) -> Option<usize> {
        self.selected.and_then(|i| dig::tunnel_of(&self.pieces, i))
    }

    /// `revision`: of the blocks of the track.
    pub(crate) fn tunnel_tool(&mut self, revision: u64) {
        let was = self.tunnel().is_some();
        self.cancel();
        self.cut_escape();
        self.put_away();
        self.selected = None;
        if !was {
            let plan = Plan { nodes: Vec::new(), walls: [None; 2], leads: [1.0; 2], gates: [None; 2], ..self.last_tunnel.clone() };
            self.cutting = Cutting::Tunnel(Box::new(Work::new(plan, self.pieces.clone(), (self.pieces.list.clone(), revision), false)));
        }
    }

    pub(crate) fn tunnel_change(&mut self, revision: u64) {
        let Some(n) = self.chosen_tunnel() else { return };
        let (at, Some(b), Some(base)) = (self.pieces.list[n].pose, self.pieces.models[self.pieces.list[n].model].bore(), dig::fill(&self.pieces, n)) else { return };
        let node = |n: &Node| Node { at: Vec3::from_array((at.position + n.at).to_array().map(round)), ..*n };
        let plan = Plan { form: b.way.form, width: b.way.width, height: b.way.height, round: b.way.round, nodes: b.way.nodes.iter().map(node).collect(), walls: [None; 2], leads: b.way.lead, gates: b.gates };
        self.cut_escape();
        self.selected = None;
        self.cutting = Cutting::Tunnel(Box::new(Work::new(plan, base, (self.pieces.list.clone(), revision), true)));
    }

    /// Takes the tunnel away again.
    pub(crate) fn tunnel_close(&mut self) {
        let n = match self.tunnel() {
            Some(w) if w.change => {
                let base = w.base.clone();
                self.cut_escape();
                self.settle(base);
                return;
            }
            _ => self.chosen_tunnel(),
        };
        self.cut_escape();
        if let Some(p) = n.and_then(|n| dig::fill(&self.pieces, n)) {
            self.selected = None;
            self.settle(p);
        }
    }

    /// Puts what is shown onto the track; the numbers of the blocks that go for it.
    pub(crate) fn tunnel_done(&mut self) -> Option<Vec<usize>> {
        let w = self.tunnel().filter(|w| w.ready())?;
        let d = w.made.as_ref()?;
        let (pieces, track, plan) = (d.pieces.clone(), d.track.clone(), w.plan.clone());
        if !self.settle(pieces) {
            return None;
        }
        self.cutting = Cutting::Off;
        self.last_tunnel = plan;
        self.selected = self.pieces.list.len().checked_sub(1);
        Some(track)
    }

    pub(crate) fn tunnel_act(&mut self, act: Act, revision: u64) {
        match act {
            Act::Tool => self.tunnel_tool(revision),
            Act::Change => self.tunnel_change(revision),
            Act::Close => self.tunnel_close(),
            _ => {}
        }
        let Some(w) = self.tunnel_mut() else { return };
        match act {
            Act::Form(f) => {
                let was = w.plan.sunk();
                w.plan.set_form(f);
                // Lower on the ground if round, and back.
                let by = was - w.plan.sunk();
                w.plan.nodes.iter_mut().for_each(|n| n.at.y = round(n.at.y + by));
            }
            Act::Point(i) => w.node = i.min(w.plan.nodes.len().saturating_sub(1)),
            Act::More => {
                if let Some(i) = w.plan.split(w.node) {
                    w.node = i;
                }
            }
            Act::Less if w.node > 0 && w.node + 1 < w.plan.nodes.len() => {
                w.plan.nodes.remove(w.node);
                w.node -= 1;
            }
            Act::Gate(end, kind) => w.plan.set_gate(end, kind),
            _ => {}
        }
    }

    /// Straight through from the beginning: the last wall before more than [`GAP`] metres of nothing. `ray`: the next surface.
    pub(crate) fn tunnel_straight(&mut self, ray: impl Fn(&OwnBlocks, Vec3, Vec3) -> Option<(f32, Vec3)>) {
        let Some(w) = self.tunnel().filter(|w| !w.plan.nodes.is_empty()) else { return };
        let (first, d) = (w.plan.nodes[0], w.plan.nodes[0].along());
        let from = w.plan.middle(0) - d * 0.5;
        let (mut way, mut last) = (0.0, None);
        while let Some((s, normal)) = ray(self, from + d * way, d).filter(|(s, _)| last.is_none() || *s < GAP) {
            way += s + 0.05;
            last = Some((way - 0.05, normal));
            if way > 1500.0 {
                break;
            }
        }
        let Some(w) = self.tunnel_mut() else { return };
        // Only one wall: as if there were a block behind it.
        let (far, wall) = last.filter(|l| l.0 > 2.0).map_or((32.0, None), |(s, n)| (s, Some(if n.dot(d) < 0.0 { -n } else { n })));
        let at = Vec3::from_array((first.at + d * (far - 0.5)).to_array().map(round));
        w.plan.nodes = vec![first, Node { at, ..first }];
        (w.plan.walls[1], w.plan.leads[1]) = (wall, 1.0);
        (w.stage, w.node) = (Stage::Edit, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(x: f32, y: f32, z: f32, normal: Vec3) -> Spot {
        Spot { point: Vec3::new(x, y, z), normal, open: false, ground: Some(9.0) }
    }

    fn work() -> Work {
        Work::new(Plan { width: 10.0, height: 6.0, ..Default::default() }, Pieces::default(), (Vec::new(), 0), false)
    }

    #[test]
    fn two_clicks_make_a_way_out_of_one_wall_and_into_another() {
        let mut w = work();
        w.put_end(0, &wall(0.0, 11.0, 0.0, Vec3::NEG_Z), Vec3::Z);
        w.put_end(1, &wall(48.0, 16.0, 40.0, Vec3::X), Vec3::Z);
        let [a, b] = w.plan.nodes[..] else { panic!() };
        assert_eq!((a.at, a.turn, a.tilt), (Vec3::new(0.0, 9.02, 0.0), 0.0, 0.0), "near the ground it begins there");
        assert_eq!((b.at, b.turn, b.tilt), (Vec3::new(48.0, 13.0, 40.0), 90.0, 0.0), "else the click is its middle");
        let way = w.plan.way().unwrap();
        assert_eq!((way.lead, way.nodes[0].at), ([1.0; 2], Vec3::ZERO));
        assert!(Tube::of(&way).unwrap().room() > 0.5);
        // Another end follows the pointer, there are never more than two.
        w.put_end(1, &wall(48.0, 13.0, 50.0, Vec3::X), Vec3::Z);
        assert_eq!(w.plan.nodes.len(), 2);
    }

    #[test]
    fn aslant_it_goes_on_until_all_of_it_is_outside() {
        let mut w = work();
        w.put_end(0, &wall(0.0, 11.0, 0.0, Vec3::NEG_Z), Vec3::Z);
        w.plan.nodes[0].turn = 45.0;
        let lead = w.plan.lead(0);
        assert!((lead - 6.0).abs() < 0.02, "half of its width more: {lead}");
        // Out of a roof it rises, and the lower edge comes out last.
        w.put_end(1, &Spot { point: Vec3::new(0.0, 40.0, 60.0), normal: Vec3::Y, open: false, ground: None }, Vec3::Z);
        let n = w.plan.nodes[1];
        assert!((n.tilt + 35.0).abs() < 0.1 && n.turn == 0.0, "{n:?}");
        assert!((w.plan.middle(1) - Vec3::new(0.0, 40.0, 60.0)).length() < 0.02);
        assert!(w.plan.lead(1) > 1.0);
        // Beside the blocks it ends on the ground.
        w.put_end(1, &Spot { point: Vec3::new(10.0, 9.0, 60.0), normal: Vec3::Y, open: true, ground: None }, Vec3::new(1.0, -0.4, 1.0));
        assert_eq!((w.plan.nodes[1].at.y, w.plan.nodes[1].turn, w.plan.nodes[1].tilt), (9.02, 45.0, 0.0));
    }

    #[test]
    fn points_are_added_taken_away_and_moved() {
        let mut w = work();
        w.put_end(0, &wall(0.0, 11.0, 0.0, Vec3::NEG_Z), Vec3::Z);
        w.put_end(1, &wall(0.0, 11.0, 96.0, Vec3::Z), Vec3::Z);
        w.stage = Stage::Edit;
        assert_eq!(w.plan.split(1), Some(1), "between the last two also from the last one");
        assert!((w.plan.nodes[1].at - Vec3::new(0.0, 9.02, 48.0)).length() < 0.1, "{:?}", w.plan.nodes[1]);
        w.node = 1;
        assert_eq!(w.handles().len(), 5);
        // From above: it moves level.
        w.moving = Some(Grip::Middle);
        w.drag(None, (Vec3::new(10.0, 500.0, 40.0), Vec3::NEG_Y));
        assert!((w.plan.middle(1) - Vec3::new(10.0, 12.02, 40.0)).length() < 0.02);
        // From the side: only its height.
        w.moving = Some(Grip::High);
        w.drag(None, (Vec3::new(-100.0, 25.0, 40.0), Vec3::X));
        assert!((w.plan.middle(1) - Vec3::new(10.0, 20.0, 40.0)).length() < 0.02, "{}", w.plan.middle(1));
        w.moving = Some(Grip::Turn);
        w.drag(None, (Vec3::new(30.0, 500.0, 60.0), Vec3::NEG_Y));
        assert_eq!(w.plan.nodes[1].turn, 45.0);
        for _ in 0..20 {
            w.plan.split(0);
        }
        assert!(w.plan.nodes.len() <= MAX_NODES);
        // Along the same wall the direction stays.
        w.node = 0;
        w.plan.nodes[0].turn = 20.0;
        w.moving = Some(Grip::Middle);
        w.drag(Some(&wall(5.0, 11.0, 0.0, Vec3::NEG_Z)), (Vec3::ZERO, Vec3::Z));
        assert_eq!((w.plan.nodes[0].turn, w.plan.nodes[0].at), (20.0, Vec3::new(5.0, 9.02, 0.0)));
        w.drag(Some(&wall(-16.0, 11.0, 5.0, Vec3::NEG_X)), (Vec3::ZERO, Vec3::Z));
        assert_eq!(w.plan.nodes[0].turn, 90.0);
    }

    #[test]
    fn a_round_one_lies_lower_and_takes_the_round_gate() {
        let mut p = Plan::default();
        p.set_gate(1, Some(suggested(p.form)));
        p.set_form(Form::Round);
        assert_eq!(p.gates[1].unwrap().kind, GateKind::Iris);
        assert!(p.gates[0].is_none() && p.sunk() > 0.5);
    }
}
