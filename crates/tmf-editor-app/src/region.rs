//! Work on a box of cells: fill, replace, empty, copy, cut and turn, each one undo step. An own addition of the editor
//! "OpenTMF", not in the original game. The clipboard and pasting are those of `state.rs`.
//!
//! Terrain and the end pieces of open sides are never part of it: the game derives both. A block belongs to the box
//! when all its cells do; one that reaches out stays as it is and is counted.

use tmf_editor::challenge::{Block, flags};
use tmf_editor::map::{Convention, placed_units};

use crate::blockmesh::BlockMeshes;
use crate::mirror::{Across, Mirrors, Partner};
use crate::state::EditorState;

/// Both corners belong to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cells {
    pub lo: [i32; 3],
    pub hi: [i32; 3],
}

impl Cells {
    pub fn between(a: [i32; 3], b: [i32; 3]) -> Cells {
        Cells { lo: std::array::from_fn(|k| a[k].min(b[k])), hi: std::array::from_fn(|k| a[k].max(b[k])) }
    }

    pub fn size(&self) -> [i32; 3] {
        std::array::from_fn(|k| self.hi[k] - self.lo[k] + 1)
    }

    pub fn holds(&self, c: &[i32; 3]) -> bool {
        (0..3).all(|k| (self.lo[k]..=self.hi[k]).contains(&c[k]))
    }
}

/// What an action did, for the line under the tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Done {
    pub changed: usize,
    /// Blocks that reach out of the box, or found no place.
    pub left_out: usize,
}

/// What becomes of a pasted block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Set,
    /// Set, and something goes for it.
    Over,
    Out,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pasted {
    pub set: usize,
    /// Blocks of the track that went away.
    pub replaced: usize,
    pub left_out: usize,
}

impl EditorState {
    /// Indices of the blocks inside, and how many reach out.
    pub fn blocks_in(&self, r: &Cells) -> (Vec<usize>, usize) {
        let (mut inside, mut out) = (Vec::new(), 0);
        for (i, b) in self.map.blocks().iter().enumerate() {
            if b.is_free() || self.cat.get(&b.name).is_none_or(|i| i.is_clip() || i.is_terrain()) {
                continue;
            }
            let cells = self.footprint(b);
            match cells.iter().filter(|c| r.holds(c)).count() {
                0 => {}
                n if n == cells.len() => inside.push(i),
                _ => out += 1,
            }
        }
        (inside, out)
    }

    /// Names of the blocks inside with their number, the most frequent first.
    pub fn kinds_in(&self, r: &Cells) -> Vec<(String, usize)> {
        let mut n = std::collections::BTreeMap::<&str, usize>::new();
        for i in self.blocks_in(r).0 {
            *n.entry(&self.map.blocks()[i].name).or_default() += 1;
        }
        let mut all: Vec<_> = n.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        all.sort_by_key(|(_, v)| std::cmp::Reverse(*v));
        all
    }

    fn take(&mut self, all: &[usize]) {
        for &i in all.iter().rev() {
            self.map.remove(i);
        }
    }

    pub fn clear_region(&mut self, r: &Cells) -> Done {
        let (inside, left_out) = self.blocks_in(r);
        if !inside.is_empty() {
            self.checkpoint();
            self.take(&inside);
            self.changed();
        }
        Done { changed: inside.len(), left_out }
    }

    pub fn copy_region(&mut self, r: &Cells) -> Done {
        let (inside, left_out) = self.blocks_in(r);
        self.copy_blocks(&inside, r.lo, r.size());
        Done { changed: inside.len(), left_out }
    }

    pub fn cut_region(&mut self, r: &Cells) -> Done {
        self.copy_region(r);
        self.clear_region(r)
    }

    /// How many blocks filling would place at most: the free cells over the cells of the chosen block.
    pub fn fill_most(&self, r: &Cells) -> usize {
        let s = r.size();
        if self.terrain_selected().is_some() {
            return (s[0] * s[2]) as usize;
        }
        let taken = self.map.occupancy(&self.cat).keys().filter(|c| r.holds(c)).count();
        let each = self.candidate().map_or(1, |b| self.footprint(&b).len().max(1));
        ((s[0] * s[1] * s[2]) as usize).saturating_sub(taken) / each
    }

