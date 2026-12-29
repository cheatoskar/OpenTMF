//! The tool that cuts openings into blocks of the game (`tmf_track3d::pieces::cut`), part of the own blocks: a block of
//! the track becomes a free one of the same place, a free one keeps its place. The block is shown with the opening while
//! it is moved; a thread cuts it, always for the newest numbers. Input and picture are in `cutting_run.rs`, the panel is in
//! `cutting_ui.rs`.

use std::sync::{Arc, mpsc};

use glam::Vec3;
use tmf_editor::challenge::Block;
use tmf_modes::doorway::{ANY_CAR, MOST_ROOM, Opens};
use tmf_modes::objects::{GateKind, Object};
use tmf_modes::rule::{Rule, Stay};
use tmf_track3d::pieces::cut::{Cut, Form, MAX_OPENINGS, Opening, SIZES};
use tmf_track3d::pieces::doors::{self, OwnGate, Seat, suggested};
use tmf_track3d::pieces::tunnel::Way;
use tmf_track3d::pieces::{GameBlock, Kind, ModelFile, Piece, Pose, Refusal, Shape, build, dig};

use tmf_place::Text;

use crate::pieces::{Axis, OwnBlocks, told};
use crate::tunneling;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Takes the tool, or lays it down.
    Tool,
    Form(Form),
    /// All the way through the block or not.
    Through,
    /// Cuts what is shown.
    Done,
    /// Closes the last opening of the chosen piece again, in the tool the one it changes.
    Close,
    /// Changes this opening of the chosen piece.
    Change(usize),
    /// The gate in it.
    Gate(Option<GateKind>),
    /// For the tunnels, `App::tunnel_act`.
    Tunnel(tunneling::Act),
}

/// What the player chose, in metres of the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wish {
    pub form: Form,
    /// From the middle of the block to the side, and its foot above the floor of the block.
    pub side: f32,
    pub up: f32,
    pub turn: f32,
    pub tilt: f32,
    pub width: f32,
    pub height: f32,
    /// `None`: all the way through.
    pub depth: Option<f32>,
    /// Where exactly it sits is only known once the block is cut.
    pub gate: Option<OwnGate>,
}

impl Default for Wish {
    fn default() -> Wish {
        Wish { form: Form::Square, side: 0.0, up: 0.0, turn: 0.0, tilt: 0.0, width: 12.0, height: 8.0, depth: None, gate: None }
    }
}

/// An opening begins and ends so far outside of the block.
const OUTSIDE: f32 = 1.0;
/// So near the floor of the block (m) it begins at the floor.
const LOW: f32 = 1.5;

impl Wish {
    /// `scale`: of the piece; `lo`, `hi`: of the block as it is without openings.
    pub fn opening(&self, scale: f32, lo: Vec3, hi: Vec3) -> Opening {
        let mut o = Opening { form: self.form, turn: self.turn, tilt: self.tilt, width: self.width / scale, height: self.height / scale, ..Default::default() }.cleaned();
        let [across, up, along] = o.axes();
        let ends = (0..8).map(|k| Vec3::from_array(std::array::from_fn(|i| if k >> i & 1 == 0 { lo[i] } else { hi[i] })).dot(along));
        let (near, far) = ends.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
        let begin = near - OUTSIDE;
        let end = self.depth.map_or(far + OUTSIDE, |d| near + d / scale);
        o.length = end - begin;
        o.at = across * (self.side / scale) + up * (self.up / scale) + along * ((begin + end) * 0.5);
        o.cleaned()
    }

    /// The same hole.
    fn cuts(&self, o: &Wish) -> bool {
        Wish { gate: None, ..*self } == Wish { gate: None, ..*o }
    }

    /// What was chosen for an opening that is there.
    fn of(o: &Opening, scale: f32, lo: Vec3, hi: Vec3) -> Wish {
        let [across, up, along] = o.axes();
        let round = |v: f32| (v * scale * 1000.0).round() / 1000.0 + 0.0;
        let all = Wish { turn: o.turn, tilt: o.tilt, ..Wish::default() }.opening(scale, lo, hi);
        let near = all.at.dot(along) - all.length * 0.5 + OUTSIDE;
        let end = o.at.dot(along) + o.length * 0.5;
        let depth = (o.length < all.length - 1e-3).then(|| round(end - near));
        Wish { form: o.form, side: round(o.at.dot(across)), up: round(o.at.dot(up)), turn: o.turn, tilt: o.tilt, width: round(o.width), height: round(o.height), depth, gate: o.gate }
    }

