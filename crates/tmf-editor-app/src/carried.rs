//! Objects and free pieces that stand in an area: they go where its blocks go, in the same undo step.

use std::sync::Arc;

use glam::{Mat3, Quat, Vec3};
use tmf_editor::Dir;
use tmf_editor::catalog::Grid;
use tmf_editor::map::Convention;
use tmf_modes::objects::Object;
use tmf_modes::portals::{Gate, MAX_NUMBER};
use tmf_place::{Item, Plan, forward_of, heading_of};
use tmf_track3d::pieces::{ModelFile, Piece, Pieces, Pose, Shape, dig};

use crate::App;
use crate::mirror::Across;
use crate::region::Cells;
use crate::state::Clipboard;
use crate::tunneling;

/// In the places they were copied from.
#[derive(Clone, Default)]
pub(crate) struct Carried {
    pub items: Vec<Item>,
    pub pieces: Vec<(Arc<ModelFile>, Arc<Shape>, Piece)>,
}

impl std::fmt::Debug for Carried {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Carried({} objects, {} pieces)", self.items.len(), self.pieces.len())
    }
}

/// Where the points of an area go.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Motion {
    linear: Mat3,
    shift: Vec3,
    mirrored: bool,
}

fn scale(g: &Grid) -> Vec3 {
    Vec3::new(g.square_size, g.square_height, g.square_size)
}

fn turned(c: [i32; 2], dir: Dir) -> [i32; 2] {
    let (x, z) = Convention::GAME.turn((c[0], c[1]), dir);
    [x, z]
}

fn low(all: impl Iterator<Item = [i32; 2]>) -> Option<[i32; 2]> {
    all.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1])])
}

/// The low corner of a box of this size after a turn about its first cell.
fn corner(size: [i32; 3], dir: Dir) -> [i32; 2] {
    let far = turned([size[0] - 1, size[2] - 1], dir);
    [far[0].min(0), far[1].min(0)]
}

impl Motion {
    /// Cells turn about the cell `from`, which then lies at `to`.
    fn turn(g: &Grid, from: [i32; 3], to: [i32; 3], dir: Dir) -> Motion {
        let along = |x, z| {
            let [x, z] = turned([x, z], dir);
            Vec3::new(x as f32, 0.0, z as f32)
        };
        let linear = Mat3::from_cols(along(1, 0), Vec3::Y, along(0, 1));
        let middle = |c: [i32; 3]| (Vec3::from_array(c.map(|v| v as f32)) + Vec3::new(0.5, 0.0, 0.5)) * scale(g);
        Motion { linear, shift: middle(to) - linear * middle(from), mirrored: false }
    }

    /// As [`crate::state::EditorState::pasted`] lays the blocks.
    pub fn paste(g: &Grid, clip: &Clipboard, at: [i32; 3], dir: Dir) -> Motion {
        let blocks = clip.blocks.iter().flat_map(|(_, cells)| cells).map(|c| turned([c[0], c[2]], dir));
        let first = low(blocks).unwrap_or_else(|| corner(clip.size, dir));
        Motion::turn(g, clip.origin, [at[0] - first[0], at[1], at[2] - first[1]], dir)
    }

    /// A quarter turn of a box that keeps its low corner.
    pub fn quarter(g: &Grid, r: &Cells) -> Motion {
        let dir = Dir::from_u8(1);
        let first = corner(r.size(), dir);
        Motion::turn(g, r.lo, [r.lo[0] - first[0], r.lo[1], r.lo[2] - first[1]], dir)
    }

    pub fn mirror(g: &Grid, r: &Cells, across: Across) -> Motion {
        let (k, side) = if across == Across::X { (0, Vec3::X) } else { (2, Vec3::Z) };
        Motion { linear: Mat3::from_diagonal(Vec3::ONE - 2.0 * side), shift: side * ((r.lo[k] + r.hi[k] + 1) as f32 * g.square_size), mirrored: true }
    }

