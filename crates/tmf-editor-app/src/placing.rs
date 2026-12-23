//! The objects of the game modes on a track made of blocks (item boxes, plates, gates, portals, start places): the tools
//! of `tmf-place` in the track editor "OpenTMF". An own addition, not in the original game; the original's editors only
//! draw the objects a track has and keep them in its file. The panel is in `placing_ui.rs`.
//!
//! The plan is the truth while the editor runs. After every change its text goes into the track
//! (`Challenge::set_mode_text`), so that saving and the test drive carry it. Blocks and objects have separate undo
//! steps; blocks never change the objects, a block taken away from under one only brings a warning.

use std::sync::{Arc, mpsc};

use glam::{Mat4, Vec3};
use tmf_modes::items::ItemSet;
use tmf_modes::objects::{Course, Spot};
use tmf_place::{Boxes, History, Hit, Look, Placer, Plan, Problem, Text, Tool, Wants, World, stands};
use tmf_scene::Mesh;

/// Tools by game mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tools {
    pub items: bool,
    pub coop: bool,
    pub portals: bool,
    pub collision: bool,
}

impl Tools {
    pub const ALL: Tools = Tools { items: true, coop: true, portals: true, collision: true };

    pub fn any(self) -> bool {
        self.items || self.coop || self.portals || self.collision
    }

    pub fn list(self) -> Vec<Tool> {
        let mut all = vec![Tool::Select];
        all.extend(self.objects());
        all
    }

    /// The tiles of the bar, in their order.
    pub fn objects(self) -> Vec<Tool> {
        let mut all = Vec::new();
        let groups: [(bool, &[Tool]); 3] =
            [(self.items, &[Tool::ItemBox, Tool::BoxRow]), (self.coop, &[Tool::Plate, Tool::Gate, Tool::Join]), (self.portals, &[Tool::Portal])];
        for (_, tools) in groups.iter().filter(|g| g.0) {
            all.extend_from_slice(tools);
        }
        all.push(Tool::Grid);
        all
    }
}

/// A click in the panel, done after the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Open(bool),
    Undo(bool),
    Check,
    Tool(Tool),
    /// Start places behind the start.
    Grid,
    Allow(ItemSet),
    Collide(bool),
    Players(usize),
    Drive,
    /// Look at a thing.
    Show(usize),
    ShowLost,
    DeleteLost,
    CloseNotice,
}

/// What the player is told, over the editor.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    Say(Text),
    /// Things without ground, by name.
    Lost(Vec<Text>),
}

/// The faces of the blocks and the ground as they are shown: mesh, place and number of the material.
pub type Shape = (Arc<Mesh>, Mat4, u32);

/// Shapes and, by number of the material, its group (see `World::set_groups`).
pub type Shapes = (Vec<Shape>, Vec<u32>);

#[derive(Clone, PartialEq)]
struct State {
    plan: Plan,
    allowed: ItemSet,
    /// Modes the track asks for by name.
    needs: Vec<&'static str>,
}

pub struct Placing {
    pub tools: Tools,
    pub open: bool,
    /// The objects could not be read: nothing is changed and nothing written.
    pub locked: bool,
    pub placer: Placer,
    pub allowed: ItemSet,
    pub needs: Vec<&'static str>,
    pub players: usize,
    pub problems: Option<Vec<Problem>>,
    pub notice: Option<Notice>,
    history: History<State>,
    saved: State,
    /// The track does not have the last change yet.
    changed: bool,
    waiting: Option<Shapes>,
    building: Option<mpsc::Receiver<World>>,
    /// The world is that of the blocks as they are.
    ready: bool,
    /// Things without ground the player knows of.
    lost: Vec<tmf_place::Item>,
}

fn world_of((shapes, groups): Shapes) -> World {
    let faces = shapes.iter().flat_map(|(mesh, place, tag)| {
        let corner = move |k: u32| mesh.vertices.get(k as usize).map(|v| place.transform_point3(Vec3::from_array(v.position)));
        mesh.indices.chunks_exact(3).filter_map(move |t| Some(([corner(t[0])?, corner(t[1])?, corner(t[2])?], *tag)))
    });
    let mut w = World::new(faces);
    w.set_groups(groups);
    w
}