    /// Another form keeps the gate that was suggested for the last one suggested.
    fn set_form(&mut self, form: Form) {
        if let Some(g) = self.gate.as_mut().filter(|g| g.kind == suggested(self.form)) {
            g.kind = suggested(form);
        }
        self.form = form;
    }

    fn set_gate(&mut self, kind: Option<GateKind>) {
        let new = |kind| {
            let area = [Opens::AREA[0].max((1.5 * self.width).round().min(MOST_ROOM)), Opens::AREA[1], Opens::AREA[2]];
            let opens = Rule::new(false, Stay::For(0), &[ANY_CAR]).ok().map(|rule| Opens { area, rule });
            OwnGate { kind, seat: Seat::default(), at: 0.0, channel: 1, opens }
        };
        self.gate = kind.map(|kind| self.gate.map_or_else(|| new(kind), |g| OwnGate { kind, ..g }));
    }

    /// Moves it to a point on the block; `normal`: it goes in there.
    fn put(&mut self, point: Vec3, normal: Vec3, scale: f32, lo: Vec3, first: bool) {
        if first {
            // From above through a roof, else level into the wall.
            if normal.y.abs() > 0.9 {
                (self.turn, self.tilt) = (0.0, 90.0 * normal.y.signum());
            } else {
                (self.turn, self.tilt) = ((-normal.x).atan2(-normal.z).to_degrees().round() + 0.0, 0.0);
            }
        }
        let [across, up, _] = self.opening(scale, lo, lo + Vec3::ONE).axes();
        let round = |v: f32| (v * scale * 100.0).round() / 100.0;
        self.side = round(point.dot(across));
        self.up = round(point.dot(up));
        if self.tilt.abs() > 45.0 {
            self.up -= self.height * 0.5;
        } else if self.up < lo.y * scale + LOW {
            self.up = round(lo.y);
        }
    }
}

/// Where the block is that gets the opening.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Its number among the pieces.
    Piece(usize),
    /// Its number among the blocks of the track.
    Track(usize, Block),
}

type Answer = Result<(Arc<Shape>, Arc<Shape>), Refusal>;

pub struct Work {
    pub source: Source,
    /// Place and ground; `model` means nothing for a block of the track.
    pub piece: Piece,
    pub wish: Wish,
    block: GameBlock,
    /// The other openings it has.
    before: Vec<Opening>,
    /// The tunnels through it.
    ways: Vec<(Way, Pose)>,
    /// Its place among them; `Some` for one that was there.
    pub change: Option<usize>,
    /// Point and normal in the block where the player clicked, until the block is known.
    first: Option<(Vec3, Vec3)>,
    /// The opening as it was, until then.
    old: Option<Opening>,
    /// The block without any opening.
    whole: Option<Arc<Shape>>,
    /// The block with this opening.
    made: Option<(Wish, Arc<Shape>)>,
    /// Where a gate sits in it, for every seat.
    seats: [f32; 3],
    job: Option<(Wish, mpsc::Receiver<Answer>)>,
    pub moving: bool,
    /// What the panel shows of it.
    pub part: Option<Part>,
}

/// Together they are longer than the panel, so only one is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Size,
    Gate,
}

#[derive(Default)]
pub enum Cutting {
    #[default]
    Off,
    /// The next click takes a block.
    Choose,
    Open(Box<Work>),
    Tunnel(Box<tunneling::Work>),
}

impl Work {
    fn slot(&self) -> usize {
        self.change.unwrap_or(self.before.len()).min(self.before.len())
    }

    pub fn openings(&self) -> usize {
        self.before.len() + 1
    }

    /// `gate`: the one in it, if it is to have one.
    fn file(&self, wish: &Wish, whole: &Shape, gate: Option<OwnGate>) -> Arc<ModelFile> {
        let mut openings = self.before.clone();
        openings.insert(self.slot(), Opening { gate, ..wish.opening(self.piece.pose.scale, whole.lo, whole.hi) });
        Arc::new(ModelFile::of_cut(&Cut { block: self.block.clone(), openings, ways: self.ways.clone() }))
    }

    /// The gate where it sits in this shape.
    fn seated(&self, made: &Shape) -> Option<OwnGate> {
        let g = self.wish.gate?;
        Some(OwnGate { at: self.seats_in(made)[g.seat as usize], ..g })
    }

