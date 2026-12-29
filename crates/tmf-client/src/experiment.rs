//! Which game modes run in the current race (docs/MODI-AUFTRAG.md, `tmf_ui::addons`). A mode is on if
//! - `TMF_EXPERIMENT=<name>,<name>` names it (for tests, in every race), or
//! - the track asks for it, whether or not the player has the add-on, or
//! - the player has the add-on, or it is a part that is always there, and chose the mode for this race; First Person, which
//!   only changes the view, needs no choice.
//!
//! With none of these the client behaves as released.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};

use tmf_modes::catalog;
use tmf_modes::options::{Options, RaceModes};
use tmf_mp::game::{Play, clash};
use tmf_ui::addons::{self, Addons, Kind};

static NAMES: LazyLock<Vec<String>> = LazyLock::new(|| parse(&std::env::var("TMF_EXPERIMENT").unwrap_or_default()));
/// The simulation threads read it every tick.
static NOW: Race = Race { bits: AtomicU32::new(0), track: AtomicU32::new(0) };

/// The modes of the current race, a bit for each of [`all_modes`].
struct Race {
    bits: AtomicU32,
    /// Those of them the track asked for.
    track: AtomicU32,
}

impl Race {
    fn begin(&self, added: &Addons, track: &[&str], chosen: &RaceModes, play: Play) {
        let bits = race_bits(added, track, &picked(added, chosen, play));
        self.bits.store(bits, Ordering::Release);
        self.track.store(track.iter().fold(0, |b, m| b | bit(m)), Ordering::Relaxed);
    }

    fn set_view(&self, mode: &str, on: bool) {
        let b = bit(mode) & !run_bits();
        if on {
            self.bits.fetch_or(b, Ordering::AcqRel);
        } else {
            self.bits.fetch_and(!b, Ordering::AcqRel);
        }
    }

    fn on(&self, mode: &str) -> bool {
        self.bits.load(Ordering::Acquire) & bit(mode) != 0
    }

    fn changes_the_run(&self) -> bool {
        self.bits.load(Ordering::Acquire) & run_bits() != 0
    }
}

/// Read when a race is built, not every tick.
static OPTIONS: LazyLock<Mutex<Options>> = LazyLock::new(Mutex::default);

fn parse(list: &str) -> Vec<String> {
    list.split(',').map(|n| n.trim().to_ascii_lowercase()).filter(|n| !n.is_empty()).collect()
}

/// Every mode with whether it only changes the view.
fn all_modes() -> impl Iterator<Item = (&'static str, bool)> {
    addons::ALL.iter().flat_map(|a| a.modes.iter().map(move |m| (*m, a.kind == Kind::View)))
}

fn bit(mode: &str) -> u32 {
    all_modes().position(|(m, _)| m == mode).map_or(0, |i| 1 << i)
}

/// Bits of the modes that change the run.
fn run_bits() -> u32 {
    all_modes().filter(|(_, view)| !view).fold(0, |b, (m, _)| b | bit(m))
}

fn race_bits<S: AsRef<str>>(added: &Addons, track: &[S], chosen: &[S]) -> u32 {
    let mine = all_modes().filter(|(m, view)| *view && added.unlocks(m)).map(|(m, _)| bit(m));
    let picked = chosen.iter().map(AsRef::as_ref).filter(|m| added.unlocks(m)).map(bit);
    track.iter().map(|m| bit(m.as_ref())).chain(picked).chain(mine).fold(0, |a, b| a | b)
}

/// Before a race is loaded and after the last one is gone: `track` holds the modes the track asks for, `chosen` those
/// the player picked for this race, and the options of both; `play` leaves out what makes no sense in it.
pub fn begin_race<S: AsRef<str>>(added: &Addons, track: &[S], chosen: &RaceModes, play: Play) {
    let track: Vec<&str> = track.iter().map(AsRef::as_ref).collect();
    NOW.begin(added, &track, chosen, play);
    *lock_options() = chosen.options.clone().cleaned();
}

