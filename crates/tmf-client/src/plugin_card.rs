//! Draft, not approved: a card of the main menu that opens the plugin menu on phones, which have no Insert key. It is
//! the original's Explorer card (`CardManialink`), whose place is empty offline, with the game's own "Puzzle" icon; the
//! word is that of the plugin menu's first tab.

use tmf_menu::screens::Screen;

pub const ID: &str = "CardPlugins";

/// Shown on Android once approved. `TMF_PLUGIN_CARD=1` shows it everywhere, for pictures.
const APPROVED: bool = false;

pub fn enabled() -> bool {
    APPROVED && cfg!(target_os = "android") || std::env::var_os("TMF_PLUGIN_CARD").is_some_and(|v| v == "1")
}

/// Turns the main page's hidden Explorer card into the plugin card.
pub fn add(s: &mut Screen) {
    let Some(card) = s.root.find_mut("CardManialink") else { return };
    card.id = Some(ID.into());
    let text = format!("{ID}/EntryStrInt1");
    s.runtime.set(&text, "Mods");
    s.runtime.literal.insert(text);
    s.runtime.set(&format!("{ID}/EnumNat1"), "Puzzle");
}