    /// Puts the chosen block, in the direction of the cursor, wherever it fits. What stands there stays, also with the
    /// building bans off.
    pub fn fill_region(&mut self, r: &Cells) -> Result<Done, String> {
        let name = self.toolbar.selected().ok_or("no block selected")?.to_string();
        if self.terrain_selected().is_some() {
            let columns: Vec<[i32; 2]> = (r.lo[0]..=r.hi[0]).flat_map(|x| (r.lo[2]..=r.hi[2]).map(move |z| [x, z])).collect();
            return self.paint_cells(&columns, &name).map(|changed| Done { changed, left_out: 0 });
        }
        let mut site = self.site();
        let before = self.map.challenge.blocks.clone();
        let mut changed = 0;
        for y in r.lo[1]..=r.hi[1] {
            for z in r.lo[2]..=r.hi[2] {
                for x in r.lo[0]..=r.hi[0] {
                    if site.taken(&[x, y, z]) {
                        continue;
                    }
                    let Some(b) = self.candidate_in(&site, [x, y, z]) else { continue };
                    let cells = self.footprint(&b);
                    if cells.iter().any(|c| !r.holds(c) || site.taken(c)) || self.problem_on(&site, &b).is_some() {
                        continue;
                    }
                    self.put_on(&mut site, b);
                    changed += 1;
                }
            }
        }
        if changed == 0 {
            return Err("the block fits nowhere in the area".into());
        }
        self.finish(before, changed);
        Ok(Done { changed, left_out: 0 })
    }

    /// The chosen block instead of every block `old` inside, at the same place in the same direction.
    pub fn replace_in_region(&mut self, r: &Cells, old: &str) -> Result<Done, String> {
        let new = self.toolbar.selected().ok_or("no block selected")?.to_string();
        let info = self.cat.get(&new).filter(|i| !i.is_terrain()).ok_or("this block cannot stand for another")?.clone();
        let (inside, _) = self.blocks_in(r);
        let before = self.map.challenge.blocks.clone();
        let mut site = self.site();
        let mut done = Done::default();
        for i in inside.into_iter().filter(|&i| before[i].name == old && old != new) {
            let was = &before[i];
            let ground = if was.is_ground() { info.has_ground() } else { !info.has_air() };
            let b = Block::new(&new, was.pos, was.dir, if ground { flags::GROUND } else { 0 });
            // Another shape would leave the place of the old one.
            let fits = placed_units(&info, &b, Convention::GAME).iter().all(|u| r.holds(&u.cell));
            // Out of the way for the check; it keeps its place in the file.
            let cells = self.footprint(was);
            site.lift(i, &cells);
            let kept = std::mem::replace(&mut self.map.challenge.blocks[i], Block::new("", [0; 3], was.dir, 0));
            if fits && self.problem_on(&site, &b).is_none() {
                site.set_down(i, &self.footprint(&b));
                self.map.challenge.blocks[i] = b;
                done.changed += 1;
            } else {
                self.map.challenge.blocks[i] = kept;
                site.set_down(i, &cells);
                done.left_out += 1;
            }
        }
        self.finish(before, done.changed);
        Ok(done)
    }

    /// Everything inside a quarter turn on, around the low corner; the box as it lies then. Nothing happens when a
    /// block would not fit.
    pub fn turn_region(&mut self, r: &Cells) -> Result<Cells, String> {
        let (inside, _) = self.blocks_in(r);
        let keep = self.clipboard.take();
        self.copy_blocks(&inside, r.lo, r.size());
        // Pasting puts the blocks' own low corner at the place given; empty cells of the box beside them count here.
        let quarter = tmf_editor::Dir::from_u8(1);
        let turn = |c: [i32; 3]| Convention::GAME.turn((c[0], c[2]), quarter);
        let low = |all: &mut dyn Iterator<Item = (i32, i32)>| all.reduce(|a, b| (a.0.min(b.0), a.1.min(b.1))).unwrap_or_default();
        let s = r.size();
        let corner = low(&mut [turn([0; 3]), turn([s[0] - 1, 0, s[2] - 1])].into_iter());
        let first = low(&mut self.clipboard.iter().flat_map(|c| &c.blocks).flat_map(|(_, cells)| cells).map(|c| turn(*c)));
        let turned = self.pasted([r.lo[0] + first.0 - corner.0, r.lo[1], r.lo[2] + first.1 - corner.1], quarter);
        self.clipboard = keep;
        let before = self.map.challenge.blocks.clone();
        self.take(&inside);
        self.put_all(turned.into_iter().map(|(b, _)| b), before, inside.len())?;
        Ok(Cells { lo: r.lo, hi: [r.lo[0] + s[2] - 1, r.hi[1], r.lo[2] + s[0] - 1] })
    }

