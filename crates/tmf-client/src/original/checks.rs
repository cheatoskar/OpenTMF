//! The program without mods stays the game, whatever settings, tracks and folders of the other one it finds.

use std::path::Path;

use tmf_modes::options::RaceModes;
use tmf_mp::game::Play;
use tmf_ui::Settings;

use crate::{course, experiment, modes, plugin_card, split_mode, workshop_page};

/// Settings in which the program with mods has switched on all it can.
pub fn everything_on() -> Settings {
    let mut s = Settings::default();
    tmf_ui::addons::ALL.iter().for_each(|a| s.addons.set(a.id, true));
    s.race_modes.solo = RaceModes { modes: vec!["items".into(), "portal".into()], ..Default::default() };
    s.race_modes.split = s.race_modes.solo.clone();
    s.graphics.improved_look = true;
    s
}

#[test]
fn no_setting_and_no_track_turns_a_mode_on() {
    let s = everything_on();
    let track = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("OpenTMF-Moving-Parts.Challenge.Gbx");
    assert!(track.is_file());
    course::watch(&track.to_string_lossy());
    for play in Play::ALL {
        experiment::begin_race(&s.addons, &["machines", "items"], &s.race_modes.solo, play);
        assert!(!experiment::any() && experiment::options().is_default());
        assert!(tmf_modes::catalog::MODES.iter().all(|m| !experiment::on(m.name)));
    }
    for a in [&s.addons, &Default::default()] {
        assert!(experiment::choices(a).is_empty() && !experiment::asks_alone(a));
        assert!(tmf_ui::addons::ALL.iter().flat_map(|a| a.modes).all(|m| !experiment::unlocks(a, m)));
    }
    assert_eq!(experiment::of_track(Some(&track)), Default::default());
    assert!(!course::brings_modes(&track) && course::file_counts(&track), "driven as the track the game sees, and its times count");
    assert_eq!(*course::current(), Default::default());
    assert!(modes::registry::ALL.is_empty() && modes::registry::running().next().is_none());
    assert!(!modes::portal::on() && !modes::collision::on());
}

#[test]
fn split_screen_offers_the_modes_of_the_game() {
    use split_mode::Mode;
    let mut m = Mode::TimeAttack;
    let mut offered = Vec::new();
    for _ in 0..4 {
        offered.push(m);
        m = m.next();
    }
    assert_eq!(offered, [Mode::TimeAttack, Mode::Rounds, Mode::Laps, Mode::TimeAttack]);
    assert_eq!(Mode::from_word("cup"), None);
}

/// What is typed on the command line for the mods has no effect and is not named in the help.
#[test]
fn the_help_says_nothing_of_mods() {
    let help = crate::args::USAGE;
    for w in ["safe-mode", "shader-pack", "improved", "track-service", "coop"] {
        assert!(!help.contains(w), "{w}");
    }
}

#[test]
fn no_card_leads_to_plugins_or_the_workshop() {
    assert_eq!((workshop_page::CARD, plugin_card::ID), ("-", "-"));
    assert!(!plugin_card::enabled());
}
