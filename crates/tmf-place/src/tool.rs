//! The tools: what a click, a drag and a turn do with the plan.

use std::sync::Arc;

use glam::Vec3;
use tmf_modes::objects::{Object, Press, Spot};
use tmf_modes::portals::Gate;

use crate::items::{Bar, Item, Plan, forward_of, heading_of, left_of, turned};
use crate::road;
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
}

impl Default for Sizes {
    fn default() -> Sizes {
        Sizes { width: 16.0, height: 8.0, boxes: 4, channel: 1, press: Press::Hold, cars: 1 }
    }
}

const DEPTH: f32 = 2.0;
/// Of a plate or meeting point placed with a click.
const PLATE: [f32; 2] = [8.0, 4.0];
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
    pub world: Arc<World>,
    pub plan: Plan,
    pub sizes: Sizes,
    pub selected: Option<usize>,
    tool: Tool,
    /// The way the viewer looks: things are placed facing away from the viewer, as if driving there.
    pub facing: f32,
    /// Turned by hand against `facing`.
    twist: f32,
    pointer: Option<Hit>,
    drag: Option<Drag>,
}

impl Placer {
    pub fn new(world: Arc<World>, plan: Plan) -> Placer {
        Placer { world, plan, sizes: Sizes::default(), selected: None, tool: Tool::Select, facing: 0.0, twist: 0.0, pointer: None, drag: None }
    }

    pub fn tool(&self) -> Tool {
        self.tool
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

    /// What lies under the pointer now.
    pub fn point_at(&mut self, hit: Option<Hit>) {
        self.pointer = hit;
        let (Some(Drag::Move { index, offset, old }), Some(hit)) = (self.drag, hit) else { return };
        let to = match old {
            // Moves along its own kind of surface and takes the direction from there.
            Item::Portal(n, _) => self.gate(hit).map(|g| Item::Portal(n, g)),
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
        let Some(hit) = self.pointer else { return };
        if self.tool != Tool::Select {
            self.drag = Some(Drag::From(hit));
            return;
        }
        self.selected = self.under_pointer(hit);
        if let Some(index) = self.selected {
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

    /// Between the button's press and now; the same point twice before the press.
    fn span(&self) -> Option<(Hit, Hit)> {
        let now = self.pointer?;
        Some((if let Some(Drag::From(h)) = self.drag { h } else { now }, now))
    }

    fn made(&self) -> Result<Vec<Item>, Text> {
        let Some((from, to)) = self.span() else { return Ok(Vec::new()) };
        if self.tool == Tool::Portal {
            let g = self.gate(to).ok_or(Text::new("There is no room for a portal here."))?;
            return Ok(vec![Item::Portal(self.plan.next_portal(), g)]);
        }
        if !from.is_level() || !to.is_level() {
            return Err(Text::new("This needs level ground."));
        }
        let way = to.point - from.point;
        let dragged = Vec3::new(way.x, 0.0, way.z).length() >= CLICK;
        // A start or start place looks where the drag goes.
        let aimed = Spot { ground: from.point.to_array(), heading: if dragged { heading_of(way) } else { self.heading() } };
        Ok(match self.tool {
            Tool::Select | Tool::Portal => Vec::new(),
            Tool::Start => vec![Item::Start(aimed)],
            Tool::Grid => vec![Item::Object(Object::Grid { spot: aimed })],
            Tool::ItemBox => vec![Item::Object(Object::ItemBox { ground: to.point.to_array() })],
            Tool::Finish => vec![Item::Finish(self.bar(from.point, to.point, dragged))],
            Tool::Checkpoint => vec![Item::Checkpoint(self.bar(from.point, to.point, dragged))],
            Tool::Gate => {
                let b = self.bar(from.point, to.point, dragged);
                vec![Item::Object(Object::Gate { spot: b.spot, width: b.width, height: self.sizes.height, channel: self.sizes.channel })]
            }
            Tool::BoxRow => {
                let b = self.bar(from.point, to.point, dragged);
                let (n, middle) = (self.sizes.boxes.max(1), Vec3::from_array(b.spot.ground));
                let place = |k: usize| middle + left_of(b.spot.heading) * (b.width * (0.5 - (k as f32 + 0.5) / n as f32));
                let height = |p: Vec3| if dragged { from.point.lerp(to.point, (p - from.point).dot(way) / way.length_squared()).y } else { middle.y };
                (0..n).map(place).map(|p| Item::Object(Object::ItemBox { ground: self.down(p, height(p)).to_array() })).collect()
            }
            Tool::Plate | Tool::Join => {
                let heading = self.heading();
                let across = way.dot(left_of(heading)).abs();
                let along = way.dot(forward_of(heading)).abs();
                let [width, depth] = if dragged { [across.max(1.0), along.max(1.0)] } else { PLATE };
                let middle = if dragged { (from.point + to.point) * 0.5 } else { to.point };
                let spot = Spot { ground: self.down(middle, middle.y).to_array(), heading };
                let Sizes { channel, press, cars, .. } = self.sizes;
                vec![Item::Object(if self.tool == Tool::Join {
                    Object::Join { spot, width, depth, channel }
                } else {
                    Object::Plate { spot, width, depth, channel, press, cars }
                })]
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
            _ => {
                let side = left_of(heading) * (self.sizes.width * 0.5);
                bar(to + side, to - side, heading)
            }
        }
    }

    fn gate(&self, hit: Hit) -> Option<Gate> {
        // On the ground its upper side points the way the viewer looks.
        let up = if hit.normal.y.abs() > 0.7 { forward_of(self.heading()) } else { Vec3::Y };
        Gate::new(hit.point.to_array(), hit.normal.to_array(), up.to_array()).ok()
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
        p.set_tool(Tool::Checkpoint);
        p.point_at(hit);
        p.press();
        assert!(p.release().is_err(), "nothing else stands on a wall");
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
