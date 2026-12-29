//! What the editor does for a box of cells (`region.rs`): mouse, keys, picture and the actions of the tool row.

use glam::Vec3;
use tmf_editor::Dir;
use tmf_editor::challenge::Block;
use tmf_place::Text;
use tmf_render::DynamicObject;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::KeyCode;

use crate::carried::Motion;
use crate::mirror::{Across, Mirrors};
use crate::region::{Cells, Done, Fit, Pasted};
use crate::toolbox::Tab;
use crate::{App, view};

/// Filling with more blocks than this asks first.
const MANY: usize = 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    Off,
    /// Waits for the first corner.
    First,
    /// The other corner is the cursor.
    Second([i32; 3]),
    Done(Cells),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Select,
    Free,
    Paste,
    Fill,
    /// Open the list of the blocks inside.
    Replace,
    /// This one of the list.
    ReplaceKind(usize),
    Clear,
    Copy,
    Cut,
    Move,
    Turn,
    Mirror,
    /// One level more or less.
    Taller(bool),
    /// To the objects (`placing.rs`) and to the own blocks (`pieces.rs`), which know no cells.
    Objects,
    Own,
    /// No to the question.
    Leave,
}

#[derive(Default)]
pub struct Region {
    pub mark: Mark,
    /// The button that set the first corner is still down.
    pressed: bool,
    /// The clipboard hangs at the cursor; a click sets it.
    pub pasting: bool,
    /// It comes from here and goes away there.
    moving: Option<Cells>,
    /// Names of the blocks inside, while one is chosen to be replaced.
    pub kinds: Option<Vec<(String, usize)>>,
    pub note: Option<Text>,
    /// Filling would place about so many blocks; it waits for the yes.
    asked: Option<usize>,
    mirrors: Mirrors,
    preview: Preview,
}

/// What hangs at the cursor while pasting; made anew only when something about it changes.
#[derive(Default)]
struct Preview {
    /// Revision of the track, cell and direction of the cursor, bans off, scene loads.
    of: Option<(u64, [i32; 3], Dir, bool, u64)>,
    models: Vec<DynamicObject>,
    good: Vec<[i32; 3]>,
    over: Vec<[i32; 3]>,
    bad: Vec<[i32; 3]>,
    /// Blocks that are set, that replace something, that are left out.
    counts: [usize; 3],
}

/// For the tool row.
pub struct Shown {
    pub mark: Mark,
    pub pasting: bool,
    /// Blocks at the cursor: set, of them in the place of others, left out; and whether it is a move, all or none.
    pub counts: ([usize; 3], bool),
    pub free: bool,
    pub can_paste: bool,
    pub size: Option<[i32; 3]>,
    /// The chosen block as the bar names it, and whether it can stand for another.
    pub block: Option<(String, bool)>,
    /// Blocks inside, blocks that reach out.
    pub count: (usize, usize),
    /// Objects and free pieces inside.
    pub things: usize,
    pub kinds: Option<Vec<(String, usize)>>,
    pub note: Option<Text>,
    /// Most blocks that filling places, and whether that waits for a yes.
    pub fill: (usize, bool),
    /// Lengths of the edges, in window pixels.
    pub lengths: Vec<([f32; 2], String)>,
}

fn told(done: Result<Done, String>) -> Option<Text> {
    match done {
        Ok(Done { left_out: 0, .. }) => None,
        Ok(d) => Some(Text::new("%1 blocks done, %2 left out").with(d.changed).with(d.left_out)),
        Err(why) => Some(refused(why)),
    }
}

/// The game's own words where it has some for the reason.
fn refused(why: String) -> Text {
    const OURS: [&str; 6] = [crate::tunneling::GOES_ON, "the block fits nowhere in the area", "the same block is there already", "no block selected", "this block cannot stand for another", "the models are still loading"];
    let known = crate::ui::original_reason(&why).or_else(|| OURS.into_iter().find(|k| *k == why));
    let no = Text::new("Not possible: %1");
    match known {
        Some(k) => no.and(Text::new(k)),
        None => no.with(why),
    }
}

