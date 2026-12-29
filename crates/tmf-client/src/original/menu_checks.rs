//! The menus of the program without mods, built from the installed game.

use super::*;
use crate::original_checks::everything_on;

#[test]
#[ignore = "needs the game's packs"]
fn the_menus_lead_nowhere_near_the_mods() {
    let catalog = Catalog::empty();
    let mut m = tests::started(&catalog);
    m.set_settings(&everything_on());
    let mut seen = 0;
    for frame in ["FrameMain", "FrameEditors", "FrameSoloCampaign", "FrameMultiLocal", "FrameNetworkLan", "FrameNetworkCreate", screens::GAME_FRAME] {
        tests::run(&mut m, &format!("page:{frame}"), &catalog);
        assert_eq!(m.nav.current(), frame);
        let ids: Vec<&str> = m.state.targets.iter().map(|t| t.id.as_str()).collect();
        println!("{frame}: {}", ids.join(" "));
        seen += ids.len();
        for foreign in ["CardWorkshop", "CardPlugins", "EntryNetModels"] {
            assert!(!ids.iter().any(|i| i.contains(foreign)), "{frame}: {ids:?}");
        }
    }
    assert!(seen > 20, "{seen}");
    for seat in [Seat::Keyboard, Seat::Left, Seat::Right, Seat::Pads] {
        assert!(!m.key_rows(&seat).iter().any(|r| matches!(r, KeyRow::Player(_, a) if a.of_modes())), "{seat:?}");
    }
}