/// The track of the current race asked for this mode, so it cannot be left out.
pub fn of_the_track(mode: &str) -> bool {
    NOW.track.load(Ordering::Relaxed) & bit(mode) != 0
}

/// The modes the track of the current race asked for that change its runs.
pub fn asked() -> Vec<&'static str> {
    let bits = NOW.track.load(Ordering::Relaxed) & run_bits();
    all_modes().map(|(m, _)| m).filter(|m| bits & bit(m) != 0).collect()
}

pub fn changes_runs(mode: &str) -> bool {
    bit(mode) & run_bits() != 0
}

/// Switches a mode that only changes the view, at once; the races to come follow the settings. Others belong to a race from
/// its first tick to its last and are left alone.
pub fn set_view(mode: &str, on: bool) {
    NOW.set_view(mode, on);
}

fn lock_options() -> MutexGuard<'static, Options> {
    OPTIONS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Options of the current race.
pub fn options() -> Options {
    lock_options().clone()
}

/// What changes the run of the current race: all its modes, whoever asked for them, and their options. Goes into a
/// recording; [`begin_race`] with the same names as `track` and the same options brings it back.
pub fn running() -> RaceModes {
    let modes = all_modes().filter(|(m, view)| !view && named(m)).map(|(m, _)| m.to_string()).collect();
    RaceModes { modes, options: options() }
}

/// Modes the track asks for and its `portal` lines. Reads the course of the race about to be loaded ([`crate::course`]).
pub fn of_track(track: Option<&std::path::Path>) -> (Vec<&'static str>, Vec<String>) {
    let course = crate::course::begin(track);
    let model = crate::track3d::chosen().then_some("track3d");
    (course.modes().chain(model).collect(), course.portals().to_vec())
}

/// Modes a player can switch on for a race, each on its own; the first ones of their add-ons.
pub const CHOICES: [&str; catalog::MODES.len()] = {
    let mut names = [""; catalog::MODES.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = catalog::MODES[i].name;
        i += 1;
    }
    names
};

/// Whether the player has what this mode needs.
pub fn unlocks(added: &Addons, mode: &str) -> bool {
    added.unlocks(mode)
}

/// Something of the checklist goes with a race alone, so the player is asked before it.
pub fn asks_alone(added: &Addons) -> bool {
    choices(added).into_iter().any(|m| clash(Play::Alone, m).is_none())
}

/// The checklist with these add-ons. Not everything in it goes with every race, see [`clash`].
pub fn choices(added: &Addons) -> Vec<&'static str> {
    CHOICES.into_iter().filter(|m| added.unlocks(m)).collect()
}

/// What of a choice counts with these add-ons in this race. Fire and water is a setting of co-op.
pub fn picked(added: &Addons, chosen: &RaceModes, play: Play) -> Vec<&'static str> {
    let mut all = choices(added);
    all.retain(|m| chosen.has(m) && clash(play, m).is_none());
    if all.contains(&"coop") && chosen.has("firewater") {
        all.push("firewater");
    }
    all
}

/// The presets every server offers too (`tmf_mp::game::presets`), as far as these add-ons have their modes and
/// they go with this race.
pub fn presets(added: &Addons, play: Play) -> Vec<(String, Vec<&'static str>)> {
    let all = tmf_mp::game::presets().into_iter().map(|p| (p.name, p.game.modes.names().collect::<Vec<_>>()));
    all.filter(|(_, m)| !m.is_empty() && m.iter().all(|m| added.unlocks(m) && clash(play, m).is_none())).collect()
}

/// The preset with exactly these modes.
pub fn preset_of(added: &Addons, play: Play, modes: &[&str]) -> Option<String> {
    let same = |p: &[&str]| p.len() == modes.len() && p.iter().all(|m| modes.contains(m));
    presets(added, play).into_iter().find(|(_, m)| same(m)).map(|(n, _)| n)
}