    fn seats_in(&self, made: &Shape) -> [f32; 3] {
        Seat::ALL.map(|s| made.through.get(self.slot()).map_or(0.0, |t| t.seat(s, self.piece.pose.scale)))
    }

    /// The gate in the world, as soon as the hole for it is there.
    pub fn door(&self) -> Option<Object> {
        let gate = self.wish.gate.filter(|_| self.ready()).map(|g| OwnGate { at: self.seats[g.seat as usize], ..g })?;
        doors::gate(&Opening { gate: Some(gate), ..self.opening()? }, &self.piece.pose)
    }

    pub fn shown(&self) -> Option<&Arc<Shape>> {
        self.made.as_ref().map(|m| &m.1)
    }

    /// What is wanted now, for the lines around it.
    pub fn opening(&self) -> Option<Opening> {
        self.whole.as_ref().filter(|_| self.first.is_none()).map(|w| self.wish.opening(self.piece.pose.scale, w.lo, w.hi))
    }

    pub fn ready(&self) -> bool {
        self.made.as_ref().is_some_and(|m| m.0.cuts(&self.wish))
    }

    fn start(&mut self) {
        let (tx, rx) = mpsc::channel();
        let wish = self.wish;
        match self.whole.clone() {
            // Also needs a moment: the game is asked for the shape.
            None => {
                let file = Arc::new(ModelFile::of_block(&self.block));
                std::thread::spawn(move || tx.send(build::shape(&file).map(|s| (s.clone(), s))));
            }
            Some(whole) => {
                let file = self.file(&wish, &whole, None);
                std::thread::spawn(move || tx.send(Shape::read(file).map(|s| (whole, Arc::new(s)))));
            }
        }
        self.job = Some((wish, rx));
    }

    /// `Err`: it cannot be cut.
    fn poll(&mut self) -> Result<(), Refusal> {
        let answer = self.job.as_ref().map(|(w, rx)| (*w, rx.try_recv()));
        match answer {
            Some((_, Err(mpsc::TryRecvError::Empty))) => return Ok(()),
            Some((_, Err(mpsc::TryRecvError::Disconnected))) => return Err(Refusal::new(FAILED)),
            Some((wish, Ok(a))) => {
                self.job = None;
                let (whole, s) = a?;
                if self.whole.is_some() {
                    self.seats = self.seats_in(&s);
                    self.made = Some((wish, s));
                } else {
                    let scale = self.piece.pose.scale;
                    if let Some(old) = self.old.take() {
                        self.wish = Wish::of(&old, scale, whole.lo, whole.hi);
                    } else if let Some((p, n)) = self.first.take() {
                        self.wish.put(p, n, scale, whole.lo, true);
                    }
                    self.first = None;
                    self.whole = Some(whole);
                }
            }
            None => {}
        }
        if self.job.is_none() && !self.ready() {
            self.start();
        }
        Ok(())
    }

    /// A point of the world on the block, in the space of the block; `None`: beside it.
    fn within(&self, point: Vec3, normal: Vec3) -> Option<(Vec3, Vec3)> {
        let w = self.whole.as_ref()?;
        let back = self.piece.pose.rotation.inverse();
        let p = back * (point - self.piece.pose.position) / self.piece.pose.scale;
        let near = Vec3::splat(0.2 / self.piece.pose.scale);
        (p.cmpge(w.lo - near).all() && p.cmple(w.hi + near).all()).then_some((p, back * normal))
    }

    fn put(&mut self, (point, normal): (Vec3, Vec3)) {
        if let Some(w) = &self.whole {
            self.wish.put(point, normal, self.piece.pose.scale, w.lo, false);
        }
    }
}

pub const FAILED: &str = "The block could not be cut.";
pub const MISSED: &str = "The opening does not touch the block.";
pub const ONLY_BLOCKS: &str = "Openings can only be cut into blocks of the game.";
pub const NOT_THIS: &str = "Start, checkpoint, finish and terrain cannot be cut.";
pub const NO_GATE: &str = "A gate needs an opening 3 to 48 m wide and high.";
pub const ENOUGH: &str = "No more than %1 openings fit into one block.";

impl OwnBlocks {
    pub fn work(&self) -> Option<&Work> {
        if let Cutting::Open(w) = &self.cutting { Some(w) } else { None }
    }

