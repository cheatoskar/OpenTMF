//! The tools: what a click, a drag and a turn do with the plan.

use std::sync::Arc;

use glam::{Mat4, Vec3};
use tmf_modes::football::arena::Size;
use tmf_modes::doorway::Opens;
use tmf_modes::objects::{CUBE_ROOM, Call, GATE_SIZES, GateKind, LIFT_SIZES, Object, PITCH_SIZES, Press, SIZES, Spot};
use tmf_modes::portals::{AREA_SIZES, Area, Gate, Look as AreaLook};
use tmf_modes::rule::{Condition, Rule, Stay, What};

use crate::items::{Bar, Item, Plan, forward_of, heading_of, left_of, turned};
use crate::road;
use crate::shapes::{Boxes, Look, shape};
use crate::text::Text;
use crate::world::{Hit, World};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Pick, move, turn, delete.
    #[default]
    Select,
    Start,
    Finish,
    Checkpoint,
    Grid,
    ItemBox,
    /// Several item boxes from one side of the road to the other.
    BoxRow,
    Plate,
    Gate,
    Join,
    Portal,
    /// Where players may place their own portals.
    Surface,
    Pitch,
    /// Turns a channel on when its conditions hold.
    Switch,
    Lift,
    Jump,
    /// The field of a cube that cars push.
    Cube,
    Tower,
    Gravity,
}

impl Tool {
    /// On its button; see [`Text`].
    pub fn name(self) -> Text {
        match self {
            Tool::Select => Text::new("|Place|Select"),
            Tool::Start => Text::new("|Place|Start"),
            Tool::Finish => Text::new("|Place|Finish"),
            Tool::Checkpoint => Text::new("|Place|Checkpoint"),
            Tool::Grid => Text::new("|Place|Start place"),
            Tool::ItemBox => Text::new("|Place|Item box"),
            Tool::BoxRow => Text::new("|Place|Row of boxes"),
            Tool::Plate => Text::new("|Place|Plate"),
            Tool::Gate => Text::new("|Place|Gate"),
            Tool::Join => Text::new("|Place|Meeting point"),
            Tool::Portal => Text::new("|Place|Portal"),
            Tool::Surface => Text::new("|Place|Portal surface"),
            Tool::Pitch => Text::new("|Place|Pitch"),
            Tool::Switch => Text::new("|Place|Switch"),
            Tool::Lift => Text::new("|Place|Platform"),
            Tool::Jump => Text::new("|Place|Jump plate"),
            Tool::Cube => Text::new("|Place|Cube"),
            Tool::Tower => Text::new("|Place|Tower"),
            Tool::Gravity => Text::new("|Place|Gravity"),
        }
    }

    /// What it does, for the player who sees it for the first time.
    pub fn hint(self) -> Text {
        match self {
            Tool::Select => Text::new("Click a thing and drag it. Q and E turn, + and - change the width, Del deletes, Page up and down change the order."),
            Tool::Start => Text::new("Click the ground, or drag in driving direction."),
            Tool::Finish | Tool::Checkpoint | Tool::Gate => Text::new("Click the road for its whole width, or drag from one side to the other."),
            Tool::Grid => Text::new("Click the ground, or drag in driving direction. The order is the start order."),
            Tool::ItemBox => Text::new("Click the ground."),
            Tool::BoxRow => Text::new("Click the road for a row over its whole width, or drag from one side to the other."),
            Tool::Plate | Tool::Join => Text::new("Click the ground, or drag a rectangle."),
            Tool::Pitch => Text::new("Click level ground for a small (3 against 3) or large pitch, or drag a rectangle. There is one pitch on a track; it reaches from goal to goal in the direction you look."),
            Tool::Switch => Text::new("Click the ground, or drag the area whose cars count. The switch turns its channel on when its conditions hold."),
            Tool::Lift => Text::new("Click the ground, or drag a rectangle. The pale platform shows the other end of its way."),
            Tool::Jump => Text::new("Click the ground, or drag a rectangle. Whoever drives over it is thrown."),
            Tool::Cube => Text::new("Click level ground, or drag the field the cube slides on. Cars push it, and on a plate it counts as a car."),
            Tool::Tower => Text::new("Click the ground, or drag in the direction it looks. It warns a car it sees and then pushes or slows it."),
            Tool::Gravity => Text::new("Click the ground, or drag a rectangle. In this zone things fall as you say here."),
            Tool::Surface => Text::new("Click a wall, a ceiling or the ground, or drag over it. Drivers can place their portals there, and with one on the track only there."),
            Tool::Portal => Text::new("Click any surface. Every second portal is the way out of the one before."),
        }
    }
}

/// For the next thing placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    /// Of a gate or line where the road shows no edges.
    pub width: f32,
    pub height: f32,
    pub boxes: usize,
    pub channel: u8,
    pub press: Press,
    pub cars: u8,
    pub kind: GateKind,
    /// What opens a gate instead of its channel.
    pub opens: Option<Opens>,
    pub rule: Rule,
    /// Of a platform: to the left, up and ahead, how fast (m/s) and when.
    pub way: [f32; 3],
    pub speed: f32,
    pub call: Call,
    /// Of a jump plate: to the left, up and ahead (m/s).
    pub push: [f32; 3],
    /// The pitch of a click.
    pub arena: Size,
    /// Edge of a cube, and whether the field has one.
    pub cube: f32,
    pub there: bool,
    /// Of a tower: metres, degrees, m/s.
    pub range: f32,
    pub angle: f32,
    pub strength: f32,
    pub slows: bool,
    /// The channel turns it off.
    pub stops: bool,
    /// Of a gravity: everywhere or up to a height (m), times the usual one, degrees.
    pub whole: bool,
    pub high: f32,
    pub pull: f32,
    pub tilt: f32,
    /// Of a surface for portals: across, along and up (m), and how it looks.
    pub area: [f32; 3],
    pub look: AreaLook,
}

