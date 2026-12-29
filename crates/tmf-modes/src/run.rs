//! A driven race as it happened, tick by tick: cars, portals and the picture of the modes. Such a race cannot be
//! computed again from its inputs, as the modes act on the cars from outside; it is shown from this record.
//!
//! Time is counted in slots of one physics tick, common to all players. A player's rows lie in parts: a new one starts
//! where the player started again. What a row means is the client's business; here it is a line of 32-bit words.

use crate::firewater::Element;
use crate::football::{BallView, PlayerView, Score};
use crate::items::Item;
use crate::portals::Change;
use crate::{CarView, End, View};

const VERSION: u32 = 1;
/// Bits in the byte of the end of a race: these things follow behind it.
const BALL: u8 = 0x80;
const MACHINES: u8 = 0x40;
/// In the byte of a tank, which holds percent or none.
const BOOSTING: u8 = 0x80;
const NO_TANK: u8 = 0x7f;
pub const MAX_PLAYERS: usize = 4;
/// Rows of all players together: an hour alone, a quarter of an hour with four.
pub const MAX_ROWS: usize = 360_000;
pub const MAX_WORDS: usize = 128;
/// Largest [`Run::to_bytes`] that is read.
pub const MAX_BYTES: usize = 192 << 20;
const MAX_SLOT: u32 = 1_000_000;
const MAX_TEXT: usize = 64 << 10;
const MAX_LIST: usize = 4096;

/// The first row behind a portal is that of `slot`; the row before it, moved by `motion`, joins up with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Jump {
    pub slot: u32,
    /// Quaternion, then the points it leads from and to.
    pub motion: [f32; 10],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub start: u32,
    /// [`Run::words`] for each slot from `start` on.
    pub rows: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    pub name: String,
    pub finish_ms: Option<u32>,
    pub checkpoints: u32,
    pub laps: u32,
    pub parts: Vec<Part>,
    pub jumps: Vec<Jump>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    /// Version of the client that wrote it.
    pub client: String,
    /// [`crate::options::RaceModes`] as the client writes it.
    pub modes: String,
    /// [`crate::objects::Course`] of the track; empty for an ordinary one.
    pub course: String,
    pub words: usize,
    pub players: Vec<Player>,
    /// From that slot on.
    pub views: Vec<(u32, View)>,
    pub gates: Vec<(u32, Change)>,
}

impl Run {
    /// One past the last slot.
    pub fn end(&self) -> u32 {
        let last = |p: &Part| p.start + (p.rows.len() / self.words.max(1)) as u32;
        self.players.iter().filter_map(|p| p.parts.last()).map(last).max().unwrap_or(0)
    }

    /// The row of player `k` at `slot` and the number of its part. Before the first and after the last one the car stands
    /// where it was.
    pub fn row(&self, k: usize, slot: u32) -> Option<(usize, &[u32])> {
        let parts = &self.players.get(k)?.parts;
        let i = parts.partition_point(|p| p.start <= slot).saturating_sub(1);
        let p = parts.get(i)?;
        let last = (p.rows.len() / self.words).checked_sub(1)?;
        let at = (slot.saturating_sub(p.start) as usize).min(last) * self.words;
        Some((i, p.rows.get(at..at + self.words)?))
    }

    pub fn view(&self, slot: u32) -> Option<&View> {
        self.views.partition_point(|(s, _)| *s <= slot).checked_sub(1).map(|i| &self.views[i].1)
    }

    /// Jump of player `k` with `after < slot <= until`.
    pub fn jump(&self, k: usize, after: u32, until: u32) -> Option<&Jump> {
        let jumps = &self.players.get(k)?.jumps;
        jumps.partition_point(|j| j.slot <= until).checked_sub(1).map(|i| &jumps[i]).filter(|j| j.slot > after)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Out(Vec::new());
        w.u32(VERSION);
        for t in [&self.client, &self.modes, &self.course] {
            w.text(t);
        }
        w.u32(self.words as u32);
        w.u32(self.players.len() as u32);
        for p in &self.players {
            w.text(&p.name);
            w.option(p.finish_ms);
            w.u32(p.checkpoints);
            w.u32(p.laps);
            w.u32(p.parts.len() as u32);
            for part in &p.parts {
                w.u32(part.start);
                w.u32((part.rows.len() / self.words) as u32);
                w.rows(&part.rows, self.words);
            }
            w.u32(p.jumps.len() as u32);
            for j in &p.jumps {
                w.u32(j.slot);
                w.floats(&j.motion);
            }
        }
        w.u32(self.views.len() as u32);
        for (slot, v) in &self.views {
            w.u32(*slot);
            w.view(v);
        }
        w.u32(self.gates.len() as u32);
        for (slot, c) in &self.gates {
            w.u32(*slot);
            w.0.extend(c.to_bytes());
        }
        w.0
    }