    pub fn item(&self, i: &Item) -> Item {
        let to = self.linear * i.ground() + self.shift;
        if let Item::Portal(n, g) = i {
            let along = |v| (self.linear * Vec3::from_array(v)).to_array();
            return Item::Portal(*n, Gate { center: to.to_array(), normal: along(g.normal), up: along(g.up) });
        }
        let mut i = i.at(to);
        if let Some(h) = i.heading() {
            i = i.turn(heading_of(self.linear * forward_of(h)) - h);
        }
        if let (true, Item::Object(Object::Lift { way: v, .. } | Object::Jump { push: v, .. })) = (self.mirrored, &mut i) {
            v[0] = -v[0];
        }
        i
    }

    /// Only a turn: no model has a mirror image.
    pub fn piece(&self, p: &Piece) -> Piece {
        let pose = Pose { position: self.linear * p.pose.position + self.shift, rotation: (Quat::from_mat3(&self.linear) * p.pose.rotation).normalize(), ..p.pose };
        Piece { pose, ..*p }
    }
}

/// Whether a point belongs to the box. What stands on the ground belongs to the lowest cells.
fn holds(g: &Grid, r: &Cells, p: Vec3) -> bool {
    const SLACK: f32 = 0.5;
    let s = scale(g);
    let (lo, hi) = (Vec3::from_array(r.lo.map(|v| v as f32)) * s, Vec3::from_array(r.hi.map(|v| (v + 1) as f32)) * s);
    (lo.x..=hi.x).contains(&p.x) && (lo.z..=hi.z).contains(&p.z) && p.y <= hi.y + SLACK && (r.lo[1] <= 1 || p.y >= lo.y - SLACK)
}

/// Adds copies to the track; portals only in pairs, which get a number of their own. How many found no place.
fn add_copies(plan: &mut Plan, new: &[Item]) -> usize {
    let mut left_out = 0;
    let mut numbers: Vec<(u16, u16)> = Vec::new();
    for i in new {
        let item = match i {
            Item::Portal(n, gate) => {
                if new.iter().filter(|o| matches!(o, Item::Portal(m, _) if m == n)).count() != 2 {
                    left_out += 1;
                    continue;
                }
                let free = || (1..=MAX_NUMBER).find(|n| !plan.items().iter().any(|o| matches!(o, Item::Portal(m, _) if m == n)));
                let Some(to) = numbers.iter().find(|k| k.0 == *n).map(|k| k.1).or_else(free) else {
                    left_out += 1;
                    continue;
                };
                numbers.push((*n, to));
                Item::Portal(to, *gate)
            }
            i => *i,
        };
        left_out += usize::from(plan.add(item).is_err());
    }
    left_out
}

/// The things of the track after a change, before it is made.
#[derive(Default)]
pub(crate) struct Settled {
    plan: Option<Plan>,
    pieces: Option<(Pieces, Vec<Arc<Shape>>)>,
}

impl App {
    /// Numbers of the objects and of the free pieces in a box.
    fn things_in(&self, r: &Cells) -> [Vec<usize>; 2] {
        let g = &self.state.map.grid;
        let items = self.placing.as_ref().filter(|p| !p.locked).map_or(Vec::new(), |p| {
            p.placer.plan.items().iter().enumerate().filter(|(_, i)| holds(g, r, i.ground())).map(|(n, _)| n).collect()
        });
        let pieces = self.pieces.as_ref().filter(|o| o.can_edit()).map_or(Vec::new(), |o| {
            let middle = |p: &Piece| o.shapes().get(p.model).map(|s| p.pose.matrix().transform_point3((s.lo + s.hi) * 0.5));
            o.pieces.list.iter().enumerate().filter(|(_, p)| middle(p).is_some_and(|m| holds(g, r, m))).map(|(n, _)| n).collect()
        });
        [items, pieces]
    }

    pub(crate) fn count_things(&self, r: &Cells) -> usize {
        self.things_in(r).iter().map(Vec::len).sum()
    }