impl Default for Sizes {
    fn default() -> Sizes {
        let rule = Rule::new(false, Stay::For(0), &[Condition::is(What::Speed { least: 200, most: 1000 })]).expect("one condition within its limits");
        Sizes { width: 16.0, height: 8.0, boxes: 4, channel: 1, press: Press::Hold, cars: 1, kind: GateKind::Bars, opens: None, rule, way: [0.0, 8.0, 0.0], speed: 6.0, call: Call::Channel(1), push: [0.0, 14.0, 0.0], arena: Size::Small, cube: 3.0, there: true, range: 60.0, angle: 90.0, strength: 14.0, slows: false, stops: false, whole: false, high: 24.0, pull: 0.3, tilt: 0.0, area: [16.0, AREA_THIN, 8.0], look: AreaLook::Panel }
    }
}

impl Sizes {
    /// The tool that places such an item, and what is set on this one. `self` fills in what it does not have.
    pub fn of(mut self, item: &Item) -> Option<(Tool, Sizes)> {
        if let Item::Area(a) = item {
            (self.area, self.look) = (a.size, a.look);
            return Some((Tool::Surface, self));
        }
        let Item::Object(o) = item else { return None };
        self.width = item.width().unwrap_or(self.width);
        self.channel = item.channel().unwrap_or(self.channel);
        Some((match *o {
            Object::Plate { press, cars, .. } => {
                (self.press, self.cars) = (press, cars);
                Tool::Plate
            }
            Object::Gate { height, kind, opens, .. } => {
                (self.height, self.kind, self.opens) = (height, kind, opens);
                Tool::Gate
            }
            Object::Join { .. } => Tool::Join,
            Object::Switch { rule, .. } => {
                self.rule = rule;
                Tool::Switch
            }
            Object::Lift { way, speed, call, .. } => {
                (self.way, self.speed, self.call) = (way, speed, call);
                Tool::Lift
            }
            Object::Jump { push, .. } => {
                self.push = push;
                Tool::Jump
            }
            Object::Cube { size, there, .. } => {
                (self.cube, self.there) = (size, there);
                Tool::Cube
            }
            Object::Tower { range, angle, strength, slows, off, .. } => {
                (self.range, self.angle, self.strength, self.slows, self.stops) = (range, angle, strength, slows, off.is_some());
                Tool::Tower
            }
            Object::Gravity { zone, strength, tilt, .. } => {
                (self.whole, self.pull, self.tilt) = (zone.is_none(), strength, tilt);
                self.high = zone.map_or(self.high, |z| z[2]);
                Tool::Gravity
            }
            _ => return None,
        }, self))
    }

    /// These settings on an item of the same kind; its place and size on the ground stay.
    #[must_use]
    pub fn on(&self, item: Item) -> Item {
        if let Item::Area(a) = item {
            return Item::Area(Area { size: self.area, look: self.look, ..a });
        }
        let Item::Object(mut o) = item else { return item };
        match &mut o {
            Object::Plate { channel, press, cars, .. } => (*channel, *press, *cars) = (self.channel, self.press, self.cars),
            Object::Gate { width, height, channel, kind, opens, .. } => {
                let fit = |v: f32| if self.kind.moves() { v.clamp(*GATE_SIZES.start(), *GATE_SIZES.end()) } else { v };
                (*width, *height, *channel, *kind, *opens) = (fit(self.width), fit(self.height), self.channel, self.kind, self.opens);
            }
            Object::Join { channel, .. } => *channel = self.channel,
            Object::Switch { channel, rule, .. } => (*channel, *rule) = (self.channel, self.rule),
            Object::Lift { way, speed, call, .. } => {
                (*way, *speed) = (self.way, self.speed);
                *call = if let Call::Channel(_) = self.call { Call::Channel(self.channel) } else { self.call };
            }
            Object::Jump { push, .. } => *push = self.push,
            Object::Cube { width, depth, size, there, .. } => {
                (*size, *there) = (self.cube, self.there);
                (*width, *depth) = (width.max(self.cube + CUBE_ROOM), depth.max(self.cube + CUBE_ROOM));
            }
            Object::Tower { range, angle, strength, slows, off, .. } => {
                (*range, *angle, *strength, *slows) = (self.range, self.angle, self.strength, self.slows);
                *off = self.stops.then_some(self.channel);
            }
            Object::Gravity { zone, strength, tilt, .. } => {
                let [w, d, _] = zone.unwrap_or([GRAVITY[0], GRAVITY[1], 0.0]);
                (*zone, *strength, *tilt) = ((!self.whole).then_some([w, d, self.high]), self.pull, self.tilt);
            }
            _ => {}
        }
        Item::Object(o)
    }
}

/// How far along `way` a box of [`shape`] begins.
fn through(m: &Mat4, eye: Vec3, way: Vec3) -> Option<f32> {
    let back = m.inverse();
    let (p, d) = (back.transform_point3(eye) - Vec3::Y * 0.5, back.transform_vector3(way));
    let (mut from, mut to) = (0.0f32, f32::MAX);
    for i in 0..3 {
        // A box without a size on one side has no inside to look for.
        if !d[i].is_finite() || !p[i].is_finite() {
            return None;
        }
        let (a, b) = ((-0.5 - p[i]) / d[i], (0.5 - p[i]) / d[i]);
        if d[i] == 0.0 {
            if p[i].abs() > 0.5 {
                return None;
            }
            continue;
        }
        (from, to) = (from.max(a.min(b)), to.min(a.max(b)));
    }
    (from <= to).then_some(from)
}

