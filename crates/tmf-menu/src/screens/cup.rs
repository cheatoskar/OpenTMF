//! The tracks of a split-screen cup: the chosen ones in the order to drive on the cup page (`network_lobby`), and the
//! marks and texts of the track browser (`FramePlayChallenge2`) while it chooses for a cup. Additions.

use super::{LobbyValues, PLAYER_PAGE, Screen, browse_preview, mode_header, network_lobby};
use crate::archive::Value;
use crate::model::Item;
use crate::scene;
use crate::set::MenuSet;

/// Buttons in a row of the chosen tracks (`GridPlayers#<n>/<button>`).
pub const CUP_UP: &str = "ButtonCupUp";
pub const CUP_DOWN: &str = "ButtonCupDown";
pub const CUP_REMOVE: &str = "ButtonCupRemove";
/// Button under the list that empties it.
pub const CUP_CLEAR_CARD: &str = "CardCupClear";
pub const CUP_REMOVE_ALL: &str = "|Cup|Remove all";
pub const CUP_ASK_CLEAR: &str = "|Cup|Take all tracks out of the cup?";
/// In place of the number once no more fit.
const FULL: &str = "|Cup|at most %1";
pub const CUP_CHOOSE: &str = "Choose the tracks";
/// Text of the browser's button on a track that is not in the cup, and on one that is.
pub const CUP_ADD: &str = "|Cup|Add";
pub const CUP_TAKE_OUT: &str = "|Cup|Remove";

/// Half of a button, and from one to the next.
const HALF: f32 = 0.02;
const PITCH: f32 = 0.042;

/// Own texts, added to the game's catalogue.
pub(crate) fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    match lang {
        "de" => &[
            (CUP_ADD, "Hinzufügen"),
            (CUP_TAKE_OUT, "Entfernen"),
            (CUP_REMOVE_ALL, "Alle entfernen"),
            ("|Cup|Done", "Fertig"),
            ("|Cup|Track lists", "Streckenlisten"),
            ("|Cup|Search a track", "Strecke suchen"),
            (CUP_ASK_CLEAR, "Alle Strecken aus dem Cup nehmen?"),
            (FULL, "höchstens %1"),
            ("|Cup|No tracks yet.", "Noch keine Strecken."),
        ],
        _ => &[],
    }
}

/// Makes the list of a cup page ([`network_lobby`]) the order to drive: `shown` rows from track `first` on of `total`,
/// each with buttons to move it and to take it out; `most` tracks fit into a cup. `marked`: the row shown on the left with
/// its picture.
pub fn cup_order(s: &mut Screen, set: &MenuSet, (first, shown, total): (usize, usize, usize), most: usize, marked: Option<usize>, picture: Option<usize>) {
    s.runtime.set_literal("/EntryCountRight", &count_text(set, total, most));
    if total > 0 {
        clear_button(s, set);
    }
    let Some(of) = s.root.find("PagerGridPlayers").and_then(|p| p.find("ButtonPrevPage")).cloned() else { return };
    for i in 0..shown {
        let id = format!("GridPlayers#{i}");
        let Some(row) = s.root.find_mut(&id) else { continue };
        let Some(e) = row.extent() else { continue };
        let front = row.find("EntryHostName").map_or(row.pos[2], |n| n.pos[2]) - 0.02;
        for (n, button) in [CUP_REMOVE, CUP_DOWN, CUP_UP].into_iter().enumerate() {
            // Menu x is mirrored: the right end of the row is the smaller x.
            let at = [e[0] + HALF + 0.004 + n as f32 * PITCH, (e[1] + e[3]) * 0.5];
            row.children.push(small_button(&of, button, at, front));
        }
        if let Some(name) = row.find_mut("EntryHostName")
            && let Some((c, half)) = scene::geometry(name)
        {
            let width = c[0] + half[0] - (e[0] + 3.0 * PITCH + 0.008);
            name.set_field("text_max_width", Value::F32(width));
        }
        for (button, icon) in [(CUP_UP, "ArrowUp"), (CUP_DOWN, "ArrowDown"), (CUP_REMOVE, "Close")] {
            s.runtime.icons.insert(format!("{id}/{button}"), icon.into());
        }
        if first + i == 0 {
            s.runtime.disabled.insert(format!("{id}/{CUP_UP}"));
        }
        if first + i + 1 == total {
            s.runtime.disabled.insert(format!("{id}/{CUP_DOWN}"));
        }
        if marked == Some(first + i) {
            // The cross is black, and so is the row.
            s.runtime.colors.insert(format!("{id}/{CUP_REMOVE}"), [1.0; 4]);
            s.runtime.selected.insert(id);
        }
    }
    for b in [CUP_UP, CUP_DOWN, CUP_REMOVE] {
        s.runtime.inner_buttons.insert(b.into());
        s.runtime.inner_keys.insert(b.into());
    }
    if let Some(p) = picture {
        cup_picture(s, set, p);
    }
}

