//! Who plays the next match of two teams, and who for whom. Only the server knows and decides it.
//!
//! Always as many as make two equal teams, at most [`TEAM_MOST`] each. Who has waited longest is in first. Of those who
//! have just played, the winners stay before the losers; among the losers whoever has played the most matches in a row
//! goes out. When a match ends because one team is gone, whoever is left of the other keeps their place in the queue.
//! Whoever comes during a match waits for the next one. The teams are drawn anew each time, as equal as the
//! points so far say.

use std::collections::BTreeMap;

use tmf_modes::football::Pitch;

pub const TEAM_MOST: usize = 5;

/// How many of `n` play a match.
pub fn playing(n: usize) -> usize {
    if n == 1 { 1 } else { (n / 2 * 2).min(2 * TEAM_MOST) }
}

#[derive(Clone, Debug, Default)]
struct Member {
    /// Waits since then; nothing but the order counts.
    since: u32,
    /// Only watches, by their own wish.
    sits: bool,
    lost: bool,
    in_a_row: u32,
    /// How often others were in while this one had to wait.
    sat_out: u32,
    matches: u32,
    points: u32,
}

/// A win counts as much as a goal.
const WIN: u32 = 10;

#[derive(Clone, Debug, Default)]
pub struct Lineup {
    members: BTreeMap<u8, Member>,
    teams: BTreeMap<u8, u8>,
    /// There were two teams when it began, whoever has gone since.
    is_match: bool,
    clock: u32,
    drawn: u32,
}

impl Lineup {
    fn now(&mut self) -> u32 {
        self.clock += 1;
        self.clock
    }

    pub fn join(&mut self, player: u8) {
        let since = self.now();
        self.members.insert(player, Member { since, ..Default::default() });
        self.teams.remove(&player);
    }

    pub fn leave(&mut self, player: u8) {
        self.members.remove(&player);
        self.teams.remove(&player);
    }

    /// Goes to the spectators, out of the match that is on too, or comes back and waits like somebody new.
    /// `false`: nothing has changed.
    pub fn sit(&mut self, player: u8, sits: bool) -> bool {
        let since = self.now();
        let Some(m) = self.members.get_mut(&player).filter(|m| m.sits != sits) else { return false };
        (m.sits, m.since, m.in_a_row, m.lost) = (sits, since, 0, false);
        if sits {
            self.teams.remove(&player);
        }
        true
    }

    pub fn sits(&self, player: u8) -> bool {
        self.members.get(&player).is_some_and(|m| m.sits)
    }

    /// Of the match that is on.
    pub fn team(&self, player: u8) -> Option<u8> {
        self.teams.get(&player).copied()
    }

    /// Where the player starts: as [`Pitch::word`] says it.
    pub fn place(&self, player: u8) -> Option<(u8, u8)> {
        let own = self.team(player)?;
        let of: Vec<u8> = self.teams.iter().filter(|(_, t)| **t == own).map(|(id, _)| *id).collect();
        Some(Pitch::word(usize::from(own), of.iter().position(|id| *id == player)?, of.len()))
    }

    pub fn is_empty(&self) -> bool {
        self.teams.is_empty()
    }

    /// There is only one, who practises until somebody else is there.
    pub fn is_alone(&self) -> bool {
        self.teams.len() == 1 && !self.is_match
    }

    /// `here`: who could start now. Those with their own wish to watch are left out.
    /// `most`: no more than so many in both teams.
    pub fn draw(&mut self, here: &[u8], most: usize) {
        let mut all: Vec<(u8, &Member)> = self.members.iter().filter(|(id, m)| here.contains(id) && !m.sits).map(|(id, m)| (*id, m)).collect();
        all.sort_by_key(|(id, m)| (m.since, m.lost, m.in_a_row, std::cmp::Reverse(m.sat_out), *id));
        let n = playing(all.len()).min(most);
        let ids: Vec<u8> = all.iter().map(|(id, _)| *id).collect();
        let (inside, outside) = ids.split_at(n);
        self.drawn += 1;
        (self.teams, self.is_match) = (self.balanced(inside), n > 1);
        if n < 2 {
            return;
        }
        for (id, m) in &mut self.members {
            if inside.contains(id) {
                m.in_a_row += 1;
            } else {
                m.in_a_row = 0;
                m.sat_out += u32::from(outside.contains(id));
            }
        }
    }