const DEPTH: f32 = 2.0;
/// Of a plate or meeting point placed with a click.
const PLATE: [f32; 2] = [8.0, 4.0];
/// Pitches from this size on get walls to drive up, as the two that come with the game have.
const ROUND_FROM: f32 = 144.0;
const SWITCH: [f32; 2] = [16.0, 8.0];
const LIFT: [f32; 2] = [12.0, 12.0];
const CUBE: [f32; 2] = [16.0, 24.0];
const GRAVITY: [f32; 2] = [32.0, 32.0];
/// Surfaces for portals placed with a click: across, along, up.
const WALL: [f32; 3] = [16.0, 0.0, 8.0];
const FLOOR: [f32; 3] = [16.0, 16.0, 0.0];
const AREA_THIN: f32 = 0.5;
/// A shorter drag is a click.
const CLICK: f32 = 1.5;
/// How far beside a thing a click still takes it.
const REACH: f32 = 3.0;

#[derive(Clone, Copy, Debug)]
enum Drag {
    From(Hit),
    /// `offset`: from the point under the pointer to the thing's own point.
    Move { index: usize, offset: Vec3, old: Item },
}

pub struct Placer {
    /// Where a portal has room at or near a hit (`None`: nowhere), the last argument being what is up on level ground.
    /// Without this it goes where the hit is.
    pub fit_portal: Option<fn(&World, Hit, Vec3) -> Option<Gate>>,
    pub world: Arc<World>,
    pub plan: Plan,
    pub sizes: Sizes,
    pub selected: Option<usize>,
    /// [`Placer::adjust`] changed the plan and the host has not written that down yet.
    pub edited: bool,
    /// Gates that slide or roll are offered beside those with bars.
    pub moving_gates: bool,
    tool: Tool,
    /// The way the viewer looks: things are placed facing away from the viewer, as if driving there.
    pub facing: f32,
    /// Turned by hand against `facing`.
    twist: f32,
    pointer: Option<Hit>,
    /// Eye and direction under the pointer.
    ray: Option<(Vec3, Vec3)>,
    drag: Option<Drag>,
}

impl Placer {
    pub fn new(world: Arc<World>, plan: Plan) -> Placer {
        Placer { fit_portal: None, world, plan, sizes: Sizes::default(), selected: None, edited: false, moving_gates: true, tool: Tool::Select, facing: 0.0, twist: 0.0, pointer: None, ray: None, drag: None }
    }

    /// With [`Placer::fit_portal`].
    pub fn fitting(mut self, fit: fn(&World, Hit, Vec3) -> Option<Gate>) -> Placer {
        self.fit_portal = Some(fit);
        self
    }

    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// The face under the pointer.
    pub fn pointer(&self) -> Option<Hit> {
        self.pointer
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.cancel();
        self.tool = tool;
        self.twist = 0.0;
        self.selected = None;
    }

    pub fn set_world(&mut self, world: World) {
        self.cancel();
        self.pointer = None;
        self.world = Arc::new(world);
    }

    /// See [`World::set_groups`].
    pub fn set_groups(&mut self, groups: Vec<u32>) {
        match Arc::get_mut(&mut self.world) {
            Some(w) => w.set_groups(groups),
            None => debug_assert!(false, "the world is in use elsewhere"),
        }
    }