    /// The blocks of `from`, which are in the clipboard, go to the cursor. All or none.
    pub fn move_region(&mut self, from: &Cells) -> Result<Done, String> {
        let (inside, _) = self.blocks_in(from);
        if self.paste_outside() {
            return Err("outside the map".into());
        }
        let to = self.pasted(self.cursor.cell, self.cursor.dir);
        let before = self.map.challenge.blocks.clone();
        self.take(&inside);
        self.put_all(to.into_iter().map(|(b, _)| b), before, inside.len())?;
        Ok(Done { changed: inside.len(), left_out: 0 })
    }

    /// Everything inside as in a mirror. Blocks without a mirror image stay as they are; their names. Nothing happens
    /// when a block would not fit.
    pub fn mirror_region(&mut self, r: &Cells, across: Across, meshes: &mut BlockMeshes, mirrors: &mut Mirrors) -> Result<Vec<String>, String> {
        let (inside, _) = self.blocks_in(r);
        let k = if across == Across::X { 0 } else { 2 };
        let (mut gone, mut new, mut without) = (Vec::new(), Vec::new(), Vec::new());
        for i in inside {
            let b = &self.map.blocks()[i];
            let (name, variant, dir) = match mirrors.partner(&self.cat, meshes, &self.map.grid, b, across) {
                Partner::Is { name, variant, dir } => (name, variant, dir),
                Partner::None => {
                    without.push(b.name.clone());
                    continue;
                }
                Partner::Unknown => return Err("the models are still loading".into()),
            };
            let cells = self.footprint(b);
            let (lo, hi) = (cells.iter().map(|c| c[k]).min().unwrap_or(0), cells.iter().map(|c| c[k]).max().unwrap_or(0));
            let mut m = b.clone();
            (m.name, m.dir, m.flags) = (name, dir, b.flags & !flags::VARIANT_MASK | variant);
            // `pos` is the low corner of the box, which is as wide as before.
            m.pos[k] = (i32::from(b.pos[k]) + r.lo[k] + r.hi[k] - lo - hi) as u8;
            gone.push(i);
            new.push(m);
        }
        let before = self.map.challenge.blocks.clone();
        self.take(&gone);
        self.put_all(new, before, gone.len())?;
        without.sort();
        without.dedup();
        Ok(without)
    }

    /// The clipboard at the cursor and what becomes of each block, without a change. With `from` it is a move from there.
    pub fn paste_preview(&mut self, from: Option<&Cells>) -> Vec<(Block, Vec<[i32; 3]>, Fit)> {
        let before = self.map.challenge.blocks.clone();
        let out = match from {
            None => self.lay_over().0,
            Some(r) => {
                let inside = self.blocks_in(r).0;
                self.take(&inside);
                let all_out = self.paste_outside();
                let mut site = self.site();
                let mut out = Vec::new();
                for (b, cells) in self.pasted(self.cursor.cell, self.cursor.dir) {
                    let fits = !all_out && self.problem_on(&site, &b).is_none();
                    if fits {
                        self.put_on(&mut site, b.clone());
                    }
                    out.push((b, cells, if fits { Fit::Set } else { Fit::Out }));
                }
                out
            }
        };
        self.map.challenge.blocks = before;
        out
    }

    /// Pastes the clipboard at the cursor. Every block that lies inside the building area is set and takes the place of
    /// the blocks in its cells; the others are left out and nothing changes where they would be. With the building bans
    /// off nothing is replaced.
    pub fn paste_over(&mut self) -> Pasted {
        let before = self.map.challenge.blocks.clone();
        let (all, mut gone) = self.lay_over();
        gone.sort_unstable();
        self.take(&gone);
        let left_out = all.iter().filter(|b| b.2 == Fit::Out).count();
        let done = Pasted { set: all.len() - left_out, replaced: gone.len(), left_out };
        self.finish(before, done.set);
        done
    }

