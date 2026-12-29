//! What is played: a [`Game`] is a session type, a set of modes, the conditions and the tracks. The settings of the
//! server ([`crate::admin::Settings`]) are the frame; inside it the game is chosen in the lobby.
//!
//! Session type and modes are independent of each other. What does not go together says [`clash`], for servers, split
//! screen and driving alone; what a server refuses says [`obstacle`].

use crate::admin::MAX_RACES;
use crate::cup::{PointRule, Points};
use crate::flow::{GridOrder, Mode};
use crate::{MAX_PLAYERS, MAX_RACERS};
use serde::{Deserialize, Serialize};
use tmf_modes::catalog::MODES;
use tmf_modes::items::ItemSet;
use tmf_modes::objects::Course;
use tmf_modes::options::Options;

pub const MAX_PRESETS: usize = 64;
pub const MAX_PROPOSALS: usize = 8;
const MAX_PRESET_NAME: usize = 48;
const MAX_ITEM_WORDS: usize = 256;

/// One line for each mode of a network game: its name, which is also the key in the settings. On the network and in the list
/// of servers a mode is the bit of its place here, so a new one goes to the end, with
/// `#[serde(skip_serializing_if = "is_off")]`: versions before it know no such field.
macro_rules! modes {
    ($($(#[$note:meta])* $mode:ident,)+) => {
        /// Additions that can be switched on for a game, or allowed by a server.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        pub struct Modes {
            $($(#[$note])* pub $mode: bool,)+
        }

        const COUNT: usize = [$(stringify!($mode)),+].len();

        impl Modes {
            pub const ALL: Modes = Modes { $($mode: true),+ };
            /// By their names in track files (`tmf_modes::objects::MODES`).
            pub const NAMES: [&str; COUNT] = [$(stringify!($mode)),+];

            fn bits(self) -> [bool; COUNT] {
                [$(self.$mode),+]
            }

            fn of([$($mode),+]: [bool; COUNT]) -> Modes {
                Modes { $($mode),+ }
            }

            pub fn get_mut(&mut self, name: &str) -> Option<&mut bool> {
                $(if name == stringify!($mode) {
                    return Some(&mut self.$mode);
                })+
                None
            }
        }
    };
}

modes! {
    /// Item boxes, or items at checkpoints on a track without boxes.
    items,
    /// Cars touch each other.
    collision,
    /// Portals of the track, and portals the players place.
    portal,
    /// Plates, gates and joins of the track.
    coop,
    /// Two teams and a ball on the pitch of the track.
    #[serde(skip_serializing_if = "is_off")]
    football,
    /// Switches, moving gates and lifts of the track.
    #[serde(skip_serializing_if = "is_off")]
    machines,
}

fn is_off(b: &bool) -> bool {
    !b
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    while i < a.len() && i < b.len() && a[i] == b[i] {
        i += 1;
    }
    i == a.len() && i == b.len()
}

impl Modes {
    /// Unknown to version 0.4: all but its four.
    pub const NEW: Modes = {
        let mut m = Modes::ALL;
        (m.items, m.collision, m.portal, m.coop) = (false, false, false, false);
        m
    };
    /// Those that can be chosen for a game (`tmf_modes::catalog::MODES`). Moving parts come with a track or not at all.
    pub const CHOICES: [&str; MODES.len()] = {
        let mut out = [""; MODES.len()];
        let (mut n, mut i) = (0, 0);
        while i < COUNT {
            let mut j = 0;
            while j < MODES.len() {
                if same(MODES[j].name, Modes::NAMES[i]) {
                    out[n] = Modes::NAMES[i];
                    n += 1;
                }
                j += 1;
            }
            i += 1;
        }
        out
    };

    pub fn names(self) -> impl Iterator<Item = &'static str> {
        Modes::NAMES.into_iter().zip(self.bits()).filter(|(_, on)| *on).map(|(n, _)| n)
    }

    /// `Err`: the first unknown name.
    pub fn named<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<Modes, String> {
        names.into_iter().try_fold(Modes::default(), |m, n| {
            let one = Modes::NAMES.map(|x| x == n);
            if one.contains(&true) { Ok(m.and(Modes::of(one))) } else { Err(n.to_string()) }
        })
    }

    pub fn has(self, name: &str) -> bool {
        self.names().any(|n| n == name)
    }

    /// With what runs along in the race without being named: cars that play football hit each other.
    pub fn with_brought(self) -> Modes {
        Modes { collision: self.collision || self.football, ..self }
    }

    /// What a track cannot do without.
    pub fn needed(course: &Course) -> Modes {
        let named = |n: &str| course.modes().any(|m| m == n);
        Modes::of(Modes::NAMES.map(named))
    }

    pub fn and(self, o: Modes) -> Modes {
        let (a, b) = (self.bits(), o.bits());
        Modes::of(std::array::from_fn(|i| a[i] || b[i]))
    }

    pub fn without(self, o: Modes) -> Modes {
        let (a, b) = (self.bits(), o.bits());
        Modes::of(std::array::from_fn(|i| a[i] && !b[i]))
    }

    pub fn is_empty(&self) -> bool {
        *self == Modes::default()
    }
}

/// Session types a server offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sessions {
    pub timeattack: bool,
    pub rounds: bool,
    pub cup: bool,
    pub coop: bool,
}

impl Default for Sessions {
    fn default() -> Self {
        Sessions { timeattack: true, rounds: true, cup: true, coop: true }
    }
}

impl Sessions {
    pub fn has(self, m: Mode) -> bool {
        match m {
            Mode::TimeAttack => self.timeattack,
            Mode::Rounds => self.rounds,
            Mode::Cup => self.cup,
            Mode::Coop => self.coop,
        }
    }
}

/// Where the tracks of a game come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pick {
    /// The server's list, on from where it was.
    #[default]
    InTurn,
    /// Drawn from the server's list, none twice before all were played.
    Random,
    /// [`Game::tracks`], from the first one on.
    Listed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Game {
    /// "timeattack", "rounds", "cup" or "coop".
    pub session: Mode,
    /// What a track needs is always added.
    pub modes: Modes,
    /// Words of `tmf_modes::items::ItemSet`, with spaces between them; `None` = the usual ones, see `ItemOptions::on_track`.
    pub items: Option<String>,
    /// How the modes play. The list of items stands in `items`, see [`Game::race_options`].
    #[serde(skip_serializing_if = "Options::is_default")]
    pub options: Options,
    pub pick: Pick,
    /// Checksums ([`crate::admin::TrackRow::sha256`]) in the order to play, for [`Pick::Listed`].
    pub tracks: Vec<String>,
    /// Tracks of the game: the races of a cup.
    pub races: u8,
    /// Laps instead of the track's own.
    pub laps: Option<u32>,
    /// Time attack, per track.
    pub time_limit_minutes: u32,
    /// Rounds: points that end the track, 0 = no end.
    pub points_limit: u32,
    /// Points by place in a cup; empty = [`PointRule::Auto`].
    pub points: Vec<u16>,
    /// Who starts where in a cup.
    pub start_order: GridOrder,
}

impl Default for Game {
    fn default() -> Self {
        Game {
            session: Mode::TimeAttack,
            modes: Modes::default(),
            items: None,
            options: Options::default(),
            pick: Pick::InTurn,
            tracks: Vec::new(),
            races: 4,
            laps: None,
            time_limit_minutes: 5,
            points_limit: 50,
            points: Vec::new(),
            start_order: GridOrder::default(),
        }
    }
}

impl Game {
    /// The first value out of its limits, for display.
    pub fn check(&self) -> Result<(), String> {
        let range = |name: &str, v: usize, lo: usize, hi: usize| if (lo..=hi).contains(&v) { Ok(()) } else { Err(format!("{name}: {v} is not between {lo} and {hi}")) };
        range("races", usize::from(self.races), 1, usize::from(MAX_RACES))?;
        range("laps", self.laps.unwrap_or(1) as usize, 1, 100)?;
        range("time_limit_minutes", self.time_limit_minutes as usize, 1, 1440)?;
        range("points_limit", self.points_limit as usize, 0, 100_000)?;
        range("points", self.points.len(), 0, MAX_RACERS)?;
        range("tracks", self.tracks.len(), usize::from(self.pick == Pick::Listed), usize::from(MAX_RACES))?;
        if self.tracks.iter().any(|t| t.len() != 64 || !t.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err("tracks: not a checksum".into());
        }
        self.item_set().map_err(|e| format!("items: {e}"))?;
        if self.options.clone().cleaned() != self.options {
            return Err("options: a value is out of its limits".into());
        }
        Ok(())
    }

    /// Everything a race is played with, the list of items included.
    pub fn race_options(&self) -> Options {
        let mut o = self.options.clone();
        if self.items.is_some() {
            o.items.allowed.clone_from(&self.items);
        }
        o.cleaned()
    }

    /// The other way round.
    pub fn set_race_options(&mut self, o: &Options) {
        self.options = o.clone().cleaned();
        self.items = self.options.items.allowed.take();
    }

    pub fn item_set(&self) -> Result<ItemSet, String> {
        match &self.items {
            Some(words) if words.len() > MAX_ITEM_WORDS => Err("too long".into()),
            Some(words) => ItemSet::parse(words),
            None => Ok(self.options.items.item_set()),
        }
    }

    pub fn point_table(&self) -> Points {
        if self.points.is_empty() { PointRule::Auto.table(self.modes.items) } else { std::array::from_fn(|i| self.points.get(i).copied().unwrap_or(0)) }
    }
}

/// How a race is driven, on a server or at one computer. A race of [`Play::Race`] has one start for everybody and no
/// points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Play {
    Alone,
    TimeAttack,
    Rounds,
    Laps,
    Cup,
    Coop,
    Race,
}

