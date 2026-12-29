//! What stands on a track, in one list.

use glam::Vec3;
use tmf_modes::objects::{BOWL_PITCH, CUBE_ROOM, Call, Course, GATE_SIZES, LIFT_SIZES, Object, PITCH_SIZES, Spot};
use tmf_modes::portals::{self, AREA_SIZES, Area, Gate, Places};

use crate::text::Text;

pub fn forward_of(heading: f32) -> Vec3 {
    let (s, c) = heading.to_radians().sin_cos();
    Vec3::new(s, 0.0, c)
}

pub fn left_of(heading: f32) -> Vec3 {
    let (s, c) = heading.to_radians().sin_cos();
    Vec3::new(c, 0.0, -s)
}

/// 0 to 360 degrees; the height of `direction` does not count.
pub fn heading_of(direction: Vec3) -> f32 {
    turned(direction.x.atan2(direction.z).to_degrees())
}

/// Into 0..360.
pub(crate) fn turned(degrees: f32) -> f32 {
    let t = degrees.rem_euclid(360.0);
    // Just below 0 the remainder rounds up to 360.
    if t >= 360.0 { 0.0 } else { t }
}

/// Upright box a car drives through; the spot is the middle of its foot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub spot: Spot,
    pub width: f32,
    pub height: f32,
    pub depth: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Start(Spot),
    Finish(Bar),
    /// Their order in the list is the order of the lap.
    Checkpoint(Bar),
    Object(Object),
    /// Two of a number lead to each other.
    Portal(u16, Gate),
    /// Its surfaces take the portals of players.
    Area(Area),
}

impl Item {
    pub fn ground(&self) -> Vec3 {
        Vec3::from_array(match self {
            Item::Start(s) => s.ground,
            Item::Finish(b) | Item::Checkpoint(b) => b.spot.ground,
            Item::Object(o) => o.spot().ground,
            Item::Portal(_, g) => g.center,
            Item::Area(a) => a.spot.ground,
        })
    }

    /// `None` for what looks the same from everywhere or lies on a surface of any slope.
    pub fn heading(&self) -> Option<f32> {
        match self {
            Item::Start(s) => Some(s.heading),
            Item::Finish(b) | Item::Checkpoint(b) => Some(b.spot.heading),
            Item::Object(Object::ItemBox { .. }) | Item::Portal(..) => None,
            Item::Object(o) => Some(o.spot().heading),
            Item::Area(a) => Some(a.spot.heading),
        }
    }

    #[must_use]
    pub fn at(mut self, ground: Vec3) -> Item {
        let ground = ground.to_array();
        match &mut self {
            Item::Start(s) => s.ground = ground,
            Item::Finish(b) | Item::Checkpoint(b) => b.spot.ground = ground,
            Item::Object(o) => *o = o.moved(Spot { ground, ..o.spot() }),
            Item::Portal(_, g) => g.center = ground,
            Item::Area(a) => a.spot.ground = ground,
        }
        self
    }

    /// About its own point; a portal about the direction it faces.
    #[must_use]
    pub fn turn(mut self, degrees: f32) -> Item {
        let spin = |s: Spot| Spot { heading: turned(s.heading + degrees), ..s };
        match &mut self {
            Item::Start(s) => *s = spin(*s),
            Item::Finish(b) | Item::Checkpoint(b) => b.spot = spin(b.spot),
            Item::Object(o) => *o = o.moved(spin(o.spot())),
            Item::Area(a) => a.spot = spin(a.spot),
            Item::Portal(_, g) => {
                let q = glam::Quat::from_axis_angle(Vec3::from_array(g.normal), degrees.to_radians());
                g.up = (q * Vec3::from_array(g.up)).to_array();
            }
        }
        self
    }