    pub fn work_mut(&mut self) -> Option<&mut Work> {
        if let Cutting::Open(w) = &mut self.cutting { Some(w) } else { None }
    }

    pub fn choosing(&self) -> bool {
        matches!(self.cutting, Cutting::Choose)
    }

    /// The button: with a chosen piece it starts there, else the next click says where.
    pub fn cut_tool(&mut self) {
        self.cancel();
        self.put_away();
        if !matches!(self.cutting, Cutting::Off) {
            self.cutting = Cutting::Off;
            self.generation += 1;
        } else if let Some(i) = self.selected {
            self.cut_piece(i, Vec3::ZERO, Vec3::NEG_Z);
        } else {
            self.cutting = Cutting::Choose;
        }
    }

    /// `point` and `normal` in the space of the block.
    pub fn cut_piece(&mut self, index: usize, point: Vec3, normal: Vec3) {
        let Some(piece) = self.pieces.list.get(index).copied() else { return };
        let (block, before, ways) = match self.pieces.models[piece.model].kind() {
            Kind::Model | Kind::Cube(_) | Kind::Tunnel(_) => {
                self.notice = Some(Text::new(ONLY_BLOCKS));
                return;
            }
            Kind::Block(b) => (b, Vec::new(), Vec::new()),
            Kind::Cut(c) => (c.block, c.openings, c.ways),
        };
        if before.len() + ways.len() >= MAX_OPENINGS {
            self.notice = Some(Text::new(ENOUGH).with(MAX_OPENINGS));
            return;
        }
        self.cut_open(Source::Piece(index), piece, block, before, (point, normal));
        self.keep_ways(ways);
        self.selected = Some(index);
    }

    /// Opens the tool on an opening the chosen piece has.
    pub fn cut_change(&mut self, n: usize) {
        let index = self.selected.or(self.work().and_then(|w| if let Source::Piece(i) = w.source { Some(i) } else { None }));
        let Some((index, piece)) = index.and_then(|i| Some((i, *self.pieces.list.get(i)?))) else { return };
        let Kind::Cut(mut c) = self.pieces.models[piece.model].kind() else { return };
        if n >= c.openings.len() {
            return;
        }
        let old = c.openings.remove(n);
        self.cut_open(Source::Piece(index), piece, c.block, c.openings, (Vec3::ZERO, Vec3::NEG_Z));
        self.keep_ways(c.ways);
        if let Some(w) = self.work_mut() {
            (w.change, w.old, w.part) = (Some(n), Some(old), Some(Part::Gate));
        }
        self.selected = Some(index);
    }

    pub fn cut_open(&mut self, source: Source, piece: Piece, block: GameBlock, before: Vec<Opening>, first: (Vec3, Vec3)) {
        let wish = Wish { side: 0.0, up: 0.0, turn: 0.0, tilt: 0.0, ..self.last_wish };
        self.cutting = Cutting::Open(Box::new(Work { source, piece, wish, block, before, ways: Vec::new(), change: None, first: Some(first), old: None, whole: None, made: None, seats: [0.0; 3], job: None, moving: false, part: Some(Part::Size) }));
        self.selected = None;
        self.generation += 1;
    }

    fn keep_ways(&mut self, ways: Vec<(Way, Pose)>) {
        if let Some(w) = self.work_mut() {
            w.ways = ways;
        }
    }

    pub(crate) fn cut_poll(&mut self) {
        let Some(w) = self.work_mut() else { return };
        let had = w.shown().is_some();
        let r = w.poll();
        if had != w.shown().is_some() {
            // The piece itself gives way to the preview.
            self.generation += 1;
        }
        if let Err(why) = r {
            self.notice = Some(told(&why));
            self.cutting = Cutting::Off;
            self.generation += 1;
        }
    }

    /// The opening follows the pointer to a point on the block.
    pub(crate) fn cut_point(&mut self, on: Option<(Vec3, Vec3)>) {
        if let (Some(w), Some((p, n))) = (self.work_mut(), on)
            && let Some(at) = w.within(p, n)
        {
            w.put(at);
        }
    }