impl Play {
    pub const ALL: [Play; 7] = [Play::Alone, Play::TimeAttack, Play::Rounds, Play::Laps, Play::Cup, Play::Coop, Play::Race];
}

impl From<Mode> for Play {
    fn from(m: Mode) -> Play {
        match m {
            Mode::TimeAttack => Play::TimeAttack,
            Mode::Rounds => Play::Rounds,
            Mode::Cup => Play::Cup,
            Mode::Coop => Play::Coop,
        }
    }
}

/// Why a mode makes no sense in a [`Play`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
    /// It is about other cars.
    NeedsOthers,
    /// Its gates open for several cars at once, and everybody starts at another time.
    NotTogether,
    /// Its ways open only with the help of those who race for the points.
    NotForPoints,
}

/// The one place that says which mode goes with what. `None`: it does.
pub fn clash(play: Play, mode: &str) -> Option<Clash> {
    let m = tmf_modes::catalog::info(mode)?;
    match play {
        Play::Alone if m.needs_others => Some(Clash::NeedsOthers),
        Play::TimeAttack if m.needs_help => Some(Clash::NotTogether),
        Play::Rounds | Play::Cup if m.needs_help => Some(Clash::NotForPoints),
        _ => None,
    }
}

/// Why a game cannot be played, or a track not in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum Obstacle {
    /// The server does not offer this session type.
    Session,
    /// The server does not allow a mode that was chosen or that the track needs.
    Mode { mode: String },
    /// Tracks made of a 3D model are not allowed here.
    Model,
    /// The track needs something this version cannot do over the network.
    Unsupported { mode: String },
    /// Gates that several cars open together, in a session where everybody starts at another time.
    NotTogether,
    /// Those gates, in a session with points.
    NotForPoints,
}

