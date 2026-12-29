//! What keeps a track from being raced, and what looks like a mistake.

use std::collections::{HashMap, VecDeque};

use glam::Vec3;

use crate::items::{Bar, Item, Plan, forward_of, left_of};
use crate::text::Text;
use crate::world::World;

/// What this kind of track must carry itself; one made of blocks has start and lines already.
#[derive(Clone, Copy, Debug)]
pub struct Wants {
    pub lines: bool,
    pub laps: u32,
    /// Cars that should get a place of their own.
    pub cars: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub text: Text,
    /// Where to look.
    pub item: Option<usize>,
    /// The track cannot be driven like this.
    pub stops: bool,
}

/// Whether the thing still has the ground, or a portal the surface, it was placed on.
pub fn stands(world: &World, item: &Item) -> bool {
    let p = item.ground();
    match item {
        Item::Portal(_, g) => {
            let out = Vec3::from_array(g.normal) * 0.5;
            world.ray(p + out, -out, 1.0).is_some()
        }
        // Around surfaces, or around room for them.
        Item::Area(_) => true,
        _ => world.ground(p, 1.0, 1.0).is_some(),
    }
}

pub fn check(world: &World, plan: &Plan, wants: Wants) -> Vec<Problem> {
    let mut out = Vec::new();
    let mut say = |stops: bool, item: Option<usize>, text: Text| out.push(Problem { text, item, stops });
    let index = |f: fn(&Item) -> bool| plan.items().iter().position(f);
    if wants.lines {
        if plan.start().is_none() {
            say(true, None, Text::new("There is no start. Place one with the Start tool."));
        }
        if plan.finish().is_none() {
            say(true, None, Text::new("There is no finish line."));
        }
        if plan.checkpoints().next().is_none() {
            if wants.laps > 1 {
                say(true, None, Text::new("A race of several laps needs at least one checkpoint, or crossing the line twice would count as a lap."));
            } else {
                say(false, None, Text::new("There is no checkpoint: any way to the finish counts."));
            }
        }
    }
    for (i, item) in plan.items().iter().enumerate() {
        let name = || name(plan, i);
        let p = item.ground();
        match item {
            Item::Portal(n, _) => {
                if plan.items().iter().filter(|o| matches!(o, Item::Portal(m, _) if m == n)).count() != 2 {
                    say(true, Some(i), Text::new("%1: needs exactly one partner.").and(name()));
                }
                if !stands(world, item) {
                    say(false, Some(i), Text::new("%1: not on a surface.").and(name()));
                }
            }
            _ if !stands(world, item) => say(true, Some(i), Text::new("%1: not on the ground.").and(name())),
            Item::Finish(b) | Item::Checkpoint(b) => {
                let sides = [1.0, -1.0].map(|s| p + left_of(b.spot.heading) * (s * b.width * 0.25));
                if sides.iter().any(|q| world.ground(*q, 3.0, 3.0).is_none()) {
                    say(false, Some(i), Text::new("%1: hangs over an edge.").and(name()));
                }
            }
            _ => {}
        }
        use tmf_modes::doorway::Opens;
        use tmf_modes::objects::Object as O;
        let turned_on = |channel: u8| plan.items().iter().any(|o| !matches!(o, Item::Object(O::Gate { .. } | O::Lift { .. })) && o.channel() == Some(channel));
        match item {
            Item::Object(O::Gate { channel, opens: None, .. }) if !turned_on(*channel) => {
                say(true, Some(i), Text::new("%1: never opens, no plate, switch or meeting point has this channel.").and(name()));
            }
            Item::Object(O::Lift { .. }) if item.channel().is_some_and(|c| !turned_on(c)) => {
                say(false, Some(i), Text::new("%1: never moves, no plate, switch or meeting point has this channel.").and(name()));
            }
            Item::Object(O::Switch { rule, .. } | O::Gate { opens: Some(Opens { rule, .. }), .. }) => {
                for c in rule.conditions() {
                    if let tmf_modes::rule::What::On(c) = c.what
                        && !turned_on(c)
                    {
                        say(false, Some(i), Text::new("%1: asks for channel %2, which nothing turns on.").and(name()).with(c));
                    }
                }
            }
            _ => {}
        }
    }
    let grid: Vec<_> = plan.grid().map(|s| Vec3::from_array(s.ground)).collect();
    if grid.len() < wants.cars {
        say(false, None, Text::new("%1 start places for %2 cars: with more cars the game looks for places behind the start by itself.").with(grid.len()).with(wants.cars));
    }
    if let Some(k) = (1..grid.len()).find(|&k| grid[..k].iter().any(|g| g.distance(grid[k]) < 2.0)) {
        say(false, None, Text::new("%1: inside another one.").and(Text::new("|Place|Start place %1").with(k + 1)));
    }
    if wants.lines
        && let (Some(start), Some(_)) = (index(|i| matches!(i, Item::Start(_))), index(|i| matches!(i, Item::Finish(_))))
    {
        route(world, plan, start, &mut say);
    }
    out
}