    /// Across the heading; `None` for what has no width.
    pub fn width(&self) -> Option<f32> {
        match self {
            Item::Finish(b) | Item::Checkpoint(b) => Some(b.width),
            Item::Area(a) => Some(a.size[0]),
            Item::Object(Object::Gravity { zone, .. }) => zone.map(|z| z[0]),
            Item::Object(Object::Cube { width, .. }) => Some(*width),
            Item::Object(Object::Plate { width, .. } | Object::Gate { width, .. } | Object::Join { width, .. } | Object::Pitch { width, .. } | Object::Switch { width, .. } | Object::Lift { width, .. } | Object::Jump { width, .. }) => Some(*width),
            _ => None,
        }
    }

    #[must_use]
    pub fn with_width(mut self, w: f32) -> Item {
        if let Item::Object(Object::Pitch { width, bowl, .. }) = &mut self {
            let least = if *bowl > 0.0 { BOWL_PITCH } else { *PITCH_SIZES.start() };
            *width = w.clamp(least, *PITCH_SIZES.end());
            return self;
        }
        if let Item::Area(a) = &mut self {
            a.size[0] = w.clamp(*AREA_SIZES.start(), *AREA_SIZES.end());
            return self;
        }
        let w = w.clamp(1.0, 200.0);
        match &mut self {
            Item::Finish(b) | Item::Checkpoint(b) => b.width = w,
            Item::Object(Object::Gate { width, kind, .. }) if kind.moves() => *width = w.clamp(*GATE_SIZES.start(), *GATE_SIZES.end()),
            Item::Object(Object::Cube { width, size, .. }) => *width = w.max(*size + CUBE_ROOM),
            Item::Object(Object::Gravity { zone: Some(z), .. }) => z[0] = w,
            Item::Object(Object::Lift { width, .. }) => *width = w.clamp(*LIFT_SIZES.start(), *LIFT_SIZES.end()),
            Item::Object(Object::Plate { width, .. } | Object::Gate { width, .. } | Object::Join { width, .. } | Object::Switch { width, .. } | Object::Jump { width, .. }) => *width = w,
            _ => {}
        }
        self
    }

    pub fn channel(&self) -> Option<u8> {
        match self {
            Item::Object(Object::Tower { off, .. }) => *off,
            Item::Object(Object::Gate { opens: Some(_), .. }) => None,
            Item::Object(Object::Plate { channel, .. } | Object::Gate { channel, .. } | Object::Join { channel, .. } | Object::Switch { channel, .. } | Object::Lift { call: Call::Channel(channel), .. }) => Some(*channel),
            _ => None,
        }
    }