    /// Points per match; who is new counts as much as the others on average.
    fn strengths(&self, ids: &[u8]) -> Vec<f32> {
        let known: Vec<Option<f32>> = ids.iter().map(|id| self.members.get(id).filter(|m| m.matches > 0).map(|m| m.points as f32 / m.matches as f32)).collect();
        let (n, sum) = known.iter().flatten().fold((0, 0.0), |(n, s), v| (n + 1, s + v));
        let usual = if n > 0 { sum / n as f32 } else { 0.0 };
        known.into_iter().map(|v| v.unwrap_or(usual)).collect()
    }

    fn balanced(&self, ids: &[u8]) -> BTreeMap<u8, u8> {
        let strength = self.strengths(ids);
        let half = (ids.len() / 2) as u32;
        // The first one's team is that of the bits that are not set; among equal teams another one every time.
        let apart = |bits: u32| (0..ids.len()).map(|i| if bits >> i & 1 == 1 { -strength[i] } else { strength[i] }).sum::<f32>().abs();
        let split = (0..1u32 << ids.len()).filter(|b| b & 1 == 0 && b.count_ones() == half);
        let best = split.min_by(|a, b| {
            let by_chance = |bits: u32| tmf_modes::rng::mix(u64::from(self.drawn), u64::from(bits));
            // In steps, or rounding would decide.
            let step = |bits: u32| (apart(bits) * 100.0).round() as u64;
            step(*a).cmp(&step(*b)).then(by_chance(*a).cmp(&by_chance(*b)))
        });
        let bits = best.unwrap_or(0);
        ids.iter().enumerate().map(|(i, id)| (*id, (bits >> i & 1) as u8)).collect()
    }