    /// Adds the pasted blocks to the track; the numbers of the old blocks they replace, which are still in the list
    /// but without a name.
    #[allow(clippy::type_complexity)]
    fn lay_over(&mut self) -> (Vec<(Block, Vec<[i32; 3]>, Fit)>, Vec<usize>) {
        let old = self.map.blocks().len();
        let mut site = self.site();
        let (mut out, mut gone) = (Vec::new(), Vec::new());
        for (b, cells) in self.pasted(self.cursor.cell, self.cursor.dir) {
            if self.outside(&cells) {
                out.push((b, cells, Fit::Out));
                continue;
            }
            // Never one that was just pasted.
            let mut under = if self.free_build { Vec::new() } else { site.blocks_at(&cells) };
            under.retain(|i| *i < old);
            let lifted: Vec<_> = under
                .iter()
                .map(|&i| {
                    let covers = self.footprint(&self.map.blocks()[i]);
                    site.lift(i, &covers);
                    let nothing = Block::new("", [0; 3], tmf_editor::Dir::North, 0);
                    (i, covers, std::mem::replace(&mut self.map.challenge.blocks[i], nothing))
                })
                .collect();
            if self.problem_on(&site, &b).is_none() {
                self.put_on(&mut site, b.clone());
                out.push((b, cells, if under.is_empty() { Fit::Set } else { Fit::Over }));
                gone.extend(under);
            } else {
                for (i, covers, block) in lifted {
                    self.map.challenge.blocks[i] = block;
                    site.set_down(i, &covers);
                }
                out.push((b, cells, Fit::Out));
            }
        }
        (out, gone)
    }

    /// All of `new` or, back at `before`, none.
    fn put_all(&mut self, new: impl IntoIterator<Item = Block>, before: Vec<Block>, changed: usize) -> Result<(), String> {
        let mut site = self.site();
        for b in new {
            if let Some(why) = self.problem_on(&site, &b) {
                self.map.challenge.blocks = before;
                return Err(why);
            }
            self.put_on(&mut site, b);
        }
        self.finish(before, changed);
        Ok(())
    }