/// The keys of the tool row. Without a marked area only keys that the editor leaves free.
fn key_act(code: KeyCode, ctrl: bool, marked: bool) -> Option<Act> {
    Some(match code {
        KeyCode::KeyB if !ctrl => Act::Select,
        KeyCode::KeyF if !ctrl => Act::Free,
        KeyCode::KeyO if !ctrl && !marked => Act::Own,
        KeyCode::KeyP if !ctrl && !marked => Act::Objects,
        KeyCode::KeyV if ctrl => Act::Paste,
        KeyCode::KeyC if ctrl && marked => Act::Copy,
        KeyCode::KeyX if ctrl && marked => Act::Cut,
        KeyCode::Delete if marked => Act::Clear,
        KeyCode::KeyL if !ctrl && marked => Act::Fill,
        KeyCode::KeyH if !ctrl && marked => Act::Replace,
        KeyCode::KeyM if !ctrl && marked => Act::Move,
        KeyCode::KeyT if !ctrl && marked => Act::Turn,
        KeyCode::KeyN if !ctrl && marked => Act::Mirror,
        _ => return None,
    })
}

impl App {
    /// Only in the editor with our additions, and not while objects are placed or driven to.
    pub(crate) fn region_offered(&self) -> bool {
        self.placing.as_ref().is_some_and(|p| p.tools.any()) && !self.hides_cursor() && self.drive.is_none() && self.replay.is_none() && self.painter.is_none()
    }

    pub(crate) fn region_active(&self) -> bool {
        self.region_offered() && (self.region.mark != Mark::Off || self.region.pasting)
    }

    /// Everything back but the mirror images found so far.
    pub(crate) fn unmark(&mut self, mark: Mark) {
        let mirrors = std::mem::take(&mut self.region.mirrors);
        self.region = Region { mark, mirrors, ..Default::default() };
    }

    fn marked(&self) -> Option<Cells> {
        match self.region.mark {
            Mark::Second(a) => Some(Cells::between(a, self.state.cursor.cell)),
            Mark::Done(r) => Some(r),
            _ => None,
        }
    }

    fn corner(&mut self) {
        let c = self.state.cursor.cell;
        self.region.note = None;
        self.region.kinds = None;
        self.region.asked = None;
        self.region.mark = match self.region.mark {
            Mark::Second(a) => Mark::Done(Cells::between(a, c)),
            _ => Mark::Second(c),
        };
    }

    /// Blocks and what stands among them change together: one step back.
    fn as_one(&mut self, change: impl FnOnce(&mut App)) {
        self.note_steps();
        let before = self.order.actions();
        change(self);
        self.note_steps();
        self.order.join_since(before);
    }

    fn set_pasted(&mut self) {
        let Some(from) = self.region.moving else {
            match self.paste_things() {
                Ok((things, more, out)) => {
                    let Pasted { set, replaced, left_out } = self.state.paste_over();
                    self.settle(things);
                    self.region.note = Some(Text::new("Set: %1, replaced: %2, left out: %3").with(set + more).with(replaced).with(left_out + out));
                }
                Err(why) => self.region.note = Some(refused(why)),
            }
            return;
        };
        let things = self.move_things(&from, self.paste_motion());
        let done = things.and_then(|(things, _)| {
            let done = self.state.move_region(&from)?;
            self.settle(things);
            Ok(done)
        });
        if done.is_ok() {
            self.region.pasting = false;
            self.region.moving = None;
            // The tool stays: the next click must not set a block.
            self.region.mark = Mark::First;
        }
        self.region.note = told(done);
    }

