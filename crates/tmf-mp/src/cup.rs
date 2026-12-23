//! Points table of a cup: several races, points by place, the sum decides. The same for a session over the network and
//! for split screen.

use crate::MAX_RACERS;
use crate::flow::GridOrder;
use std::collections::BTreeMap;
use tmf_rules::match_rules;

/// Points by place; places without an entry get none.
pub type Points = [u16; MAX_RACERS];

/// The points a round gives by the rules of the game.
pub fn default_points() -> Points {
    std::array::from_fn(|place| match_rules::points_for_place(false, place) as u16)
}

/// The points of a kart cup, down to the twelfth place.
const KART: [u16; 12] = [15, 12, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1];

/// The ready-made points; a server can have a list of its own instead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointRule {
    /// Kart points in a race with items, else those of the game.
    #[default]
    Auto,
    Game,
    Kart,
}

impl PointRule {
    pub const ALL: [PointRule; 3] = [PointRule::Auto, PointRule::Game, PointRule::Kart];

    pub fn word(self) -> &'static str {
        match self {
            PointRule::Auto => "auto",
            PointRule::Game => "game",
            PointRule::Kart => "kart",
        }
    }

    pub fn from_word(s: &str) -> Option<PointRule> {
        PointRule::ALL.into_iter().find(|r| r.word() == s)
    }

    /// What it means in a race with or without items: `Game` or `Kart`.
    pub fn meant(self, items: bool) -> PointRule {
        match self {
            PointRule::Auto if items => PointRule::Kart,
            PointRule::Auto => PointRule::Game,
            r => r,
        }
    }

    /// The other one of the two tables. The one meant anyway is `Auto`, so that it goes on following the items.
    pub fn other(self, items: bool) -> PointRule {
        let new = if self.meant(items) == PointRule::Kart { PointRule::Game } else { PointRule::Kart };
        if PointRule::Auto.meant(items) == new { PointRule::Auto } else { new }
    }

    pub fn table(self, items: bool) -> Points {
        match self.meant(items) {
            PointRule::Kart => std::array::from_fn(|place| KART.get(place).copied().unwrap_or(1)),
            _ => default_points(),
        }
    }
}

/// One player in one race.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placed {
    /// From 0; `None` = did not finish.
    pub place: Option<u8>,
    pub points: u16,
    pub time_ms: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    races: usize,
    /// By race; `None` = did not take part.
    rows: BTreeMap<u8, Vec<Option<Placed>>>,
}

impl Table {
    /// Starts with no points, whenever that is. Somebody already in the table stays as they are.
    pub fn join(&mut self, player: u8) {
        self.rows.entry(player).or_insert_with(|| vec![None; self.races]);
    }

    pub fn leave(&mut self, player: u8) {
        self.rows.remove(&player);
    }

    /// Everybody back to nothing.
    pub fn clear(&mut self) {
        self.races = 0;
        self.rows.values_mut().for_each(Vec::clear);
    }

    /// Enters a race: who took part and the time of those who finished. Equal times share a place.
    pub fn race(&mut self, times: &[(u8, Option<u32>)], points: &Points) -> Vec<(u8, Placed)> {
        let placed: Vec<(u8, Placed)> = times
            .iter()
            .map(|(player, time)| {
                let place = time.map(|t| times.iter().filter(|(_, o)| o.is_some_and(|o| o < t)).count());
                let points = place.and_then(|p| points.get(p)).copied().unwrap_or(0);
                (*player, Placed { place: place.map(|p| p as u8), points, time_ms: *time })
            })
            .collect();
        self.enter(&placed);
        placed
    }

    /// Enters a race somebody else has judged.
    pub fn enter(&mut self, placed: &[(u8, Placed)]) {
        placed.iter().for_each(|(p, _)| self.join(*p));
        self.races += 1;
        for (player, row) in &mut self.rows {
            row.push(placed.iter().find(|(p, _)| p == player).map(|(_, r)| *r));
        }
    }

    pub fn races(&self) -> usize {
        self.races
    }

    pub fn row(&self, player: u8) -> &[Option<Placed>] {
        self.rows.get(&player).map_or(&[], Vec::as_slice)
    }

    pub fn total(&self, player: u8) -> u32 {
        self.row(player).iter().flatten().map(|p| u32::from(p.points)).sum()
    }

    /// How often this player came in at a place.
    fn times_at(&self, player: u8, place: u8) -> usize {
        self.row(player).iter().flatten().filter(|p| p.place == Some(place)).count()
    }

    /// Best first. With equal points the better single places decide (more wins, then more second places, ...), then the
    /// last race.
    pub fn standings(&self) -> Vec<u8> {
        let mut all: Vec<u8> = self.rows.keys().copied().collect();
        let places = |p: u8| -> Vec<usize> { (0..MAX_RACERS as u8).map(|at| self.times_at(p, at)).collect() };
        let last = |p: u8| self.row(p).last().copied().flatten().and_then(|r| r.place).unwrap_or(u8::MAX);
        all.sort_by(|a, b| self.total(*b).cmp(&self.total(*a)).then_with(|| places(*b).cmp(&places(*a))).then_with(|| last(*a).cmp(&last(*b))));
        all
    }