impl Obstacle {
    /// English; a page has its own words.
    pub fn text(&self) -> String {
        match self {
            Obstacle::Session => "this server does not offer the session type".into(),
            Obstacle::Mode { mode } => format!("'{mode}' is not allowed on this server"),
            Obstacle::Model => "3D model tracks are not allowed on this server".into(),
            Obstacle::Unsupported { mode } => format!("'{mode}' is not possible over the network yet"),
            Obstacle::NotTogether => "gates that need several cars at once do not go with time attack, where everybody starts at another time".into(),
            Obstacle::NotForPoints => "gates that need several cars at once do not go with points against each other".into(),
        }
    }
}

/// What a server allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub sessions: Sessions,
    pub modes: Modes,
    pub track3d: bool,
}

/// What a game asks of a track, as far as it matters here.
#[derive(Clone, Copy, Debug, Default)]
pub struct Needs<'a> {
    /// `None`: the question is about the game without a track.
    pub course: Option<&'a Course>,
    pub model: bool,
}

/// Whether a server can play it: what it allows, and [`clash`]. `None`: yes.
pub fn obstacle(frame: &Frame, session: Mode, chosen: Modes, track: Needs) -> Option<Obstacle> {
    if !frame.sessions.has(session) {
        return Some(Obstacle::Session);
    }
    if track.model && !frame.track3d {
        return Some(Obstacle::Model);
    }
    // The view from the driver's seat is everybody's own business; fire and water has no way over the network yet.
    if track.course.is_some_and(|c| c.modes().any(|m| m == "firewater")) {
        return Some(Obstacle::Unsupported { mode: "firewater".into() });
    }
    let modes = chosen.and(track.course.map(Modes::needed).unwrap_or_default());
    match modes.names().find_map(|m| clash(session.into(), m)) {
        Some(Clash::NotForPoints) => return Some(Obstacle::NotForPoints),
        Some(Clash::NotTogether) => return Some(Obstacle::NotTogether),
        Some(Clash::NeedsOthers) | None => {}
    }
    modes.without(frame.modes).names().next().map(|m| Obstacle::Mode { mode: m.into() })
}