    /// Makes the cut and ends the tool. The caller takes a block of the track away: `Some` with its number then.
    pub fn cut_done(&mut self) -> Option<Source> {
        let Some(w) = self.work() else { return None };
        let whole = w.whole.clone()?;
        let (source, piece, wish) = (w.source.clone(), w.piece, w.wish);
        if wish.gate.is_some() && !doors::takes(wish.width, wish.height) {
            self.notice = Some(Text::new(NO_GATE));
            return None;
        }
        let made = match w.shown().filter(|_| w.ready()).cloned().map_or_else(|| build::shape(&w.file(&wish, &whole, None)), Ok) {
            Ok(m) => m,
            Err(why) => {
                self.notice = Some(told(&why));
                return None;
            }
        };
        let file = w.file(&wish, &whole, w.seated(&made));
        let ready = match tmf_track3d::pieces::folder::Ready::of(file) {
            Ok(r) => r,
            Err(why) => {
                self.notice = Some(told(&why));
                return None;
            }
        };
        if ready.shape.missed > 0 {
            self.notice = Some(Text::new(MISSED));
            return None;
        }
        let at = if let Source::Piece(i) = source { Some(i) } else { None };
        if !self.stand_cut(&ready, piece, at) {
            return None;
        }
        self.cutting = Cutting::Off;
        self.last_wish = wish;
        self.selected = at.or(self.pieces.list.len().checked_sub(1));
        self.offer(ready);
        Some(source)
    }

    /// A piece with other openings; the walls of the tunnels through it are made anew, as an opening may cross them.
    fn stand_cut(&mut self, ready: &tmf_track3d::pieces::folder::Ready, piece: Piece, at: Option<usize>) -> bool {
        let tunnels: Vec<_> = at.map_or(Vec::new(), |i| dig::through(&self.pieces, i));
        let Some(i) = at.filter(|_| !tunnels.is_empty()) else { return self.stand(ready, piece, at) };
        let mut new = self.pieces.clone();
        new.list[i].model = new.number_of(&ready.file);
        match dig::again(&new, &tunnels) {
            Ok(p) => self.settle(p),
            Err(why) => {
                self.notice = Some(told(&why));
                false
            }
        }
    }

    pub fn chosen_openings(&self) -> usize {
        self.selected_piece().and_then(|p| self.pieces.models.get(p.model)).map_or(0, |m| m.openings().len())
    }

    /// Takes the last opening of the chosen piece back, or the one the tool changes.
    pub fn close_opening(&mut self) {
        let change = self.work().and_then(|w| w.change);
        self.cut_escape();
        let (Some(i), Some(piece)) = (self.selected, self.selected_piece()) else { return };
        let Kind::Cut(mut c) = self.pieces.models[piece.model].kind() else { return };
        if c.openings.is_empty() {
            return;
        }
        c.openings.remove(change.unwrap_or(usize::MAX).min(c.openings.len() - 1));
        let file = if c.openings.is_empty() && c.ways.is_empty() { ModelFile::of_block(&c.block) } else { ModelFile::of_cut(&c) };
        match tmf_track3d::pieces::folder::Ready::of(Arc::new(file)) {
            Ok(ready) => {
                if self.stand_cut(&ready, piece, Some(i)) {
                    self.offer(ready);
                }
            }
            Err(why) => self.notice = Some(told(&why)),
        }
    }

    /// One step back in the tool; `true`: it was in use.
    pub(crate) fn cut_escape(&mut self) -> bool {
        let used = !matches!(self.cutting, Cutting::Off);
        self.cutting = Cutting::Off;
        self.generation += u64::from(used);
        used
    }

    pub(crate) fn cut_turn(&mut self, axis: Axis, degrees: f32) -> bool {
        if let Some(t) = self.tunnel_mut() {
            t.turn(axis, degrees);
            return true;
        }
        let Some(w) = self.work_mut() else { return false };
        let around = |v: f32| (v + 180.0).rem_euclid(360.0) - 180.0;
        match axis {
            Axis::Turn => w.wish.turn = around(w.wish.turn + degrees),
            Axis::Tilt => w.wish.tilt = (w.wish.tilt + degrees).clamp(-90.0, 90.0),
            Axis::Roll => {}
        }
        true
    }

    pub(crate) fn cut_raise(&mut self, metres: f32) -> bool {
        if let Some(t) = self.tunnel_mut() {
            t.raise(metres);
            return true;
        }
        self.work_mut().map(|w| w.wish.up = ((w.wish.up + metres) * 1000.0).round() / 1000.0).is_some()
    }

    pub(crate) fn cut_resize(&mut self, factor: f32) -> bool {
        if let Some(t) = self.tunnel_mut() {
            t.resize(factor);
            return true;
        }
        let to = |v: f32| (v * factor).clamp(*SIZES.start(), *SIZES.end());
        self.work_mut().map(|w| (w.wish.width, w.wish.height) = (to(w.wish.width), to(w.wish.height))).is_some()
    }