    /// Players of the last race, the winner first; those who did not finish come after the others.
    fn last_race(&self) -> Vec<u8> {
        let mut all: Vec<(Option<u32>, u8)> = self.rows.iter().filter_map(|(p, r)| Some(((*r.last()?)?.time_ms, *p))).collect();
        all.sort_by_key(|(time, _)| (time.is_none(), *time));
        all.into_iter().map(|(_, p)| p).collect()
    }

    /// Who starts where in the next race, the first place first. `players`: who drives, in the order they came.
    pub fn grid(&self, order: GridOrder, mut players: Vec<u8>) -> Vec<u8> {
        let last = self.last_race();
        let at = |list: &[u8], p: &u8| list.iter().position(|o| o == p);
        let new = |p: &u8| at(&last, p).is_none();
        match order {
            GridOrder::Joined => {}
            GridOrder::Reverse => players.sort_by_key(|p| (new(p), std::cmp::Reverse(at(&last, p)))),
            GridOrder::Standings => {
                let table = self.standings();
                players.sort_by_key(|p| (new(p), if new(p) { None } else { at(&table, p) }));
            }
        }
        players
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINTS: Points = [10, 6, 4, 3, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn points_add_up_over_the_races() {
        let mut t = Table::default();
        t.race(&[(0, Some(100)), (1, Some(90)), (2, None)], &POINTS);
        t.race(&[(0, Some(80)), (1, Some(90)), (2, Some(90))], &POINTS);
        assert_eq!((t.total(0), t.total(1), t.total(2)), (16, 16, 6));
        assert_eq!(t.row(2)[1], Some(Placed { place: Some(1), points: 6, time_ms: Some(90) }), "equal times share the place");
        assert_eq!(t.standings(), [0, 1, 2], "level in everything but the last race");
    }

    #[test]
    fn better_single_places_break_a_tie() {
        let mut t = Table::default();
        let points = [5, 4, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        t.race(&[(0, Some(2)), (1, Some(1)), (2, Some(3))], &points);
        t.race(&[(0, Some(2)), (1, Some(3)), (2, Some(1))], &points);
        assert_eq!([0, 1, 2].map(|p| t.total(p)), [8, 8, 8]);
        assert_eq!(t.standings(), [2, 1, 0], "one win each for 1 and 2, the last race decides; none for 0");
    }

    #[test]
    fn who_comes_late_starts_with_nothing_and_who_leaves_is_gone() {
        let mut t = Table::default();
        t.race(&[(0, Some(1)), (1, Some(2))], &POINTS);
        t.join(5);
        t.race(&[(5, Some(1)), (0, Some(2))], &POINTS);
        assert_eq!((t.row(5)[0], t.total(5), t.row(1)[1]), (None, 10, None));
        t.leave(0);
        assert_eq!(t.standings(), [5, 1]);
        t.clear();
        assert_eq!((t.races(), t.total(5), t.row(5).len()), (0, 0, 0));
    }

    #[test]
    fn the_grid_follows_the_last_race() {
        let mut t = Table::default();
        assert_eq!(t.grid(GridOrder::Reverse, vec![2, 0, 1]), [2, 0, 1], "nothing was driven yet");
        t.race(&[(0, Some(20)), (1, Some(10)), (2, None), (3, Some(30))], &POINTS);
        let all = || vec![0, 1, 2, 3];
        assert_eq!(t.grid(GridOrder::Reverse, all()), [2, 3, 0, 1]);
        assert_eq!(t.grid(GridOrder::Standings, all()), [1, 0, 3, 2]);
        assert_eq!(t.grid(GridOrder::Joined, all()), all());
        t.join(4);
        assert_eq!(t.grid(GridOrder::Reverse, vec![4, 0, 1]), [0, 1, 4], "who is new starts at the back");
        t.race(&[(0, Some(1)), (1, Some(2))], &POINTS);
        assert_eq!(t.grid(GridOrder::Reverse, vec![0, 1, 2]), [1, 0, 2], "who sat out, too");
    }

    #[test]
    fn items_bring_the_points_of_a_kart_cup() {
        let game = PointRule::Game.table(true);
        assert_eq!(game[..6], [10, 6, 4, 3, 2, 1]);
        let kart = PointRule::Kart.table(false);
        assert_eq!((kart[0], kart[1], kart[11], kart[12], kart[MAX_RACERS - 1]), (15, 12, 1, 1, 1));
        assert_eq!((PointRule::Auto.table(true), PointRule::Auto.table(false)), (kart, game));
        assert_eq!((PointRule::Auto.other(true), PointRule::Game.other(true)), (PointRule::Game, PointRule::Auto));
        assert_eq!((PointRule::Auto.other(false), PointRule::Kart.other(false)), (PointRule::Kart, PointRule::Auto));
        let mut t = Table::default();
        t.race(&[(0, None), (1, Some(1))], &kart);
        assert_eq!((t.total(0), t.total(1)), (0, 15), "nothing without a finish");
        for r in PointRule::ALL {
            assert_eq!(PointRule::from_word(r.word()), Some(r));
        }
    }

    #[test]
    fn without_own_points_every_finisher_gets_some() {
        let p = default_points();
        assert!(p.windows(2).all(|w| w[0] >= w[1]) && p[MAX_RACERS - 1] > 0);
    }
}
