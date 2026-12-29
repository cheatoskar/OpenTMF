//! Course of a session on the server: lobby, loading, countdown, race, results. Points, limits and the end of a match
//! come from `tmf_rules::match_rules` (the original's rules); here is only who takes part and when a phase ends.
//! Times are session ms.

use crate::MAX_RACERS;
use crate::lineup::{Lineup, TEAM_MOST};
use crate::cup::{self, Placed, Points, Table};
use serde::{Deserialize, Serialize};
use crate::msg::{PhaseInfo, ScoreRow};
use std::collections::BTreeMap;
use tmf_modes::football::arena::{SMALL_MOST, Size};
use tmf_rules::match_rules::{self, MatchMode, MatchSettings, PlayerScore, ROUND_RESULT_PAUSE_MS, TrackInfo};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Everyone drives for the best time until the clock runs out.
    #[default]
    TimeAttack = 0,
    /// Races started together, points by place.
    Rounds = 1,
    /// Several races from start places, one track after the other; the points add up ([`crate::cup`]).
    Cup = 2,
    /// Everybody solves the track together; what counts is the time of the last one.
    Coop = 3,
}

impl Mode {
    pub fn from_code(c: u8) -> Option<Mode> {
        [Mode::TimeAttack, Mode::Rounds, Mode::Cup, Mode::Coop].into_iter().find(|m| *m as u8 == c)
    }

    pub fn from_word(s: &str) -> Option<Mode> {
        match s {
            "timeattack" => Some(Mode::TimeAttack),
            "rounds" => Some(Mode::Rounds),
            "cup" => Some(Mode::Cup),
            "coop" => Some(Mode::Coop),
            _ => None,
        }
    }

    /// Everybody starts at once and has one run.
    pub fn together(self) -> bool {
        self != Mode::TimeAttack
    }

    /// Players gather in the lobby before it starts, and nobody is dropped into a race that is on.
    pub fn gathers(self) -> bool {
        matches!(self, Mode::Cup | Mode::Coop)
    }

    pub fn rules(self) -> MatchMode {
        match self {
            Mode::TimeAttack => MatchMode::TimeAttack,
            Mode::Rounds | Mode::Cup | Mode::Coop => MatchMode::Rounds,
        }
    }
}

/// Who starts where in a cup. The first race always goes by who came first; who is new starts at the back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GridOrder {
    /// Who came first to the session.
    Joined,
    /// The last of the race before starts first.
    #[default]
    Reverse,
    /// The leader of the cup starts first.
    Standings,
}

impl GridOrder {
    pub fn from_word(s: &str) -> Option<GridOrder> {
        match s {
            "joined" => Some(GridOrder::Joined),
            "reverse" => Some(GridOrder::Reverse),
            "standings" => Some(GridOrder::Standings),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            GridOrder::Joined => "joined",
            GridOrder::Reverse => "reverse",
            GridOrder::Standings => "standings",
        }
    }
}

/// When a lobby starts without a host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutoStart {
    /// So many players are ready; 0 = not this way.
    pub ready: u8,
    /// So long after the first player came; 0 = not this way.
    pub after_ms: u32,
    /// The clock of `after_ms` runs only while so many are there who can drive; 0 = one is enough.
    pub players: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Nobody there, or the host has not started yet.
    Lobby = 0,
    /// Players load the track.
    Loading = 1,
    Countdown = 2,
    Race = 3,
    /// Result of a round.
    Results = 4,
    /// Result of the match; the next track follows.
    MatchOver = 5,
}