    pub fn cut_act(&mut self, act: Act) {
        match (act, self.work_mut()) {
            (Act::Tool, _) => self.cut_tool(),
            (Act::Close, _) => self.close_opening(),
            (Act::Change(n), _) => self.cut_change(n),
            (Act::Form(f), Some(w)) => w.wish.set_form(f),
            (Act::Gate(kind), Some(w)) => w.wish.set_gate(kind),
            (Act::Through, Some(w)) => w.wish.depth = if w.wish.depth.is_some() { None } else { Some(8.0) },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LO: Vec3 = Vec3::new(-16.0, 0.0, -16.0);
    const HI: Vec3 = Vec3::new(16.0, 40.0, 16.0);

    #[test]
    fn the_opening_goes_where_the_block_was_clicked() {
        // The wall at -X, seen from there.
        let mut w = Wish::default();
        w.put(Vec3::new(-16.0, 9.0, 3.0), Vec3::NEG_X, 1.0, LO, true);
        let o = w.opening(1.0, LO, HI);
        assert_eq!((w.turn, w.tilt, w.up), (90.0, 0.0, 9.0));
        assert!((o.at - Vec3::new(0.0, 9.0, 3.0)).length() < 1e-3, "{o:?}");
        assert!((o.length - 34.0).abs() < 1e-3, "through the whole block");
        // Another point keeps the direction, near the floor it begins there.
        w.put(Vec3::new(-16.0, 0.8, -5.0), Vec3::Z, 1.0, LO, false);
        assert_eq!((w.turn, w.up), (90.0, 0.0));
        // A niche begins at the clicked side.
        w.depth = Some(6.0);
        let o = w.opening(1.0, LO, HI);
        let [_, _, along] = o.axes();
        let ends = [-0.5, 0.5].map(|e| (o.at + along * (e * o.length)).x);
        assert!((ends[0] + 17.0).abs() < 1e-3 && (ends[1] + 10.0).abs() < 1e-3, "{ends:?}");
    }

    #[test]
    fn an_opening_that_is_there_shows_what_was_chosen_for_it() {
        for (turn, tilt) in [(0.0, 0.0), (90.0, 0.0), (-35.0, 20.0), (0.0, 90.0)] {
            for depth in [None, Some(9.0)] {
                for scale in [1.0, 2.5] {
                    let mut w = Wish { form: Form::Round, side: 1.5, up: 3.25, turn, tilt, width: 10.0, height: 9.0, depth, gate: None };
                    w.set_gate(Some(suggested(w.form)));
                    let made = Opening { gate: w.gate, ..w.opening(scale, LO, HI) };
                    assert_eq!(Wish::of(&made, scale, LO, HI), w, "{turn} {tilt} {depth:?} {scale}");
                }
            }
        }
    }

    #[test]
    fn a_round_opening_is_offered_the_round_gate() {
        let mut w = Wish::default();
        w.set_gate(Some(suggested(w.form)));
        assert_eq!(w.gate.unwrap().kind, GateKind::Slide);
        assert!(w.gate.unwrap().opens.unwrap().for_cars());
        w.set_form(Form::Round);
        assert_eq!(w.gate.unwrap().kind, GateKind::Iris);
        w.set_gate(Some(GateKind::Roll));
        w.set_form(Form::Arch);
        assert_eq!(w.gate.unwrap().kind, GateKind::Roll, "what the player chose stays");
        w.set_gate(None);
        assert!(w.gate.is_none());
    }

    #[test]
    fn from_above_and_in_another_size() {
        let mut w = Wish { width: 6.0, height: 6.0, ..Default::default() };
        w.put(Vec3::new(4.0, 40.0, 5.0), Vec3::Y, 2.0, LO, true);
        let o = w.opening(2.0, LO, HI);
        assert_eq!((o.width, o.height), (3.0, 3.0), "metres of the world, not of the model");
        let ends = o.ends();
        let middle = ends.iter().flatten().sum::<Vec3>() / 8.0;
        assert!((middle - Vec3::new(4.0, 20.0, 5.0)).length() < 1e-3, "{middle}");
        assert!(ends[0].iter().all(|p| p.y > 40.0) && ends[1].iter().all(|p| p.y < 0.0));
    }
}