    /// Of a file from anywhere: every length is checked before memory is taken for it.
    pub fn from_bytes(bytes: &[u8]) -> Result<Run, String> {
        if bytes.len() > MAX_BYTES {
            return Err("the record of the race is too large".into());
        }
        let mut r = In(bytes);
        match r.u32() {
            Some(VERSION) => {}
            Some(v) if v > VERSION => return Err("the replay needs a newer version of OpenTMF".into()),
            _ => return Err(BROKEN.into()),
        }
        let run = r.run().ok_or(BROKEN)?;
        if r.0.is_empty() { Ok(run) } else { Err(BROKEN.into()) }
    }
}

const BROKEN: &str = "the record of the race is damaged";

struct Out(Vec<u8>);

/// For a value that runs on evenly the difference to where it would be is small.
fn expected(before: &[u32; 2], n: usize) -> u32 {
    match n {
        0 => 0,
        1 => before[0],
        _ => before[0].wrapping_mul(2).wrapping_sub(before[1]),
    }
}

impl Out {
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }

    fn text(&mut self, t: &str) {
        self.u32(t.len() as u32);
        self.0.extend(t.as_bytes());
    }

    fn option(&mut self, v: Option<u32>) {
        self.u32(v.unwrap_or(u32::MAX));
    }

    fn floats(&mut self, v: &[f32]) {
        v.iter().for_each(|f| self.u32(f.to_bits()));
    }

    fn flags(&mut self, v: &[bool]) {
        self.u32(v.len() as u32);
        self.0.extend(v.iter().map(|b| u8::from(*b)));
    }

    /// Column by column and in each the four bytes apart, which packs best.
    fn rows(&mut self, rows: &[u32], words: usize) {
        let n = rows.len() / words;
        for c in 0..words {
            let from = self.0.len();
            self.0.resize(from + 4 * n, 0);
            let planes = &mut self.0[from..];
            let mut before = [0; 2];
            for t in 0..n {
                let v = rows[t * words + c];
                let d = v.wrapping_sub(expected(&before, t)) as i32;
                // Small values of either sign have small numbers.
                let z = ((d << 1) ^ (d >> 31)) as u32;
                for (b, byte) in z.to_le_bytes().into_iter().enumerate() {
                    planes[b * n + t] = byte;
                }
                before = [v, before[0]];
            }
        }
    }

    fn item(&mut self, i: Item) {
        self.0.push(Item::ALL.iter().position(|a| *a == i).unwrap_or(0) as u8);
    }

    fn view(&mut self, v: &View) {
        self.u32(v.cars.len() as u32);
        for c in &v.cars {
            let element = c.element.map_or(0, |e| 1 + u8::from(e == Element::Water));
            let bits = [c.shield, c.surge, c.spinning, c.at_gate, c.hand.is_some(), c.waits.is_some()];
            self.0.push(bits.iter().enumerate().fold(element << 6, |b, (i, on)| b | u8::from(*on) << i));
            self.item(c.hand.unwrap_or(Item::ALL[0]));
            let (here, needed) = c.waits.unwrap_or_default();
            self.0.extend([here, needed]);
            self.0.extend(c.closed.to_le_bytes());
        }
        self.flags(&v.boxes);
        self.u32(v.traps.len() as u32);
        for (i, p) in &v.traps {
            self.item(*i);
            self.floats(p);
        }
        self.u32(v.fences.len() as u32);
        v.fences.iter().flatten().for_each(|p| self.floats(p));
        self.u32(v.tows.len() as u32);
        for (a, b) in &v.tows {
            self.0.extend([*a as u8, *b as u8]);
        }
        self.u32(v.shots.len() as u32);
        for (i, a, b) in &v.shots {
            self.item(*i);
            self.floats(a);
            self.floats(b);
        }
        self.flags(&v.plates);
        self.flags(&v.joins);
        self.u32(v.opened.len() as u32);
        v.opened.iter().for_each(|f| self.u32(*f as u32));
        // Ball and machines stand behind the end of what version 1 knows; without them the bytes are those of before.
        let machines = v.on != 0 || v.lifts != 0;
        self.0.push(v.over.map_or(0, |e| 1 + u8::from(e == End::Abandoned)) | if v.ball.is_some() { BALL } else { 0 } | if machines { MACHINES } else { 0 });
        self.option(v.team_ms);
        if let Some(b) = &v.ball {
            [b.at, b.before, b.velocity].iter().for_each(|p| self.floats(p));
            self.0.extend([b.goals[0], b.goals[1], u8::from(b.golden)]);
            self.u32(b.clock_ms);
            self.u32(b.kickoff_ms);
            self.u32(b.pads);
            for c in &v.cars {
                let tank = c.play.tank.map_or(NO_TANK, |t| t.min(100));
                self.0.extend([c.team.map_or(0, |t| 1 + t), tank | if c.play.boosting { BOOSTING } else { 0 }]);
                self.0.extend(c.play.score.0);
            }
        }
        if machines {
            self.0.extend(v.on.to_le_bytes());
            self.0.extend(v.lifts.to_le_bytes());
        }
    }
}

struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)?.try_into().ok().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take(8)?.try_into().ok().map(u64::from_le_bytes)
    }

    fn option(&mut self) -> Option<Option<u32>> {
        self.u32().map(|v| (v != u32::MAX).then_some(v))
    }

    fn slot(&mut self) -> Option<u32> {
        self.u32().filter(|s| *s <= MAX_SLOT)
    }

    fn text(&mut self) -> Option<String> {
        let n = self.count(MAX_TEXT, 1)?;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }

    /// Length of a list of things that take at least `bytes` each: never more than what is there.
    fn count(&mut self, most: usize, bytes: usize) -> Option<usize> {
        let n = self.u32()? as usize;
        (n <= most && n.checked_mul(bytes)? <= self.0.len()).then_some(n)
    }

    fn list<T>(&mut self, most: usize, bytes: usize, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let n = self.count(most, bytes)?;
        (0..n).map(|_| one(self)).collect()
    }

    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = f32::from_bits(self.u32()?);
        }
        out.iter().all(|v| v.is_finite()).then_some(out)
    }

    fn flags(&mut self) -> Option<Vec<bool>> {
        self.list(MAX_LIST, 1, |r| r.u8().map(|b| b != 0))
    }

    fn rows(&mut self, n: usize, words: usize) -> Option<Vec<u32>> {
        let all = self.take(n.checked_mul(words)?.checked_mul(4)?)?;
        let mut rows = vec![0; n * words];
        for (c, planes) in all.chunks_exact(4 * n).enumerate() {
            let mut before = [0; 2];
            for t in 0..n {
                let z = u32::from_le_bytes(std::array::from_fn(|b| planes[b * n + t]));
                let d = (z >> 1) ^ (z & 1).wrapping_neg();
                let v = expected(&before, t).wrapping_add(d);
                rows[t * words + c] = v;
                before = [v, before[0]];
            }
        }
        Some(rows)
    }

    fn item(&mut self) -> Option<Item> {
        Item::ALL.get(usize::from(self.u8()?)).copied()
    }

    fn car(&mut self) -> Option<CarView> {
        let bits = self.u8()?;
        let on = |i: u8| bits >> i & 1 != 0;
        let (hand, here, needed) = (self.item()?, self.u8()?, self.u8()?);
        Some(CarView {
            hand: on(4).then_some(hand),
            shield: on(0),
            surge: on(1),
            spinning: on(2),
            element: [None, Some(Element::Fire), Some(Element::Water), None][usize::from(bits >> 6)],
            closed: self.u64()?,
            at_gate: on(3),
            waits: on(5).then_some((here, needed)),
            ..CarView::default()
        })
    }

    fn view(&mut self) -> Option<View> {
        let (mut v, behind) = self.first_view()?;
        if behind & BALL != 0 {
            let b = BallView {
                at: self.floats()?,
                before: self.floats()?,
                velocity: self.floats()?,
                goals: [self.u8()?, self.u8()?],
                golden: self.u8()? != 0,
                clock_ms: self.u32()?,
                kickoff_ms: self.u32()?,
                pads: self.u32()?,
            };
            for c in &mut v.cars {
                c.team = self.u8()?.checked_sub(1).map(|t| t & 1);
                let tank = self.u8()?;
                let score = Score(self.take(4)?.try_into().ok()?);
                c.play = PlayerView { tank: Some(tank & !BOOSTING).filter(|t| *t <= 100), boosting: tank & BOOSTING != 0, score };
            }
            v.ball = Some(b);
        }
        if behind & MACHINES != 0 {
            (v.on, v.lifts) = (self.u64()?, self.u64()?);
        }
        Some(v)
    }

    /// What version 1 knows, and the bits of what follows.
    fn first_view(&mut self) -> Option<(View, u8)> {
        let mut behind = 0;
        let v = View {
            cars: self.list(MAX_PLAYERS, 12, Self::car)?,
            boxes: self.flags()?,
            traps: self.list(MAX_LIST, 13, |r| Some((r.item()?, r.floats()?)))?,
            fences: self.list(MAX_LIST, 24, |r| Some([r.floats()?, r.floats()?]))?,
            tows: self.list(MAX_LIST, 2, |r| Some((usize::from(r.u8()?), usize::from(r.u8()?))))?,
            shots: self.list(MAX_LIST, 25, |r| Some((r.item()?, r.floats()?, r.floats()?)))?,
            plates: self.flags()?,
            joins: self.flags()?,
            opened: self.list(MAX_LIST, 4, |r| r.u32().map(|f| f as usize))?,
            over: match self.u8().inspect(|b| behind = *b)? & !(BALL | MACHINES) {
                0 => None,
                1 => Some(End::Finished),
                _ => Some(End::Abandoned),
            },
            team_ms: self.option()?,
            ball: None,
            on: 0,
            lifts: 0,
        };
        Some((v, behind))
    }

    fn player(&mut self, words: usize, left: &mut usize) -> Option<Player> {
        let (name, finish_ms, checkpoints, laps) = (self.text()?, self.option()?, self.u32()?, self.u32()?);
        let mut end = 0;
        let parts = self.list(MAX_ROWS, 8, |r| {
            let start = r.slot().filter(|s| *s >= end)?;
            let n = r.u32().filter(|n| (1..=*left).contains(&(*n as usize)))?;
            *left -= n as usize;
            end = start + n;
            Some(Part { start, rows: r.rows(n as usize, words)? })
        })?;
        let jumps = self.list(MAX_ROWS, 44, |r| Some(Jump { slot: r.slot()?, motion: r.floats()? }))?;
        (!parts.is_empty() && jumps.is_sorted_by_key(|j| j.slot)).then_some(Player { name, finish_ms, checkpoints, laps, parts, jumps })
    }

    fn run(&mut self) -> Option<Run> {
        let (client, modes, course) = (self.text()?, self.text()?, self.text()?);
        let words = Some(self.u32()? as usize).filter(|w| (1..=MAX_WORDS).contains(w))?;
        let mut left = MAX_ROWS;
        let players = self.list(MAX_PLAYERS, 1, |r| r.player(words, &mut left))?;
        let views = self.list(MAX_ROWS, 4, |r| Some((r.slot()?, r.view()?)))?;
        let gates = self.list(MAX_ROWS, 4 + Change::BYTES, |r| Some((r.slot()?, Change::from_bytes(r.take(Change::BYTES)?)?)))?;
        let sorted = views.is_sorted_by_key(|(s, _)| *s) && gates.is_sorted_by_key(|(s, _)| *s);
        (!players.is_empty() && sorted).then_some(Run { client, modes, course, words, players, views, gates })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portals::Gate;

    fn part(start: u32, n: u32, words: usize) -> Part {
        let word = |t: u32, c: u32| match c {
            0 => (100.0 + 0.37 * t as f32).to_bits(),
            1 => (-0.001 * (t * t) as f32).to_bits(),
            2 => t.wrapping_mul(0x9e37_79b9),
            _ => c,
        };
        Part { start, rows: (0..n).flat_map(|t| (0..words as u32).map(move |c| word(t, c))).collect() }
    }

    fn view() -> View {
        View {
            cars: vec![
                CarView { hand: Some(Item::Oil), shield: true, spinning: true, closed: 1 << 63, waits: Some((1, 2)), element: Some(Element::Water), ..Default::default() },
                CarView { surge: true, at_gate: true, element: Some(Element::Fire), ..Default::default() },
            ],
            boxes: vec![true, false],
            traps: vec![(Item::ALL[3], [1.0, 2.0, 3.0])],
            fences: vec![[[1.0; 3], [2.0; 3]]],
            tows: vec![(1, 0)],
            shots: vec![(Item::Comet, [0.5; 3], [0.75; 3])],
            plates: vec![true],
            joins: vec![false, true],
            opened: vec![7],
            over: Some(End::Abandoned),
            team_ms: Some(61_230),
            ball: None,
            on: 1 << 63 | 5,
            lifts: 1 << 31,
        }
    }

    fn run() -> Run {
        let gate = Gate::new([10.0, 2.0, 5.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]).unwrap();
        let change = |tick, gate| Change { owner: 1, slot: 0, tick, gate };
        let first = Player {
            name: "Player 1".into(),
            finish_ms: Some(1230),
            checkpoints: 3,
            laps: 1,
            parts: vec![part(0, 40, 5), part(60, 3, 5)],
            jumps: vec![Jump { slot: 12, motion: [0.0, 1.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0] }],
        };
        let second = Player { name: "Player 2".into(), parts: vec![part(5, 70, 5)], ..Default::default() };
        Run {
            client: "0.0.0".into(),
            modes: "modes = [\"portal\"]".into(),
            course: String::new(),
            words: 5,
            players: vec![first, second],
            views: vec![(0, View::default()), (9, view())],
            gates: vec![(3, change(1, Some(gate))), (8, change(2, None))],
        }
    }

    #[test]
    fn a_run_goes_there_and_back() {
        let r = run();
        assert_eq!(Run::from_bytes(&r.to_bytes()).unwrap(), r);
    }

    #[test]
    fn every_slot_has_the_row_of_its_part() {
        let r = run();
        assert_eq!(r.end(), 75);
        let row = |k, slot| r.row(k, slot).map(|(p, row)| (p, row[0])).unwrap();
        let x = |t: u32| (100.0 + 0.37 * t as f32).to_bits();
        assert_eq!((row(0, 0).1, row(0, 39).1, row(0, 50).1), (x(0), x(39), x(39)), "stands after its last row");
        assert_eq!((row(0, 60).0, row(0, 61).1, row(0, 900).1), (1, x(1), x(2)));
        assert_eq!((row(1, 0).1, row(1, 5).1, row(1, 6).1), (x(0), x(0), x(1)), "waits before its first row");
        assert!(r.row(2, 0).is_none());
        assert_eq!((r.view(8).unwrap().cars.len(), r.view(9).unwrap().cars.len()), (0, 2));
        assert_eq!([r.jump(0, 10, 11), r.jump(0, 12, 20)], [None, None]);
        assert_eq!(r.jump(0, 11, 12).unwrap().slot, 12);
    }

    #[test]
    fn cut_or_changed_bytes_are_refused_or_read_but_never_break_anything() {
        let all = run().to_bytes();
        for n in 0..all.len() {
            assert!(Run::from_bytes(&all[..n]).is_err(), "{n}");
        }
        let longer: Vec<u8> = all.iter().copied().chain([0]).collect();
        assert!(Run::from_bytes(&longer).is_err());
        for i in 0..all.len() {
            for v in [0, 1, 0x7f, 0xff] {
                let mut b = all.clone();
                b[i] = v;
                if let Ok(r) = Run::from_bytes(&b) {
                    // Whatever it says, it can be shown.
                    for slot in [0, 1, 40, r.end(), u32::MAX] {
                        assert!((0..r.players.len()).all(|k| r.row(k, slot).is_some_and(|(_, row)| row.len() == r.words)));
                        r.view(slot);
                    }
                }
            }
        }
    }

    #[test]
    fn stated_lengths_take_no_memory() {
        let r = Run { players: vec![Player { parts: vec![part(0, 1, 5)], ..Default::default() }], words: 5, ..Default::default() };
        let good = r.to_bytes();
        let at = good.windows(4).position(|w| w == 5u32.to_le_bytes()).unwrap();
        for (offset, name) in [(0, "words"), (4, "players"), (8, "name"), (24, "parts"), (28, "start"), (32, "rows")] {
            for stated in [u32::MAX, 0x7fff_ffff, 1 << 28] {
                let mut b = good.clone();
                b[at + offset..at + offset + 4].copy_from_slice(&stated.to_le_bytes());
                assert!(Run::from_bytes(&b).is_err(), "{name} {stated}");
            }
        }
        let mut newer = good;
        newer[0] = 9;
        assert!(Run::from_bytes(&newer).unwrap_err().contains("newer"));
    }
}