impl Placing {
    /// `text`: what the track says about the modes. `None`: nothing to do with this track.
    pub fn begin(tools: Tools, text: Result<Option<&str>, String>) -> Option<Placing> {
        if !tools.any() && matches!(text, Ok(None)) {
            return None;
        }
        let read = text.and_then(|t| {
            let course = t.map(Course::parse).transpose()?.unwrap_or_default();
            let mut plan = Plan::default();
            plan.add_course(&course)?;
            Ok(State { plan, allowed: course.items_allowed(), needs: tmf_place::named_modes(&course) })
        });
        let (state, locked) = match read {
            Ok(s) => (s, false),
            Err(e) => {
                eprintln!("Objects of the track: {e}");
                (State { plan: Plan::default(), allowed: ItemSet::ALL, needs: Vec::new() }, true)
            }
        };
        let unreadable = "The objects of this track were written by another version and cannot be changed here. They stay in the track as they are.";
        Some(Placing {
            tools,
            open: false,
            locked,
            placer: Placer::new(Arc::default(), state.plan.clone()),
            allowed: state.allowed,
            needs: state.needs.clone(),
            players: 1,
            problems: None,
            notice: (locked && tools.any()).then(|| Notice::Say(Text::new(unreadable))),
            history: History::new(state.clone()),
            saved: state,
            changed: false,
            waiting: None,
            building: None,
            ready: false,
            lost: Vec::new(),
        })
    }

    fn state(&self) -> State {
        State { plan: self.placer.plan.clone(), allowed: self.allowed, needs: self.needs.clone() }
    }

    pub fn unsaved(&self) -> bool {
        !self.locked && self.state() != self.saved
    }

    /// The bar offers the objects.
    pub fn offered(&self) -> bool {
        self.tools.any() && !self.locked
    }

