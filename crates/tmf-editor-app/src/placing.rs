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
use tmf_modes::portals::{Area, Places};
use tmf_modes::objects::{Course, GateKind, MAX_GATES, Object, Spot};
use tmf_place::{Boxes, History, Look, Placer, Plan, Problem, Text, Tool, Wants, World, stands};
use tmf_scene::{Ground, Mesh};

/// What the editor adds to the original's; nothing by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tools {
    /// The editor "OpenTMF": areas, own blocks, open ground. The others are its tools by game mode.
    pub own: bool,
    pub items: bool,
    pub coop: bool,
    pub machines: bool,
    pub portals: bool,
    pub collision: bool,
    pub football: bool,
}

impl Tools {
    pub const ALL: Tools = Tools { own: true, items: true, coop: true, machines: true, portals: true, collision: true, football: true };

    /// The editor "OpenTMF" with the tools of the modes that `unlocked` names.
    pub fn unlocked(unlocked: impl Fn(&str) -> bool) -> Tools {
        Tools {
            own: true,
            items: unlocked("items"),
            coop: unlocked("coop"),
            machines: unlocked("machines"),
            portals: unlocked("portal"),
            collision: unlocked("collision"),
            football: unlocked("football"),
        }
    }

    pub fn any(self) -> bool {
        self.own || self.places()
    }

    /// Whether there are objects to place.
    pub fn places(self) -> bool {
        self.items || self.coop || self.machines || self.portals || self.collision || self.football
    }

    pub fn list(self) -> Vec<Tool> {
        let mut all = vec![Tool::Select];
        all.extend(self.objects());
        all
    }

    /// The tiles of the bar, in their order.
    pub fn objects(self) -> Vec<Tool> {
        let groups: [(bool, &[Tool]); 7] = [
            (self.items, &[Tool::ItemBox, Tool::BoxRow]),
            (self.coop || self.machines, &[Tool::Plate, Tool::Gate]),
            (self.coop, &[Tool::Join]),
            (self.machines, &[Tool::Switch, Tool::Lift, Tool::Jump, Tool::Cube, Tool::Tower, Tool::Gravity]),
            (self.portals, &[Tool::Portal, Tool::Surface]),
            (self.football, &[Tool::Pitch]),
            (self.places(), &[Tool::Grid]),
        ];
        groups.iter().filter(|g| g.0).flat_map(|g| g.1).copied().collect()
    }

    /// Every kind of gate has its own.
    pub fn tiles(self) -> Vec<Tile> {
        let kinds = if self.machines { &GateKind::ALL[..] } else { &[GateKind::Bars] };
        self.objects().into_iter().flat_map(|tool| {
            let kinds: Vec<_> = if tool == Tool::Gate { kinds.iter().copied().map(Some).collect() } else { vec![None] };
            kinds.into_iter().map(move |kind| Tile { tool, kind })
        }).collect()
    }

    pub fn tiles_of(self, g: Group) -> Vec<Tile> {
        self.tiles().into_iter().filter(|t| Group::of(t.tool) == Some(g)).collect()
    }
}

/// Folders of the bar, by what the things do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Kart,
    Gates,
    Moving,
    Portals,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Kart, Group::Gates, Group::Moving, Group::Portals];

    pub fn name(self) -> &'static str {
        match self {
            Group::Kart => "|Place|Kart",
            Group::Gates => "|Place|Gates and switches",
            Group::Moving => "|Place|Moving parts",
            Group::Portals => "|Place|Portals",
        }
    }

    /// `None`: straight on the bar.
    fn of(tool: Tool) -> Option<Group> {
        match tool {
            Tool::ItemBox | Tool::BoxRow => Some(Group::Kart),
            Tool::Plate | Tool::Gate | Tool::Join | Tool::Switch => Some(Group::Gates),
            Tool::Lift | Tool::Jump | Tool::Cube | Tool::Tower | Tool::Gravity => Some(Group::Moving),
            Tool::Portal | Tool::Surface => Some(Group::Portals),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarTile {
    Folder(Group),
    Tile(Tile),
}

/// One thing on the bar: a tool, and for gates which kind it places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub tool: Tool,
    pub kind: Option<GateKind>,
}

impl Tile {
    pub fn name(self) -> Text {
        match self.kind {
            Some(GateKind::Slide) => Text::new("|Place|Sliding gate"),
            Some(GateKind::Roll) => Text::new("|Place|Rolling gate"),
            Some(GateKind::Iris) => Text::new("|Place|Round gate"),
            Some(GateKind::Bars) | None => self.tool.name(),
        }
    }
}

/// What a click with the tool for portal surfaces takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pick {
    /// A rectangle.
    #[default]
    Free,
    Block,
    /// All blocks on the track that are like the one.
    Kind,
}