/// Names of the add-ons of a choice; one with two modes is named once.
pub fn names(modes: &[&'static str]) -> Vec<&'static str> {
    let mut names: Vec<_> = modes.iter().filter_map(|m| addons::of_mode(m)).map(|a| a.name).collect();
    names.dedup();
    names
}

/// The names in one line; `None` for none.
pub fn choice_title(modes: &[&'static str]) -> Option<String> {
    let names = names(modes);
    (!names.is_empty()).then(|| names.join(" + "))
}

pub fn on(name: &str) -> bool {
    named(name) || name == "collision" && named("football")
}

/// Without what another mode brings along (`tmf_mp::game::Modes::with_brought`).
fn named(name: &str) -> bool {
    NAMES.iter().any(|n| n == name) || NOW.on(name)
}

/// A mode runs that changes the run: such runs never count as records, and only `mod_tape` records them.
pub fn any() -> bool {
    !NAMES.is_empty() || NOW.changes_the_run()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [&str; 0] = [];

    fn added(ids: &[&str]) -> Addons {
        Addons { added: ids.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn names_are_split_trimmed_and_lowered() {
        assert_eq!(parse(" Portal, firstperson,,"), ["portal", "firstperson"]);
        assert!(parse("").is_empty());
    }

    #[test]
    fn every_mode_has_a_bit_of_its_own() {
        let all = all_modes().fold(0u32, |a, (m, _)| {
            assert!(bit(m) != 0 && a & bit(m) == 0, "{m}");
            a | bit(m)
        });
        assert_eq!(all.count_ones() as usize, all_modes().count());
        assert_eq!(bit("unknown"), 0);
    }

    #[test]
    fn added_addons_alone_change_no_run() {
        let every = added(&addons::ALL.iter().map(|a| a.id).collect::<Vec<_>>());
        let b = race_bits(&every, &NONE, &NONE);
        assert_eq!(b, bit("firstperson"));
        assert_eq!(b & run_bits(), 0, "records still count");
    }

    #[test]
    fn a_race_keeps_its_modes_until_the_next_one() {
        let all = added(&["portal", "collision", "firstperson"]);
        let none = RaceModes::default();
        let r = Race { bits: AtomicU32::new(0), track: AtomicU32::new(0) };
        r.begin(&all, &NONE, &none, Play::Race);
        assert!(!r.changes_the_run() && r.on("firstperson"), "an ordinary run");
        // Nothing but a new race brings a mode that changes the run, or takes it away.
        r.set_view("portal", true);
        r.set_view("firstperson", false);
        assert!(!r.changes_the_run() && !r.on("portal") && !r.on("firstperson"));

        r.begin(&added(&["portal", "collision"]), &NONE, &chosen(&["portal"]), Play::Race);
        assert!(r.changes_the_run() && r.on("portal") && !r.on("firstperson"), "the view is what the settings say");
        r.set_view("portal", false);
        assert!(r.changes_the_run() && r.on("portal"), "this run counts for no record any more");

        r.begin(&all, &["collision"], &none, Play::Race);
        assert!(r.changes_the_run() && !r.on("portal"));
        assert_eq!(r.track.load(Ordering::Relaxed), bit("collision"));

        r.begin(&all, &NONE, &none, Play::Race);
        r.set_view("firstperson", true);
        assert!(!r.changes_the_run() && !r.on("portal") && r.on("firstperson"), "ordinary again");
        assert_eq!(r.track.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_track_switches_its_modes_on_without_the_addon() {
        let b = race_bits(&added(&[]), &["portal", "unknown"], &[]);
        assert_eq!(b, bit("portal"));
        assert_ne!(b & run_bits(), 0);
        for ids in [&[][..], &["coop"], &["machines"]] {
            assert_eq!(race_bits(&added(ids), &["machines"], &[]), bit("machines"), "{ids:?}");
        }
        assert_eq!(names(&["coop", "firewater", "machines"]), ["Co-op", "Moving Parts"]);
    }

    fn chosen(modes: &[&str]) -> RaceModes {
        RaceModes { modes: modes.iter().map(|m| m.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn every_combination_can_be_ticked() {
        let all = added(&["kart", "portal", "coop", "collision", "football", "firstperson", "track3d"]);
        assert_eq!(choices(&all), CHOICES);
        for bits in 0..1 << CHOICES.len() {
            let some: Vec<&str> = (0..CHOICES.len()).filter(|i| bits >> i & 1 == 1).map(|i| CHOICES[i]).collect();
            assert_eq!(picked(&all, &chosen(&some), Play::Race), some);
            let b = race_bits(&all, &[], &some);
            assert!(some.iter().all(|m| b & bit(m) != 0) && (b & run_bits()).count_ones() as usize == some.len());
        }
        assert_eq!(picked(&all, &chosen(&["firewater", "coop"]), Play::Race), ["coop", "firewater"]);
        assert!(picked(&all, &chosen(&["firewater", "track3d", "later"]), Play::Race).is_empty());
    }

    #[test]
    fn what_was_taken_off_in_the_launcher_does_not_count() {
        let c = chosen(&["items", "portal"]);
        assert_eq!(picked(&added(&["portal"]), &c, Play::Race), ["portal"]);
        assert!(picked(&added(&[]), &c, Play::Race).is_empty());
    }

    #[test]
    fn with_nothing_added_a_race_is_the_original_and_nobody_is_asked() {
        // What a file from before may hold changes nothing.
        for a in [added(&[]), added(&["machines", "track3d", "collision", "firstperson"])] {
            assert!(!asks_alone(&a));
            for play in Play::ALL {
                let r = Race { bits: AtomicU32::new(0), track: AtomicU32::new(0) };
                r.begin(&a, &NONE, &RaceModes::default(), play);
                assert!(!r.changes_the_run(), "{play:?}");
            }
        }
        for id in ["kart", "portal", "football"] {
            assert!(asks_alone(&added(&[id])), "{id}");
        }
    }

    #[test]
    fn collisions_can_be_ticked_without_an_addon() {
        let (none, c) = (added(&[]), chosen(&["collision", "items"]));
        assert_eq!(choices(&none), ["collision"]);
        assert_eq!(picked(&none, &c, Play::Race), ["collision"]);
        assert!(picked(&none, &c, Play::Alone).is_empty(), "alone there is nobody to hit");
        assert_eq!(presets(&none, Play::Cup).into_iter().map(|(n, _)| n).collect::<Vec<_>>(), ["Cup with collisions"]);
    }

    #[test]
    fn what_does_not_go_with_a_race_stays_off_in_it() {
        let all = added(&["kart", "portal", "coop", "collision"]);
        let c = chosen(&["items", "portal", "coop", "firewater", "collision"]);
        for play in Play::ALL {
            let on = picked(&all, &c, play);
            for m in c.modes.iter().map(String::as_str) {
                assert_eq!(on.contains(&m), clash(play, m).is_none(), "{play:?} {m}");
            }
        }
        assert_eq!(picked(&all, &c, Play::Alone), ["items", "portal"]);
        assert_eq!(picked(&all, &c, Play::Cup), ["items", "portal", "collision"]);
    }

    #[test]
    fn presets_need_their_addons_and_are_found_by_their_modes() {
        let a = added(&["kart"]);
        let names: Vec<_> = presets(&a, Play::Cup).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["Kart Cup", "Kart Cup without collisions", "Cup with collisions"]);
        assert_eq!(preset_of(&a, Play::Cup, &["collision", "items"]).as_deref(), Some("Kart Cup"));
        assert_eq!((preset_of(&a, Play::Cup, &[]), preset_of(&a, Play::Cup, &["portal"])), (None, None));
    }

    #[test]
    fn a_choice_needs_the_addon() {
        assert_eq!(race_bits::<&str>(&added(&[]), &[], &[]), 0);
        assert_eq!(race_bits(&added(&["kart"]), &[], &["items", "portal"]), bit("items"));
    }
}