fn count_text(set: &MenuSet, n: usize, most: usize) -> String {
    if n < most { n.to_string() } else { set.assets.catalog.tr(FULL).replace("%1", &most.to_string()) }
}

/// The track browser's own button, below the window with the list.
fn clear_button(s: &mut Screen, set: &MenuSet) {
    let Some(mut b) = set.frame("FramePlayChallenge2").and_then(|f| f.find("ButtonOk")).cloned() else { return };
    let Some(frame) = s.root.find_mut("FramePlayers") else { return };
    let (Some(at), Some(window)) = (b.extent(), frame.find("QuadBg").and_then(Item::extent)) else { return };
    // The first `QuadBg` is the title of the window; the window itself reaches lowest.
    let low = frame.children.iter().filter_map(Item::extent).map(|e| e[1]).fold(window[1], f32::min);
    b.id = Some(CUP_CLEAR_CARD.into());
    b.translate((window[0] + window[2] - at[0] - at[2]) * 0.5, low - 0.02 - at[3]);
    frame.children.push(b);
    s.runtime.set(&format!("{CUP_CLEAR_CARD}/EntryStrInt1"), CUP_REMOVE_ALL);
}

/// A copy of the round button `of`.
fn small_button(of: &Item, id: &str, at: [f32; 2], z: f32) -> Item {
    let mut b = of.clone();
    b.id = Some(id.into());
    b.pos = [at[0], at[1], z];
    b.set_field("box", Value::Floats(vec![0.0, 0.0, 0.0, HALF, HALF, 0.0]));
    b
}

/// The picture of the marked track in the lower right of the left window: the browser's own, smaller.
fn cup_picture(s: &mut Screen, set: &MenuSet, texture: usize) {
    const SIZE: f32 = 0.17;
    let Some(window) = s.root.find("FrameServers").and_then(|f| f.find("QuadBgCardList")).and_then(Item::extent) else { return };
    let Some(z) = s.root.find("GridServers").map(|g| g.pos[2]) else { return };
    let Some(page) = set.frame("FramePlayChallenge2") else { return };
    let at = [window[0] + SIZE + 0.02, window[1] + SIZE + 0.02];
    for (id, new, half, dz) in [("QuadBgThumbnail", "QuadCupPicture", SIZE + 0.006, 0.01), ("LabelThumbnail", "LabelCupPicture", SIZE, 0.0)] {
        let Some(mut c) = page.find(id).cloned() else { return };
        c.id = Some(new.into());
        c.pos = [at[0], at[1], z + dz];
        c.set_field("box", Value::Floats(vec![0.0, 0.0, 0.0, half, half, 0.0]));
        if let Some(f) = s.root.find_mut("FrameServers") {
            f.children.push(c);
        }
    }
    s.runtime.images.insert("/LabelCupPicture".into(), texture);
}