impl Pick {
    pub const ALL: [Pick; 3] = [Pick::Free, Pick::Block, Pick::Kind];
}

/// A click in the panel, done after the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Open(bool),
    /// Degrees, metres, the place in the order.
    Turn(f32),
    Widen(f32),
    Order(bool),
    Delete,
    Check,
    Tool(Tool),
    Tile(Tile),
    /// Opens a folder of the bar.
    Group(Group),
    /// Start places behind the start.
    Grid,
    Allow(ItemSet),
    Collide(bool),
    PortalsForAll(bool),
    PortalPlaces(Places),
    Pick(Pick),
    Players(usize),
    Drive,
    /// Look at a thing.
    Show(usize),
    ShowLost,
    DeleteLost,
    CloseNotice,
    /// What the open ground is made of.
    Ground(Ground),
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
    /// Chosen with the new track, never changed here.
    open_ground: bool,
    ground: Ground,
    /// Kept by `pieces.rs`; the text only says that there are any.
    own_blocks: bool,
}

pub struct Placing {
    pub tools: Tools,
    pub open: bool,
    /// The open folder of the bar.
    pub inside: Option<Group>,
    /// Somebody else needs the faces of the track.
    pub watched: bool,
    /// The objects could not be read: nothing is changed and nothing written.
    pub locked: bool,
    pub placer: Placer,
    pub allowed: ItemSet,
    pub needs: Vec<&'static str>,
    pub players: usize,
    pub pick: Pick,
    pub problems: Option<Vec<Problem>>,
    pub notice: Option<Notice>,
    ground: Ground,
    own_blocks: bool,
    /// Gates in the openings of own blocks. Kept by `pieces.rs`, no part of the plan and without steps of their own.
    doors: Vec<Object>,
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
        let mut doors = Vec::new();
        let read = text.and_then(|t| {
            let mut course = t.map(Course::parse).transpose()?.unwrap_or_default();
            for i in (0..course.objects.len()).rev() {
                if matches!(course.objects.get(i), Some(Object::Gate { fit: Some(_), .. })) {
                    doors.extend(course.objects.remove(i));
                }
            }
            doors.reverse();
            let mut plan = Plan::default();
            plan.add_course(&course)?;
            Ok(State { plan, allowed: course.items_allowed(), needs: tmf_place::named_modes(&course), open_ground: course.open_ground, ground: course.ground, own_blocks: course.own_blocks })
        });
        let (state, locked) = match read {
            Ok(s) => (s, false),
            Err(e) => {
                eprintln!("Objects of the track: {e}");
                (State { plan: Plan::default(), allowed: ItemSet::ALL, needs: Vec::new(), open_ground: false, ground: Ground::Grass, own_blocks: false }, true)
            }
        };
        let unreadable = "The objects of this track were written by another version and cannot be changed here. They stay in the track as they are.";
        let mut placer = Placer::new(Arc::default(), state.plan.clone());
        placer.moving_gates = tools.machines;
        Some(Placing {
            tools,
            open: false,
            inside: None,
            watched: false,
            locked,
            placer,
            allowed: state.allowed,
            needs: state.needs.clone(),
            players: 1,
            pick: Pick::Free,
            problems: None,
            notice: (locked && tools.any()).then(|| Notice::Say(Text::new(unreadable))),
            ground: state.ground,
            own_blocks: state.own_blocks,
            doors,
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
        State { plan: self.placer.plan.clone(), allowed: self.allowed, needs: self.needs.clone(), open_ground: self.saved.open_ground, ground: self.ground, own_blocks: self.own_blocks }
    }

    pub fn unsaved(&self) -> bool {
        !self.locked && self.state() != self.saved
    }

    /// The bar offers the objects.
    pub fn offered(&self) -> bool {
        self.tools.places() && !self.locked
    }

    /// Hint of the editors that only show the objects.
    pub fn only_shown(&self) -> Option<&'static str> {
        let why = if self.tools.any() {
            "The objects of this track stay as they are. Add their add-on in the launcher to change them."
        } else {
            "The objects of this track are edited in the \"OpenTMF\" editor."
        };
        (!self.tools.places() && (self.locked || !self.placer.plan.items().is_empty())).then_some(why)
    }