    fn finish(&mut self, before: Vec<Block>, changed: usize) {
        if changed > 0 {
            self.push_undo(before);
            self.changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::state;

    fn put(s: &mut EditorState, name: &str, c: [i32; 3]) {
        assert!(s.toolbar.select_name(name));
        s.set_cursor(c);
        s.place().unwrap();
    }

    #[test]
    fn a_box_is_filled_emptied_and_cut_in_one_step_each() {
        let mut s = state();
        put(&mut s, "TCheckpoint", [5, 1, 5]);
        let r = Cells::between([6, 2, 7], [4, 1, 4]);
        assert_eq!(r.size(), [3, 2, 4]);
        assert!(s.toolbar.select_name("TLong"));
        // Two cells deep: the checkpoint costs its column of the ground layer one of two.
        let done = s.fill_region(&r).unwrap();
        assert_eq!(done.changed, 11);
        assert!(s.map.blocks().iter().all(|b| s.footprint(b).iter().all(|c| r.holds(c))));
        assert_eq!(s.blocks_in(&r).0.len(), 12);
        let narrow = Cells { hi: [6, 2, 4], ..r };
        assert_eq!(s.clear_region(&narrow), Done { changed: 0, left_out: 5 });
        assert_eq!(s.cut_region(&r), Done { changed: 12, left_out: 0 });
        assert!(s.map.blocks().is_empty());
        s.set_cursor([20, 1, 20]);
        assert_eq!(s.paste(), Ok(12));
        assert!(s.undo() && s.map.blocks().is_empty());
        assert!(s.undo() && s.map.blocks().len() == 12);
        assert!(s.undo() && s.map.blocks().len() == 1);
    }

    /// A block wider than the area: a reason instead of silence, and what stands there stays.
    #[test]
    fn filling_without_room_says_so() {
        let mut s = state();
        put(&mut s, "TCheckpoint", [5, 1, 5]);
        let was = s.map.blocks().to_vec();
        assert!(s.toolbar.select_name("TLong"));
        let narrow = Cells::between([4, 1, 5], [6, 1, 5]);
        assert_eq!(s.fill_region(&narrow), Err("the block fits nowhere in the area".into()));
        assert_eq!(s.map.blocks(), &was[..]);
        assert!(s.undo() && s.map.blocks().is_empty(), "no empty undo step");
    }

    #[test]
    fn filling_never_stacks() {
        let mut s = state();
        s.free_build = true;
        put(&mut s, "TCheckpoint", [5, 1, 5]);
        assert!(s.toolbar.select_name("TFinish"));
        assert_eq!(s.fill_region(&Cells::between([4, 1, 4], [6, 1, 6])).unwrap().changed, 8);
    }

    #[test]
    fn one_kind_is_replaced_where_the_other_fits() {
        let mut s = state();
        for x in [4, 5, 6] {
            put(&mut s, "TCheckpoint", [x, 1, 4]);
        }
        put(&mut s, "TFinish", [5, 1, 5]);
        let r = Cells::between([4, 1, 4], [6, 1, 5]);
        assert_eq!(s.kinds_in(&r), [("TCheckpoint".to_string(), 3), ("TFinish".to_string(), 1)]);
        assert!(s.toolbar.select_name("TLong"));
        assert_eq!(s.replace_in_region(&r, "TCheckpoint"), Ok(Done { changed: 2, left_out: 1 }));
        assert_eq!(s.kinds_in(&r), [("TLong".to_string(), 2), ("TCheckpoint".to_string(), 1), ("TFinish".to_string(), 1)]);
        assert!(s.undo());
        assert_eq!(s.kinds_in(&r)[0].1, 3);
    }

    #[test]
    fn a_box_moves_over_its_own_place_in_one_step() {
        let mut s = state();
        put(&mut s, "TLong", [10, 2, 10]);
        put(&mut s, "TCheckpoint", [10, 2, 12]);
        let r = Cells::between([10, 2, 10], [10, 2, 12]);
        s.copy_region(&r);
        s.set_cursor([10, 2, 11]);
        s.move_region(&r).unwrap();
        let at: Vec<_> = s.map.blocks().iter().map(|b| b.pos).collect();
        assert_eq!(at, [[10, 2, 11], [10, 2, 13]]);
        assert!(s.undo());
        s.set_cursor([10, 2, 30]);
        let was = s.map.blocks().to_vec();
        assert!(s.move_region(&r).is_err());
        assert_eq!(s.map.blocks(), &was[..], "all or none");
    }

    fn seen(s: &EditorState) -> Vec<(String, [u8; 3])> {
        s.map.blocks().iter().map(|b| (b.name.clone(), b.pos)).collect()
    }

    /// Over each border and the top: what lies inside is set, the rest is left out; undo and redo bring all back.
    #[test]
    fn a_box_half_over_the_border() {
        let mut s = state();
        // `TLong` is two cells long.
        put(&mut s, "TLong", [10, 2, 10]);
        put(&mut s, "TCheckpoint", [11, 2, 10]);
        put(&mut s, "TCheckpoint", [11, 3, 11]);
        let was = s.map.blocks().to_vec();
        let r = Cells::between([10, 2, 10], [11, 3, 11]);
        assert_eq!(s.cut_region(&r).changed, 3);
        let [w, h, d] = s.map.grid.size.map(|v| v as i32);
        let (long, one) = ("TLong".to_string(), "TCheckpoint".to_string());
        let at = |x: i32, y: i32, z: i32| [x as u8, y as u8, z as u8];
        let cases = [
            ([w - 1, 2, 10], vec![(long.clone(), at(w - 1, 2, 10))]),
            ([-1, 2, 10], vec![(one.clone(), at(0, 2, 10)), (one.clone(), at(0, 3, 11))]),
            ([10, 2, d - 1], vec![(one.clone(), at(11, 2, d - 1))]),
            ([10, 2, -1], vec![(one.clone(), at(11, 3, 0))]),
            ([10, h - 1, 10], vec![(long.clone(), at(10, h - 1, 10)), (one.clone(), at(11, h - 1, 10))]),
        ];
        for (cell, expected) in cases {
            s.cursor.cell = cell;
            let colours: Vec<Fit> = s.paste_preview(None).iter().map(|b| b.2).collect();
            assert!(s.map.blocks().is_empty(), "the preview changes nothing");
            let done = s.paste_over();
            assert_eq!(seen(&s), expected, "{cell:?}");
            assert_eq!(done, Pasted { set: expected.len(), replaced: 0, left_out: 3 - expected.len() });
            assert_eq!(colours.iter().filter(|c| **c == Fit::Out).count(), done.left_out);
            assert!(s.undo() && s.map.blocks().is_empty());
            assert!(s.redo());
            assert_eq!(seen(&s), expected);
            assert!(s.undo());
        }
        assert!(s.undo());
        assert_eq!(s.map.blocks(), &was[..], "cutting taken back");
    }

    /// Pasted blocks take the place of whole blocks; under the holes of the copy everything stays.
    #[test]
    fn pasting_replaces_what_is_there() {
        let mut s = state();
        put(&mut s, "TCheckpoint", [10, 2, 10]);
        put(&mut s, "TCheckpoint", [12, 2, 10]);
        s.copy_region(&Cells::between([10, 2, 10], [12, 2, 10]));
        // Reaches into the first cell from behind, stands in the hole, stands beside.
        put(&mut s, "TLong", [20, 2, 19]);
        put(&mut s, "TFinish", [21, 2, 20]);
        put(&mut s, "TFinish", [22, 2, 21]);
        let was = s.map.blocks().to_vec();
        s.set_cursor([20, 2, 20]);
        assert_eq!(s.paste_preview(None).iter().map(|b| b.2).collect::<Vec<_>>(), [Fit::Over, Fit::Set]);
        assert_eq!(s.paste_over(), Pasted { set: 2, replaced: 1, left_out: 0 });
        let after = s.map.blocks().to_vec();
        assert!(!seen(&s).iter().any(|b| b.0 == "TLong") && !seen(&s).iter().any(|b| b.0.is_empty()));
        assert_eq!(seen(&s).iter().filter(|b| b.0 == "TFinish").count(), 2);
        assert!(s.undo());
        assert_eq!(s.map.blocks(), &was[..], "one step");
        assert!(s.redo());
        assert_eq!(s.map.blocks(), &after[..]);
        assert!(s.undo() && s.clipboard.is_some());
        // Bans off: in each other, nothing goes.
        s.free_build = true;
        assert_eq!(s.paste_over(), Pasted { set: 2, replaced: 0, left_out: 0 });
        assert_eq!(s.map.blocks().len(), was.len() + 2);
        assert!(s.undo());
        assert_eq!(s.map.blocks(), &was[..]);
        // What is left out leaves the block there alone.
        s.free_build = false;
        let w = s.map.grid.size[0] as i32;
        put(&mut s, "TFinish", [w - 1, 2, 5]);
        s.copy_region(&Cells::between([20, 2, 19], [20, 2, 20]));
        s.cursor.dir = tmf_editor::Dir::East;
        s.set_cursor([w - 1, 2, 5]);
        let n = s.map.blocks().len();
        assert_eq!(s.paste_over(), Pasted { set: 0, replaced: 0, left_out: 1 });
        assert_eq!(s.map.blocks().len(), n);
    }

    #[test]
    fn four_turns_bring_everything_back() {
        let mut s = state();
        put(&mut s, "TLong", [10, 2, 10]);
        put(&mut s, "TCheckpoint", [11, 2, 10]);
        put(&mut s, "TFinish", [12, 3, 11]);
        let seen = |s: &EditorState| {
            let mut v: Vec<_> = s.map.blocks().iter().map(|b| (b.name.clone(), b.pos, b.dir as u8, b.flags)).collect();
            v.sort();
            v
        };
        let was = seen(&s);
        let first = Cells::between([9, 2, 10], [12, 3, 11]);
        let mut r = first;
        for n in 1..=4 {
            r = s.turn_region(&r).unwrap();
            assert_eq!(r.size(), if n % 2 == 1 { [2, 2, 4] } else { [4, 2, 2] });
            assert_eq!(s.blocks_in(&r).0.len(), 3, "turn {n}");
        }
        assert_eq!((r, seen(&s)), (first, was));
        // Something in the way: nothing moves.
        put(&mut s, "TFinish", [9, 3, 13]);
        let all = s.map.blocks().to_vec();
        assert!(s.turn_region(&first).is_err());
        assert_eq!(s.map.blocks(), &all[..]);
    }

    /// 32 x 32 x 5 cells.
    #[test]
    fn a_large_area() {
        let mut s = state();
        assert!(s.toolbar.select_name("TCheckpoint"));
        let r = Cells::between([0, 1, 0], [31, 5, 31]);
        let t = std::time::Instant::now();
        let most = s.fill_most(&r);
        let done = s.fill_region(&r).unwrap();
        println!("{most} cells, {} blocks in {:.0} ms", done.changed, t.elapsed().as_secs_f64() * 1e3);
        assert!(done.changed > 900 && done.changed <= most, "{done:?} of {most}");
        assert!(s.fill_region(&r).is_err(), "it is full");
        s.undo();
        assert!(s.blocks_in(&r).0.is_empty(), "one step");
    }
}