impl Phase {
    pub fn from_code(c: u8) -> Option<Phase> {
        use Phase::*;
        [Lobby, Loading, Countdown, Race, Results, MatchOver].into_iter().find(|p| *p as u8 == c)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FlowSettings {
    pub mode: Mode,
    pub rules: MatchSettings,
    /// Shortest time before the first start on a track, so that players who arrive together start together.
    pub gather_ms: u32,
    /// Longest wait for players still loading once somebody is ready; see also [`REST_MS`].
    pub load_wait_ms: u32,
    /// From the start command to the start signal: the countdown and time for the command to arrive.
    pub lead_ms: u32,
    /// The first start waits for [`Flow::release`].
    pub by_host: bool,
    pub auto_start: AutoStart,
    /// Races of a cup.
    pub races: u8,
    /// Points of a cup.
    pub points: Points,
    /// Laps on tracks with laps, instead of what the rules say.
    pub laps: Option<u32>,
    /// A cup race or round ends then, even if nobody has finished: with nobody at the server one player who has gone away
    /// would hold it up for ever. 0 = no end, as in the original.
    pub longest_ms: u32,
    pub grid: GridOrder,
    /// A match of two teams ([`Lineup`]): only who is drawn starts, and the mode says when it is over, not the clock.
    pub drawn: bool,
    /// The next match is on this pitch of the two that come with the game, and goes to the other one if so many play.
    pub arena: Option<Size>,
}

impl Default for FlowSettings {
    fn default() -> Self {
        FlowSettings { mode: Mode::default(), rules: MatchSettings::default(), gather_ms: 3000, load_wait_ms: 60_000, lead_ms: 4000, by_host: false, auto_start: AutoStart::default(), races: 4, points: cup::default_points(), laps: None, longest_ms: 0, grid: GridOrder::default(), drawn: false, arena: None }
    }
}

/// Longest wait for the rest once enough for a game have loaded the track ([`AutoStart::players`], two for a match of teams).
/// Whoever takes longer is not thrown out: they watch, and are in the next race or match.
const REST_MS: u64 = 20_000;
/// A finish may arrive this long after the end of the race.
const GRACE_MS: u64 = 1500;
/// Longest wait for re-simulated times before a result is final.
const CHECK_WAIT_MS: u64 = 10_000;
/// A finish nobody has proven by then does not count: a cheater could simply keep the inputs back.
const PROOF_WAIT_MS: u64 = 60_000;
/// A finish cannot be announced before it happened; clocks differ by less than this.
const EARLY_MS: u64 = 300;
/// A finish announced later than this was not driven in real time (slowed down). Time offline is added.
const LATE_MS: u64 = 5000;
/// Start of a run relative to the time its announcement arrives.
const START_EARLY_MS: u64 = 10_000;
const START_LATE_MS: u64 = 5000;
/// Faster finishes than this do not exist.
const MIN_RUN_MS: u32 = 1000;
/// Stands in for the author time of a track that has none (a new 3D track): no first finish ends a race for the others before
/// this and [`match_rules::finish_timeout_ms`]. Three quarters of the campaign tracks of Nations have a shorter author time, five
/// of six in all campaigns; on a longer one `longest_ms` still ends the race. No time is refused by it, for the track may be short.
const NO_AUTHOR_MS: u32 = 60_000;
/// Cup and co-op: result and standings after each race.
const RESULT_MS: u64 = 12_000;
/// Times kept per player, best first: a rejected one is replaced by the next.
const KEPT_TIMES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Check {
    /// Only compared with the server's clock.
    Clock,
    /// The inputs are being fetched or driven again.
    Pending,
    Verified,
}

#[derive(Clone, Copy, Debug)]
struct Finish {
    run: u16,
    time_ms: u32,
    check: Check,
    taken_ms: u64,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    id: u16,
    start_ms: u64,
    /// Time without connection during the run.
    offline_ms: u64,
}

#[derive(Clone, Debug)]
struct Racer {
    online: bool,
    offline_since: Option<u64>,
    ready: bool,
    /// Said in the lobby that it can start.
    marked: bool,
    /// Has not got the track: watches.
    no_track: bool,
    /// So it was on the last track this player spoke about.
    lacks: bool,
    /// Has not touched anything for long: nobody waits. With [`FlowSettings::drawn`] the lineup knows it instead.
    away: bool,
    /// Got a start signal for this round.
    racing: bool,
    /// Rounds: finished or gave up.
    done: bool,
    run: Option<Run>,
    times: Vec<Finish>,
    score: PlayerScore,
    /// Counts who came when.
    joined: u32,
    /// Start place of this race, from 0.
    place: Option<u8>,
}

impl Racer {
    fn new(id: u8) -> Racer {
        Racer { online: true, offline_since: None, ready: false, marked: false, no_track: false, lacks: false, away: false, racing: false, done: false, run: None, times: Vec::new(), score: PlayerScore::new(id), joined: 0, place: None }
    }

    fn pending(&self) -> bool {
        self.times.iter().any(|f| f.check == Check::Pending)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowEvent {
    PhaseChanged,
    /// `place`: start place from 0 and how many there are; in a match as [`Lineup::place`] says it.
    Go { player: u8, go_ms: u64, place: Option<(u8, u8)> },
    ScoreChanged { player: u8 },
    WantProof { player: u8, run: u16, time_ms: u32 },
    Rejected { player: u8, time_ms: u32 },
    /// Driven again and right.
    Verified { player: u8, time_ms: u32 },
    /// A race of a cup or a co-op track has a result ([`Flow::results`]).
    RaceOver { round: u16 },
    /// The match on this track is over: [`Flow::start_track`] is expected.
    NextTrack,
    /// So many are about to play, and that takes the other pitch ([`FlowSettings::arena`]): [`Flow::start_track`] is
    /// expected.
    OtherArena { players: usize },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RaceResult {
    /// Counts the races of the cup from 1.
    pub round: u16,
    pub rows: Vec<(u8, Placed)>,
    /// Co-op: everybody arrived, the last one at this time.
    pub team_ms: Option<u32>,
}

pub struct Flow {
    pub settings: FlowSettings,
    track: TrackInfo,
    /// Author time of the laps that are driven.
    author_ms: Option<u32>,
    /// Finishes are checked by driving them again.
    check: bool,
    /// The host has not started yet.
    held: bool,
    phase: Phase,
    since_ms: u64,
    go_ms: u64,
    round: u16,
    end_ms: Option<u64>,
    /// The race is over, finishes under way are waited for.
    closing_ms: Option<u64>,
    /// Since when enough players have loaded the track.
    enough_ms: Option<u64>,
    racers: BTreeMap<u8, Racer>,
    /// Points of the cup.
    table: Table,
    /// Results of the cup so far, or of the last co-op track.
    results: Vec<RaceResult>,
    joins: u32,
    lineup: Lineup,
    /// The pitch was changed for the match that is about to start: not again.
    resized: bool,
    events: Vec<FlowEvent>,
}

impl Flow {
    pub fn new(settings: FlowSettings, track: TrackInfo, check: bool) -> Flow {
        Flow { settings, track, author_ms: author_ms(&settings, &track), check, held: settings.by_host || settings.mode.gathers(), phase: Phase::Lobby, since_ms: 0, go_ms: 0, round: 0, end_ms: None, closing_ms: None, enough_ms: None, racers: BTreeMap::new(), table: Table::default(), results: Vec::new(), joins: 0, lineup: Lineup::default(), resized: false, events: Vec::new() }
    }

    pub fn take_events(&mut self) -> Vec<FlowEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn info(&self) -> PhaseInfo {
        PhaseInfo { phase: self.phase, round: self.round, go_ms: self.go_ms, end_ms: self.end_ms }
    }

    pub fn score(&self, player: u8) -> Option<ScoreRow> {
        let r = self.racers.get(&player)?;
        let verified = r.score.best_time.is_some_and(|b| r.times.iter().any(|f| f.time_ms == b && f.check == Check::Verified));
        Some(ScoreRow { player, points: r.score.score, last_points: r.score.last_race_score, last_ms: r.score.last_race_time, best_ms: r.score.best_time, verified })
    }

    /// Players in the order of the match table.
    pub fn standings(&self) -> Vec<u8> {
        if self.settings.mode == Mode::Cup {
            return self.table.standings();
        }
        let mut s: Vec<PlayerScore> = self.racers.values().map(|r| r.score.clone()).collect();
        match_rules::sort_standings(self.settings.mode.rules(), &mut s);
        s.iter().map(|p| p.player).collect()
    }

    /// Laps to drive when they are not the track's own.
    pub fn forced_laps(settings: &FlowSettings, track: &TrackInfo) -> Option<u32> {
        let laps = settings.laps.unwrap_or_else(|| match_rules::race_laps(settings.mode.rules(), &settings.rules, track));
        (track.is_lap_race && laps != track.nb_laps).then_some(laps)
    }

    /// The next race of a cup, or a new match; everybody has to report the track as loaded again.
    pub fn start_track(&mut self, track: TrackInfo, check: bool, now: u64) {
        (self.track, self.author_ms, self.check) = (track, author_ms(&self.settings, &track), check);
        if let Some(laps) = self.settings.laps.filter(|_| track.is_lap_race) {
            self.track.nb_laps = laps;
        }
        let goes_on = self.settings.mode.gathers() && self.phase != Phase::MatchOver && !self.held;
        if !goes_on {
            self.round = 0;
            self.table.clear();
            self.results.clear();
            // Before the next cup everybody meets in the lobby again.
            self.held |= self.settings.mode.gathers();
        } else if matches!(self.phase, Phase::Countdown | Phase::Race) {
            // Called off by the host: it does not count.
            self.round = self.round.saturating_sub(1);
        }
        for (id, r) in &mut self.racers {
            let fresh = Racer { online: r.online, offline_since: r.offline_since, joined: r.joined, lacks: r.lacks, away: r.away, marked: r.marked && self.phase == Phase::Lobby, ..Racer::new(*id) };
            *r = if goes_on { Racer { score: r.score.clone(), ..fresh } } else { fresh };
            self.events.push(FlowEvent::ScoreChanged { player: *id });
        }
        self.enter(if self.held { Phase::Lobby } else { Phase::Loading }, now, None);
    }

    /// The host starts the game; from here on the tracks follow each other by themselves.
    pub fn release(&mut self) {
        self.held = false;
    }

    /// The next [`Flow::start_track`] ends the game: everybody meets in the lobby, and nothing goes on from there but by
    /// [`Flow::release`] or [`FlowSettings::auto_start`].
    pub fn hold(&mut self) {
        self.held = true;
    }

    /// The player starts anew on the same seat (another program, or the same one after a crash): nothing is loaded.
    /// Points stay.
    pub fn restarted(&mut self, player: u8) {
        if let Some(r) = self.racers.get_mut(&player) {
            (r.ready, r.marked, r.no_track, r.run) = (false, false, false, None);
            if self.settings.mode.together() {
                r.done |= r.racing;
            } else {
                // Gets a new start signal.
                r.racing = false;
            }
        }
    }

    /// The player can (not) start, for the lobby.
    /// `true`: that is news.
    pub fn mark(&mut self, player: u8, ready: bool) -> bool {
        self.racers.get_mut(&player).filter(|r| r.marked != ready).map(|r| r.marked = ready).is_some()
    }

    pub fn is_marked(&self, player: u8) -> bool {
        self.racers.get(&player).is_some_and(|r| r.marked)
    }

    /// Waits in the lobby for the host, for enough ready players or for the clock.
    pub fn is_held(&self) -> bool {
        self.held
    }

    /// Results of the cup so far, for who comes later; in co-op the last one.
    pub fn results(&self) -> &[RaceResult] {
        &self.results
    }

    /// Ends the race now; who is still driving gets nothing. `false`: there is none.
    pub fn end_race(&mut self, now: u64) -> bool {
        let on = self.phase == Phase::Race;
        if on {
            self.close(now);
        }
        on
    }

    /// Of the match that is on, with [`FlowSettings::drawn`].
    pub fn team(&self, player: u8) -> Option<u8> {
        self.lineup.team(player)
    }

    /// Watches by their own wish.
    pub fn sits(&self, player: u8) -> bool {
        self.lineup.sits(player)
    }

    /// Others wait in the race that is on until this player is done.
    pub fn is_waited_for(&self, player: u8) -> bool {
        let waits = self.settings.drawn || self.settings.mode.together();
        self.phase == Phase::Race && waits && self.racers.get(&player).is_some_and(|r| r.online && r.racing && !r.done && !r.away)
    }

    /// `false`: that is nothing new.
    pub fn sit(&mut self, player: u8, sits: bool) -> bool {
        let drawn = self.settings.drawn;
        let Some(r) = self.racers.get_mut(&player) else { return false };
        let was = std::mem::replace(&mut r.away, sits && !drawn);
        if !drawn {
            // Coming back is for whatever is played next.
            if !sits {
                self.lineup.sit(player, false);
            }
            return was != sits;
        }
        let new = self.lineup.sit(player, sits);
        if let Some(r) = self.racers.get_mut(&player).filter(|_| new && sits && self.settings.drawn) {
            (r.racing, r.run) = (false, None);
        }
        new
    }

    /// The match is decided; the race still has to end ([`Flow::end_race`]).
    pub fn played(&mut self, winner: Option<u8>, points: impl Fn(u8) -> u32) {
        let racers = &self.racers;
        self.lineup.played(winner, |p| racers.get(&p).is_some_and(|r| r.online && r.racing), points);
    }

    /// Who could play a match now.
    fn at_hand(&self) -> Vec<u8> {
        self.racers.iter().filter(|(id, r)| r.online && r.ready && !self.lineup.sits(**id)).map(|(id, _)| *id).collect()
    }

    /// How many the next match is for, before anybody has loaded its track.
    pub fn expected(&self) -> usize {
        self.racers.iter().filter(|(id, r)| r.online && !r.lacks && !self.lineup.sits(**id)).count()
    }

    /// In the race that is on (or about to start), not only watching.
    pub fn is_racing(&self, player: u8) -> bool {
        self.racers.get(&player).is_some_and(|r| r.racing)
    }

    fn enter(&mut self, phase: Phase, now: u64, end_ms: Option<u64>) {
        (self.phase, self.since_ms, self.end_ms, self.closing_ms, self.enough_ms) = (phase, now, end_ms, None, None);
        self.events.push(FlowEvent::PhaseChanged);
    }

    pub fn join(&mut self, player: u8) {
        self.joins += 1;
        self.racers.insert(player, Racer { joined: self.joins, ..Racer::new(player) });
        self.table.join(player);
        self.lineup.join(player);
    }

    pub fn leave(&mut self, player: u8) {
        self.racers.remove(&player);
        self.lineup.leave(player);
        self.table.leave(player);
        // The number goes to somebody else, who must not get these results.
        self.results.iter_mut().for_each(|r| r.rows.retain(|(p, _)| *p != player));
    }

    pub fn set_online(&mut self, player: u8, online: bool, now: u64) {
        let Some(r) = self.racers.get_mut(&player) else { return };
        r.online = online;
        if !online {
            r.offline_since.get_or_insert(now);
        } else if let (Some(since), Some(run)) = (r.offline_since.take(), r.run.as_mut()) {
            run.offline_ms += now.saturating_sub(since);
        }
    }

    pub fn ready(&mut self, player: u8, has_track: bool) {
        if let Some(r) = self.racers.get_mut(&player) {
            (r.ready, r.no_track, r.lacks) = (has_track, !has_track, !has_track);
            // Back from watching a start signal is due again, so the old one must not count.
            if !has_track {
                (r.racing, r.run) = (false, None);
            }
        }
    }

    pub fn run_started(&mut self, player: u8, run: u16, start_ms: u64, now: u64) {
        let (phase, go, mode) = (self.phase, self.go_ms, self.settings.mode);
        let Some(r) = self.racers.get_mut(&player).filter(|r| r.racing) else { return };
        let near = start_ms <= now + START_EARLY_MS && start_ms.saturating_add(START_LATE_MS) >= now && start_ms.saturating_add(EARLY_MS) >= go;
        // One run per round.
        let again = mode.together() && r.run.is_some();
        if near && !again && matches!(phase, Phase::Countdown | Phase::Race) {
            r.run = Some(Run { id: run, start_ms, offline_ms: 0 });
        }
    }

    pub fn give_up(&mut self, player: u8, round: u16) {
        if self.settings.mode.together()
            && round == self.round
            && let Some(r) = self.racers.get_mut(&player)
        {
            r.done |= r.racing;
        }
    }

    /// `false`: the time does not count.
    pub fn finished(&mut self, player: u8, run: u16, time_ms: u32, now: u64) -> bool {
        let ok = self.take_finish(player, run, time_ms, now);
        if !ok && self.racers.contains_key(&player) {
            self.events.push(FlowEvent::Rejected { player, time_ms });
        }
        ok
    }

    fn take_finish(&mut self, player: u8, run: u16, time_ms: u32, now: u64) -> bool {
        let race_end = self.end_ms.unwrap_or(u64::MAX);
        let (check, mode, author) = (self.check, self.settings.mode, self.author_ms);
        if self.phase != Phase::Race {
            return false;
        }
        let Some(r) = self.racers.get_mut(&player).filter(|r| r.racing && !r.done) else { return false };
        let Some(d) = r.run.filter(|d| d.id == run) else { return false };
        let end = d.start_ms.saturating_add(u64::from(time_ms));
        let real_time = now + EARLY_MS >= end && now <= end.saturating_add(LATE_MS + d.offline_ms);
        // Nobody is twice as fast as the author; where the finish is driven again, that decides.
        let too_fast = time_ms < MIN_RUN_MS || !check && author.is_some_and(|a| time_ms < a / 2);
        if too_fast || !real_time || end > race_end {
            // Nobody waits for a player whose only run of the round does not count.
            r.done = mode.together();
            return false;
        }
        r.run = None;
        let improves = r.times.first().is_none_or(|f| time_ms < f.time_ms);
        r.score.last_race_time = Some(time_ms);
        if mode.together() {
            r.done = true;
        }
        if improves {
            let state = if check { Check::Pending } else { Check::Clock };
            r.times.insert(0, Finish { run, time_ms, check: state, taken_ms: now });
            r.times.truncate(KEPT_TIMES);
            if mode == Mode::TimeAttack {
                r.score.best_time = Some(time_ms);
            }
            if check {
                self.events.push(FlowEvent::WantProof { player, run, time_ms });
            }
        }
        self.events.push(FlowEvent::ScoreChanged { player });
        true
    }

    /// Result of driving a finish again; `None` = could not be checked, the time stays as it is.
    pub fn checked(&mut self, player: u8, run: u16, right: Option<bool>) {
        let mode = self.settings.mode;
        let Some(r) = self.racers.get_mut(&player) else { return };
        let Some(i) = r.times.iter().position(|f| f.run == run && f.check == Check::Pending) else { return };
        match right {
            Some(true) => {
                r.times[i].check = Check::Verified;
                self.events.push(FlowEvent::Verified { player, time_ms: r.times[i].time_ms });
            }
            None => r.times[i].check = Check::Clock,
            Some(false) => {
                let f = r.times.remove(i);
                if r.score.last_race_time == Some(f.time_ms) {
                    r.score.last_race_time = None;
                }
                if mode == Mode::TimeAttack {
                    r.score.best_time = r.times.first().map(|f| f.time_ms);
                }
                self.events.push(FlowEvent::Rejected { player, time_ms: f.time_ms });
            }
        }
        self.events.push(FlowEvent::ScoreChanged { player });
    }

    fn online(&self) -> usize {
        self.racers.values().filter(|r| r.online).count()
    }

    pub fn tick(&mut self, now: u64) {
        let unproven = |f: &&Finish| f.check == Check::Pending && now > f.taken_ms + PROOF_WAIT_MS;
        let late: Vec<(u8, u16)> = self.racers.iter().flat_map(|(id, r)| r.times.iter().filter(unproven).map(|f| (*id, f.run))).collect();
        for (player, run) in late {
            self.checked(player, run, Some(false));
        }
        let online = self.online();
        self.resized &= online > 0;
        if online == 0 && self.settings.mode.gathers() && !self.held {
            // Everybody has gone: a cup ends here.
            self.held = true;
            self.round = 0;
            self.table.clear();
            self.results.clear();
        }
        if online == 0 || self.held {
            if self.phase != Phase::Lobby {
                self.enter(Phase::Lobby, now, None);
            }
            self.lobby(online, now);
            return;
        }
        match self.phase {
            Phase::Lobby => self.enter(Phase::Loading, now, None),
            Phase::Loading => {
                // Nobody waits for who does not play.
                let (drawn, waits) = (self.settings.drawn, self.settings.mode.together());
                let sits = |id: &u8, r: &Racer| if drawn { self.lineup.sits(*id) } else { waits && r.away };
                let here = self.racers.iter().filter(|(id, r)| r.online && !sits(id, r)).map(|(_, r)| r);
                let waiting = here.clone().any(|r| !r.ready && !r.no_track);
                let ready = here.filter(|r| r.ready).count();
                let enough = if drawn { 2 } else { usize::from(self.settings.auto_start.players) };
                let since = if enough > 0 && ready >= enough { Some(*self.enough_ms.get_or_insert(now)) } else { None };
                self.enough_ms = since;
                let waits = waiting && since.is_none_or(|at| now < at + REST_MS);
                let least = if waits { self.settings.load_wait_ms } else { self.settings.gather_ms };
                if ready > 0 && now >= self.since_ms + u64::from(least) {
                    self.start_round(now);
                }
            }
            Phase::Countdown if now >= self.go_ms => {
                let end = self.race_end();
                self.enter(Phase::Race, now, end);
            }
            Phase::Countdown => {}
            Phase::Race => self.race(now),
            Phase::Results if now >= self.end_ms.unwrap_or(0) => {
                let over = match self.settings.mode {
                    Mode::Cup => self.round >= u16::from(self.settings.races.max(1)),
                    Mode::Coop => false,
                    _ => {
                        let scores: Vec<PlayerScore> = self.racers.values().map(|r| r.score.clone()).collect();
                        match_rules::rounds_match_over(&self.settings.rules, &scores)
                    }
                };
                if over {
                    let end = now + u64::from(self.settings.rules.chat_time_ms);
                    self.enter(Phase::MatchOver, now, Some(end));
                } else if self.settings.mode.gathers() {
                    // Asked for once, as below.
                    self.end_ms = Some(u64::MAX);
                    self.events.push(FlowEvent::NextTrack);
                } else if self.racers.values().any(|r| r.online && r.ready) {
                    self.start_round(now);
                } else {
                    self.enter(Phase::Loading, now, None);
                }
            }
            Phase::MatchOver if now >= self.end_ms.unwrap_or(0) => {
                // Asked for once: the caller answers with `start_track`.
                self.end_ms = Some(u64::MAX);
                self.events.push(FlowEvent::NextTrack);
            }
            Phase::Results | Phase::MatchOver => {}
        }
    }

    /// Starts by itself when that is set.
    fn lobby(&mut self, online: usize, now: u64) {
        let auto = self.settings.auto_start;
        if online == 0 {
            // The clock runs from the first player on.
            (self.since_ms, self.end_ms) = (now, None);
            return;
        }
        let enough = self.racers.values().filter(|r| r.online && !r.no_track && !r.away).count() >= usize::from(auto.players);
        if !enough {
            self.since_ms = now;
        }
        let end = (auto.after_ms > 0 && enough).then(|| self.since_ms + u64::from(auto.after_ms));
        if self.end_ms != end {
            self.end_ms = end;
            self.events.push(FlowEvent::PhaseChanged);
        }
        let marked = self.racers.values().filter(|r| r.online && r.marked).count();
        if auto.ready > 0 && marked >= usize::from(auto.ready) || end.is_some_and(|e| now >= e) {
            self.held = false;
        }
    }

    fn start_round(&mut self, now: u64) {
        if self.settings.drawn {
            let here = self.at_hand();
            let small = self.settings.arena == Some(Size::Small);
            if self.settings.arena.is_some_and(|a| a != crate::arena::wanted(0, here.len())) && !std::mem::replace(&mut self.resized, true) {
                self.events.push(FlowEvent::OtherArena { players: here.len() });
                return self.enter(Phase::Loading, now, None);
            }
            self.resized = false;
            self.lineup.draw(&here, if small { SMALL_MOST } else { 2 * TEAM_MOST });
        }
        self.round = self.round.wrapping_add(1);
        self.go_ms = now + u64::from(self.settings.lead_ms);
        let grid = self.line_up();
        for (id, r) in &mut self.racers {
            (r.racing, r.done, r.run) = (r.online && r.ready, false, None);
            r.racing &= !self.settings.drawn || self.lineup.team(*id).is_some();
            r.place = grid.iter().position(|p| p == id).map(|i| i as u8);
            r.racing &= !(self.settings.mode.together() && r.away);
            // There are places for so many only.
            r.racing &= r.place.is_some() || !self.settings.mode.gathers();
            if self.settings.mode.together() {
                r.times.clear();
            }
            r.score.start_round();
            self.events.push(FlowEvent::ScoreChanged { player: *id });
        }
        self.enter(Phase::Countdown, now, Some(self.go_ms));
        self.signal_starts(self.go_ms);
    }

    fn signal_starts(&mut self, go_ms: u64) {
        let of = self.starters().len() as u8;
        let all: Vec<_> = self.racers.iter().filter(|(_, r)| r.racing).map(|(id, r)| FlowEvent::Go { player: *id, go_ms, place: r.place.map(|p| (p, of)).or_else(|| self.kickoff(*id)) }).collect();
        self.events.extend(all);
    }

    /// Of a match of two teams.
    fn kickoff(&self, player: u8) -> Option<(u8, u8)> {
        self.settings.drawn.then(|| self.lineup.place(player))?
    }

    /// Who starts in a cup or together, best place first.
    fn line_up(&self) -> Vec<u8> {
        if !self.settings.mode.gathers() {
            return Vec::new();
        }
        let mut ids: Vec<u8> = self.racers.iter().filter(|(_, r)| r.online && r.ready && !r.away).map(|(id, _)| *id).collect();
        ids.sort_by_key(|id| self.racers[id].joined);
        // Nothing but the order of coming counts in co-op.
        let mut ids = self.table.grid(if self.settings.mode == Mode::Cup { self.settings.grid } else { GridOrder::Joined }, ids);
        ids.truncate(MAX_RACERS);
        ids
    }

    /// The players of the race that is on, by start place.
    pub fn starters(&self) -> Vec<u8> {
        let mut s: Vec<(u8, u8)> = self.racers.iter().filter(|(_, r)| r.racing).filter_map(|(id, r)| Some((r.place?, *id))).collect();
        s.sort_unstable();
        s.into_iter().map(|(_, id)| id).collect()
    }

    /// Session time at which the race stops, as far as known.
    fn race_end(&self) -> Option<u64> {
        if self.settings.mode == Mode::Coop || self.settings.drawn {
            // Whoever is ahead waits for the others.
            return None;
        }
        let first = self.racers.values().filter(|r| r.racing).filter_map(|r| r.times.first()).map(|f| f.time_ms).min();
        // Nobody has less time because somebody else is faster than the author, or says so.
        let first = first.filter(|_| self.settings.mode.together()).map(|t| t.max(self.author_ms.unwrap_or(NO_AUTHOR_MS)));
        let limit = match_rules::race_deadline_ms(self.settings.mode.rules(), &self.settings.rules, &self.track, first);
        let longest = (self.settings.longest_ms > 0 && self.settings.mode.together()).then_some(self.settings.longest_ms);
        Some(self.go_ms + u64::from([limit, longest].into_iter().flatten().min()?))
    }

    fn race(&mut self, now: u64) {
        if self.settings.drawn {
            let here = self.at_hand();
            // Who practises alone, or has gone and left nobody, makes room for a match.
            let better = here.len() > 1 || here.first().is_some_and(|p| self.lineup.team(*p).is_none());
            if self.lineup.is_empty() || self.lineup.is_alone() && better {
                self.played(None, |_| 0);
                return if here.is_empty() { self.close(now) } else { self.start_round(now) };
            }
            // A draw goes on until the next goal, which may never come.
            if self.settings.longest_ms > 0 && !self.lineup.is_alone() && now >= self.go_ms + u64::from(self.settings.longest_ms) {
                return self.close(now);
            }
        }
        if self.settings.mode == Mode::TimeAttack {
            // Who comes late starts at once, not with a round.
            let lead = u64::from(self.settings.lead_ms);
            let (drawn, lineup) = (self.settings.drawn, &self.lineup);
            for (id, r) in self.racers.iter_mut().filter(|(id, r)| r.online && r.ready && !r.racing && (!drawn || lineup.team(**id).is_some())) {
                r.racing = true;
                self.events.push(FlowEvent::Go { player: *id, go_ms: now + lead, place: drawn.then(|| lineup.place(*id)).flatten() });
            }
        }
        if self.closing_ms.is_none() {
            let end = self.race_end();
            if end != self.end_ms {
                self.end_ms = end;
                self.events.push(FlowEvent::PhaseChanged);
            }
        }
        let all_in = self.settings.mode.together() && self.racers.values().all(|r| !r.racing || r.done || r.away || !r.online);
        let late = self.end_ms.is_some_and(|e| now > e.saturating_add(GRACE_MS));
        if !all_in && !late {
            return;
        }
        let since = *self.closing_ms.get_or_insert(now);
        if self.racers.values().any(Racer::pending) && now < since + CHECK_WAIT_MS {
            return;
        }
        self.close(now);
    }

    fn close(&mut self, now: u64) {
        if self.settings.drawn && !self.lineup.is_empty() {
            // Ended by the host, or nobody is left.
            self.played(None, |_| 0);
        }
        match self.settings.mode {
            Mode::TimeAttack => {
                let end = now + u64::from(self.settings.rules.chat_time_ms);
                self.enter(Phase::MatchOver, now, Some(end));
            }
            Mode::Rounds => {
                let mut scores: Vec<PlayerScore> = Vec::new();
                for r in self.racers.values_mut().filter(|r| r.racing) {
                    r.score.insert_time(r.times.first().map(|f| f.time_ms));
                    scores.push(r.score.clone());
                }
                match_rules::end_round(&self.settings.rules, &mut scores);
                for s in scores {
                    self.events.push(FlowEvent::ScoreChanged { player: s.player });
                    if let Some(r) = self.racers.get_mut(&s.player) {
                        r.score = s;
                    }
                }
                let alone = self.racers.len() < 2;
                let pause = if alone { 0 } else { u64::from(ROUND_RESULT_PAUSE_MS) };
                self.enter(Phase::Results, now, Some(now + pause));
            }
            Mode::Cup | Mode::Coop => {
                let times: Vec<(u8, Option<u32>)> = self.racers.iter().filter(|(_, r)| r.racing).map(|(id, r)| (*id, r.times.first().map(|f| f.time_ms))).collect();
                let cup = self.settings.mode == Mode::Cup;
                let mut result = RaceResult { round: self.round, ..Default::default() };
                if cup {
                    result.rows = self.table.race(&times, &self.settings.points);
                } else {
                    result.rows = times.iter().map(|(p, t)| (*p, Placed { time_ms: *t, ..Default::default() })).collect();
                    result.team_ms = times.iter().map(|(_, t)| *t).collect::<Option<Vec<u32>>>().and_then(|t| t.into_iter().max());
                    self.results.clear();
                }
                result.rows.sort_by_key(|(_, r)| (r.time_ms.is_none(), r.time_ms));
                for (player, placed) in &result.rows {
                    if let Some(r) = self.racers.get_mut(player) {
                        r.score.insert_time(placed.time_ms);
                        (r.score.score, r.score.last_race_score) = (self.table.total(*player), u32::from(placed.points));
                    }
                    self.events.push(FlowEvent::ScoreChanged { player: *player });
                }
                self.results.push(result);
                self.events.push(FlowEvent::RaceOver { round: self.round });
                self.enter(Phase::Results, now, Some(now + RESULT_MS));
            }
        }
    }
}

fn author_ms(settings: &FlowSettings, track: &TrackInfo) -> Option<u32> {
    let whole = u64::from(track.author_time_ms);
    let ms = match Flow::forced_laps(settings, track) {
        Some(laps) if track.nb_laps > 0 => whole * u64::from(laps) / u64::from(track.nb_laps),
        _ => whole,
    };
    u32::try_from(ms).ok().filter(|ms| *ms > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACK: TrackInfo = TrackInfo { is_lap_race: false, nb_laps: 0, author_time_ms: 60_000 };

    struct Session {
        flow: Flow,
        now: u64,
        log: Vec<FlowEvent>,
    }

    impl Session {
        fn new(mode: Mode, players: u8, check: bool) -> Session {
            let mut flow = Flow::new(FlowSettings { mode, ..Default::default() }, TRACK, check);
            (0..players).for_each(|p| flow.join(p));
            Session { flow, now: 1000, log: Vec::new() }
        }

        fn run(&mut self, ms: u64) {
            for _ in 0..ms / 10 {
                self.now += 10;
                self.flow.tick(self.now);
                self.log.extend(self.flow.take_events());
            }
        }

        fn until(&mut self, phase: Phase) {
            for _ in 0..100_000 {
                if self.flow.phase == phase {
                    return;
                }
                self.run(10);
            }
            panic!("{phase:?} never came, still {:?}", self.flow.phase);
        }

        fn start(&mut self, players: u8) {
            (0..players).for_each(|p| self.flow.ready(p, true));
            self.until(Phase::Countdown);
            let (go, now, round) = (self.flow.go_ms, self.now, self.flow.round);
            (0..players).for_each(|p| self.flow.run_started(p, round, go, now));
            self.until(Phase::Race);
        }

        /// Announces at the right moment.
        fn finish(&mut self, player: u8, run: u16, time: u32) -> bool {
            let end = self.flow.racers[&player].run.unwrap().start_ms + u64::from(time);
            self.run(end.saturating_sub(self.now) + 50);
            self.flow.finished(player, run, time, self.now)
        }
    }

    fn football(players: u8) -> Session {
        let mut t = Session::new(Mode::TimeAttack, players, false);
        t.flow.settings.drawn = true;
        t.flow.settings.rules.time_attack_limit_ms = 60_000;
        t
    }

    fn started(log: &[FlowEvent]) -> Vec<u8> {
        log.iter().filter_map(|e| if let FlowEvent::Go { player, .. } = e { Some(*player) } else { None }).collect()
    }

    #[test]
    fn only_who_is_drawn_starts_and_the_clock_of_the_race_does_not_cut_a_match_short() {
        let mut t = football(3);
        t.start(3);
        assert_eq!(started(&t.log), [0, 1]);
        t.log.clear();
        t.flow.join(3);
        t.flow.ready(3, true);
        t.run(400_000);
        assert!(started(&t.log).is_empty() && t.flow.phase == Phase::Race && t.flow.info().end_ms.is_none());
        assert!(t.flow.is_racing(1) && !t.flow.is_racing(2) && !t.flow.is_racing(3));
        // Decided: the next one with all four.
        t.flow.played(t.flow.team(0), |_| 0);
        assert!(t.flow.end_race(t.now));
        t.until(Phase::MatchOver);
        t.log.clear();
        t.run(60_000);
        assert!(t.log.contains(&FlowEvent::NextTrack));
        t.flow.start_track(TRACK, false, t.now);
        t.start(4);
        let mut in_it = started(&t.log);
        in_it.sort_unstable();
        assert_eq!(in_it, [0, 1, 2, 3]);
    }

    #[test]
    fn the_start_signal_of_a_match_says_where_to_stand() {
        let mut t = football(5);
        t.start(5);
        let places = |log: &[FlowEvent]| -> Vec<_> { log.iter().filter_map(|e| if let FlowEvent::Go { player, place, .. } = e { Some((*player, *place)) } else { None }).collect() };
        let first = places(&t.log);
        assert_eq!(first.len(), 4);
        assert!(first.iter().all(|(id, p)| p.is_some() && *p == t.flow.lineup.place(*id)), "{first:?}");
        // The same one for somebody whose program had to start again.
        t.log.clear();
        t.flow.restarted(1);
        t.flow.ready(1, true);
        t.run(100);
        assert_eq!(places(&t.log), [(1, t.flow.lineup.place(1))]);
    }

    #[test]
    fn a_match_nobody_wins_ends_at_the_longest_time_if_there_is_one() {
        for (longest_ms, phase) in [(0, Phase::Race), (900_000, Phase::MatchOver)] {
            let mut t = football(2);
            t.flow.settings.longest_ms = longest_ms;
            t.start(2);
            t.run(890_000);
            assert_eq!(t.flow.phase, Phase::Race);
            t.run(20_000);
            assert_eq!(t.flow.phase, phase);
        }
        let mut t = football(1);
        t.flow.settings.longest_ms = 900_000;
        t.start(1);
        t.run(2_000_000);
        assert_eq!(t.flow.phase, Phase::Race, "whoever practises may go on");
    }

    #[test]
    fn who_comes_back_plays_on_for_the_same_team() {
        let mut t = football(3);
        t.start(3);
        let team = t.flow.team(1);
        t.log.clear();
        t.flow.restarted(1);
        t.run(1000);
        assert_eq!((started(&t.log), t.flow.team(1)), (vec![], team));
        t.flow.ready(1, true);
        t.run(100);
        assert_eq!((started(&t.log), t.flow.team(1)), (vec![1], team));
    }

    #[test]
    fn somebody_alone_practises_until_a_second_one_is_there() {
        let mut t = football(1);
        t.start(1);
        t.run(20_000);
        assert_eq!((t.flow.phase, started(&t.log)), (Phase::Race, vec![0]));
        t.flow.join(1);
        t.run(20_000);
        assert_eq!(t.flow.phase, Phase::Race, "still loading");
        t.log.clear();
        t.flow.ready(1, true);
        t.run(100);
        assert_eq!((t.flow.phase, started(&t.log)), (Phase::Countdown, vec![0, 1]));
    }

    #[test]
    fn who_only_watches_holds_nobody_up_and_gets_no_start_signal() {
        let mut t = football(3);
        assert!(t.flow.sit(0, true));
        // Does not even load.
        t.flow.ready(1, true);
        t.flow.ready(2, true);
        t.run(4000);
        assert_eq!((t.flow.phase, started(&t.log)), (Phase::Countdown, vec![1, 2]));
        t.until(Phase::Race);
        t.flow.ready(0, true);
        t.log.clear();
        assert!(t.flow.sit(1, true) && !t.flow.is_racing(1));
        t.run(3000);
        assert!(started(&t.log).is_empty());
        // The last one goes too: nobody plays, and the first who wants to does again.
        t.flow.sit(2, true);
        t.run(100);
        assert_eq!(t.flow.phase, Phase::MatchOver);
        t.run(60_000);
        t.flow.start_track(TRACK, false, t.now);
        (0..3).for_each(|p| t.flow.ready(p, true));
        t.run(100_000);
        assert_eq!((t.flow.phase, started(&t.log)), (Phase::Loading, vec![]));
        t.flow.sit(2, false);
        t.run(100);
        assert_eq!(started(&t.log), [2]);
    }

    #[test]
    fn who_watched_gets_a_new_start_signal() {
        let mut t = Session::new(Mode::TimeAttack, 2, false);
        t.start(2);
        t.flow.ready(1, false);
        t.log.clear();
        t.run(100);
        assert!(!t.log.iter().any(|e| matches!(e, FlowEvent::Go { .. })));
        assert!(!t.flow.finished(1, 1, 5000, t.now), "the old run is over");
        t.flow.ready(1, true);
        t.run(100);
        assert!(t.log.iter().any(|e| matches!(e, FlowEvent::Go { player: 1, .. })));
    }

    #[test]
    fn the_clock_of_a_lobby_waits_for_enough_players() {
        let mut t = Session::new(Mode::Cup, 1, false);
        t.flow.settings.auto_start = AutoStart { after_ms: 15_000, players: 2, ..Default::default() };
        t.flow.ready(0, true);
        t.run(300_000);
        assert_eq!((t.flow.phase, t.flow.info().end_ms), (Phase::Lobby, None), "one alone waits");
        t.flow.join(1);
        t.run(10_000);
        assert!(t.flow.phase == Phase::Lobby && t.flow.info().end_ms.is_some());
        // Gone again: the clock starts anew with the next one.
        t.flow.leave(1);
        t.run(10_000);
        assert_eq!((t.flow.phase, t.flow.info().end_ms), (Phase::Lobby, None));
        t.flow.join(2);
        t.flow.ready(2, false);
        t.run(30_000);
        assert_eq!(t.flow.phase, Phase::Lobby, "who lacks the track does not count");
        t.flow.ready(2, true);
        t.run(14_900);
        assert_eq!(t.flow.phase, Phase::Lobby);
        t.run(200);
        assert_ne!(t.flow.phase, Phase::Lobby);
    }

    #[test]
    fn a_race_nobody_finishes_can_have_an_end() {
        for (longest_ms, ends) in [(0, false), (120_000, true)] {
            let mut t = Session::new(Mode::Cup, 2, false);
            t.flow.settings.longest_ms = longest_ms;
            t.flow.release();
            t.start(2);
            t.run(110_000);
            assert_eq!(t.flow.phase, Phase::Race);
            t.run(20_000);
            assert_eq!(t.flow.phase == Phase::Results, ends);
        }
        // Early enough, the first one in still sets the usual end.
        let mut t = Session::new(Mode::Cup, 2, false);
        t.flow.settings.longest_ms = 120_000;
        t.flow.release();
        t.start(2);
        assert!(t.finish(0, 1, 30_000));
        t.run(100);
        assert!(t.flow.info().end_ms.is_some_and(|e| e < t.flow.go_ms + 120_000));
    }

    #[test]
    fn a_cup_that_needs_one_player_is_driven_alone_and_takes_in_who_comes() {
        let mut t = Session::new(Mode::Cup, 1, false);
        t.flow.settings.auto_start = AutoStart { players: 1, after_ms: 15_000, ready: 0 };
        t.run(16_000);
        let mut races = 0;
        while t.flow.phase != Phase::MatchOver {
            if races == 1 {
                t.flow.join(1);
            }
            (0..=u8::from(races > 0)).for_each(|p| t.flow.ready(p, true));
            t.until(Phase::Race);
            assert_eq!(t.flow.starters().len(), if races > 0 { 2 } else { 1 });
            t.run(1000);
            t.flow.end_race(t.now);
            t.until(Phase::Results);
            t.run(20_000);
            races += 1;
            assert!(races <= t.flow.settings.races, "{:?}", t.flow.phase);
            if t.flow.phase != Phase::MatchOver {
                t.flow.start_track(TRACK, false, t.now);
                t.run(10);
            }
        }
        assert_eq!(races, t.flow.settings.races);
    }

    #[test]
    fn once_enough_have_loaded_the_rest_is_not_waited_for_long() {
        // How many a game needs, when the second one is ready, when it starts.
        for (players, second, starts) in [(2, 1000, 21_000), (2, 30_000, 50_000), (0, 1000, 60_000), (4, 1000, 60_000)] {
            let mut t = Session::new(Mode::Cup, 4, false);
            t.flow.settings.auto_start = AutoStart { players, after_ms: 1, ready: 0 };
            t.flow.release();
            t.run(10);
            let since = t.now;
            t.flow.ready(0, true);
            t.run(second);
            t.flow.ready(1, true);
            t.until(Phase::Countdown);
            assert!((t.now - since).abs_diff(starts) < 200, "{players} {second}: {} ms", t.now - since);
            assert!(t.flow.is_racing(0) && t.flow.is_racing(1) && !t.flow.is_racing(2));
            // A slow computer: a little too late here, in time for the next one.
            t.flow.ready(2, true);
            t.until(Phase::Race);
            t.run(1000);
            t.flow.end_race(t.now);
            t.until(Phase::Results);
            t.run(20_000);
            t.flow.start_track(TRACK, false, t.now);
            t.run(10);
            (0..2).for_each(|p| t.flow.ready(p, true));
            t.run(15_000);
            assert_eq!(t.flow.phase, Phase::Loading);
            t.flow.ready(2, true);
            t.until(Phase::Countdown);
            assert_eq!(t.flow.starters().len(), 3);
        }
    }

    #[test]
    fn a_round_gives_points_and_the_next_one_starts() {
        let mut t = Session::new(Mode::Rounds, 3, false);
        t.start(3);
        assert_eq!(t.log.iter().filter(|e| matches!(e, FlowEvent::Go { .. })).count(), 3);
        assert!(t.finish(1, 1, 30_000));
        assert!(t.finish(0, 1, 31_000));
        t.flow.give_up(2, 1);
        t.until(Phase::Results);
        assert_eq!(t.flow.standings(), [1, 0, 2]);
        assert_eq!([0, 1, 2].map(|p| t.flow.score(p).unwrap().points), [6, 10, 0]);
        t.until(Phase::Countdown);
        assert_eq!(t.flow.round, 2);
        assert_eq!(t.flow.score(0).unwrap().last_ms, None);
    }

    #[test]
    fn a_cup_adds_its_points_over_the_tracks_and_turns_the_start_order() {
        let mut t = Session::new(Mode::Cup, 3, false);
        t.flow.settings.races = 2;
        t.flow.settings.points[..4].copy_from_slice(&[9, 7, 5, 0]);
        t.run(60_000);
        assert_eq!(t.flow.phase, Phase::Lobby, "nobody has started it");
        t.flow.release();
        t.start(3);
        assert_eq!(t.flow.starters(), [0, 1, 2]);
        assert!(t.log.contains(&FlowEvent::Go { player: 2, go_ms: t.flow.go_ms, place: Some((2, 3)) }));
        assert!(t.finish(1, 1, 30_000) && t.finish(0, 1, 30_500) && t.finish(2, 1, 31_000));
        t.until(Phase::Results);
        // Comes during the cup: watches, then starts behind everybody.
        t.flow.join(3);
        t.run(RESULT_MS + 100);
        assert_eq!(t.log.iter().filter(|e| **e == FlowEvent::NextTrack).count(), 1);
        t.flow.start_track(TRACK, false, t.now);
        t.start(4);
        assert_eq!((t.flow.round, t.flow.starters()), (2, vec![2, 0, 1, 3]));
        assert_eq!([0, 1, 2, 3].map(|p| t.flow.score(p).unwrap().points), [7, 9, 5, 0]);
        assert!(t.finish(0, 2, 30_000) && t.finish(3, 2, 30_100) && t.finish(1, 2, 30_200) && t.finish(2, 2, 30_300));
        t.until(Phase::Results);
        assert_eq!(t.flow.results().len(), 2);
        t.run(RESULT_MS + 100);
        assert_eq!((t.flow.phase, t.flow.standings()), (Phase::MatchOver, vec![0, 1, 3, 2]));
        t.run(60_000);
        t.flow.start_track(TRACK, false, t.now);
        assert_eq!((t.flow.phase, t.flow.round, t.flow.score(0).unwrap().points), (Phase::Lobby, 0, 0));
        t.run(60_000);
        assert_eq!(t.flow.phase, Phase::Lobby, "the next cup is started again");
    }

    #[test]
    fn a_lobby_starts_with_enough_ready_players_or_by_the_clock() {
        let mut t = Session::new(Mode::Cup, 3, false);
        t.flow.settings.auto_start.ready = 2;
        assert!(t.flow.mark(0, true) && !t.flow.mark(0, true));
        t.run(5000);
        assert_eq!(t.flow.phase, Phase::Lobby);
        t.flow.mark(2, true);
        t.run(50);
        assert_eq!(t.flow.phase, Phase::Loading);
        let mut t = Session::new(Mode::Coop, 1, false);
        t.flow.settings.auto_start.after_ms = 20_000;
        t.run(19_000);
        assert!(t.flow.phase == Phase::Lobby && t.flow.end_ms.is_some());
        t.run(1100);
        assert_eq!(t.flow.phase, Phase::Loading);
    }

    #[test]
    fn a_team_is_done_when_the_last_one_is() {
        let mut t = Session::new(Mode::Coop, 2, false);
        t.flow.release();
        t.start(2);
        assert!(t.finish(0, 1, 30_000));
        t.run(300_000);
        assert_eq!(t.flow.phase, Phase::Race, "waits as long as it takes");
        assert!(t.finish(1, 1, 400_000));
        t.until(Phase::Results);
        assert_eq!(t.flow.results()[0].team_ms, Some(400_000));
        t.run(RESULT_MS + 100);
        assert_eq!(t.log.last(), Some(&FlowEvent::NextTrack));
        t.flow.start_track(TRACK, false, t.now);
        t.run(20);
        assert_eq!(t.flow.phase, Phase::Loading, "on without a lobby");
    }

    #[test]
    fn only_so_many_race_as_there_are_places() {
        let mut t = Session::new(Mode::Cup, 20, false);
        t.flow.release();
        t.start(20);
        assert_eq!(t.flow.starters().len(), MAX_RACERS);
        assert!(!t.flow.is_racing(19));
        assert!(t.flow.end_race(t.now) && t.flow.phase == Phase::Results);
    }

    #[test]
    fn the_first_finish_sets_the_end_of_the_round() {
        let mut t = Session::new(Mode::Rounds, 2, false);
        t.start(2);
        assert_eq!(t.flow.end_ms, None);
        assert!(t.finish(0, 1, 30_000));
        t.run(10);
        assert_eq!(t.flow.end_ms, Some(t.flow.go_ms + 75_000), "from the author time on");
        t.until(Phase::Results);
        assert_eq!(t.flow.score(1).unwrap().points, 0);
        let mut t = Session::new(Mode::Rounds, 2, false);
        t.start(2);
        assert!(t.finish(0, 1, 70_000));
        t.run(10);
        assert_eq!(t.flow.end_ms, Some(t.flow.go_ms + 85_000), "or from a later finish");
    }

    #[test]
    fn a_time_nobody_can_drive_takes_nothing_from_the_others() {
        for (author_time_ms, wrong, end) in [(60_000, 29_990, 75_000), (0, 990, NO_AUTHOR_MS + 5000)] {
            let track = TrackInfo { author_time_ms, ..TRACK };
            let mut t = Session::new(Mode::Cup, 3, false);
            t.flow = Flow::new(FlowSettings { mode: Mode::Cup, ..Default::default() }, track, false);
            (0..3).for_each(|p| t.flow.join(p));
            t.flow.release();
            t.start(3);
            assert!(!t.finish(0, 1, wrong));
            t.run(10);
            assert_eq!(t.flow.end_ms, None, "it counts for nothing");
            // One that could be true does not leave the others less time either.
            assert!(t.finish(1, 1, 31_000));
            t.run(10);
            assert_eq!(t.flow.end_ms, Some(t.flow.go_ms + u64::from(end)));
            assert!(t.finish(2, 1, 64_000));
        }
        let laps = TrackInfo { is_lap_race: true, nb_laps: 3, author_time_ms: 60_000 };
        for (laps_set, author) in [(None, 60_000), (Some(6), 120_000), (Some(1), 20_000)] {
            assert_eq!(author_ms(&FlowSettings { mode: Mode::Cup, laps: laps_set, ..Default::default() }, &laps), Some(author));
        }
    }

    #[test]
    fn the_match_ends_at_the_points_limit_and_asks_for_a_track() {
        let mut t = Session::new(Mode::Rounds, 2, false);
        t.flow.settings.rules.rounds_points_limit = 20;
        for round in 1..=2 {
            t.start(2);
            assert!(t.finish(0, round, 30_000) && t.finish(1, round, 30_500));
            t.until(Phase::Results);
            t.run(5010);
        }
        assert_eq!(t.flow.phase, Phase::MatchOver);
        t.run(60_000);
        assert_eq!(t.log.iter().filter(|e| **e == FlowEvent::NextTrack).count(), 1);
        t.flow.start_track(TRACK, false, t.now);
        assert_eq!((t.flow.phase, t.flow.score(0).unwrap().points), (Phase::Loading, 0));
    }

    #[test]
    fn time_attack_takes_the_best_time_until_the_limit() {
        let mut t = Session::new(Mode::TimeAttack, 2, false);
        t.start(1);
        assert!(t.finish(0, 1, 40_000));
        for (run, time) in [(2, 35_000), (3, 38_000)] {
            t.flow.run_started(0, run, t.now + 2500, t.now);
            assert!(t.finish(0, run, time));
        }
        assert_eq!(t.flow.score(0).unwrap().best_ms, Some(35_000));
        // The second player loaded longer and starts at once.
        t.flow.ready(1, true);
        t.run(20);
        assert!(matches!(t.log.last(), Some(FlowEvent::Go { player: 1, .. })));
        // A run over the end of the match does not count.
        let left = t.flow.end_ms.unwrap() - t.now;
        t.run(left - 5000);
        t.flow.run_started(0, 9, t.now, t.now);
        t.run(5900);
        assert!(!t.flow.finished(0, 9, 5900, t.now));
        t.until(Phase::MatchOver);
    }

    #[test]
    fn impossible_finishes_are_refused() {
        let mut t = Session::new(Mode::TimeAttack, 1, false);
        t.start(1);
        t.run(10_000);
        assert!(!t.flow.finished(0, 1, 30_000, t.now), "before it can have happened");
        assert!(!t.flow.finished(0, 7, 10_000, t.now), "another run");
        assert!(!t.flow.finished(0, 1, 500, t.now), "too fast for any track");
        t.run(30_000);
        assert!(!t.flow.finished(0, 1, 30_000, t.now), "ten seconds late: slowed down");
        t.run(30_000);
        t.flow.run_started(0, 2, t.now - 60_000, t.now);
        assert!(!t.flow.finished(0, 2, 60_000, t.now), "start announced afterwards");
        assert!(!t.flow.finished(5, 1, 30_000, t.now), "nobody");
    }

    #[test]
    fn no_number_of_a_client_breaks_the_arithmetic() {
        for mode in [Mode::TimeAttack, Mode::Rounds, Mode::Cup, Mode::Coop] {
            let mut t = Session::new(mode, 2, false);
            t.flow.release();
            t.start(2);
            for start in [0, 1, t.now, (1 << 40) - 1, u64::MAX - 1, u64::MAX] {
                for run in [0, 1, u16::MAX] {
                    t.flow.run_started(0, run, start, t.now);
                    for time in [0, 1, u32::MAX - 1, u32::MAX] {
                        assert!(!t.flow.finished(0, run, time, t.now), "{mode:?} {start} {run} {time}");
                    }
                }
                t.flow.give_up(0, u16::MAX);
                t.run(100);
            }
        }
    }

    #[test]
    fn time_offline_is_no_slow_motion() {
        let mut t = Session::new(Mode::TimeAttack, 2, false);
        t.start(2);
        t.run(5000);
        t.flow.set_online(0, false, t.now);
        t.run(45_000);
        t.flow.set_online(0, true, t.now);
        assert!(t.flow.finished(0, 1, 30_000, t.now));
    }

    #[test]
    fn a_wrong_time_is_taken_back() {
        let mut t = Session::new(Mode::TimeAttack, 1, true);
        t.start(1);
        assert!(t.finish(0, 1, 40_000));
        t.flow.checked(0, 1, Some(true));
        assert!(t.flow.score(0).unwrap().verified);
        t.flow.run_started(0, 2, t.now, t.now);
        assert!(t.finish(0, 2, 30_000));
        assert_eq!(t.flow.score(0).unwrap().best_ms, Some(30_000));
        t.flow.checked(0, 2, Some(false));
        let s = t.flow.score(0).unwrap();
        assert_eq!((s.best_ms, s.verified), (Some(40_000), true));
        assert!(t.flow.take_events().contains(&FlowEvent::Rejected { player: 0, time_ms: 30_000 }));
    }

    #[test]
    fn a_time_without_proof_goes_after_a_minute() {
        let mut t = Session::new(Mode::TimeAttack, 1, true);
        t.start(1);
        assert!(t.finish(0, 1, 40_000));
        t.run(59_000);
        assert_eq!(t.flow.score(0).unwrap().best_ms, Some(40_000));
        t.run(2000);
        assert_eq!(t.flow.score(0).unwrap().best_ms, None);
    }

    #[test]
    fn a_round_waits_for_the_check_but_not_forever() {
        let mut t = Session::new(Mode::Rounds, 2, true);
        t.start(2);
        assert!(t.finish(0, 1, 30_000) && t.finish(1, 1, 30_500));
        t.run(3000);
        assert_eq!(t.flow.phase, Phase::Race);
        t.flow.checked(0, 1, Some(false));
        t.run(3000);
        assert_eq!(t.flow.phase, Phase::Race);
        t.run(5000);
        assert_eq!(t.flow.phase, Phase::Results);
        assert_eq!([0, 1].map(|p| t.flow.score(p).unwrap().points), [0, 10]);
    }

    #[test]
    fn players_who_vanish_do_not_hold_the_others() {
        let mut t = Session::new(Mode::Rounds, 3, false);
        t.flow.ready(2, false);
        t.start(2);
        t.flow.set_online(1, false, t.now);
        assert!(t.finish(0, 1, 30_000));
        t.run(20);
        assert_eq!(t.flow.phase, Phase::Results);
        t.flow.set_online(0, false, t.now);
        t.flow.set_online(2, false, t.now);
        t.run(20);
        assert_eq!(t.flow.phase, Phase::Lobby);
    }
}