    /// A channel in common, or the two gates of a portal.
    pub fn works_with(&self, other: &Item) -> bool {
        match (self, other) {
            (Item::Portal(a, _), Item::Portal(b, _)) => a == b,
            _ => self.channel().is_some() && self.channel() == other.channel(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    items: Vec<Item>,
    /// `portal` lines that name materials, as the track had them.
    materials: Vec<String>,
}

impl Plan {
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn start(&self) -> Option<Spot> {
        self.items.iter().find_map(|i| if let Item::Start(s) = i { Some(*s) } else { None })
    }

    pub fn finish(&self) -> Option<Bar> {
        self.items.iter().find_map(|i| if let Item::Finish(b) = i { Some(*b) } else { None })
    }

    pub fn checkpoints(&self) -> impl Iterator<Item = Bar> {
        self.items.iter().filter_map(|i| if let Item::Checkpoint(b) = i { Some(*b) } else { None })
    }

    /// Start places in their order.
    pub fn grid(&self) -> impl Iterator<Item = Spot> {
        self.items.iter().filter_map(|i| if let Item::Object(Object::Grid { spot }) = i { Some(*spot) } else { None })
    }

    /// Number from 1 among its kind, for those whose order counts.
    pub fn number(&self, index: usize) -> Option<usize> {
        let same = |i: &Item| match self.items.get(index)? {
            Item::Checkpoint(_) => Some(usize::from(matches!(i, Item::Checkpoint(_)))),
            Item::Object(Object::Grid { .. }) => Some(usize::from(matches!(i, Item::Object(Object::Grid { .. })))),
            _ => None,
        };
        self.items[..=index.min(self.items.len().checked_sub(1)?)].iter().map(same).sum::<Option<usize>>()
    }

    /// Returns its place in the list. A second start, finish or pitch takes the place of the first.
    pub fn add(&mut self, item: Item) -> Result<usize, Text> {
        let old = match item {
            Item::Start(_) => self.items.iter().position(|i| matches!(i, Item::Start(_))),
            Item::Finish(_) => self.items.iter().position(|i| matches!(i, Item::Finish(_))),
            Item::Object(o @ Object::Pitch { .. }) => {
                o.check()?;
                self.items.iter().position(|i| matches!(i, Item::Object(Object::Pitch { .. })))
            }
            Item::Object(o) => {
                o.check()?;
                let mut all = Course::default().objects;
                self.objects().chain([o]).try_for_each(|o| all.add(o).map(|_| ())).map_err(|_| Text::new("No more of these fit on one track."))?;
                None
            }
            Item::Portal(..) if self.items.iter().filter(|i| matches!(i, Item::Portal(..))).count() >= tmf_modes::objects::MAX_PORTALS => {
                return Err(Text::new("No more portals fit on one track."));
            }
            Item::Area(a) => {
                a.check()?;
                if self.materials.len() + self.areas().count() >= tmf_modes::objects::MAX_SURFACES {
                    return Err(Text::new("No more of these fit on one track."));
                }
                None
            }
            _ => None,
        };
        match old {
            Some(i) => {
                self.items[i] = item;
                Ok(i)
            }
            None => {
                self.items.push(item);
                Ok(self.items.len() - 1)
            }
        }
    }

    pub fn replace(&mut self, index: usize, item: Item) {
        if let Some(i) = self.items.get_mut(index) {
            *i = item;
        }
    }

    pub fn remove(&mut self, index: usize) -> Option<Item> {
        (index < self.items.len()).then(|| self.items.remove(index))
    }

    pub fn remove_grid(&mut self) {
        self.items.retain(|i| !matches!(i, Item::Object(Object::Grid { .. })));
    }

    /// Lets a checkpoint or start place change places with the next (`later`) or previous one of its kind; its new index.
    pub fn reorder(&mut self, index: usize, later: bool) -> Option<usize> {
        let number = self.number(index)?;
        let kind = std::mem::discriminant(self.items.get(index)?);
        let wanted = if later { number + 1 } else { number.checked_sub(1).filter(|n| *n > 0)? };
        let other = (0..self.items.len()).find(|&i| std::mem::discriminant(&self.items[i]) == kind && self.number(i) == Some(wanted))?;
        self.items.swap(index, other);
        Some(other)
    }

    /// Moves everything with the ground: a turn about the world's up axis, then a scale. Bars grow with the road.
    pub fn follow(&mut self, turn_deg: f32, scale: f32) {
        let q = glam::Quat::from_rotation_y(turn_deg.to_radians());
        for i in &mut self.items {
            let to = q * i.ground() * scale;
            *i = match i {
                Item::Portal(n, g) => {
                    let along = |v| (q * Vec3::from_array(v)).to_array();
                    Item::Portal(*n, Gate { center: to.to_array(), normal: along(g.normal), up: along(g.up) })
                }
                _ => i.at(to).turn(turn_deg),
            };
            if let Item::Finish(_) | Item::Checkpoint(_) = i {
                *i = i.with_width(i.width().unwrap_or(1.0) * scale);
            }
            if let Item::Area(a) = i {
                a.size = a.size.map(|s| (s * scale).clamp(*AREA_SIZES.start(), *AREA_SIZES.end()));
            }
        }
    }

    pub fn objects(&self) -> impl Iterator<Item = Object> {
        self.items.iter().filter_map(|i| if let Item::Object(o) = i { Some(*o) } else { None })
    }

    pub fn areas(&self) -> impl Iterator<Item = Area> {
        self.items.iter().filter_map(|i| if let Item::Area(a) = i { Some(*a) } else { None })
    }

    /// Where the drivers may place portals.
    pub fn portal_places(&self) -> Places {
        portals::surfaces(&self.materials.iter().cloned().chain(self.areas().map(|a| a.line())).collect::<Vec<_>>()).places()
    }

    /// `None`: as the areas and materials say. With the surfaces alone no material takes portals any more.
    pub fn set_portal_places(&mut self, places: Option<Places>) {
        let names: Vec<String> = portals::surfaces(&self.materials).materials.into_iter().filter(|m| Places::read(m).is_none()).collect();
        self.materials.retain(|l| l.split_whitespace().nth(1) != Some("on"));
        if places != Some(Places::Surfaces) {
            self.materials.extend(names.iter().map(|n| format!("portal on {n}")));
        }
        self.materials.extend(places.map(|p| format!("portal on {}", p.word())));
    }

    /// Lets portals on all these boxes, or, if they are all there, no longer; `true`: on.
    pub fn toggle_areas(&mut self, all: &[Area]) -> Result<bool, Text> {
        let there = |items: &[Item], a: &Area| items.iter().position(|i| matches!(i, Item::Area(o) if (o.spot, o.size) == (a.spot, a.size)));
        if all.iter().all(|a| there(&self.items, a).is_some()) {
            self.items.retain(|i| !matches!(i, Item::Area(o) if all.iter().any(|a| (o.spot, o.size) == (a.spot, a.size))));
            return Ok(false);
        }
        let mut next = self.clone();
        for a in all.iter().filter(|a| there(&self.items, a).is_none()) {
            next.add(Item::Area(*a))?;
        }
        *self = next;
        Ok(true)
    }

    /// The gate a further portal of this number needs: the number of the first one without partner, else a free one.
    pub fn next_portal(&self) -> u16 {
        let count = |n: u16| self.items.iter().filter(|i| matches!(i, Item::Portal(m, _) if *m == n)).count();
        (1..=portals::MAX_NUMBER).find(|n| count(*n) == 1).or_else(|| (1..=portals::MAX_NUMBER).find(|n| count(*n) == 0)).unwrap_or(1)
    }

    /// Complete pairs in the order of their first gates.
    fn pairs(&self) -> Result<Vec<[Gate; 2]>, Text> {
        let gates: Vec<_> = self.items.iter().filter_map(|i| if let Item::Portal(n, g) = i { Some((*n, *g)) } else { None }).collect();
        let mut out = Vec::new();
        for (k, (n, a)) in gates.iter().enumerate() {
            if gates[..k].iter().any(|(m, _)| m == n) {
                continue;
            }
            match gates[k + 1..].iter().filter(|(m, _)| m == n).collect::<Vec<_>>()[..] {
                [(_, b)] => out.push([*a, *b]),
                _ => return Err(Text::new("%1: needs exactly one partner.").and(Text::new("|Place|Portal %1").with(n))),
            }
        }
        Ok(out)
    }

    /// Without the portals that lead nowhere yet, which a track cannot carry.
    #[must_use]
    pub fn finished(&self) -> Plan {
        let count = |n: u16| self.items.iter().filter(|i| matches!(i, Item::Portal(m, _) if *m == n)).count();
        Plan { items: self.items.iter().filter(|i| !matches!(i, Item::Portal(n, _) if count(*n) != 2)).copied().collect(), materials: self.materials.clone() }
    }

    /// Objects and portals as the track carries them; `needs` are the modes the track asks for by name.
    pub fn course(&self, needs: &[&str]) -> Result<Course, Text> {
        let mut c = Course::default();
        needs.iter().try_for_each(|m| c.need(m))?;
        self.objects().try_for_each(|o| c.objects.add(o).map(|_| ()))?;
        self.materials.iter().cloned().chain(self.areas().map(|a| a.line())).try_for_each(|l| c.add_portal(&l))?;
        portals::store(&mut c, &self.pairs()?)?;
        Ok(c)
    }

    /// Adds what [`Plan::course`] wrote.
    pub fn add_course(&mut self, c: &Course) -> Result<(), String> {
        self.items.extend(c.objects.iter().copied().map(Item::Object));
        for (i, pair) in portals::parse(c.portals())?.into_iter().enumerate() {
            self.items.extend(pair.map(|g| Item::Portal(i as u16 + 1, g)));
        }
        for line in c.portals().iter().filter(|l| portals::is_surface(l)) {
            match Area::parse(line) {
                Some(a) => self.items.push(Item::Area(a?)),
                None => self.materials.push(line.clone()),
            }
        }
        Ok(())
    }
}

/// The modes a course names itself, without those its objects bring.
pub fn named_modes(c: &Course) -> Vec<&'static str> {
    let mut c = c.clone();
    c.forget_shown();
    c.clear_portals();
    while c.objects.remove(0).is_some() {}
    c.modes().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(x: f32, z: f32, heading: f32) -> Spot {
        Spot { ground: [x, 0.0, z], heading }
    }

    fn bar(x: f32) -> Bar {
        Bar { spot: spot(x, 0.0, 90.0), width: 10.0, height: 8.0, depth: 2.0 }
    }

    fn grid(x: f32) -> Item {
        Item::Object(Object::Grid { spot: spot(x, 0.0, 0.0) })
    }

    #[test]
    fn headings() {
        assert_eq!(heading_of(Vec3::new(1.0, 5.0, 0.0)), 90.0);
        assert!((heading_of(forward_of(200.0)) - 200.0).abs() < 1e-3);
        assert!(left_of(0.0).distance(Vec3::X) < 1e-6);
        assert_eq!((turned(-1e-9), turned(-90.0)), (0.0, 270.0));
    }

    #[test]
    fn numbers_follow_the_order_and_can_be_changed() {
        let mut p = Plan::default();
        for i in [Item::Checkpoint(bar(1.0)), grid(1.0), Item::Checkpoint(bar(2.0)), Item::Start(spot(0.0, 0.0, 0.0)), Item::Checkpoint(bar(3.0))] {
            p.add(i).unwrap();
        }
        assert_eq!((0..6).map(|i| p.number(i)).collect::<Vec<_>>(), [Some(1), Some(1), Some(2), None, Some(3), None]);
        assert_eq!(p.reorder(4, false), Some(2));
        assert_eq!(p.checkpoints().map(|b| b.spot.ground[0]).collect::<Vec<_>>(), [1.0, 3.0, 2.0]);
        assert_eq!((p.reorder(4, true), p.reorder(0, false), p.reorder(3, true)), (None, None, None));
    }

    #[test]
    fn one_start_and_the_limits_of_the_file() {
        let mut p = Plan::default();
        let a = p.add(Item::Start(spot(0.0, 0.0, 0.0))).unwrap();
        assert_eq!(p.add(Item::Start(spot(5.0, 0.0, 0.0))), Ok(a));
        assert_eq!((p.items().len(), p.start().unwrap().ground[0]), (1, 5.0));
        (0..tmf_modes::objects::MAX_GRID).for_each(|i| assert!(p.add(grid(i as f32)).is_ok()));
        assert!(p.add(grid(0.0)).is_err());
        p.remove_grid();
        assert_eq!(p.items().len(), 1);
    }

    #[test]
    fn everything_follows_the_ground() {
        let mut p = Plan::default();
        p.add(Item::Finish(bar(10.0))).unwrap();
        p.add(Item::Portal(1, Gate { center: [0.0, 1.0, 2.0], normal: [0.0, 0.0, 1.0], up: [0.0, 1.0, 0.0] })).unwrap();
        p.follow(90.0, 2.0);
        // +X turns to -Z, +Z to +X.
        let f = p.finish().unwrap();
        assert!(Vec3::from_array(f.spot.ground).distance(Vec3::new(0.0, 0.0, -20.0)) < 1e-4);
        assert!((f.spot.heading - 180.0).abs() < 1e-3 && f.width == 20.0);
        let Item::Portal(_, g) = p.items()[1] else { panic!() };
        assert!(Vec3::from_array(g.normal).distance(Vec3::X) < 1e-6 && Vec3::from_array(g.center).distance(Vec3::new(4.0, 2.0, 0.0)) < 1e-5);
    }

    #[test]
    fn portals_come_in_pairs() {
        let gate = |x: f32| Gate { center: [x, 0.0, 0.0], normal: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0] };
        let mut p = Plan::default();
        for x in 0..4 {
            assert!(p.course(&[]).is_err() == (x % 2 == 1));
            p.add(Item::Portal(p.next_portal(), gate(x as f32))).unwrap();
        }
        p.add(Item::Object(Object::ItemBox { ground: [1.0, 2.0, 3.0] })).unwrap();
        let c = p.course(&["collision"]).unwrap();
        assert_eq!(c.modes().collect::<Vec<_>>(), ["collision", "items", "portal"]);
        let mut back = Plan::default();
        back.add_course(&c).unwrap();
        assert_eq!(back.items().len(), 5);
        assert_eq!(back.course(&["collision"]).unwrap(), c);
        assert!(p.course(&["wings"]).is_err());
        p.add(Item::Portal(p.next_portal(), gate(9.0))).unwrap();
        assert!(p.course(&[]).is_err() && p.finished().course(&["collision"]).unwrap() == c);
    }

    #[test]
    fn the_author_says_where_portals_go() {
        let mut p = Plan::default();
        assert_eq!(p.portal_places(), Places::Everywhere);
        let area = |x: f32| Area { spot: Spot { ground: [x, 9.0, 0.0], heading: 0.0 }, size: [32.0, 32.0, 8.0], look: Default::default() };
        assert_eq!(p.toggle_areas(&[area(0.0), area(32.0)]), Ok(true));
        assert_eq!((p.areas().count(), p.portal_places()), (2, Places::Surfaces));
        for w in Places::ALL {
            p.set_portal_places(Some(w));
            let mut back = Plan::default();
            back.add_course(&p.course(&["portal"]).unwrap()).unwrap();
            assert_eq!((back.portal_places(), back.areas().count()), (w, 2));
        }
        p.set_portal_places(None);
        assert_eq!((p.portal_places(), p.materials.len()), (Places::Surfaces, 0));
        assert_eq!(p.toggle_areas(&[area(0.0), area(64.0)]), Ok(true), "one was missing");
        assert_eq!((p.areas().count(), p.toggle_areas(&[area(0.0), area(64.0)]), p.areas().count()), (3, Ok(false), 1), "all there: both go, the third stays");
        let mut old = Plan::default();
        old.add_course(&Course::parse("opentmf-mode 1\nportal on StadiumPlatform other\nportal look dark\n").unwrap()).unwrap();
        old.set_portal_places(Some(Places::Everywhere));
        old.set_portal_places(Some(Places::Blocks));
        assert_eq!(old.materials, ["portal look dark", "portal on stadiumplatform", "portal on other", "portal on blocks"]);
        old.set_portal_places(Some(Places::Surfaces));
        assert_eq!(old.materials, ["portal look dark", "portal on surfaces"]);
    }

    #[test]
    fn surfaces_for_portals_stay_on_the_track() {
        let text = "opentmf-mode 1\nportal on StadiumPlatform\nportal look dark\nportal area 1 2 3 90 16 0.5 8 quiet\nportal area 5 2 3 0 16 16 0.5 panel\n";
        let c = Course::parse(text).unwrap();
        let mut p = Plan::default();
        p.add_course(&c).unwrap();
        assert_eq!((p.items().len(), p.areas().next().unwrap().size), (2, [16.0, 0.5, 8.0]));
        assert_eq!(p.finished().course(&[]).unwrap(), c);
        p.follow(90.0, 2.0);
        let a = p.areas().next().unwrap();
        assert_eq!((a.spot.heading, a.size), (180.0, [32.0, 1.0, 16.0]));
        while p.add(Item::Area(a)).is_ok() {}
        assert_eq!(p.areas().count() + 2, tmf_modes::objects::MAX_SURFACES);
    }

    #[test]
    fn only_named_modes_are_kept_by_name() {
        let c = Course::parse("opentmf-mode 1\nneeds collision\nitembox 1 2 3\n").unwrap();
        assert_eq!(named_modes(&c), ["collision"]);
        assert_eq!(named_modes(&Course::default()), Vec::<&str>::new());
    }
}