/// A named game, in the lobby, the launcher and on the web page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    /// Of the built-in ones the key for a translation, see [`presets`].
    pub name: String,
    #[serde(default)]
    pub game: Game,
}

impl Preset {
    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.len() > MAX_PRESET_NAME || self.name.chars().any(char::is_control) {
            return Err(format!("name: 1 to {MAX_PRESET_NAME} bytes"));
        }
        self.game.check()
    }
}

/// The built-in ones, always there.
pub fn presets() -> Vec<Preset> {
    let of = |name: &str, session, modes| Preset { name: name.into(), game: Game { session, modes, ..Default::default() } };
    let m = |items, collision, portal, coop| Modes { items, collision, portal, coop, ..Modes::default() };
    vec![
        of("Kart Cup", Mode::Cup, m(true, true, false, false)),
        of("Kart Cup without collisions", Mode::Cup, m(true, false, false, false)),
        of("Cup with collisions", Mode::Cup, m(false, true, false, false)),
        of("Kart and Portals", Mode::Cup, m(true, true, true, false)),
        of("Portal Race", Mode::Cup, m(false, false, true, false)),
        of("Portal Co-op", Mode::Coop, m(false, true, true, true)),
        of("Car Football", Mode::TimeAttack, Modes { football: true, ..Modes::default() }),
        of("Time Attack", Mode::TimeAttack, Modes::default()),
        of("Rounds", Mode::Rounds, Modes::default()),
    ]
}

/// Who says what is played next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// The owner and admins.
    #[default]
    Host,
    /// Everybody proposes and votes; most votes win, a draw is drawn by lot.
    Vote,
    /// Always the server's game, on through its tracks.
    Rotation,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    /// Player who made it.
    pub by: u8,
    pub game: Game,
    /// Players for it.
    pub votes: Vec<u8>,
}

/// What everybody in the lobby sees; sent whole with every change.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lobby {
    /// Is played next.
    pub game: Game,
    /// Checksums of the tracks of that game, as far as they are drawn.
    pub plan: Vec<String>,
    /// How many of them are over.
    pub played: u8,
    pub choice: Choice,
    pub proposals: Vec<Proposal>,
    /// Session time at which the vote is counted.
    pub vote_ends_ms: Option<u64>,
    /// Players who are ready.
    pub ready: Vec<u8>,
    /// Starts by itself with so many ready ones; 0 = not that way.
    pub ready_needed: u8,
}

/// The winner of a vote; nobody has to vote. `lot`: any number.
pub fn count(proposals: &[Proposal], lot: u64) -> Option<usize> {
    let most = proposals.iter().map(|p| p.votes.len()).max()?;
    let best: Vec<usize> = (0..proposals.len()).filter(|i| proposals[*i].votes.len() == most).collect();
    Some(best[(lot % best.len() as u64) as usize])
}