/// Marks the rows of the track browser that are in the cup: `chosen` holds a row and its number in the order to drive,
/// `count` how many are chosen and how many fit.
pub fn cup_browser(s: &mut Screen, set: &MenuSet, names: &[(usize, usize, String)], count: (usize, usize)) {
    mode_header(s, "Split screen", "Inputs");
    let tracks = format!("{} {}", set.assets.catalog.tr("Tracks:"), count_text(set, count.0, count.1));
    s.runtime.set_literal("CardHeader/EntryStrInt2", &tracks);
    s.runtime.set("CardBack/EntryStrInt1", "|Cup|Done");
    s.runtime.set("ButtonOk/EntryStrInt1", CUP_ADD);
    for (row, number, name) in names {
        let id = format!("GridChallenges#{row}");
        s.runtime.set_literal(&format!("{id}/EntryName"), &format!("{number}. {name}"));
    }
}

/// The cup page as `menu_cup.rs` of the client fills it, for shots: `by hand` with the chosen tracks, or their source.
pub(super) fn sample_cup(set: &MenuSet, hand: bool) -> Option<Screen> {
    let tr = |m: &str| set.assets.catalog.tr(m).to_string();
    let track = |n: usize| if n == 3 { "A sample track with a very long name".to_string() } else { format!("Sample track {n:02}") };
    let mut rows = vec![("Cup:", tr(if hand { "Five Lap Cup" } else { "own choice" })), ("Tracks:", tr(if hand { "by hand" } else { "random" }))];
    rows.extend([("Start order:", tr("last one first")), ("Points:", tr("Kart (15, 12, 10 ...)"))]);
    if !hand {
        rows.extend([("List:", tr("My tracks")), ("Races:", "8".into())]);
    }
    let v = LobbyValues {
        title: "Split screen",
        list: "Tracks",
        server: tr("Tracks of the cup"),
        targets: ((0..rows.len()).collect(), Vec::new(), hand),
        rows,
        notes: if hand { vec![format!("{} 5", tr("Laps:")), format!("{} E05-Endurance", tr("Not here:"))] } else { Vec::new() },
        players: (1..=if hand { 8 } else { PLAYER_PAGE }).map(|n| if hand { format!("{n}. {}", track(n)) } else { track(n) }).collect(),
        total: 40,
        page: if hand { (1, 1) } else { (1, 4) },
        cards: [Some(("Start", "Launch")), hand.then_some((CUP_CHOOSE, "Browse"))],
        more: Vec::new(),
        back: "Back",
    };
    let mut s = network_lobby(set, &v)?;
    mode_header(&mut s, "Split screen", "Inputs");
    s.runtime.set("/LabelTitle", "Cup");
    if hand {
        cup_order(&mut s, set, (0, 8, 8), 32, Some(0), set.assets.background);
    }
    Some(s)
}

/// The track browser while it chooses for a cup, for shots.
pub(super) fn sample_browser(set: &MenuSet) -> Option<Screen> {
    let row = |name: String, dir: bool| super::BrowseRow { gold: if dir { String::new() } else { "0:25.00".into() }, name, dir, banner: None, price: None };
    let rows: Vec<_> = (1..=9).map(|n| if n <= 2 { row(format!("Folder {n}\\"), true) } else { row(format!("Sample track {n:02}"), false) }).collect();
    let mut s = super::browse_tracks(set, "Challenges\\", 40, &rows, (0, 4), false)?;
    cup_browser(&mut s, set, &[(3, 2, "Sample track 04".into()), (6, 1, "Sample track 07".into())], (2, 32));
    browse_preview(&mut s, Some(&super::BrowsePreview { name: "Sample track 04".into(), author: "Player".into(), record: "0:27.45".into(), thumbnail: set.assets.background, medal: 3, copper: Some(957) }));
    s.runtime.set("ButtonOk/EntryStrInt1", CUP_TAKE_OUT);
    s.runtime.selected.insert("GridChallenges#3".into());
    Some(s)
}