    pub(crate) fn region_event(&mut self, event: &WindowEvent, over_ui: bool) -> bool {
        if !self.region_active() || self.alt() {
            return false;
        }
        match event {
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } if !over_ui => {
                self.update_cursor_from_mouse();
                if self.region.pasting {
                    self.as_one(App::set_pasted);
                } else {
                    self.region.pressed = !matches!(self.region.mark, Mark::Second(_));
                    self.corner();
                }
                true
            }
            // A drag ends at the second corner; a click leaves it open for the next one.
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
                if std::mem::take(&mut self.region.pressed) && matches!(self.region.mark, Mark::Second(a) if a != self.state.cursor.cell) {
                    self.corner();
                }
                false
            }
            _ => false,
        }
    }

    pub(crate) fn region_key(&mut self, code: KeyCode) -> bool {
        if !self.region_offered() {
            return false;
        }
        let (ctrl, shift) = (self.mods.control_key(), self.mods.shift_key());
        let active = self.region_active();
        let marked = matches!(self.region.mark, Mark::Done(_)) && !self.region.pasting;
        if let Some(act) = key_act(code, ctrl, marked) {
            self.region_act(act);
            return true;
        }
        match code {
            KeyCode::PageUp | KeyCode::PageDown if marked && shift => {
                self.region_act(Act::Taller(code == KeyCode::PageUp));
            }
            KeyCode::Space if self.region.pasting => self.as_one(App::set_pasted),
            KeyCode::Space if active => self.corner(),
            KeyCode::Escape if self.region.pasting => {
                self.region.pasting = false;
                self.region.moving = None;
            }
            KeyCode::Escape if self.region.asked.is_some() => self.region.asked = None,
            KeyCode::Escape if self.region.kinds.is_some() => self.region.kinds = None,
            KeyCode::Escape if active => self.unmark(if self.region.mark == Mark::First { Mark::Off } else { Mark::First }),
            _ => return false,
        }
        true
    }

    pub fn region_act(&mut self, act: Act) {
        if self.region_offered() {
            self.as_one(|app| app.region_do(act));
        }
    }

    fn region_do(&mut self, act: Act) {
        match act {
            Act::Own => return self.choose_tab(Tab::Free),
            Act::Objects => return self.choose_tab(Tab::Objects),
            _ => {}
        }
        self.region.note = None;
        let kinds = self.region.kinds.take();
        let asked = self.region.asked.take();
        if act == Act::Select {
            self.unmark(if self.region.mark == Mark::Off { Mark::First } else { Mark::Off });
        }
        let st = &mut self.state;
        match act {
            Act::Select => {
                (st.erase, st.skin_tool, st.area, st.copy_anchor) = (false, false, None, None);
                (self.test_mode, self.taking) = (false, false);
                return;
            }
            Act::Free => {
                st.free_build = !st.free_build;
                return;
            }
            Act::Paste => {
                self.region.pasting = st.clipboard.is_some();
                self.region.moving = None;
                st.cursor.dir = Dir::North;
                return;
            }
            _ => {}
        }
        let Mark::Done(r) = self.region.mark else { return };
        let done = match act {
            Act::Fill => {
                let most = st.fill_most(&r);
                if most > MANY && asked.is_none() {
                    self.region.asked = Some(most);
                    return;
                }
                st.fill_region(&r)
            }
            Act::Mirror => {
                // Left and right as seen now.
                let ([dx, _], meshes) = (view::cursor_step(self.cam.yaw, 0, 1), &mut self.meshes);
                let across = if dx != 0 { Across::X } else { Across::Z };
                let done = st.mirror_region(&r, across, meshes, &mut self.region.mirrors).and_then(|mut names| {
                    let (things, more) = self.move_things(&r, Some(Motion::mirror(&self.state.map.grid, &r, across)))?;
                    self.settle(things);
                    names.extend(more);
                    names.dedup();
                    Ok(names)
                });
                match done {
                    Ok(names) if names.is_empty() => Ok(Done::default()),
                    Ok(names) => {
                        self.region.note = Some(Text::new("No mirror image, left as they are: %1").with(names.join(", ")));
                        return;
                    }
                    Err(why) => Err(why),
                }
            }
            Act::Clear => self.clear_all(&r),
            Act::Taller(more) => {
                let top = st.map.grid.size[1] as i32 - 1;
                let hi = (r.hi[1] + if more { 1 } else { -1 }).clamp(r.lo[1], top);
                self.region.mark = Mark::Done(Cells { hi: [r.hi[0], hi, r.hi[2]], ..r });
                return;
            }
            Act::Copy => self.copy_all(&r),
            Act::Cut => self.copy_all(&r).and_then(|_| self.clear_all(&r)),
            Act::Replace => {
                self.region.kinds = kinds.is_none().then(|| st.kinds_in(&r));
                return;
            }
            Act::ReplaceKind(i) => match kinds.as_ref().and_then(|k| k.get(i)) {
                Some((old, _)) => st.replace_in_region(&r, old),
                None => return,
            },
            Act::Turn => self.move_things(&r, Some(Motion::quarter(&self.state.map.grid, &r))).and_then(|(things, _)| {
                let now = self.state.turn_region(&r)?;
                self.settle(things);
                self.region.mark = Mark::Done(now);
                Ok(Done::default())
            }),
            Act::Move => {
                if let Err(why) = self.copy_all(&r) {
                    self.region.note = Some(refused(why));
                    return;
                }
                self.state.cursor.dir = Dir::North;
                self.region.pasting = true;
                self.region.moving = Some(r);
                return;
            }
            Act::Select | Act::Free | Act::Paste | Act::Objects | Act::Own | Act::Leave => return,
        };
        self.region.note = told(done);
    }

    fn copy_all(&mut self, r: &Cells) -> Result<Done, String> {
        let (carried, mut done) = (self.carried(r)?, self.state.copy_region(r));
        done.changed += carried.items.len() + carried.pieces.len();
        if let Some(clip) = self.state.clipboard.as_mut() {
            clip.carried = carried;
        }
        Ok(done)
    }

    fn clear_all(&mut self, r: &Cells) -> Result<Done, String> {
        let (count, (things, _)) = (self.count_things(r), self.move_things(r, None)?);
        let mut done = self.state.clear_region(r);
        self.settle(things);
        done.changed += count;
        Ok(done)
    }

    /// The models that hang at the cursor; `false` drops them (a scene load takes the meshes with it).
    pub(crate) fn update_paste(&mut self, drawable: bool) {
        if !drawable || !self.region.pasting || !self.region_active() {
            self.region.preview = Preview::default();
            return;
        }
        let st = &mut self.state;
        let (Some(g), Some(src)) = (self.gfx.as_mut(), self.textures.get()) else { return };
        let of = Some((st.revision, st.cursor.cell, st.cursor.dir, st.free_build, g.loads as u64));
        if self.region.preview.of == of {
            return;
        }
        let all = st.paste_preview(self.region.moving.as_ref());
        let p = &mut self.region.preview;
        let cells = |fit: Fit| all.iter().filter(|a| a.2 == fit).flat_map(|a| a.1.iter().copied()).collect();
        (p.good, p.over, p.bad) = (cells(Fit::Set), cells(Fit::Over), cells(Fit::Out));
        let count = |fit: Fit| all.iter().filter(|a| a.2 == fit).count();
        p.counts = [count(Fit::Set) + count(Fit::Over), count(Fit::Over), count(Fit::Out)];
        let tint = |fit| match fit {
            Fit::Set => [1.0; 4],
            Fit::Over => [1.0, 0.85, 0.25, 1.0],
            Fit::Out => [1.0, 0.25, 0.2, 1.0],
        };
        let blocks: Vec<(&Block, [f32; 4])> = all.iter().map(|a| (&a.0, tint(a.2))).collect();
        let whole = self.view.ghosts(st, blocks.into_iter(), &mut self.meshes, &mut g.scene, src.as_ref(), &mut p.models);
        p.of = of.filter(|_| whole);
    }

    /// `true`: drawn instead of the cursor.
    pub(crate) fn draw_region(&self, out: &mut Vec<DynamicObject>) -> bool {
        if !self.region_active() {
            return false;
        }
        const CYAN: [f32; 3] = [0.0, 0.17, 0.15];
        let grid = &self.state.map.grid;
        if let Some(r) = self.marked() {
            self.push_lines(&view::box_outline(grid, r.lo, r.hi), CYAN, out);
        }
        if self.region.pasting {
            let p = &self.region.preview;
            out.extend(p.models.iter().copied());
            self.push_outline(&p.good, [0.05, 0.17, 0.05], out);
            self.push_outline(&p.over, [0.4, 0.32, 0.0], out);
            self.push_outline(&p.bad, [0.45, 0.02, 0.02], out);
        } else if !matches!(self.region.mark, Mark::Done(_)) {
            self.push_outline(&[self.state.cursor.cell], CYAN, out);
        }
        true
    }

    pub(crate) fn region_shown(&self) -> Option<Shown> {
        if !self.region_offered() {
            return None;
        }
        let r = self.marked();
        let done = matches!(self.region.mark, Mark::Done(_));
        let count = r.filter(|_| done).map_or((0, 0), |r| {
            let (inside, out) = self.state.blocks_in(&r);
            (inside.len(), out)
        });
        let fill = r.filter(|_| done && !self.region.pasting).map_or(0, |r| self.state.fill_most(&r));
        let mut lengths = Vec::new();
        if let Some(r) = r {
            let g = &self.state.map.grid;
            let scale = Vec3::new(g.square_size, g.square_height, g.square_size);
            let (lo, hi) = (Vec3::from_array(r.lo.map(|v| v as f32)) * scale, Vec3::from_array(r.hi.map(|v| (v + 1) as f32)) * scale);
            let (eye, mid) = (self.cam.eye(), (lo + hi) * 0.5);
            let near = |k: usize| if eye[k] < mid[k] { lo[k] } else { hi[k] };
            let far = |k: usize| if eye[k] < mid[k] { hi[k] } else { lo[k] };
            let at = [Vec3::new(mid.x, hi.y, near(2)), Vec3::new(far(0), mid.y, near(2)), Vec3::new(near(0), hi.y, mid.z)];
            lengths = at.iter().zip(r.size()).filter_map(|(p, n)| Some((self.on_screen(*p)?, n.to_string()))).collect();
        }
        Some(Shown {
            mark: self.region.mark,
            pasting: self.region.pasting,
            counts: (self.region.preview.counts, self.region.moving.is_some()),
            free: self.state.free_build,
            can_paste: self.state.clipboard.is_some(),
            size: r.map(|r| r.size()),
            block: self.state.toolbar.selected().map(|n| (crate::ui::short(n).to_string(), self.state.terrain_selected().is_none())),
            count,
            things: r.filter(|_| done).map_or(0, |r| self.count_things(&r)),
            kinds: self.region.kinds.clone(),
            note: self.region.note.clone(),
            fill: (fill, self.region.asked.is_some()),
            lengths,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys of the editor as the code asks for them; a key of ours may only be one of them where it does the same.
    #[test]
    fn the_keys_of_the_editor_stay() {
        let lib = include_str!("lib.rs");
        let from = lib.find("|| self.region_key(code) {").expect("the key handler");
        let body = &lib[from..];
        let body = &body[..body.find("\n    }\r\n").or_else(|| body.find("\n    }\n")).expect("its end")];
        let theirs: std::collections::BTreeSet<&str> = body.split("KeyCode::").skip(1).filter_map(|s| s.split(|c: char| !c.is_alphanumeric()).next()).collect();
        for known in ["KeyC", "KeyV", "KeyX", "KeyS", "KeyG", "KeyW", "Delete", "Space", "Escape"] {
            assert!(theirs.contains(known), "{known} not found, the search is wrong");
        }
        let ours = ["B", "C", "F", "H", "L", "M", "N", "O", "P", "T", "V", "X"].map(|k| format!("Key{k}"));
        let codes = [
            KeyCode::KeyB,
            KeyCode::KeyC,
            KeyCode::KeyF,
            KeyCode::KeyH,
            KeyCode::KeyL,
            KeyCode::KeyM,
            KeyCode::KeyN,
            KeyCode::KeyO,
            KeyCode::KeyP,
            KeyCode::KeyT,
            KeyCode::KeyV,
            KeyCode::KeyX,
        ];
        for (name, code) in ours.iter().zip(codes) {
            for marked in [false, true] {
                assert!(key_act(code, false, marked).is_none() || !theirs.contains(name.as_str()), "{name} is taken");
            }
        }
        assert_eq!(key_act(KeyCode::Delete, false, false), None);
        assert_eq!(key_act(KeyCode::KeyX, true, false), None);
        for other in [KeyCode::KeyZ, KeyCode::KeyY, KeyCode::KeyS, KeyCode::KeyU, KeyCode::KeyR, KeyCode::KeyI, KeyCode::KeyG, KeyCode::KeyW, KeyCode::Tab] {
            assert!([false, true].into_iter().all(|ctrl| key_act(other, ctrl, true).is_none()), "{other:?}");
        }
    }
}