    /// Another plan (undo) or world; what was selected may be gone.
    pub fn set_plan(&mut self, plan: Plan) {
        self.drag = None;
        self.selected = self.selected.filter(|i| *i < plan.items().len());
        self.plan = plan;
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn heading(&self) -> f32 {
        // Steps of 5 degrees, so that rows placed one after the other are parallel.
        turned(((self.facing + self.twist) / 5.0).round() * 5.0)
    }

    /// The settings of the selected thing, with the tool that places such.
    pub fn picked(&self) -> Option<(Tool, Sizes)> {
        self.sizes.of(self.plan.items().get(self.selected?)?)
    }

    /// Other settings for the selected thing. What no track may have is left as it was.
    pub fn adjust(&mut self, to: &Sizes) {
        let Some((i, old)) = self.selected.and_then(|i| Some((i, *self.plan.items().get(i)?))) else { return };
        let new = to.on(old);
        if new != old && self.drag.is_none() && match new {
            Item::Object(o) => o.check().is_ok(),
            Item::Area(a) => a.check().is_ok(),
            _ => false,
        } {
            self.plan.replace(i, new);
            self.edited = true;
        }
    }

    /// The way from the eye through the pointer.
    pub fn aim(&mut self, ray: Option<(Vec3, Vec3)>) {
        self.point_at(ray.and_then(|(eye, d)| self.world.ray(eye, d, 5000.0)));
        self.ray = ray;
    }

    /// The nearest thing whose picture is under the pointer.
    fn seen(&self, glassy: bool) -> Option<usize> {
        let (eye, way) = self.ray?;
        let ground = self.pointer.map_or(f32::MAX, |h| h.point.distance(eye));
        let mut best = None;
        for (i, item) in self.plan.items().iter().enumerate() {
            let (mut solid, mut glass) = (Boxes::new(), Boxes::new());
            shape(item, Look::Placed, &mut solid, &mut glass);
            let near = if glassy { glass } else { solid }.iter().filter_map(|(m, _)| through(m, eye, way)).fold(f32::MAX, f32::min);
            // What lies on the road is no higher than it.
            if near < best.map_or(ground + 0.5, |(d, _)| d) {
                best = Some((near, i));
            }
        }
        best.map(|(_, i)| i)
    }

    /// What lies under the pointer now.
    pub fn point_at(&mut self, hit: Option<Hit>) {
        (self.pointer, self.ray) = (hit, None);
        let (Some(Drag::Move { index, offset, old }), Some(hit)) = (self.drag, hit) else { return };
        let to = match old {
            // Moves along its own kind of surface and takes the direction from there.
            Item::Portal(n, _) => self.gate(hit, Some(index)).map(|g| Item::Portal(n, g)),
            // Along the surface it lies on; a wall of another direction turns it.
            Item::Area(a) if a.size[2] > a.size[1] => (hit.normal.y.abs() < 0.7).then(|| {
                let heading = heading_of(hit.normal);
                let same = (turned(heading - a.spot.heading + 45.0) - 45.0).abs() < 1.0;
                let foot = hit.point + if same { offset } else { Vec3::Y * offset.y };
                Item::Area(Area { spot: Spot { ground: foot.to_array(), heading }, ..a })
            }),
            Item::Area(_) => (hit.normal.y.abs() > 0.7).then(|| old.at(hit.point + offset)),
            _ => hit.is_level().then(|| old.at(self.down(hit.point + offset, hit.point.y))),
        };
        if let Some(to) = to {
            self.plan.replace(index, to);
        }
    }

    /// `p` on the ground near the height `y`.
    fn down(&self, p: Vec3, y: f32) -> Vec3 {
        let p = Vec3::new(p.x, y, p.z);
        self.world.ground(p, 2.0, 3.0).map_or(p, |h| h.point)
    }

    /// The thing whose point is nearest to the pointer; bars count over their whole width.
    fn under_pointer(&self, hit: Hit) -> Option<usize> {
        let far = |i: &Item| {
            let d = hit.point - i.ground();
            let (Some(w), Some(h)) = (i.width(), i.heading()) else { return d.length() };
            let side = d.dot(left_of(h));
            (d - left_of(h) * side.clamp(-w * 0.5, w * 0.5)).length()
        };
        let near = self.plan.items().iter().map(far).enumerate().filter(|(_, d)| *d <= REACH);
        near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
    }

    pub fn press(&mut self) {
        if self.tool != Tool::Select {
            self.drag = self.pointer.map(Drag::From);
            return;
        }
        // Panes come last: they are in front of much else.
        self.selected = self.seen(false).or_else(|| self.under_pointer(self.pointer?)).or_else(|| self.seen(true));
        if let (Some(index), Some(hit)) = (self.selected, self.pointer) {
            let old = self.plan.items()[index];
            self.drag = Some(Drag::Move { index, offset: old.ground() - hit.point, old });
        }
    }

    /// `Ok(true)`: the plan is another one now.
    pub fn release(&mut self) -> Result<bool, Text> {
        let Some(drag) = self.drag else { return Ok(false) };
        let made = match drag {
            Drag::Move { index, old, .. } => {
                self.drag = None;
                return Ok(self.plan.items().get(index) != Some(&old));
            }
            Drag::From(_) => self.made(),
        };
        self.drag = None;
        // All or nothing: half a row of boxes is no help.
        let mut plan = self.plan.clone();
        let made = made?;
        if made.is_empty() {
            return Ok(false);
        }
        made.into_iter().try_for_each(|i| plan.add(i).map(|_| ()))?;
        self.plan = plan;
        Ok(true)
    }

    /// Ends a drag without effect.
    pub fn cancel(&mut self) {
        if let Some(Drag::Move { index, old, .. }) = self.drag.take() {
            self.plan.replace(index, old);
        }
    }

    /// What a release would place now.
    pub fn preview(&self) -> Vec<Item> {
        if self.tool == Tool::Select { Vec::new() } else { self.made().unwrap_or_default() }
    }

    /// Why a click here would place nothing, and the place itself.
    pub fn refused(&self) -> Option<(Hit, Text)> {
        let at = self.pointer.filter(|_| self.tool != Tool::Select)?;
        let why = self.made().and_then(|all| {
            let mut plan = self.plan.clone();
            all.into_iter().try_for_each(|i| plan.add(i).map(|_| ()))
        });
        Some((at, why.err()?))
    }

    /// Between the button's press and now; the same point twice before the press.
    fn span(&self) -> Option<(Hit, Hit)> {
        let now = self.pointer?;
        Some((if let Some(Drag::From(h)) = self.drag { h } else { now }, now))
    }

    fn made(&self) -> Result<Vec<Item>, Text> {
        let Some((from, to)) = self.span() else { return Ok(Vec::new()) };
        if self.tool == Tool::Portal {
            let g = self.gate(to, None).ok_or(Text::new("There is no room for a portal here."))?;
            return Ok(vec![Item::Portal(self.plan.next_portal(), g)]);
        }
        if self.tool == Tool::Surface {
            return Ok(vec![Item::Area(self.surface(from, to))]);
        }
        if !from.is_level() || !to.is_level() {
            return Err(Text::new("This needs level ground."));
        }
        let way = to.point - from.point;
        let dragged = Vec3::new(way.x, 0.0, way.z).length() >= CLICK;
        // A start or start place looks where the drag goes.
        let aimed = Spot { ground: from.point.to_array(), heading: if dragged { heading_of(way) } else { self.heading() } };
        Ok(match self.tool {
            Tool::Select | Tool::Portal | Tool::Surface => Vec::new(),
            Tool::Start => vec![Item::Start(aimed)],
            Tool::Grid => vec![Item::Object(Object::Grid { spot: aimed })],
            Tool::Tower => vec![self.sizes.on(Item::Object(Object::Tower { spot: aimed, range: 0.0, angle: 0.0, strength: 0.0, slows: false, off: None }))],
            Tool::ItemBox => vec![Item::Object(Object::ItemBox { ground: to.point.to_array() })],
            Tool::Finish => vec![Item::Finish(self.bar(from.point, to.point, dragged))],
            Tool::Checkpoint => vec![Item::Checkpoint(self.bar(from.point, to.point, dragged))],
            Tool::Gate => {
                let mut b = self.bar(from.point, to.point, dragged);
                let widest = if self.sizes.kind.moves() || !dragged { *GATE_SIZES.end() } else { *SIZES.end() };
                if b.width > widest {
                    // The road is wider than any gate.
                    b = if dragged { Bar { width: widest, ..b } } else { self.standing(to.point) };
                }
                let gate = Object::Gate { spot: b.spot, width: b.width, height: self.sizes.height, channel: self.sizes.channel, kind: self.sizes.kind, fit: None, opens: None };
                vec![Sizes { width: b.width, ..self.sizes }.on(Item::Object(gate))]
            }
            Tool::BoxRow => {
                let b = self.bar(from.point, to.point, dragged);
                let (n, middle) = (self.sizes.boxes.max(1), Vec3::from_array(b.spot.ground));
                let place = |k: usize| middle + left_of(b.spot.heading) * (b.width * (0.5 - (k as f32 + 0.5) / n as f32));
                let height = |p: Vec3| if dragged { from.point.lerp(to.point, (p - from.point).dot(way) / way.length_squared()).y } else { middle.y };
                (0..n).map(place).map(|p| Item::Object(Object::ItemBox { ground: self.down(p, height(p)).to_array() })).collect()
            }
            Tool::Pitch => {
                // Goals along the axes of the blocks unless it is turned by hand.
                let heading = tmf_modes::objects::turn((self.heading() / 90.0).round() * 90.0);
                let fit = |v: f32| v.abs().clamp(*PITCH_SIZES.start(), *PITCH_SIZES.end());
                let (across, along) = (way.dot(left_of(heading)), way.dot(forward_of(heading)));
                let [width, length, round] = self.sizes.arena.pitch();
                let [width, length] = if dragged { [fit(across), fit(along)] } else { [width, length] };
                let bowl = if width.min(length) >= ROUND_FROM { round } else { 0.0 };
                let middle = if dragged { (from.point + to.point) * 0.5 } else { to.point };
                vec![Item::Object(Object::Pitch { spot: Spot { ground: [middle.x, from.point.y, middle.z], heading }, width, length, bowl })]
            }
            Tool::Plate | Tool::Join | Tool::Switch | Tool::Lift | Tool::Jump | Tool::Cube | Tool::Gravity => {
                let heading = self.heading();
                let across = way.dot(left_of(heading)).abs();
                let along = way.dot(forward_of(heading)).abs();
                let (click, [least, most]) = match self.tool {
                    Tool::Switch => (SWITCH, [1.0, 200.0]),
                    Tool::Lift => (LIFT, [*LIFT_SIZES.start(), *LIFT_SIZES.end()]),
                    Tool::Cube => (CUBE, [self.sizes.cube + CUBE_ROOM, 200.0]),
                    Tool::Gravity => (GRAVITY, [1.0, 200.0]),
                    _ => (PLATE, [1.0, f32::INFINITY]),
                };
                let [width, depth] = if dragged { [across.clamp(least, most), along.clamp(least, most)] } else { click };
                let middle = if dragged { (from.point + to.point) * 0.5 } else { to.point };
                let spot = Spot { ground: self.down(middle, middle.y).to_array(), heading };
                let Sizes { channel, press, cars, rule, way, speed, call, push, .. } = self.sizes;
                vec![self.sizes.on(Item::Object(match self.tool {
                    Tool::Join => Object::Join { spot, width, depth, channel },
                    Tool::Switch => Object::Switch { spot, width, depth, channel, rule },
                    Tool::Lift => Object::Lift { spot, width, depth, way, speed, call },
                    Tool::Jump => Object::Jump { spot, width, depth, push },
                    Tool::Cube => Object::Cube { spot, width, depth, size: self.sizes.cube, there: true },
                    Tool::Gravity => Object::Gravity { spot, zone: Some([width, depth, self.sizes.high]), strength: 1.0, tilt: 0.0 },
                    _ => Object::Plate { spot, width, depth, channel, press, cars },
                }))]
            }
        })
    }

    /// From one side of the drag to the other; for a click from edge to edge of the road, if it has any.
    fn bar(&self, from: Vec3, to: Vec3, dragged: bool) -> Bar {
        let heading = self.heading();
        let bar = |a: Vec3, b: Vec3, heading: f32| {
            let middle = (a + b) * 0.5;
            let spot = Spot { ground: self.down(middle, middle.y).to_array(), heading };
            Bar { spot, width: Vec3::new(b.x - a.x, 0.0, b.z - a.z).length().max(1.0), height: self.sizes.height, depth: DEPTH }
        };
        if dragged {
            // Of the two directions across the line the one the viewer looks in.
            let d = to - from;
            let across = Vec3::new(d.z, 0.0, -d.x);
            let same = across.dot(forward_of(heading)) >= 0.0;
            return bar(from, to, heading_of(if same { across } else { -across }));
        }
        match road::edges(&self.world, to, heading) {
            Some([l, r]) if (l - r).length() >= 2.0 => bar(l, r, heading),
            _ => self.standing(to),
        }
    }

    /// As wide as the last one, whatever the road is.
    fn standing(&self, at: Vec3) -> Bar {
        Bar { spot: Spot { ground: self.down(at, at.y).to_array(), heading: self.heading() }, width: self.sizes.width, height: self.sizes.height, depth: DEPTH }
    }

    /// A flat box around the piece of wall, ceiling or ground between two points.
    fn surface(&self, from: Hit, to: Hit) -> Area {
        let wall = from.normal.y.abs() < 0.7;
        let heading = if wall { heading_of(from.normal) } else { self.heading() };
        let way = to.point - from.point;
        let along = [way.dot(left_of(heading)), way.dot(forward_of(heading)), way.y];
        let dragged = way.length() >= CLICK;
        let fit = |v: f32| v.clamp(*AREA_SIZES.start(), *AREA_SIZES.end());
        // Of its thin side it reaches as far in front of the surface as behind it.
        let (click, thin) = if wall { (WALL, 1) } else { (FLOOR, 2) };
        let size = std::array::from_fn(|i| {
            let v = if dragged { along[i].abs() } else { click[i] };
            fit(if i == thin { v + AREA_THIN } else { v })
        });
        let middle = if dragged { (from.point + to.point) * 0.5 } else { to.point };
        let ground = (middle - Vec3::Y * (size[2] * 0.5)).to_array();
        Area { spot: Spot { ground, heading }, size, look: self.sizes.look }
    }

    /// Not on another portal, except on the thing `own`, which is the one being moved.
    fn gate(&self, hit: Hit, own: Option<usize>) -> Option<Gate> {
        let ahead = forward_of(self.heading());
        let gate = match self.fit_portal {
            Some(fit) => fit(&self.world, hit, ahead)?,
            // On the ground its upper side points the way the viewer looks.
            None => Gate::new(hit.point.to_array(), hit.normal.to_array(), if hit.normal.y.abs() > 0.7 { ahead } else { Vec3::Y }.to_array()).ok()?,
        };
        let taken = |(i, o): (usize, &Item)| Some(i) != own && matches!(o, Item::Portal(_, g) if g.overlaps(&gate));
        (!self.plan.items().iter().enumerate().any(taken)).then_some(gate)
    }

    /// Turns the selected thing or what is about to be placed; `true`: the plan is another one now.
    pub fn turn(&mut self, degrees: f32) -> bool {
        if self.tool != Tool::Select {
            self.twist += degrees;
            return false;
        }
        self.change(|i| i.turn(degrees))
    }

    pub fn widen(&mut self, metres: f32) -> bool {
        if self.tool != Tool::Select {
            self.sizes.width = (self.sizes.width + metres).clamp(1.0, 200.0);
            return false;
        }
        self.change(|i| i.with_width(i.width().unwrap_or(0.0) + metres))
    }

    fn change(&mut self, f: impl Fn(Item) -> Item) -> bool {
        let Some((n, old)) = self.selected.and_then(|n| Some((n, *self.plan.items().get(n)?))) else { return false };
        // A drag under way would bring the old state back.
        if self.drag.is_some() {
            return false;
        }
        self.plan.replace(n, f(old));
        self.plan.items()[n] != old
    }

    pub fn delete(&mut self) -> bool {
        self.cancel();
        self.selected.take().and_then(|i| self.plan.remove(i)).is_some()
    }

    /// Start places for `count` cars behind the start, in place of those there are.
    pub fn grid_behind_start(&mut self, count: usize) -> Result<bool, Text> {
        let start = self.plan.start().ok_or(Text::new("Place the start first."))?;
        self.grid_behind(&start, count)
    }

    /// The same for a track whose start is not on the plan.
    pub fn grid_behind(&mut self, start: &Spot, count: usize) -> Result<bool, Text> {
        // The first car stands on the start itself.
        let places = road::grid_behind(&self.world, start, count, 0.0)?;
        let mut plan = self.plan.clone();
        plan.remove_grid();
        places.into_iter().try_for_each(|spot| plan.add(Item::Object(Object::Grid { spot })).map(|_| ()))?;
        let changed = plan != self.plan;
        self.set_plan(plan);
        self.selected = None;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::tests::{floor, wall};

    /// A road 12 m wide along Z on grass, a wall at x = 30.
    fn placer() -> Placer {
        let mut all = floor([-6, -60], [6, 60], 0.0, 1);
        all.extend(floor([-40, -60], [-6, 60], -0.02, 2));
        all.extend(floor([6, -60], [40, 60], -0.02, 2));
        all.extend(wall([30.0, -60.0], [30.0, 60.0], 9.0, 3));
        Placer::new(Arc::new(World::new(all)), Plan::default())
    }

    fn point(p: &mut Placer, x: f32, z: f32) {
        let hit = p.world.ray(Vec3::new(x, 50.0, z), Vec3::NEG_Y, 100.0);
        p.point_at(hit);
    }

    fn drag(p: &mut Placer, a: [f32; 2], b: [f32; 2]) -> Result<bool, Text> {
        point(p, a[0], a[1]);
        p.press();
        point(p, b[0], b[1]);
        p.release()
    }

    #[test]
    fn a_click_spans_the_road_and_a_drag_its_own_width() {
        let mut p = placer();
        p.set_tool(Tool::Checkpoint);
        p.facing = 178.0;
        assert_eq!(drag(&mut p, [2.0, 0.3], [2.0, 0.3]), Ok(true));
        let b = p.plan.checkpoints().next().unwrap();
        assert!((b.width - 12.0).abs() <= 1.0 && b.spot.ground[0].abs() <= 0.5 && b.spot.heading == 180.0, "{b:?}");
        assert_eq!(drag(&mut p, [-10.0, 9.0], [10.0, 9.0]), Ok(true));
        let b = p.plan.checkpoints().nth(1).unwrap();
        assert!((b.width - 20.0).abs() < 1e-3 && (b.spot.heading - 180.0).abs() < 1e-3, "{b:?}");
        p.facing = 10.0;
        drag(&mut p, [-10.0, 9.0], [10.0, 9.0]).unwrap();
        let h = p.plan.checkpoints().nth(2).unwrap().spot.heading;
        assert!(h.min(360.0 - h) < 1e-3, "the viewer looks the other way: {h}");
        p.set_tool(Tool::Finish);
        p.facing = 90.0;
        drag(&mut p, [20.0, 9.0], [20.0, 9.0]).unwrap();
        assert_eq!(p.plan.finish().unwrap().width, p.sizes.width, "no edges on the grass");
    }

    #[test]
    fn a_gate_on_a_field_wider_than_any_gate_stands_at_the_pointer() {
        let mut p = Placer::new(Arc::new(World::new(floor([-300, -300], [300, 300], 0.0, 1))), Plan::default());
        p.set_tool(Tool::Gate);
        for kind in GateKind::ALL {
            p.sizes.kind = kind;
            point(&mut p, 20.0, 30.0);
            assert_eq!(p.refused(), None, "{kind:?}");
            assert_eq!(drag(&mut p, [20.0, 30.0], [20.0, 30.0]), Ok(true), "{kind:?}");
            assert_eq!(drag(&mut p, [-90.0, 60.0], [90.0, 60.0]), Ok(true), "{kind:?}");
        }
        assert_eq!(p.plan.items().len(), 2 * GateKind::ALL.len());
    }

    #[test]
    fn where_nothing_can_stand_it_says_why_before_the_click() {
        let mut p = placer();
        let wall = p.world.ray(Vec3::new(0.0, 4.0, 0.0), Vec3::X, 100.0);
        p.point_at(wall);
        assert_eq!(p.refused(), None, "nothing in the hand");
        p.set_tool(Tool::Tower);
        p.point_at(wall);
        let (at, why) = p.refused().unwrap();
        assert!(at.point.x > 29.9 && why == Text::new("This needs level ground.") && p.preview().is_empty());
        point(&mut p, 0.0, 0.0);
        assert!(p.refused().is_none() && p.preview().len() == 1);
    }

    #[test]
    fn a_click_on_what_is_seen_takes_it() {
        let mut p = placer();
        let read = |t: &str| Item::Object(Object::parse_line(t).unwrap().unwrap());
        for t in ["cube 0 0 20 0 24 16 3", "tower 0 0 -20 0 60 90 14 push", "gravity 25 0 0 0 10 10 24 0.3 0", "gate 0 0 45 0 12 8 1 roll", "gate 0 0 57 0 12 8 1 slide opens 12 30 10 all hold cars 1 16"] {
            p.plan.add(read(t)).unwrap();
        }
        let eye = Vec3::new(0.0, 30.0, -60.0);
        let mut pick = |x: f32, y: f32, z: f32| {
            p.aim(Some((eye, (Vec3::new(x, y, z) - eye).normalize())));
            p.press();
            p.cancel();
            p.selected
        };
        // The road behind a high thing is far from its foot.
        assert_eq!(pick(0.0, 2.5, 20.0), Some(0));
        assert_eq!(pick(0.0, 5.0, -20.0), Some(1));
        assert_eq!(pick(20.0, 24.0, 5.0), Some(2), "an edge of its zone");
        assert_eq!(pick(22.0, 12.0, 0.0), Some(2), "and in the middle of it");
        assert_eq!(pick(0.0, 8.5, 45.0), Some(3));
        assert_eq!(pick(6.0, 0.05, 35.0), Some(4), "the line around its area");
        assert_eq!(pick(-20.0, 0.0, -40.0), None);
    }

    #[test]
    fn rows_of_boxes_are_even_and_on_the_ground() {
        let mut p = placer();
        p.set_tool(Tool::BoxRow);
        p.sizes.boxes = 3;
        assert_eq!(p.preview().len(), 0, "nothing under the pointer yet");
        point(&mut p, 0.0, 0.5);
        assert_eq!(p.preview().len(), 3);
        drag(&mut p, [-9.0, 5.0], [9.0, 5.0]).unwrap();
        let mut x: Vec<_> = p.plan.objects().map(|o| o.spot().ground).collect();
        x.sort_by(|a, b| a[0].total_cmp(&b[0]));
        for (at, want) in x.iter().zip([[-6.0, 0.0], [0.0, 0.0], [6.0, 0.0]]) {
            assert!((at[0] - want[0]).abs() < 1e-3 && (at[1] - want[1]).abs() < 0.03 && at[2] == 5.0, "{at:?}");
        }
        p.sizes.boxes = tmf_modes::objects::MAX_ITEM_BOXES;
        assert!(drag(&mut p, [-9.0, 5.0], [9.0, 5.0]).is_err());
        assert_eq!(p.plan.items().len(), 3, "all or nothing");
    }

    #[test]
    fn starts_look_along_the_drag() {
        let mut p = placer();
        p.set_tool(Tool::Start);
        drag(&mut p, [0.0, 0.0], [10.0, 0.0]).unwrap();
        assert!((p.plan.start().unwrap().heading - 90.0).abs() < 1e-3);
        p.facing = 0.0;
        p.turn(-90.0);
        drag(&mut p, [1.0, 0.0], [1.0, 0.0]).unwrap();
        assert_eq!((p.plan.start().unwrap().heading, p.plan.items().len()), (270.0, 1));
        assert!(p.grid_behind_start(12).is_err(), "the wall is in the way");
        p.turn(90.0);
        drag(&mut p, [1.0, 0.0], [1.0, 0.0]).unwrap();
        assert_eq!(p.grid_behind_start(12), Ok(true));
        assert_eq!(p.grid_behind_start(12), Ok(false), "the same places again");
        assert_eq!(p.plan.grid().count(), 12);
    }

    #[test]
    fn select_move_turn_delete() {
        let mut p = placer();
        p.set_tool(Tool::Finish);
        drag(&mut p, [0.0, 0.3], [0.0, 0.3]).unwrap();
        p.set_tool(Tool::Select);
        assert_eq!(drag(&mut p, [20.0, 20.0], [21.0, 20.0]), Ok(false));
        assert!(p.selected.is_none() && !p.turn(5.0) && !p.delete());
        assert_eq!(drag(&mut p, [4.0, 1.0], [5.0, 11.0]), Ok(true));
        let at = p.plan.finish().unwrap().spot.ground;
        assert!((at[0] - 1.0).abs() <= 0.5 && (at[2] - 10.3).abs() < 1e-3, "{at:?}");
        assert!(p.turn(15.0) && p.widen(2.0));
        assert_eq!(p.plan.finish().unwrap().spot.heading, 15.0);
        point(&mut p, at[0], at[2]);
        p.press();
        point(&mut p, 0.0, -20.0);
        p.cancel();
        assert_eq!(p.plan.finish().unwrap().spot.ground, at);
        assert!(p.delete() && p.plan.items().is_empty());
    }

    #[test]
    fn surfaces_for_portals_lie_on_walls_and_ground() {
        // A wall in the plane x = 0 that looks along +X, and the ground.
        let wall = |z: f32, y: f32| Hit { point: Vec3::new(0.0, y, z), normal: Vec3::X, tag: 0, way: 1.0 };
        let floor = |x: f32, z: f32| Hit { point: Vec3::new(x, 0.0, z), normal: Vec3::Y, tag: 0, way: 1.0 };
        let mut p = Placer::new(Arc::default(), Plan::default());
        p.set_tool(Tool::Surface);
        p.sizes.look = AreaLook::Dark;
        p.point_at(Some(wall(4.0, 10.0)));
        assert!(matches!(p.preview()[..], [Item::Area(a)] if a.size == [16.0, 0.5, 8.0] && a.spot.ground == [0.0, 6.0, 4.0]));
        p.press();
        p.point_at(Some(wall(24.0, 22.0)));
        assert_eq!(p.release(), Ok(true));
        let a = p.plan.areas().next().unwrap();
        assert_eq!((a.spot.ground, a.spot.heading, a.look), ([0.0, 10.0, 14.0], 90.0, AreaLook::Dark));
        assert!((a.size[0] - 20.0).abs() < 1e-3 && (a.size[1] - 0.5).abs() < 1e-3 && a.size[2] == 12.0);
        assert!(a.holds([0.0, 11.0, 5.0]) && !a.holds([0.0, 11.0, 25.0]) && !a.holds([1.0, 11.0, 5.0]));

        p.point_at(Some(floor(40.0, 0.0)));
        p.press();
        p.point_at(Some(floor(50.0, 30.0)));
        assert_eq!(p.release(), Ok(true));
        let a = p.plan.areas().nth(1).unwrap();
        assert!(a.holds([41.0, 0.0, 1.0]) && a.holds([49.0, 0.0, 29.0]) && !a.holds([45.0, 1.0, 15.0]));

        // Its settings and its place change like those of every other thing.
        p.set_tool(Tool::Select);
        p.selected = Some(0);
        let (tool, sizes) = p.picked().unwrap();
        assert_eq!(tool, Tool::Surface);
        p.adjust(&Sizes { look: AreaLook::Quiet, area: [10.0, 0.5, 9.0], ..sizes });
        assert!(p.edited && matches!(p.plan.items()[0], Item::Area(a) if a.look == AreaLook::Quiet && a.size == [10.0, 0.5, 9.0]));
        p.adjust(&Sizes { area: [0.0; 3], ..sizes });
        assert!(matches!(p.plan.items()[0], Item::Area(a) if a.size[0] == 10.0), "no track may have such a size");
    }

    #[test]
    fn portals_hang_on_walls_and_lie_on_roads() {
        let mut p = placer();
        p.set_tool(Tool::Portal);
        drag(&mut p, [0.0, 0.3], [0.0, 0.3]).unwrap();
        let hit = p.world.ray(Vec3::new(0.0, 5.0, 0.0), Vec3::X, 100.0);
        p.point_at(hit);
        p.press();
        p.release().unwrap();
        let [Item::Portal(1, a), Item::Portal(1, b)] = p.plan.items()[..] else { panic!("{:?}", p.plan) };
        assert_eq!((a.normal, a.up), ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]));
        assert!((b.normal[0] + 1.0).abs() < 1e-5 && (b.up[1] - 1.0).abs() < 1e-5);
        p.point_at(hit);
        assert!(p.refused().is_some() && p.preview().is_empty(), "one is there already");
        p.press();
        assert!(p.release().is_err());
        assert_eq!(p.plan.items().len(), 2);
        p.set_tool(Tool::Checkpoint);
        p.point_at(hit);
        p.press();
        assert!(p.release().is_err(), "nothing else stands on a wall");
    }