/// Gates in the openings of own blocks: they are no things of the plan, but their channels come from there.
pub fn doors(plan: &Plan, doors: &[tmf_modes::objects::Object]) -> Vec<Problem> {
    use tmf_modes::objects::Object as O;
    let turned_on = |channel: u8| plan.items().iter().any(|o| !matches!(o, Item::Object(O::Gate { .. } | O::Lift { .. })) && o.channel() == Some(channel));
    let mut out = Vec::new();
    for d in doors {
        match d {
            O::Gate { channel, opens: None, .. } if !turned_on(*channel) => {
                out.push(Problem { stops: true, item: None, text: Text::new("A gate in an opening never opens: no plate, switch or meeting point has channel %1.").with(channel) });
            }
            O::Gate { opens: Some(o), .. } => {
                for c in o.rule.conditions() {
                    if let tmf_modes::rule::What::On(c) = c.what
                        && !turned_on(c)
                    {
                        let text = Text::new("A gate in an opening asks for channel %1, which nothing turns on.").with(c);
                        out.push(Problem { stops: false, item: None, text });
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Of one thing on the plan, with its number or channel.
pub fn name(plan: &Plan, index: usize) -> Text {
    use tmf_modes::objects::Object as O;
    let number = plan.number(index).unwrap_or_default();
    match plan.items().get(index) {
        None => Text::from(String::new()),
        Some(Item::Start(_)) => Text::new("|Place|Start"),
        Some(Item::Finish(_)) => Text::new("|Place|Finish line"),
        Some(Item::Checkpoint(_)) => Text::new("|Place|Checkpoint %1").with(number),
        Some(Item::Portal(n, _)) => Text::new("|Place|Portal %1").with(n),
        Some(Item::Area(_)) => Text::new("|Place|Portal surface"),
        Some(Item::Object(o)) => match o {
            O::Grid { .. } => Text::new("|Place|Start place %1").with(number),
            O::ItemBox { .. } => Text::new("|Place|Item box"),
            O::Plate { channel, .. } => Text::new("|Place|Plate, channel %1").with(channel),
            O::Gate { opens: Some(_), .. } => Text::new("|Place|Gate"),
            O::Gate { channel, .. } => Text::new("|Place|Gate, channel %1").with(channel),
            O::Pitch { .. } => Text::new("|Place|Pitch"),
            O::Switch { channel, .. } => Text::new("|Place|Switch, channel %1").with(channel),
            O::Lift { call: tmf_modes::objects::Call::Channel(c), .. } => Text::new("|Place|Platform, channel %1").with(c),
            O::Lift { .. } => Text::new("|Place|Platform"),
            O::Jump { .. } => Text::new("|Place|Jump plate"),
            O::Cube { .. } => Text::new("|Place|Cube"),
            O::Tower { .. } => Text::new("|Place|Tower"),
            O::Gravity { .. } => Text::new("|Place|Gravity"),
            O::Join { channel, .. } => Text::new("|Place|Meeting point, channel %1").with(channel),
        },
    }
}

/// What is written over a thing in the picture, for those that belong to others or have an order.
pub fn label(plan: &Plan, index: usize) -> Option<Text> {
    let item = plan.items().get(index)?;
    match item {
        Item::Start(_) | Item::Finish(_) | Item::Portal(..) => Some(name(plan, index)),
        _ => match (plan.number(index), item.channel()) {
            (Some(n), _) => Some(Text::from(n.to_string())),
            (None, Some(c)) => Some(Text::new("|Place|Ch %1").with(c)),
            (None, None) => None,
        },
    }
}

/// How far over the ground it is written.
pub fn label_height(item: &Item) -> f32 {
    if let Item::Finish(b) | Item::Checkpoint(b) = item { b.height + 1.0 } else { 2.5 }
}

/// Follows the lap over the ground, from line to line. Cars also jump and use portals, so what is not found is only a hint.
fn route(world: &World, plan: &Plan, start: usize, say: &mut impl FnMut(bool, Option<usize>, Text)) {
    if plan.items().iter().any(|i| matches!(i, Item::Portal(..) | Item::Area(_))) {
        return;
    }
    let bar = |i: usize| if let Item::Checkpoint(b) | Item::Finish(b) = plan.items()[i] { Some(b) } else { None };
    let checkpoints: Vec<usize> = (0..plan.items().len()).filter(|i| matches!(plan.items()[*i], Item::Checkpoint(_))).collect();
    let finish = (0..plan.items().len()).filter(|i| matches!(plan.items()[*i], Item::Finish(_)));
    let stops: Vec<usize> = checkpoints.iter().copied().chain(finish).collect();
    let mut from = (start, plan.items()[start].ground(), plan.start().map_or(0.0, |s| s.heading));
    let mut legs = Vec::new();
    for (k, &to) in stops.iter().enumerate() {
        let Some(goal) = bar(to) else { continue };
        legs.push((k, from, to, goal));
        from = (to, Vec3::from_array(goal.spot.ground), goal.spot.heading);
    }
    for ((k, from, to, _), way) in legs.iter().zip(ways(world, &legs)) {
        let (k, to) = (*k, *to);
        let ends = |t: Text| t.and(name(plan, from.0)).and(name(plan, to));
        match way {
            Way::Found(points) => {
                let skipped = stops[k + 1..].iter().find(|&&later| {
                    checkpoints.contains(&later) && bar(later).is_some_and(|b| points.iter().any(|p| inside(&b, *p)))
                });
                if let Some(&later) = skipped {
                    say(false, Some(later), ends(Text::new("%1: lies on the way from %2 to %3. Is the order right?").and(name(plan, later))));
                }
            }
            Way::None => {
                say(false, Some(to), ends(Text::new("No way over the ground from %1 to %2. That is fine if the cars jump there.")));
            }
            Way::TooFar => {}
        }
    }
}

/// Stop number, thing with place and heading it starts from, thing it leads to and its bar.
type Leg = (usize, (usize, Vec3, f32), usize, Bar);

/// The way of every leg, on several threads: together they take seconds, and the player waits.
fn ways(world: &World, legs: &[Leg]) -> Vec<Way> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let share = |first: usize| legs.iter().enumerate().skip(first).step_by(threads).map(|(i, (_, from, _, goal))| (i, way(world, from.1, from.2, goal))).collect::<Vec<_>>();
    let mut all: Vec<_> = std::thread::scope(|s| {
        let running: Vec<_> = (1..threads.min(legs.len())).map(|t| s.spawn(move || share(t))).collect();
        let mut all = share(0);
        for r in running {
            all.extend(r.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        }
        all
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, w)| w).collect()
}

fn inside(b: &Bar, p: Vec3) -> bool {
    let d = p - Vec3::from_array(b.spot.ground);
    // Half a cell more: the way runs over points, not over the line itself.
    let near = d.dot(forward_of(b.spot.heading)).abs() <= b.depth * 0.5 + CELL * 0.5;
    near && d.dot(left_of(b.spot.heading)).abs() <= b.width * 0.5 && (-2.0..=b.height).contains(&d.y)
}

enum Way {
    Found(Vec<Vec3>),
    None,
    TooFar,
}

const CELL: f32 = 3.0;
/// Per leg.
const MOST_CELLS: usize = 60_000;
/// Up within one cell; down any height the car survives.
const CLIMB: f32 = 2.0;
const DROP: f32 = 30.0;

fn way(world: &World, from: Vec3, heading: f32, goal: &Bar) -> Way {
    let key = |p: Vec3| ((p.x / CELL).round() as i32, (p.z / CELL).round() as i32, (p.y / 3.0).round() as i32);
    // Off the line it starts on, in driving direction: a lap must not begin backwards.
    let first = from + forward_of(heading) * CELL;
    let Some(first) = world.ground(first, 2.0, 5.0).map(|h| h.point) else { return Way::None };
    let mut before = HashMap::from([(key(first), None)]);
    let mut open = VecDeque::from([first]);
    while let Some(p) = open.pop_front() {
        if inside(goal, p) {
            let mut points = vec![p];
            let mut at = p;
            while let Some(Some(q)) = before.get(&key(at)).copied() {
                points.push(q);
                at = q;
            }
            return Way::Found(points);
        }
        if before.len() > MOST_CELLS {
            return Way::TooFar;
        }
        for step in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
            let next = p + step * CELL;
            let Some(ground) = world.ground(next, CLIMB, DROP).map(|h| h.point) else { continue };
            let bumper = Vec3::Y * 0.7;
            let ahead = Vec3::new(next.x, p.y.max(ground.y), next.z);
            let lifted = Vec3::new(p.x, ahead.y, p.z);
            if world.ray(lifted + bumper, step, CELL).is_some_and(|h| h.normal.y.abs() < 0.5) {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(e) = before.entry(key(ground)) {
                e.insert(Some(p));
                open.push_back(ground);
            }
        }
    }
    Way::None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::tests::{floor, wall};
    use tmf_modes::objects::{Object, Spot};

    fn spot(x: f32, z: f32) -> Spot {
        Spot { ground: [x, 0.0, z], heading: 0.0 }
    }

    fn bar(z: f32) -> Bar {
        Bar { spot: spot(0.0, z), width: 12.0, height: 8.0, depth: 2.0 }
    }

    fn plan(items: &[Item]) -> Plan {
        let mut p = Plan::default();
        items.iter().for_each(|i| assert!(p.add(*i).is_ok()));
        p
    }

    const WANTS: Wants = Wants { lines: true, laps: 1, cars: 0 };

    fn texts(world: &World, items: &[Item], wants: Wants) -> Vec<String> {
        check(world, &plan(items), wants).into_iter().map(|p| format!("{}{}", if p.stops { "! " } else { "" }, p.text)).collect()
    }

    fn road() -> Vec<([Vec3; 3], u32)> {
        floor([-6, -20], [6, 100], 0.0, 1)
    }

    #[test]
    fn a_good_track_has_no_problems() {
        let items = [Item::Start(spot(0.0, 0.0)), Item::Checkpoint(bar(30.0)), Item::Checkpoint(bar(60.0)), Item::Finish(bar(90.0))];
        assert_eq!(texts(&World::new(road()), &items, WANTS), Vec::<String>::new());
    }

    #[test]
    fn what_is_missing_is_named() {
        let w = World::new(road());
        let all = texts(&w, &[], Wants { laps: 3, cars: 12, ..WANTS });
        assert_eq!(all.len(), 4);
        assert_eq!(all.iter().filter(|t| t.starts_with("! ")).count(), 3);
        assert!(texts(&w, &[], Wants { lines: false, laps: 1, cars: 0 }).is_empty(), "a track made of blocks has its own");
        let t = texts(&w, &[Item::Start(spot(50.0, 0.0)), Item::Finish(bar(200.0))], WANTS);
        assert!(t.iter().any(|t| t == "! Start: not on the ground.") && t.iter().any(|t| t == "! Finish line: not on the ground."));
        let gate = Object::Gate { spot: spot(0.0, 9.0), width: 8.0, height: 4.0, channel: 5, kind: Default::default(), fit: None, opens: None };
        assert!(texts(&w, &[Item::Object(gate)], Wants { lines: false, ..WANTS })[0].contains("channel 5"));
        let grid = |z| Item::Object(Object::Grid { spot: spot(0.0, z) });
        assert!(texts(&w, &[grid(0.0), grid(5.0), grid(6.0)], Wants { lines: false, ..WANTS })[0].contains("Start place 3"));
    }

    #[test]
    fn what_nothing_turns_on_is_named() {
        let read = |lines: &str| -> Vec<Item> { tmf_modes::objects::Course::parse(&format!("opentmf-mode 2\n{lines}")).unwrap().objects.iter().map(|o| Item::Object(*o)).collect() };
        let says = |lines: &str| texts(&World::new(road()), &read(lines), Wants { lines: false, ..WANTS });
        let gate = "gate 0 0 30 0 8 4 5 slide\n";
        assert!(says(gate)[0].starts_with("! Gate, channel 5: never opens"));
        assert!(says(&format!("{gate}switch 0 0 9 0 8 4 5 all hold beat 3 3")).is_empty(), "a switch opens it");
        let lift = "lift 0 0 40 0 8 8 0 5 0 5 on 6\n";
        assert!(says(lift)[0].starts_with("Platform, channel 6: never moves") && says(&lift.replace("on 6", "beat 2 2")).is_empty());
        assert!(says("switch 0 0 9 0 8 4 5 all hold on 8")[0].ends_with("asks for channel 8, which nothing turns on."));
    }

    #[test]
    fn things_lose_the_ground_with_the_block_under_them() {
        let portal = |x: f32| Item::Portal(1, tmf_modes::portals::Gate::new([x, 2.0, 50.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]).unwrap());
        let all = [Item::Object(Object::ItemBox { ground: [0.0, 0.0, 5.0] }), portal(6.0), portal(2.0)];
        let mut faces = road();
        faces.extend(wall([6.0, 40.0], [6.0, 60.0], 5.0, 2));
        let w = World::new(faces);
        assert_eq!(all.map(|i| stands(&w, &i)), [true, true, false]);
        assert_eq!(all.map(|i| stands(&World::default(), &i)), [false; 3]);
        let t = texts(&w, &all, Wants { lines: false, ..WANTS });
        assert_eq!(t, ["Portal 1: not on a surface."]);
    }

    #[test]
    fn a_wrong_order_is_noticed() {
        let items = [Item::Start(spot(0.0, 0.0)), Item::Checkpoint(bar(60.0)), Item::Checkpoint(bar(30.0)), Item::Finish(bar(90.0))];
        let t = texts(&World::new(road()), &items, WANTS);
        assert!(t[0].contains("Checkpoint 2: lies on the way from Start to Checkpoint 1"), "{t:?}");
    }

    #[test]
    fn walls_and_gaps_are_only_hints() {
        let items = [Item::Start(spot(0.0, 0.0)), Item::Checkpoint(bar(30.0)), Item::Finish(bar(90.0))];
        let mut walled = road();
        walled.extend(wall([-6.0, 50.0], [6.0, 50.0], 4.0, 2));
        let gap: Vec<_> = road().into_iter().filter(|(t, _)| !(50.0..56.0).contains(&t[0].z)).collect();
        for w in [walled, gap] {
            let t = texts(&World::new(w), &items, WANTS);
            assert!(t.len() == 1 && t[0].starts_with("No way over the ground from Checkpoint 1 to Finish line"), "{t:?}");
        }
    }
}