    /// Hint of the editors that only show the objects.
    pub fn only_shown(&self) -> Option<&'static str> {
        (!self.tools.any() && (self.locked || !self.placer.plan.items().is_empty())).then_some("The objects of this track are edited in the \"OpenTMF\" editor.")
    }

    /// A click on the tile of `tool`: takes it, or lays it down again.
    pub fn pick(&self, tool: Tool) -> Act {
        Act::Tool(if self.placer.tool() == tool { Tool::Select } else { tool })
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.state();
    }

    /// Every finished change goes through here.
    pub fn commit(&mut self) {
        let s = self.state();
        if self.history.record(s) {
            self.after_change();
        }
    }

    fn after_change(&mut self) {
        self.changed = true;
        self.problems = None;
        // What the player does with the objects needs no warning.
        self.note_lost(false);
    }

    pub fn can(&self) -> [bool; 2] {
        [self.history.can_undo(), self.history.can_redo()]
    }

    pub fn undo(&mut self, back: bool) {
        self.placer.cancel();
        let state = if back { self.history.undo() } else { self.history.redo() };
        let Some(s) = state.cloned() else { return };
        self.placer.set_plan(s.plan);
        self.allowed = s.allowed;
        self.needs = s.needs;
        self.after_change();
    }

    /// The text for the track after a change: `Some(None)` takes it out. Portals without partner stay out until they
    /// have one; [`Placing::unfinished`] keeps the track from being saved like that.
    pub fn take_text(&mut self) -> Option<Option<String>> {
        if !std::mem::take(&mut self.changed) || self.locked {
            return None;
        }
        match self.placer.plan.finished().course(&self.needs) {
            Ok(mut c) => {
                c.allow_items(self.allowed);
                Some((c != Course::default()).then(|| c.to_string()))
            }
            Err(e) => {
                self.notice = Some(Notice::Say(e));
                None
            }
        }
    }

    /// Why the objects cannot be saved.
    pub fn unfinished(&self) -> Option<Text> {
        if self.locked { None } else { self.placer.plan.course(&self.needs).err() }
    }

    /// The track plays with added rules, so a test drive needs them.
    pub fn has_modes(&self) -> bool {
        self.placer.plan.finished().course(&self.needs).is_ok_and(|c| c.modes().next().is_some())
    }

    pub fn say(&mut self, text: impl Into<Text>) {
        self.notice = Some(Notice::Say(text.into()));
    }

    /// The blocks are shown differently now.
    pub fn blocks_changed(&mut self, shapes: Shapes) {
        self.waiting = Some(shapes);
        self.ready = false;
    }

    /// Whether anything needs the faces of the track.
    fn wants_world(&self) -> bool {
        self.open || !self.placer.plan.items().is_empty()
    }

    /// Takes a finished world and starts the next one, on a thread: a large track takes a moment.
    pub fn poll(&mut self) {
        if let Some(rx) = &self.building {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.building = None,
                Ok(w) => {
                    self.building = None;
                    self.placer.set_world(w);
                    self.ready = self.waiting.is_none();
                    // While more is to come, what is missing may only be on its way.
                    if self.ready {
                        self.note_lost(true);
                    }
                }
            }
        }
        if self.wants_world()
            && let Some(shapes) = self.waiting.take()
        {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || tx.send(world_of(shapes)));
            self.building = Some(rx);
        }
    }

    /// `warn`: tell the player about things that had their ground before.
    fn note_lost(&mut self, warn: bool) {
        if !self.ready || !self.offered() {
            return;
        }
        let plan = &self.placer.plan;
        let now: Vec<usize> = (0..plan.items().len()).filter(|&i| !stands(&self.placer.world, &plan.items()[i])).collect();
        let new = now.iter().any(|&i| !self.lost.contains(&plan.items()[i]));
        let names = now.iter().map(|&i| tmf_place::check::name(plan, i)).collect();
        self.lost = now.iter().map(|&i| plan.items()[i]).collect();
        if now.is_empty() {
            self.notice.take_if(|n| matches!(n, Notice::Lost(_)));
        } else if (new && warn) || matches!(self.notice, Some(Notice::Lost(_))) {
            self.notice = Some(Notice::Lost(names));
        }
    }

    pub fn first_lost(&self) -> Option<usize> {
        self.placer.plan.items().iter().position(|i| self.lost.contains(i))
    }

    pub fn delete_lost(&mut self) {
        let mut plan = self.placer.plan.clone();
        for i in (0..plan.items().len()).rev() {
            if self.lost.contains(&plan.items()[i]) {
                plan.remove(i);
            }
        }
        self.placer.cancel();
        self.placer.selected = None;
        self.placer.set_plan(plan);
        self.commit();
    }

    pub fn check(&mut self) {
        self.problems = self.ready.then(|| tmf_place::check(&self.placer.world, &self.placer.plan, Wants { lines: false, laps: 1, cars: 0 }));
        if !self.ready {
            self.say("The track is still being prepared. Try again in a moment.");
        }
    }

    /// `start`: where a car starts that is driven now.
    pub fn grid(&mut self, start: Option<Spot>) {
        let Some(start) = start.filter(|_| self.ready) else {
            return self.say("The track is still being prepared. Try again in a moment.");
        };
        match self.placer.grid_behind(&start, 12) {
            Ok(_) => self.commit(),
            Err(why) => self.say(why),
        }
    }

    /// Whether cars push each other, which no object shows.
    pub fn collides(&self) -> bool {
        self.needs.contains(&"collision")
    }

    pub fn set_collide(&mut self, on: bool) {
        self.needs.retain(|n| *n != "collision");
        if on {
            self.needs.push("collision");
        }
        self.commit();
    }

    /// What lies under the pointer, and the heading the viewer looks in.
    pub fn point(&mut self, ray: Option<(Vec3, Vec3)>, facing: f32) {
        self.placer.facing = facing;
        let hit: Option<Hit> = ray.and_then(|(eye, d)| self.placer.world.ray(eye, d, 5000.0));
        self.placer.point_at(hit);
    }

    pub fn release(&mut self) {
        match self.placer.release() {
            Ok(true) => self.commit(),
            Ok(false) => {}
            Err(why) => self.say(why),
        }
    }

    pub fn turn(&mut self, degrees: f32) {
        if self.placer.turn(degrees) {
            self.commit();
        }
    }

    pub fn widen(&mut self, metres: f32) {
        if self.placer.widen(metres) {
            self.commit();
        }
    }

    pub fn delete(&mut self) {
        if self.placer.delete() {
            self.commit();
        }
    }

    pub fn reorder(&mut self, later: bool) {
        let mut plan = self.placer.plan.clone();
        if let Some(to) = self.placer.selected.and_then(|i| plan.reorder(i, later)) {
            self.placer.set_plan(plan);
            self.placer.selected = Some(to);
            self.commit();
        }
    }

    /// One step back: the drag, the tool, the choice, the panel.
    pub fn escape(&mut self) {
        if self.placer.dragging() {
            self.placer.cancel();
        } else if self.placer.tool() != Tool::Select {
            self.placer.set_tool(Tool::Select);
        } else if self.placer.selected.take().is_none() {
            self.open = false;
        }
    }

    /// Everything on the track, and with the panel open what a click would place.
    pub fn picture(&self) -> (Boxes, Boxes) {
        let (mut solid, mut glass) = (Boxes::new(), Boxes::new());
        for (i, item) in self.placer.plan.items().iter().enumerate() {
            let look = if self.open && self.placer.selected == Some(i) { Look::Selected } else { Look::Placed };
            tmf_place::shape(item, look, &mut solid, &mut glass);
        }
        if self.open {
            self.placer.preview().iter().for_each(|i| tmf_place::shape(i, Look::Coming, &mut solid, &mut glass));
        }
        (solid, glass)
    }

    /// Names over the things: point in the world and text.
    pub fn labels(&self) -> Vec<(Vec3, Text)> {
        let plan = &self.placer.plan;
        let all = plan.items().iter().enumerate();
        all.filter_map(|(i, item)| Some((item.ground() + Vec3::Y * tmf_place::label_height(item), tmf_place::label(plan, i)?))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::Vertex;

    const ALL: Tools = Tools::ALL;

    /// A level square of 32 m at height `y`.
    fn block(x: f32, y: f32) -> Shape {
        let v = |x: f32, z: f32| Vertex { position: [x, 0.0, z], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] };
        let mesh = Mesh { vertices: vec![v(0.0, 0.0), v(0.0, 32.0), v(32.0, 32.0), v(32.0, 0.0)], indices: vec![0, 1, 2, 0, 2, 3] };
        (Arc::new(mesh), Mat4::from_translation(Vec3::new(x, y, 0.0)), 0)
    }

    fn settle(p: &mut Placing, blocks: Vec<Shape>) {
        p.blocks_changed((blocks, vec![0]));
        for _ in 0..500 {
            p.poll();
            if p.ready {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no world");
    }

    fn click(p: &mut Placing, x: f32, z: f32) {
        p.point(Some((Vec3::new(x, 90.0, z), Vec3::NEG_Y)), 0.0);
        p.placer.press();
        p.release();
    }

    fn open() -> Placing {
        let mut p = Placing::begin(ALL, Ok(None)).unwrap();
        p.open = true;
        settle(&mut p, vec![block(0.0, 1.0), block(32.0, 1.0)]);
        p
    }

    #[test]
    fn nothing_without_an_addon_and_without_objects() {
        assert!(Placing::begin(Tools::default(), Ok(None)).is_none());
        let p = Placing::begin(Tools::default(), Ok(Some("opentmf-mode 1\nitembox 1 2 3\n"))).unwrap();
        assert_eq!(p.placer.plan.items().len(), 1, "drawn and watched, although there is no button");
        assert_eq!(Tools { portals: true, ..Default::default() }.list(), [Tool::Select, Tool::Portal, Tool::Grid]);
    }

    #[test]
    fn the_originals_editors_keep_the_objects_of_a_track() {
        let text = "opentmf-mode 1\nitembox 5 1 6\n";
        let mut st = crate::state::EditorState::new(Arc::default(), "Stadium", "Objects");
        st.set_mode_text(Some(text)).unwrap();
        let mut p = Placing::begin(Tools::default(), Ok(Some(text))).unwrap();
        assert!(!p.offered() && p.only_shown().is_some() && open().only_shown().is_none());
        settle(&mut p, vec![block(0.0, 1.0)]);
        settle(&mut p, vec![block(64.0, 1.0)]);
        assert!(p.notice.is_none() && p.take_text().is_none() && !p.unsaved() && p.picture().0.len() == 1);
        let saved = tmf_editor::Challenge::parse(&st.file_bytes().unwrap()).unwrap();
        assert_eq!(saved.mode_text().unwrap(), Some(text));
    }

    #[test]
    fn placing_writes_the_text_and_undo_takes_it_out() {
        let mut p = open();
        assert_eq!(p.take_text(), None);
        p.placer.set_tool(Tool::ItemBox);
        click(&mut p, 5.0, 6.0);
        let text = p.take_text().unwrap().unwrap();
        assert!(text.contains("itembox 5 1 6") && p.unsaved() && p.has_modes(), "{text}");
        assert_eq!(p.take_text(), None, "only once");
        p.mark_saved();
        p.undo(true);
        assert_eq!(p.take_text(), Some(None));
        assert!(p.unsaved() && !p.has_modes());
        p.undo(false);
        assert!(!p.unsaved());
        p.allowed = ItemSet::NONE;
        p.commit();
        let again = Placing::begin(ALL, Ok(Some(&p.take_text().unwrap().unwrap()))).unwrap();
        assert!(again.allowed.is_empty() && again.placer.plan == p.placer.plan && !again.unsaved());
    }

    #[test]
    fn a_portal_alone_is_not_saved_quietly() {
        let mut p = open();
        p.placer.set_tool(Tool::Portal);
        click(&mut p, 5.0, 6.0);
        assert!(p.unfinished().is_some() && p.take_text() == Some(None));
        click(&mut p, 40.0, 6.0);
        assert!(p.unfinished().is_none() && p.take_text().unwrap().unwrap().contains("portal"));
    }

    #[test]
    fn a_block_taken_away_warns_and_changes_nothing() {
        let mut p = open();
        p.placer.set_tool(Tool::ItemBox);
        click(&mut p, 5.0, 6.0);
        click(&mut p, 40.0, 6.0);
        p.take_text();
        let plan = p.placer.plan.clone();
        settle(&mut p, vec![block(0.0, 1.0)]);
        assert!(matches!(&p.notice, Some(Notice::Lost(n)) if n.len() == 1));
        assert!(p.placer.plan == plan && p.take_text().is_none() && p.first_lost() == Some(1));
        p.notice = None;
        settle(&mut p, vec![block(0.0, 1.0), block(64.0, 1.0)]);
        assert_eq!(p.notice, None, "told once");
        settle(&mut p, vec![block(0.0, 1.0), block(32.0, 1.0)]);
        settle(&mut p, vec![block(0.0, 1.0)]);
        assert!(p.notice.is_some(), "again after it had ground");
        settle(&mut p, vec![block(0.0, 1.0), block(32.0, 1.0)]);
        assert_eq!(p.notice, None, "the ground is back");
        settle(&mut p, vec![block(0.0, 1.0)]);
        p.delete_lost();
        assert_eq!((p.placer.plan.items().len(), &p.notice), (1, &None));
    }

    #[test]
    fn unreadable_objects_are_left_alone() {
        let mut p = Placing::begin(ALL, Ok(Some("opentmf-mode 99\n"))).unwrap();
        assert!(p.locked && p.notice.is_some() && !p.unsaved() && p.unfinished().is_none());
        p.commit();
        p.changed = true;
        assert_eq!(p.take_text(), None);
    }
}