/// One vote per player: the new one replaces the old one. `false`: no such proposal.
pub fn vote(proposals: &mut [Proposal], player: u8, choice: usize) -> bool {
    if choice >= proposals.len() || usize::from(player) >= MAX_PLAYERS {
        return false;
    }
    proposals.iter_mut().for_each(|p| p.votes.retain(|v| *v != player));
    proposals[choice].votes.push(player);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: Frame = Frame { sessions: Sessions { timeattack: true, rounds: true, cup: true, coop: true }, modes: Modes::ALL, track3d: true };
    const SESSIONS: [Mode; 4] = [Mode::TimeAttack, Mode::Rounds, Mode::Cup, Mode::Coop];

    fn course(text: &str) -> Course {
        Course::parse(&format!("opentmf-mode 2\n{text}")).unwrap()
    }

    #[test]
    fn every_pair_of_play_and_mode() {
        use Clash::*;
        let (yes, alone, start, points) = (None, Some(NeedsOthers), Some(NotTogether), Some(NotForPoints));
        // Alone, time attack, rounds, laps, cup, co-op, race.
        let table = [
            ("items", [yes; 7]),
            ("portal", [yes; 7]),
            ("football", [yes; 7]),
            ("machines", [yes; 7]),
            ("collision", [alone, yes, yes, yes, yes, yes, yes]),
            ("coop", [alone, start, points, yes, points, yes, yes]),
            ("firewater", [alone, start, points, yes, points, yes, yes]),
            ("firstperson", [yes; 7]),
            ("track3d", [yes; 7]),
        ];
        assert!(Modes::NAMES.iter().all(|n| table.iter().any(|(m, _)| m == n)));
        for (mode, row) in table {
            assert_eq!(Play::ALL.map(|p| clash(p, mode)), row, "{mode}");
        }
    }

    #[test]
    fn everything_goes_together_but_gates_only_in_a_coop_session() {
        for session in SESSIONS {
            for bits in 0..1 << Modes::NAMES.len() {
                let modes = Modes::of(std::array::from_fn(|i| bits >> i & 1 == 1));
                let o = obstacle(&OPEN, session, modes, Needs::default());
                let not = match session {
                    Mode::TimeAttack => Some(Obstacle::NotTogether),
                    Mode::Rounds | Mode::Cup => Some(Obstacle::NotForPoints),
                    Mode::Coop => None,
                };
                assert_eq!(o, not.filter(|_| modes.coop), "{session:?} {modes:?}");
            }
        }
    }

    /// Where the ways do not need anybody else, they go with every kind of game.
    #[test]
    fn moving_parts_go_with_every_session() {
        let ask = |text: &str, s| obstacle(&OPEN, s, Modes::default(), Needs { course: Some(&course(text)), model: false });
        for s in SESSIONS {
            assert_eq!(ask("plate 0 0 9 0 8 4 1 hold\ngate 0 0 90 0 8 4 1 slide\nlift 0 0 99 0 9 9 0 5 0 5 on 1", s), None, "{s:?}");
        }
        let two = "plate 0 0 9 0 8 4 1 hold 2\ngate 0 0 90 0 8 4 1 slide";
        assert_eq!((ask(two, Mode::Cup), ask(two, Mode::Coop)), (Some(Obstacle::NotForPoints), None));
        // A program from before them reads what is written when they are off.
        assert!(!serde_json::to_string(&Modes { items: true, ..Modes::default() }).unwrap().contains("machines"));
    }

    #[test]
    fn what_the_track_needs_counts_like_what_was_chosen() {
        let gates = course("gate 0 0 90 0 8 4 1");
        let frame = Frame { modes: Modes { coop: false, ..Modes::ALL }, ..OPEN };
        let ask = |f: &Frame, s, c: &Course, model| obstacle(f, s, Modes::default(), Needs { course: Some(c), model });
        assert_eq!(ask(&OPEN, Mode::Coop, &gates, false), None);
        assert_eq!(ask(&OPEN, Mode::Cup, &gates, false), Some(Obstacle::NotForPoints));
        assert_eq!(ask(&frame, Mode::Coop, &gates, false), Some(Obstacle::Mode { mode: "coop".into() }));
        assert_eq!(ask(&OPEN, Mode::TimeAttack, &gates, false), Some(Obstacle::NotTogether));
        assert_eq!(ask(&Frame { track3d: false, ..OPEN }, Mode::Cup, &course(""), true), Some(Obstacle::Model));
        assert_eq!(ask(&Frame { sessions: Sessions { cup: false, ..OPEN.sessions }, ..OPEN }, Mode::Cup, &course(""), false), Some(Obstacle::Session));
        assert!(matches!(ask(&OPEN, Mode::Cup, &course("needs firewater"), false), Some(Obstacle::Unsupported { .. })));
        assert_eq!(ask(&OPEN, Mode::Cup, &course("needs firstperson"), false), None);
    }

    #[test]
    fn presets_can_be_played_on_an_open_server() {
        for p in presets() {
            assert_eq!(p.check(), Ok(()), "{}", p.name);
            assert_eq!(obstacle(&OPEN, p.game.session, p.game.modes, Needs::default()), None, "{}", p.name);
            let json = serde_json::to_string(&p).unwrap();
            assert_eq!(serde_json::from_str::<Preset>(&json).unwrap(), p);
        }
    }

    #[test]
    fn games_out_of_their_limits_are_refused() {
        let bad: [fn(&mut Game); 6] = [|g| g.items = Some("anvil".into()), |g| g.races = 0, |g| g.pick = Pick::Listed, |g| g.tracks = vec!["../x".into()], |g| g.tracks = vec!["a".repeat(64); 33], |g| g.laps = Some(101)];
        for change in bad {
            let mut g = Game::default();
            change(&mut g);
            assert!(g.check().is_err());
        }
    }

    #[test]
    fn options_go_with_the_game_and_older_games_still_load() {
        let mut g = Game::default();
        assert!(!serde_json::to_string(&g).unwrap().contains("options"));
        let mut o = g.race_options();
        assert!(o.is_default());
        o.items.allow(ItemSet::parse("boost oil").unwrap());
        (o.items.box_seconds, o.portal.distance, o.collision.spin) = (10, 50, 0);
        g.set_race_options(&o);
        assert_eq!((g.items.as_deref(), g.check()), (Some("boost oil"), Ok(())));
        let again: Game = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
        assert_eq!((again.race_options(), &again), (o, &g));
        let old: Game = serde_json::from_str(r#"{"items":"dart"}"#).unwrap();
        assert_eq!(old.race_options().items.item_set(), ItemSet::parse("dart").unwrap());
        g.options.portal.distance = 9999;
        assert!(g.check().is_err());
    }

    #[test]
    fn points_of_ones_own_go_before_those_of_the_items() {
        let mut g = Game { session: Mode::Cup, ..Default::default() };
        assert_eq!(g.point_table()[0], 10);
        g.modes.items = true;
        assert_eq!(g.point_table()[..3], [15, 12, 10]);
        g.points = vec![3, 1];
        assert_eq!(g.point_table()[..3], [3, 1, 0]);
    }

    #[test]
    fn most_votes_win_and_a_draw_is_drawn() {
        let p = |by| Proposal { by, game: Game::default(), votes: Vec::new() };
        let mut all = vec![p(0), p(1), p(2)];
        assert!(vote(&mut all, 0, 0) && vote(&mut all, 1, 1) && vote(&mut all, 2, 1) && !vote(&mut all, 2, 3));
        assert_eq!(count(&all, 7), Some(1));
        assert!(vote(&mut all, 2, 0) && vote(&mut all, 1, 1) && vote(&mut all, 1, 1));
        assert_eq!((all[0].votes.len(), all[1].votes.len()), (2, 1));
        assert!(vote(&mut all, 0, 1) && vote(&mut all, 1, 2) && vote(&mut all, 2, 0));
        assert_eq!((count(&all, 0), count(&all, 1), count(&all, 2)), (Some(0), Some(1), Some(2)));
        assert_eq!(count(&[], 0), None);
    }
}
