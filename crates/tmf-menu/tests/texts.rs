//! Every text the code sets into a menu control must be a msgid of the game's catalogue, otherwise the German
//! game shows English (`cargo test -p tmf-menu --test texts -- --ignored`, needs the installed game).

use std::path::Path;

use tmf_menu::scene::Catalog;

/// Texts without a catalogue entry that are kept on purpose, each with the reason.
const DRAFTS: &[&str] = &[
    // `ButtonExportGhost` of `FrameDialogSendScore`: the original only names "Export ghost" as the title of its file dialog;
    // the button's msgid is not in the catalogue (draft).
    "Export ghost",
];

fn pairs(src: &str) -> Vec<(String, String, usize)> {
    let mut out = Vec::new();
    // Values typed in the tests of a file are no texts of the menu.
    for (n, line) in src.lines().take_while(|l| !l.starts_with("mod tests")).enumerate() {
        let mut rest = line;
        while let Some(i) = rest.find("(\"") {
            let after = &rest[i + 2..];
            let Some(j) = after.find('"') else { break };
            let id = &after[..j];
            let tail = after[j + 1..].trim_start();
            if let Some(t) = tail.strip_prefix(',').map(str::trim_start).and_then(|t| t.strip_prefix('"'))
                && let Some(k) = t.find('"')
            {
                out.push((id.to_string(), t[..k].to_string(), n + 1));
            }
            rest = &after[j + 1..];
        }
    }
    out
}

#[test]
#[ignore]
fn fixed_menu_texts_are_catalogue_msgids() {
    let packs = tmf_paths::find_packs(None).expect("Packs folder");
    let game = tmf_paths::game_dir_of(&packs);
    let mo = tmf_paths::resolve_ci(&game, "GameData/Translations/de/de.mo");
    let cat = Catalog::load(&mo.expect("de.mo path")).expect("de.mo");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = ["src/screens.rs", "src/screens/dialogs.rs", "src/screens/network.rs", "src/screens/net_race.rs", "../tmf-client/src/menu.rs", "../tmf-client/src/menu_net.rs"];
    let mut missing = Vec::new();
    for f in files {
        let src = std::fs::read_to_string(root.join(f)).expect(f);
        for (id, text, line) in pairs(&src) {
            let control = ["Button", "Label", "Entry", "Card"].iter().any(|p| id.starts_with(p));
            // Style names, enum values and the ids of other controls are data, not texts.
            let data = id.ends_with("/EnumNat1") || ["Text", "Button", "Label", "Entry", "Enum"].iter().any(|p| text.starts_with(p));
            // Own texts are added to the catalogue with their translation (`screens::own_texts`).
            let own = tmf_menu::screens::has_own_text("de", &text);
            // Our name is the same in every language.
            if control && !data && text != "OpenTMF" && !text.is_empty() && !cat.knows(&text) && !own && !DRAFTS.contains(&text.as_str()) {
                missing.push(format!("{f}:{line} {id} = {text:?}"));
            }
        }
    }
    assert!(missing.is_empty(), "texts missing in de.mo:\n{}", missing.join("\n"));
}