    /// A click on the tile of `tool`: takes it, or lays it down again.
    pub fn pick(&self, tile: Tile) -> Act {
        if self.tile() == tile { Act::Tool(Tool::Select) } else { Act::Tile(tile) }
    }

    /// The one in the hand.
    pub fn tile(&self) -> Tile {
        let tool = self.placer.tool();
        Tile { tool, kind: (tool == Tool::Gate).then_some(self.placer.sizes.kind) }
    }

    /// What fits into the nine slots needs no folders.
    pub fn bar(&self) -> Vec<BarTile> {
        let all = self.tools.tiles();
        if let Some(g) = self.inside {
            return self.tools.tiles_of(g).into_iter().map(BarTile::Tile).collect();
        }
        if all.len() <= 9 {
            return all.into_iter().map(BarTile::Tile).collect();
        }
        let folders = Group::ALL.into_iter().filter(|g| !self.tools.tiles_of(*g).is_empty()).map(BarTile::Folder);
        folders.chain(all.into_iter().filter(|t| Group::of(t.tool).is_none()).map(BarTile::Tile)).collect()
    }

    /// Out of the folder, then out of the tools.
    pub fn leave(&mut self) {
        self.placer.cancel();
        self.open = self.inside.take().is_some();
    }

    pub fn take(&mut self, tile: Tile) {
        self.placer.set_tool(tile.tool);
        if let Some(kind) = tile.kind {
            self.placer.sizes.kind = kind;
        }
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

    /// Counts the undo steps made so far.
    pub fn steps(&self) -> u64 {
        self.history.recorded()
    }

    pub fn undo(&mut self, back: bool) {
        self.placer.cancel();
        let state = if back { self.history.undo() } else { self.history.redo() };
        let Some(s) = state.cloned() else { return };
        self.placer.set_plan(s.plan);
        self.allowed = s.allowed;
        self.needs = s.needs;
        self.ground = s.ground;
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
                c.open_ground = self.saved.open_ground;
                c.ground = self.ground;
                c.own_blocks = self.own_blocks;
                if let Err(why) = self.add_doors(&mut c) {
                    self.say(why);
                }
                Some((c != Course::default()).then(|| c.to_string()))
            }
            Err(e) => {
                self.notice = Some(Notice::Say(e));
                None
            }
        }
    }

    fn add_doors(&self, c: &mut Course) -> Result<(), Text> {
        let all = self.doors.iter().filter(|d| c.objects.add(**d).is_err()).count() == 0;
        if all { Ok(()) } else { Err(Text::new("Not every gate fits on the track: %1 are the most.").with(MAX_GATES)) }
    }

    /// The ground of a track on open ground, if it can be changed here.
    pub fn ground(&self) -> Option<Ground> {
        (self.tools.any() && !self.locked && self.saved.open_ground).then_some(self.ground)
    }

    pub fn set_ground(&mut self, ground: Ground) {
        if self.ground().is_some_and(|g| g != ground) {
            self.ground = ground;
            self.commit();
        }
    }

    /// The track has own blocks beside its objects now, or none any more.
    pub fn set_own_blocks(&mut self, on: bool) {
        self.changed |= std::mem::replace(&mut self.own_blocks, on) != on;
    }

    /// The gates that stand in the openings now.
    pub fn set_doors(&mut self, doors: Vec<Object>) {
        if self.doors != doors {
            self.doors = doors;
            self.changed = true;
            self.problems = None;
        }
    }

    pub fn objects(&self) -> impl Iterator<Item = Object> + '_ {
        self.placer.plan.items().iter().filter_map(|i| if let tmf_place::Item::Object(o) = i { Some(*o) } else { None })
    }

    pub fn doors(&self) -> &[Object] {
        &self.doors
    }

    /// Why the objects cannot be saved.
    pub fn unfinished(&self) -> Option<Text> {
        if self.locked { None } else { self.placer.plan.course(&self.needs).and_then(|mut c| self.add_doors(&mut c)).err() }
    }

    /// The track plays with added rules, so a test drive needs them.
    pub fn has_modes(&self) -> bool {
        !self.doors.is_empty() || self.placer.plan.finished().course(&self.needs).is_ok_and(|c| c.modes().next().is_some())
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
        self.open || self.watched || !self.placer.plan.items().is_empty()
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
        self.problems = self.ready.then(|| {
            let mut all = tmf_place::check(&self.placer.world, &self.placer.plan, Wants { lines: false, laps: 1, cars: 0 });
            all.extend(tmf_place::check::doors(&self.placer.plan, &self.doors));
            all
        });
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

    /// Whether the drivers can place portals of their own: the track asks for it, or has portals or surfaces for them.
    pub fn portals_for_all(&self) -> bool {
        self.placer.plan.finished().course(&self.needs).is_ok_and(|c| c.needs("portal"))
    }

    /// `None`: the drivers place none. The tool for it is in the hand then.
    pub fn set_portal_places(&mut self, places: Option<Places>) {
        self.placer.plan.set_portal_places(places);
        self.pick = if places == Some(Places::Blocks) { Pick::Block } else { Pick::Free };
        if matches!(places, Some(Places::Blocks | Places::Surfaces)) {
            self.placer.set_tool(Tool::Surface);
        }
        self.set_need("portal", places.is_some());
    }

    /// The boxes of blocks that were clicked.
    pub fn toggle_areas(&mut self, all: &[Area]) {
        match self.placer.plan.toggle_areas(all) {
            Ok(_) => self.commit(),
            Err(why) => self.say(why),
        }
    }

    /// A mode the track asks for by name.
    pub fn set_need(&mut self, mode: &'static str, on: bool) {
        self.needs.retain(|n| *n != mode);
        if on {
            self.needs.push(mode);
        }
        self.commit();
    }

    /// What lies under the pointer, and the heading the viewer looks in.
    pub fn point(&mut self, ray: Option<(Vec3, Vec3)>, facing: f32) {
        self.placer.facing = facing;
        self.placer.aim(ray);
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
            self.leave();
        }
    }

    /// Number of the pair, place and look of the portals, with the panel open also of the one a click would place.
    pub fn portals(&self) -> Vec<(u16, tmf_modes::portals::Gate, Look)> {
        let gate = |i: &tmf_place::Item, look| if let tmf_place::Item::Portal(n, g) = i { Some((*n, *g, look)) } else { None };
        let placed = self.placer.plan.items().iter().enumerate();
        let mut all: Vec<_> = placed.filter_map(|(i, o)| gate(o, if self.open && self.placer.selected == Some(i) { Look::Selected } else { Look::Placed })).collect();
        if self.open {
            all.extend(self.placer.preview().iter().filter_map(|i| gate(i, Look::Coming)));
        }
        all
    }

    /// Everything on the track but its portals, and with the panel open what a click would place.
    pub fn picture(&self) -> (Boxes, Boxes) {
        self.picture_without(false, |_, _| false)
    }

    /// Without the things which `drawn` puts into the picture itself; `surfaces`: those for portals are in it already.
    pub fn picture_without(&self, surfaces: bool, mut drawn: impl FnMut(&Object, Look) -> bool) -> (Boxes, Boxes) {
        let (mut solid, mut glass) = (Boxes::new(), Boxes::new());
        for (i, item) in self.placer.plan.items().iter().enumerate() {
            let picked = self.open && self.placer.selected == Some(i);
            let look = if picked { Look::Selected } else { Look::Placed };
            if let tmf_place::Item::Object(o) = item
                && drawn(o, look)
            {
                // Where a chosen one goes or throws is not to be seen on itself.
                if picked && matches!(o, Object::Lift { .. } | Object::Jump { .. }) {
                    let mut way = Boxes::new();
                    tmf_place::shape(item, Look::Selected, &mut way, &mut glass);
                    solid.extend(way.into_iter().skip(1));
                }
                continue;
            }
            match item {
                tmf_place::Item::Portal(..) => {}
                // The edges stay: they are all there is of one that reaches no surface.
                tmf_place::Item::Area(_) if surfaces && !picked => tmf_place::shape(item, look, &mut solid, &mut Boxes::new()),
                _ => tmf_place::shape(item, look, &mut solid, &mut glass),
            }
        }
        if self.open {
            for i in self.placer.preview() {
                let done = match &i {
                    tmf_place::Item::Object(o) => drawn(o, Look::Coming),
                    tmf_place::Item::Portal(..) => true,
                    _ => false,
                };
                if !done {
                    tmf_place::shape(&i, Look::Coming, &mut solid, &mut glass);
                }
            }
            self.links().into_iter().for_each(|(a, b)| tmf_place::link(a, b, &mut solid));
            if let Some((at, _)) = self.placer.refused() {
                tmf_place::no_room(&at, &mut glass);
            }
        }
        (solid, glass)
    }

    /// From the selected thing, or what a click would place, to all it works with.
    fn links(&self) -> Vec<(Vec3, Vec3)> {
        let items = self.placer.plan.items();
        let (from, own) = match self.placer.selected.and_then(|i| Some((*items.get(i)?, i))) {
            Some((item, i)) => (item, Some(i)),
            None => match self.placer.preview().first() {
                Some(item) => (*item, None),
                None => return Vec::new(),
            },
        };
        let over = |i: &tmf_place::Item| i.ground() + Vec3::Y;
        let others = items.iter().enumerate().filter(|(i, o)| Some(*i) != own && from.works_with(o));
        others.map(|(_, o)| (over(&from), over(o))).collect()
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
        assert_eq!(Tools { portals: true, ..Default::default() }.list(), [Tool::Select, Tool::Portal, Tool::Surface, Tool::Grid]);
        assert_eq!(Tools { machines: true, ..Default::default() }.objects(), [Tool::Plate, Tool::Gate, Tool::Switch, Tool::Lift, Tool::Jump, Tool::Cube, Tool::Tower, Tool::Gravity, Tool::Grid]);
    }

    #[test]
    fn what_works_together_is_joined_by_lines() {
        let text = "opentmf-mode 1\nplate 1 0 3 0 8 4 5 hold\ngate 9 0 3 0 8 4 5\ngate 20 0 3 0 8 4 6\nitembox 1 2 3\n";
        let mut p = Placing::begin(ALL, Ok(Some(text))).unwrap();
        p.open = true;
        let find = |p: &Placing, x: f32| p.placer.plan.items().iter().position(|i| i.ground().x == x).unwrap();
        p.placer.selected = Some(find(&p, 9.0));
        assert_eq!(p.links(), [(Vec3::new(9.0, 1.0, 3.0), Vec3::new(1.0, 1.0, 3.0))]);
        p.placer.selected = Some(find(&p, 20.0));
        assert!(p.links().is_empty());
        let before = p.picture().0.len();
        p.placer.selected = Some(find(&p, 9.0));
        assert_eq!(p.picture().0.len(), before + 1);
    }

    #[test]
    fn every_kind_of_gate_has_its_tile() {
        let mut p = Placing::begin(ALL, Ok(None)).unwrap();
        let gates: Vec<Tile> = ALL.tiles().into_iter().filter(|t| t.tool == Tool::Gate).collect();
        assert_eq!(gates.iter().map(|t| t.kind.unwrap()).collect::<Vec<_>>(), GateKind::ALL);
        assert!(gates.iter().enumerate().all(|(i, a)| gates[..i].iter().all(|b| a.name() != b.name())));
        for t in gates {
            assert_eq!(p.pick(t), Act::Tile(t));
            p.take(t);
            assert_eq!((p.tile(), p.placer.sizes.kind), (t, t.kind.unwrap()));
            assert_eq!(p.pick(t), Act::Tool(Tool::Select));
        }
        let bars = Tools { coop: true, ..Default::default() }.tiles();
        assert_eq!(bars.iter().filter(|t| t.tool == Tool::Gate).count(), 1);
    }

    #[test]
    fn every_tile_is_in_one_place_of_the_bar_and_has_a_key() {
        let mut p = Placing::begin(ALL, Ok(None)).unwrap();
        p.open = true;
        let mut seen = Vec::new();
        let root = p.bar();
        assert!(root.len() <= 9, "{root:?}");
        for t in root {
            match t {
                BarTile::Tile(t) => seen.push(t),
                BarTile::Folder(g) => {
                    p.inside = Some(g);
                    let inner = p.bar();
                    assert!(inner.len() <= 9);
                    seen.extend(inner.into_iter().map(|t| if let BarTile::Tile(t) = t { t } else { panic!("a folder in {g:?}") }));
                    p.leave();
                    assert!(p.open && p.inside.is_none());
                }
            }
        }
        let all = ALL.tiles();
        assert!(seen.len() == all.len() && all.iter().all(|t| seen.contains(t)), "{seen:?}");
        p.leave();
        assert!(!p.open);
        let few = Placing::begin(Tools { items: true, ..Default::default() }, Ok(None)).unwrap();
        assert!(few.bar().iter().all(|t| matches!(t, BarTile::Tile(_))));
    }

    /// Without the add-on its tools are away, and what the track has of it stays.
    #[test]
    fn an_addon_that_is_off_shows_no_tools_and_loses_nothing() {
        assert_eq!(Tools::unlocked(|_| true), Tools::ALL);
        let bare = Tools::unlocked(|_| false);
        assert!(bare.any() && bare.objects().is_empty());
        let text = "opentmf-mode 1\nneeds items\nitembox 1 2 3\n";
        let mut p = Placing::begin(bare, Ok(Some(text))).unwrap();
        assert!(!p.offered() && p.only_shown().is_some());
        p.set_own_blocks(true);
        let after = p.take_text().unwrap().unwrap();
        assert!(after.contains("itembox 1 2 3") && after.contains("blocks own"), "{after}");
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
    fn open_ground_survives_every_change_of_the_objects() {
        let text = tmf_editor::map::OPEN_GROUND_TEXT;
        let mut p = Placing::begin(ALL, Ok(Some(text))).unwrap();
        p.open = true;
        settle(&mut p, vec![block(0.0, 1.0)]);
        assert!(!p.has_modes() && !p.unsaved() && p.take_text().is_none());
        p.placer.set_tool(Tool::ItemBox);
        click(&mut p, 8.0, 8.0);
        let placed = p.take_text().unwrap().unwrap();
        assert!(tmf_editor::mode_chunk::says_open_ground(&placed) && placed.contains("itembox"), "{placed}");
        p.mark_saved();
        p.undo(true);
        assert_eq!(p.take_text().unwrap().as_deref(), Some(text));
        p.set_ground(Ground::Moon);
        assert_eq!((p.take_text().unwrap().as_deref(), p.unsaved()), (Some("opentmf-mode 1\nground open moon\n"), true));
        p.undo(true);
        assert_eq!((p.take_text().unwrap().as_deref(), p.ground()), (Some(text), Some(Ground::Grass)));
        p.undo(false);
        assert_eq!(p.ground(), Some(Ground::Moon));
        let mut plain = Placing::begin(ALL, Ok(None)).unwrap();
        plain.set_ground(Ground::Moon);
        assert!(plain.ground().is_none() && plain.take_text().is_none(), "the stadium has its own ground");
        // What cannot be read as a whole is no open ground for the modes either, except behind a line that can.
        for (t, ground) in tmf_editor::mode_chunk::GROUND_LINES {
            let t = format!("opentmf-mode 1\n{t}\n");
            if let Ok(c) = Course::parse(&t) {
                assert_eq!(c.open_ground.then_some(c.ground), *ground, "{t:?}");
            }
        }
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
    fn gates_beyond_the_limit_are_not_dropped_quietly() {
        let mut p = open();
        let gate = Object::parse_line("gate 1 2 3 0 16 4 1 bars").unwrap().unwrap();
        p.set_doors(vec![gate; MAX_GATES]);
        assert!(p.unfinished().is_none());
        p.set_doors(vec![gate; MAX_GATES + 1]);
        assert_eq!(p.unfinished(), Some(Text::new("Not every gate fits on the track: %1 are the most.").with(MAX_GATES)));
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