    #[test]
    fn moving_things_are_placed_and_set_afterwards() {
        let mut p = placer();
        p.sizes.kind = GateKind::Iris;
        p.sizes.channel = 7;
        for (tool, at) in [(Tool::Gate, 0.3), (Tool::Lift, 20.3), (Tool::Switch, 40.3)] {
            p.set_tool(tool);
            assert_eq!(drag(&mut p, [0.0, at], [0.0, at]), Ok(true), "{tool:?}");
        }
        assert!(matches!(p.plan.objects().next(), Some(Object::Gate { kind: GateKind::Iris, channel: 7, .. })));
        assert!(matches!(p.plan.objects().nth(1), Some(Object::Lift { call: Call::Channel(7), way: [0.0, 8.0, 0.0], .. })));
        // A gate as wide as a field is cut to what its kind can be.
        p.set_tool(Tool::Gate);
        assert_eq!(drag(&mut p, [-35.0, 50.0], [25.0, 50.0]), Ok(true));
        assert_eq!(p.plan.items()[3].width(), Some(48.0));
        p.set_tool(Tool::Select);
        assert_eq!(p.picked(), None);
        for (i, tool) in [(0, Tool::Gate), (1, Tool::Lift), (2, Tool::Switch)] {
            p.selected = Some(i);
            let (t, mut s) = p.picked().unwrap();
            assert_eq!(t, tool);
            p.adjust(&s);
            assert!(!std::mem::take(&mut p.edited), "nothing new");
            (s.channel, s.way[1], s.call) = (9, -3.0, Call::Channel(1));
            p.adjust(&s);
            assert!(std::mem::take(&mut p.edited) && p.plan.items()[i].channel() == Some(9), "{tool:?}");
        }
        // No way at all is not taken.
        p.selected = Some(1);
        let s = Sizes { way: [0.0; 3], ..p.picked().unwrap().1 };
        p.adjust(&s);
        assert!(!p.edited && p.picked().unwrap().1.way[1] == -3.0);
    }

    #[test]
    fn plates_take_the_dragged_square() {
        let mut p = placer();
        p.set_tool(Tool::Plate);
        drag(&mut p, [-3.0, 0.0], [3.0, 4.0]).unwrap();
        let Some(Object::Plate { width, depth, spot, .. }) = p.plan.objects().next() else { panic!() };
        assert!((width - 6.0).abs() < 1e-3 && (depth - 4.0).abs() < 1e-3 && spot.ground[2] == 2.0);
    }
}