    pub(crate) fn carried(&self, r: &Cells) -> Result<Carried, String> {
        let [items, pieces] = self.things_in(r);
        self.whole_tunnels(&pieces)?;
        Ok(Carried {
            items: self.placing.as_ref().map_or(Vec::new(), |p| items.iter().map(|&i| p.placer.plan.items()[i]).collect()),
            pieces: self.pieces.as_ref().map_or(Vec::new(), |o| {
                pieces.iter().map(|&i| o.pieces.list[i]).map(|p| (o.pieces.models[p.model].clone(), o.shapes()[p.model].clone(), p)).collect()
            }),
        })
    }

    fn whole_tunnels(&self, pieces: &[usize]) -> Result<(), String> {
        let parted = self.pieces.as_ref().is_some_and(|o| dig::parted(&o.pieces, pieces));
        if parted { Err(tunneling::GOES_ON.into()) } else { Ok(()) }
    }

    /// Of the clipboard to the cursor.
    pub(crate) fn paste_motion(&self) -> Option<Motion> {
        let c = &self.state.cursor;
        self.state.clipboard.as_ref().map(|clip| Motion::paste(&self.state.map.grid, clip, c.cell, c.dir))
    }

    /// Everything in the box goes the way `m`; `None`: off the track. The names of what cannot go that way.
    pub(crate) fn move_things(&self, r: &Cells, m: Option<Motion>) -> Result<(Settled, Vec<String>), String> {
        let [items, pieces] = self.things_in(r);
        self.whole_tunnels(&pieces)?;
        let (mut out, mut without) = (Settled::default(), Vec::new());
        if let Some(p) = self.placing.as_ref().filter(|_| !items.is_empty()) {
            let mut plan = p.placer.plan.clone();
            for &i in items.iter().rev() {
                match m {
                    Some(m) => plan.replace(i, m.item(&p.placer.plan.items()[i])),
                    None => _ = plan.remove(i),
                }
            }
            out.plan = Some(plan);
        }
        if let Some(o) = self.pieces.as_ref().filter(|_| !pieces.is_empty()) {
            if m.is_some_and(|m| m.mirrored) {
                without.extend(pieces.iter().map(|&i| o.pieces.models[o.pieces.list[i].model].name.clone()));
            } else {
                out.pieces = Some(o.changed(|all, _| {
                    for &i in pieces.iter().rev() {
                        match m {
                            Some(m) => all.list[i] = m.piece(&all.list[i]),
                            None => _ = all.list.remove(i),
                        }
                    }
                })?);
            }
        }
        Ok((out, without))
    }

    /// Copies of what the clipboard carries. How many were set and how many found no place.
    pub(crate) fn paste_things(&self) -> Result<(Settled, usize, usize), String> {
        let (Some(clip), Some(m)) = (&self.state.clipboard, self.paste_motion()) else { return Ok((Settled::default(), 0, 0)) };
        let (mut out, mut left_out) = (Settled::default(), 0);
        let c = &clip.carried;
        if let Some(p) = self.placing.as_ref().filter(|p| !p.locked && !c.items.is_empty()) {
            let mut plan = p.placer.plan.clone();
            left_out = add_copies(&mut plan, &c.items.iter().map(|i| m.item(i)).collect::<Vec<_>>());
            out.plan = Some(plan);
        }
        if let Some(o) = self.pieces.as_ref().filter(|o| o.can_edit() && !c.pieces.is_empty()) {
            out.pieces = Some(o.changed(|all, shapes| {
                for (file, shape, p) in &c.pieces {
                    let model = all.number_of(file);
                    if model == shapes.len() {
                        shapes.push(shape.clone());
                    }
                    all.list.push(Piece { model, ..m.piece(p) });
                }
            })?);
        }
        Ok((out, c.items.len() + c.pieces.len() - left_out, left_out))
    }