    /// The match is over. `winner`: `None` = nobody. `here`: still in it, `points` of a player in it.
    pub fn played(&mut self, winner: Option<u8>, here: impl Fn(u8) -> bool, points: impl Fn(u8) -> u32) {
        if std::mem::take(&mut self.is_match) {
            let since = self.now();
            let still = [0, 1].map(|t| self.teams.iter().any(|(id, team)| *team == t && here(*id)));
            let given_up = still[0] != still[1];
            for (id, team) in &self.teams {
                let Some(m) = self.members.get_mut(id) else { continue };
                // Otherwise somebody who leaves at once and comes back is before them, again and again. Nobody waits for
                // ever because of that: every time a whole team goes behind those who wait, and nobody gets before them.
                if !(given_up && here(*id)) {
                    m.since = since;
                    m.lost = winner.is_some_and(|w| w != *team);
                }
                m.matches += 1;
                m.points += points(*id) + if winner == Some(*team) { WIN } else { 0 };
            }
        }
        self.teams.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(n: u8) -> (Lineup, Vec<u8>) {
        let mut l = Lineup::default();
        (0..n).for_each(|p| l.join(p));
        (l, (0..n).collect())
    }

    fn sizes(l: &Lineup) -> [usize; 2] {
        [0, 1].map(|t| l.teams.values().filter(|v| **v == t).count())
    }

    fn inside(l: &Lineup) -> Vec<u8> {
        l.teams.keys().copied().collect()
    }

    #[test]
    fn everybody_in_a_match_has_a_place_of_their_own() {
        for n in [1u8, 2, 4, 6, 10] {
            let (mut l, mut all) = of(n + 1);
            // Somebody with a small number only watches.
            l.sit(1, true);
            all.remove(1);
            l.draw(&all, 10);
            assert_eq!(l.place(1), None);
            let mut places: Vec<(u8, u8)> = all.iter().map(|p| l.place(*p).unwrap()).collect();
            places.sort_unstable();
            assert_eq!(places, (0..n).map(|k| (k, n.max(2))).collect::<Vec<_>>());
            for p in &all {
                let (team, _, size) = Pitch::told(l.place(*p).unwrap());
                assert_eq!((team as u8, size), (l.team(*p).unwrap(), usize::from(n.max(2) / 2)));
            }
        }
    }

    #[test]
    fn always_two_equal_teams_and_at_most_ten_players() {
        for (n, each) in [(0, [0, 0]), (1, [1, 0]), (2, [1, 1]), (3, [1, 1]), (4, [2, 2]), (5, [2, 2]), (7, [3, 3]), (9, [4, 4]), (10, [5, 5]), (11, [5, 5]), (16, [5, 5]), (32, [5, 5])] {
            let (mut l, all) = of(n);
            l.draw(&all, 10);
            assert_eq!(sizes(&l), each, "{n} players");
            // Who came first is in first.
            assert_eq!(inside(&l), (0..each.iter().sum::<usize>() as u8).collect::<Vec<_>>());
        }
    }

    #[test]
    fn of_three_the_loser_goes_out() {
        let (mut l, all) = of(3);
        l.draw(&all, 10);
        for _ in 0..20 {
            let waiting = all.iter().copied().find(|p| l.team(*p).is_none()).unwrap();
            let winner = 0;
            let loser = inside(&l).into_iter().find(|p| l.team(*p) == Some(1)).unwrap();
            l.played(Some(winner), |_| true, |_| 0);
            l.draw(&all, 10);
            assert!(l.team(waiting).is_some() && l.team(loser).is_none(), "{waiting} is in for {loser}: {l:?}");
        }
    }

    #[test]
    fn of_five_the_loser_with_the_most_matches_in_a_row_goes_out() {
        let (mut l, all) = of(5);
        l.draw(&all, 10);
        let mut waited = [0u32; 5];
        for round in 0..60 {
            let out = all.iter().copied().find(|p| l.team(*p).is_none()).unwrap();
            waited[usize::from(out)] += 1;
            let losers: Vec<u8> = inside(&l).into_iter().filter(|p| l.team(*p) == Some(1)).collect();
            let longest = losers.iter().map(|p| l.members[p].in_a_row).max().unwrap();
            l.played(Some(0), |_| true, |_| 0);
            let rows: BTreeMap<u8, u32> = l.members.iter().map(|(id, m)| (*id, m.in_a_row)).collect();
            l.draw(&all, 10);
            let next = all.iter().copied().find(|p| l.team(*p).is_none()).unwrap();
            assert!(l.team(out).is_some() && losers.contains(&next) && rows[&next] == longest, "match {round}: {next}, losers {losers:?}, {rows:?}");
        }
        assert!(waited.iter().all(|w| (6..=18).contains(w)), "{waited:?}");
    }

    #[test]
    fn after_a_match_without_a_winner_everybody_takes_turns() {
        let (mut l, all) = of(11);
        let mut out = Vec::new();
        for _ in 0..11 {
            l.draw(&all, 10);
            out.extend(all.iter().copied().filter(|p| l.team(*p).is_none()));
            l.played(None, |_| true, |_| 0);
        }
        out.sort_unstable();
        assert_eq!(out, all, "each of them waits once");
    }

    #[test]
    fn who_comes_later_waits_and_is_in_the_next_one() {
        let (mut l, _) = of(2);
        l.draw(&[0, 1], 10);
        l.join(2);
        l.join(3);
        l.join(4);
        assert_eq!(inside(&l), [0, 1]);
        // One of them has not got the track yet: does not count, and does not lose the place in the queue.
        l.played(Some(0), |_| true, |_| 0);
        l.draw(&[0, 1, 3, 4], 10);
        assert_eq!(inside(&l), [0, 1, 3, 4]);
        l.played(Some(0), |_| true, |_| 0);
        l.draw(&[0, 1, 2, 3, 4], 10);
        assert!(l.team(2).is_some() && sizes(&l) == [2, 2]);
    }

    #[test]
    fn who_only_watches_is_left_out_until_they_come_back() {
        let (mut l, all) = of(5);
        l.draw(&all, 10);
        assert!(l.sit(1, true) && !l.sit(1, true) && l.sits(1) && !l.sit(77, true));
        assert_eq!((l.team(1), sizes(&l).iter().sum::<usize>()), (None, 3), "out of the match at once, which goes on");
        for _ in 0..4 {
            l.played(Some(1), |_| true, |_| 0);
            l.draw(&all, 10);
            assert_eq!(inside(&l), [0, 2, 3, 4]);
        }
        assert!(l.sit(1, false));
        assert_eq!(l.team(1), None, "not into the match that is on");
        l.played(Some(1), |_| true, |_| 0);
        l.draw(&all, 10);
        assert!(l.team(1).is_some() && sizes(&l) == [2, 2]);
        // All of them: nobody plays.
        all.iter().for_each(|p| drop(l.sit(*p, true)));
        l.draw(&all, 10);
        assert!(l.is_empty());
    }

    #[test]
    fn sitting_down_for_a_moment_does_not_help_in_the_queue() {
        let (mut l, _) = of(3);
        l.draw(&[0, 1, 2], 10);
        l.join(3);
        // 2 waits longer than 3, but leaves the queue.
        l.sit(2, true);
        l.sit(2, false);
        l.leave(0);
        l.played(None, |_| true, |_| 0);
        l.draw(&[1, 2, 3], 10);
        assert_eq!(inside(&l), [1, 3], "1 was left alone and keeps the place, 3 has waited since before 2 came back");
        l.played(None, |_| true, |_| 0);
        l.join(4);
        l.sit(4, true);
        l.draw(&[1, 2, 3, 4], 10);
        assert!(l.team(2).is_some() && l.team(4).is_none());
    }

    #[test]
    fn whoever_is_left_alone_keeps_the_place() {
        // 2 has joined last. Goes to the spectators for a moment, leaves and comes back, or only loses the connection.
        for way in 0..3 {
            let (mut l, all) = of(3);
            l.draw(&all, 10);
            l.played(None, |_| true, |_| 0);
            for _ in 0..5 {
                l.draw(&all, 10);
                assert!(l.team(2).is_some(), "has waited longest");
                match way {
                    0 => assert!(l.sit(2, true) && l.sit(2, false)),
                    1 => {
                        l.leave(2);
                        l.join(2);
                    }
                    _ => {}
                }
                l.played(None, |p| p != 2, |_| 0);
                l.draw(&all, 10);
                assert_eq!(inside(&l), [0, 1], "{way}");
                l.played(None, |_| true, |_| 0);
            }
        }
    }

    #[test]
    fn nobody_waits_long_however_often_others_vanish() {
        for n in 3..=16u8 {
            let (mut l, all) = of(n);
            let (mut waited, mut most) = (vec![0u32; usize::from(n)], 0);
            for round in 0..5000u64 {
                l.draw(&all, 10);
                for p in &all {
                    let w = &mut waited[usize::from(*p)];
                    *w = if l.team(*p).is_some() { 0 } else { *w + 1 };
                    most = most.max(*w);
                }
                // Mostly a team is gone, always as a whole and in one of the three ways.
                let chance = tmf_modes::rng::mix(u64::from(n), round);
                let gone = (chance % 4 != 0).then_some((chance >> 8 & 1) as u8);
                let team: Vec<u8> = inside(&l).into_iter().filter(|p| gone.is_some() && l.team(*p) == gone).collect();
                for p in &team {
                    match chance >> 16 & 3 {
                        0 => assert!(l.sit(*p, true) && l.sit(*p, false)),
                        1 => {
                            l.leave(*p);
                            l.join(*p);
                        }
                        _ => {}
                    }
                }
                l.played(None, |p| !team.contains(&p), |_| 0);
            }
            assert!(most <= 3, "{n} players: {most} matches in a row");
        }
    }

    #[test]
    fn strong_players_are_shared_out() {
        let (mut l, all) = of(4);
        for _ in 0..3 {
            l.draw(&all, 10);
            l.played(None, |_| true, |p| if p < 2 { 40 } else { 5 });
        }
        for _ in 0..10 {
            l.draw(&all, 10);
            assert_ne!(l.team(0), l.team(1), "{l:?}");
            l.played(None, |_| true, |p| if p < 2 { 40 } else { 5 });
        }
        // Equal ones do not always play with the same.
        let (mut l, all) = of(4);
        let mut with = std::collections::BTreeSet::new();
        for _ in 0..20 {
            l.draw(&all, 10);
            with.extend((1..4).filter(|p| l.team(*p) == l.team(0)));
            l.played(None, |_| true, |_| 3);
        }
        assert_eq!(with.len(), 3);
    }

    #[test]
    fn somebody_alone_practises_and_does_not_lose_the_turn() {
        let (mut l, _) = of(1);
        l.draw(&[0], 10);
        assert!(l.is_alone());
        l.join(1);
        l.join(2);
        l.played(None, |_| true, |_| 0);
        l.draw(&[0, 1, 2], 10);
        assert_eq!(inside(&l), [0, 1]);
    }
}