    pub(crate) fn settle(&mut self, s: Settled) {
        if let (Some(plan), Some(p)) = (s.plan, self.placing.as_mut()) {
            p.placer.selected = None;
            p.placer.set_plan(plan);
            p.commit();
        }
        if let (Some(all), Some(o)) = (s.pieces, self.pieces.as_mut()) {
            o.set_all(all);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_modes::objects::Spot;

    fn grid() -> Grid {
        Grid { square_size: 32.0, square_height: 8.0, size: [32; 3] }
    }

    fn jump(x: f32, z: f32, heading: f32) -> Item {
        Item::Object(Object::Jump { spot: Spot { ground: [x, 9.0, z], heading }, width: 8.0, depth: 4.0, push: [3.0, 5.0, 7.0] })
    }

    fn near(a: &Item, b: &Item) {
        let turn = (a.heading().unwrap() - b.heading().unwrap()).rem_euclid(360.0);
        assert!(a.ground().distance(b.ground()) < 1e-2 && turn.min(360.0 - turn) < 1e-2, "{a:?} {b:?}");
    }

    #[test]
    fn four_quarter_turns_bring_everything_back() {
        let g = grid();
        let mut r = Cells { lo: [4, 1, 6], hi: [7, 2, 7] };
        let first = jump(4.25 * 32.0, 7.5 * 32.0, 30.0);
        let mut i = first;
        for _ in 0..4 {
            i = Motion::quarter(&g, &r).item(&i);
            let s = r.size();
            r = Cells { lo: r.lo, hi: [r.lo[0] + s[2] - 1, r.hi[1], r.lo[2] + s[0] - 1] };
            assert!(holds(&g, &r, i.ground()), "{i:?}");
        }
        near(&i, &first);
    }

    #[test]
    fn a_copy_keeps_its_place_on_its_block() {
        let g = grid();
        // One block, in the second cell of the box: its own corner goes to the cursor.
        let block = tmf_editor::challenge::Block::new("StadiumPlatformRoad", [5, 1, 6], Dir::North, 0);
        let clip = Clipboard { blocks: vec![(block, vec![[1, 0, 0]])], size: [2, 1, 1], origin: [4, 1, 6], carried: Carried::default() };
        let on = jump(5.25 * 32.0, 6.5 * 32.0, 0.0);
        near(&Motion::paste(&g, &clip, [10, 3, 10], Dir::North).item(&on), &jump(10.25 * 32.0, 10.5 * 32.0, 0.0).at(Vec3::new(328.0, 25.0, 336.0)));
        for dir in 0..4 {
            let i = Motion::paste(&g, &clip, [10, 1, 10], Dir::from_u8(dir)).item(&on);
            assert!(holds(&g, &Cells { lo: [10, 1, 10], hi: [10, 1, 10] }, i.ground()), "{i:?}");
        }
    }

    #[test]
    fn the_mirror_changes_sides_and_goes_back() {
        let (g, r) = (grid(), Cells { lo: [4, 1, 6], hi: [7, 2, 7] });
        for across in [Across::X, Across::Z] {
            let (m, first) = (Motion::mirror(&g, &r, across), jump(4.25 * 32.0, 7.5 * 32.0, 30.0));
            let there = m.item(&first);
            assert!(holds(&g, &r, there.ground()));
            assert!(matches!(there, Item::Object(Object::Jump { push: [x, 5.0, 7.0], .. }) if x == -3.0));
            near(&m.item(&there), &first);
        }
    }

    #[test]
    fn copied_portals_get_a_number_of_their_own() {
        let gate = |x: f32| Gate { center: [x, 10.0, 0.0], normal: [1.0, 0.0, 0.0], up: [0.0, 1.0, 0.0] };
        let mut plan = Plan::default();
        for x in [0.0, 10.0] {
            plan.add(Item::Portal(1, gate(x))).unwrap();
        }
        let copies = [Item::Portal(1, gate(20.0)), Item::Portal(1, gate(30.0)), Item::Portal(4, gate(40.0))];
        assert_eq!(add_copies(&mut plan, &copies), 1, "a gate without its partner");
        let numbers: Vec<_> = plan.items().iter().map(|i| if let Item::Portal(n, _) = i { *n } else { 0 }).collect();
        assert_eq!(numbers, [1, 1, 2, 2]);
    }
}
