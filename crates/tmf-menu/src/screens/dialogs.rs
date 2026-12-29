//! Dialogs of the race and the menus beyond the pages: opponent ghosts, rewards, help, name entry,
//! waiting, and the editor's questions. Each builder fills one frame of `TrackManiaDialogsUnited`,
//! `GameDialogsUnited` or `TrackManiaSystemDialogsUnited` and takes an optional page to open over.
//!
//! The pages under a dialog have labels and entries with the same ids (`LabelTitle`, `EntryName`), and
//! runtime values are keyed by id. Labels and entries outside cards therefore get a `Dlg` suffix here
//! (`LabelTitleDlg`); buttons and cards keep their names, the client's events use them.

use super::{POSITION_MEDALS, Screen, dialog};
use crate::classes;
use crate::model::Item;
use crate::scene;
use crate::set::MenuSet;

/// Opens `d` over `base` (a page or the race menu), or alone when there is none.
fn place(base: Option<Screen>, d: Screen) -> Screen {
    match base {
        Some(mut b) => {
            b.overlay_screen(d);
            b
        }
        None => d,
    }
}

fn tr(set: &MenuSet, msgid: &str) -> String {
    set.assets.catalog.tr(msgid).to_string()
}

fn shield(it: &mut Item, in_card: bool) {
    let card = in_card || classes::is_kind_of(it.class, classes::CGAME_CONTROL_CARD);
    if !card
        && let Some(id) = &it.id
        && (id.starts_with("Label") || id.starts_with("Entry"))
    {
        it.id = Some(format!("{id}Dlg"));
    }
    for c in &mut it.children {
        shield(c, card);
    }
}

/// The dialog frame with its labels and entries renamed (see the module comment).
fn open(set: &MenuSet, frame: &str) -> Option<Screen> {
    let mut s = dialog(set, frame)?;
    shield(&mut s.root, false);
    Some(s)
}

/// The frames of the system dialogs (`FrameAskString`, `FrameWaitMessage`, `FrameDialogPopUp`) sit in a grid the original
/// lays out at run time (one cell per part, about a screen high). We move the parts by `(id, dx, dy)` to where they
/// fit one screen; the window is not in the frame.
fn arrange(s: &mut Screen, moves: &[(&str, f32, f32)]) {
    for (id, dx, dy) in moves {
        let id = if id.starts_with("Label") || id.starts_with("Entry") { format!("{id}Dlg") } else { (*id).to_string() };
        if let Some(it) = s.root.find_mut(&id) {
            it.translate(*dx, *dy);
        }
    }
}

/// `/Label` -> `/LabelDlg`: the runtime key of a shielded label or entry.
fn k(id: &str) -> String {
    format!("/{id}Dlg")
}

/// Sets texts keyed by plain control id (labels, entries) or `<card>/<id>` (buttons).
fn set_texts(s: &mut Screen, kv: &[(&str, &str)]) {
    for (key, v) in kv {
        let key = if key.contains('/') { (*key).to_string() } else { k(key) };
        s.runtime.set(&key, v);
    }
}

fn hide_ids(s: &mut Screen, ids: &[&str]) {
    for id in ids {
        s.runtime.hide(&if id.starts_with("Label") || id.starts_with("Entry") { format!("{id}Dlg") } else { (*id).to_string() });
    }
}

fn grey(s: &mut Screen, button: &str) {
    s.runtime.disabled.insert(button.to_string());
    s.runtime.colors.insert(format!("{button}/EntryStrInt1"), [0.72, 0.72, 0.72, 1.0]);
}

/// Sets the medal of `<card>/QuadIcon`; `medal` counts like `EMedal`: 0 none, 1 finished, 2 bronze .. 5 author. The pictures
/// are the ones of `ListItemMedal` (analysis of the original executable), not the atlas `MedalsBig`.
fn card_medal(s: &mut Screen, set: &MenuSet, card: &str, medal: Option<usize>) {
    let icon = format!("{card}/QuadIcon");
    let atlas = set.assets.styles.get("ListItemMedal").and_then(|s| s.atlas.as_ref());
    match medal.and_then(|m| atlas?.states.get(m).copied().flatten()) {
        Some(picture) => {
            s.runtime.images.insert(icon, picture);
        }
        None => s.runtime.hide(&icon),
    }
}

/// Button labels of a dialog: `(button id, msgid)`.
fn buttons(s: &mut Screen, list: &[(&str, &str)]) {
    for (id, text) in list {
        s.runtime.set(&format!("{id}/EntryStrInt1"), text);
    }
}

// ------------------------------------------------------------------ opponent ghosts

/// One card of the quick opponent choice.
#[derive(Clone, Debug, Default)]
pub struct GhostCard {
    /// First line: the ghost's driver or the medal (msgid).
    pub name: String,
    /// Second line: the time of the ghost.
    pub time: String,
    /// Medal symbol, 0..=3 bronze to author.
    pub medal: Option<usize>,
    /// Without a ghost the card is greyed.
    pub available: bool,
}

/// Cards of [`quick_choose_ghosts`] in the frame's order (author, gold, silver, bronze).
pub const QUICK_CARDS: [&str; 4] = ["CardNadeo", "CardGold", "CardSilver", "CardBronze"];

/// Quick opponent choice (`FrameDialogQuickChooseGhostOpponents`): one card per medal ghost and `CardNone`, the
/// five cards of the frame and nothing else.
pub fn quick_choose_ghosts(base: Option<Screen>, set: &MenuSet, cards: &[GhostCard; 4]) -> Option<Screen> {
    let mut s = open(set, "FrameDialogQuickChooseGhostOpponents")?;
    let medal_of = [3usize, 2, 1, 0];
    for ((id, c), m) in QUICK_CARDS.iter().zip(cards).zip(medal_of) {
        s.runtime.set(&format!("{id}/EntryStrInt1"), &c.name);
        s.runtime.set(&format!("{id}/EntryStrInt2"), &c.time);
        card_medal(&mut s, set, id, Some(c.medal.unwrap_or(m) + 2));
        s.hide(&[&format!("{id}/BaseNod1"), &format!("{id}/BaseNod2")]);
        // `DialogQuickChooseGhostOpponents` (analysis of the original executable, Nations exe map) never greys a card: all five are shown and
        // only `CardNadeo` is hidden when `IsNadeoGhostAvailable` says no.
        if !c.available {
            s.runtime.hide(id);
        }
    }
    for (id, text) in [("CardNone", "None")] {
        s.runtime.set(&format!("{id}/EntryStrInt1"), text);
        // The original keeps `QuadIcon` visible on all five cards and fills `CardNone` from `ListItemMedal` entry 0
        // (analysis of the original executable): the empty medal slot. The time bar stays empty.
        s.hide(&[&format!("{id}/BaseNod1"), &format!("{id}/BaseNod2")]);
        card_medal(&mut s, set, id, Some(0));
    }
    Some(place(base, s))
}

/// Ghosts per page of [`choose_ghosts`].
pub const GHOST_PAGE: usize = 8;

/// One replay of the opponent list.
#[derive(Clone, Debug, Default)]
pub struct GhostRow {
    pub name: String,
    pub time: String,
    pub picked: bool,
}

/// The two display switches under the opponent list (both on in the reference capture).
#[derive(Clone, Copy, Debug, Default)]
pub struct GhostSwitches {
    /// "Show your ghost" (`ButtonDisplayPlayerGhost`, `IsBestRaceGhostVisible`).
    pub own_ghost: bool,
    /// "Show opponents names" (`ButtonDisplayGhostNames`, `ForceDisplayNames`).
    pub names: bool,
}

/// Opponent list (`FrameDialogChooseGhostOpponents`): one page of `rows` in `GridReplays` (cards
/// `GridReplays#<i>`), picked ones drawn selected, and the two display switches.
pub fn choose_ghosts(base: Option<Screen>, set: &MenuSet, rows: &[GhostRow], page: (u32, u32), empty: bool, switches: GhostSwitches) -> Option<Screen> {
    let mut s = open(set, "FrameDialogChooseGhostOpponents")?;
    s.runtime.set("ButtonOk/EntryStrInt1", "Ok");
    // `DialogChooseGhostOpponents` titles the list by whether it holds any ghost.
    set_texts(&mut s, &[("LabelChooseOpponents", if empty { "No opponent ghosts available" } else { "Choose opponent ghosts:" })]);
    s.runtime.set("ButtonDisplayPlayerGhost2/EntryStrInt1", "Show your ghost");
    s.runtime.set("ButtonDisplayGhostNames2/EntryStrInt1", "Show opponents names");
    for (on, id) in [(switches.own_ghost, "ButtonDisplayPlayerGhost"), (switches.names, "ButtonDisplayGhostNames")] {
        if on {
            s.runtime.selected.insert(id.to_string());
        }
    }
    for (id, r) in s.fill_from("GridReplays", rows.len(), None, 0).iter().zip(rows) {
        // Names as they are: the original lists the medal ghosts untranslated ("Gold Medal" in the German game).
        s.runtime.set_literal(&format!("{id}/EntryName"), &r.name);
        s.runtime.set(&format!("{id}/EntryTime"), &r.time);
        if r.picked {
            s.runtime.selected.insert(id.clone());
            s.runtime.selected.insert(format!("{id}/EntryName"));
            s.runtime.selected.insert(format!("{id}/EntryTime"));
        }
    }
    if page.1 <= 1 {
        s.hide(&["PagerGridReplays"]);
    }
    if page.0 <= 1 {
        s.runtime.disabled.insert("ButtonPrevPage".into());
    }
    if page.0 >= page.1 {
        s.runtime.disabled.insert("ButtonNextPage".into());
    }
    Some(place(base, s))
}

/// What the "use this ghost?" question shows.
#[derive(Clone, Debug, Default)]
pub struct UseGhostValues {
    /// Medal the ghost stands for, e.g. `Gold Medal`.
    pub medal: String,
    pub author: String,
    pub time: String,
    pub target_time: String,
}

/// "Compatible ghost found" (`FrameDialogUseGhost`): `ButtonYes` uses it, `ButtonNo` declines.
pub fn use_ghost(base: Option<Screen>, set: &MenuSet, v: &UseGhostValues) -> Option<Screen> {
    let mut s = open(set, "FrameDialogUseGhost")?;
    set_texts(
        &mut s,
        &[
            ("LabelTargetMedal", &v.medal),
            ("LabelTime", "Ghost Time"),
            ("LabelTargetTime", "Target Time"),
            ("EntryAuthor", &v.author),
            ("EntryTime", &v.time),
            ("EntryTargetTime", &v.target_time),
        ],
    );
    buttons(&mut s, &[("ButtonYes", "Yes"), ("ButtonNo", "No")]);
    Some(place(base, s))
}

/// "You beat the Bronze medal!" (`FrameDialogNextGhostOpponent`): challenge the next ghost (`card`) with
/// `ButtonOk`, or stay with `ButtonCancel`. `beaten` and `next` are medal msgids (`Bronze Medal`).
pub fn next_ghost(base: Option<Screen>, set: &MenuSet, beaten: &str, next: &str, card: &GhostCard) -> Option<Screen> {
    let mut s = open(set, "FrameDialogNextGhostOpponent")?;
    let title = tr(set, "You beat the %1!").replace("%1", &tr(set, beaten));
    let ask = tr(set, "Do you want to challenge the %1?").replace("%1", &tr(set, next));
    set_texts(&mut s, &[("LabelTitle", &title), ("LabelNextOpponent", &ask)]);
    buttons(&mut s, &[("ButtonOk", "Yes"), ("ButtonCancel", "No")]);
    s.runtime.set("CardOpponent/EntryStrInt1", &card.name);
    s.runtime.set("CardOpponent/EntryStrInt2", &card.time);
    card_medal(&mut s, set, "CardOpponent", card.medal.map(|m| m + 2));
    s.hide(&["CardOpponent/BaseNod1", "CardOpponent/BaseNod2", "CardOpponent/ButtonSelection"]);
    Some(place(base, s))
}

/// Values of the ghost creation dialog (the track author's way to record a medal ghost).
#[derive(Clone, Debug, Default)]
pub struct CreateGhostValues {
    pub medal: String,
    /// `1'02'00 < Target Time < 1'05'00`
    pub window: String,
    pub time: String,
    pub too_slow: bool,
}

/// Ghost creation (`FrameDialogCreateGhost`): `ButtonUse`, `ButtonRetry`, `ButtonSaveGhost`, `ButtonQuit`.
pub fn create_ghost(base: Option<Screen>, set: &MenuSet, v: &CreateGhostValues) -> Option<Screen> {
    let mut s = open(set, "FrameDialogCreateGhost")?;
    set_texts(&mut s, &[("LabelTargetMedal", &v.medal), ("LabelTargetTime", &v.window), ("LabelTime", "Your time:"), ("EntryTime", &v.time)]);
    buttons(&mut s, &[("ButtonUse", "Use this ghost"), ("ButtonRetry", "Retry"), ("ButtonSaveGhost", "Save"), ("ButtonQuit", "Quit")]);
    if v.too_slow {
        set_texts(&mut s, &[("LabelWarning", "---Too Slow!")]);
        for id in ["ButtonUse", "ButtonSaveGhost"] {
            grey(&mut s, id);
        }
    } else {
        hide_ids(&mut s, &["LabelWarning"]);
    }
    Some(place(base, s))
}

/// "Replay loaded" (`FrameDialogReplayLoaded`): `ButtonPlayAgainst`, `ButtonWatch`, `ButtonCancel`.
pub fn replay_loaded(base: Option<Screen>, set: &MenuSet) -> Option<Screen> {
    let mut s = open(set, "FrameDialogReplayLoaded")?;
    buttons(&mut s, &[("ButtonPlayAgainst", "Play against"), ("ButtonWatch", "Watch"), ("ButtonCancel", "Cancel")]);
    Some(place(base, s))
}

// ------------------------------------------------------------------ rewards and help

/// Coppers earned per medal for [`gain_coppers`]; a tier that was not reached stays `None` and its line hidden.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CopperGain {
    pub bronze: Option<u32>,
    pub silver: Option<u32>,
    pub gold: Option<u32>,
}

/// Copper reward (`FrameDialogGainMedalCoppers`) with the values the counter shows right now; the client
/// repaints with growing numbers. `ButtonOk` closes it.
pub fn gain_coppers(base: Option<Screen>, set: &MenuSet, shown: CopperGain, reached: CopperGain) -> Option<Screen> {
    let mut s = open(set, "FrameDialogGainMedalCoppers")?;
    for (tier, shown, reached) in [("Bronze", shown.bronze, reached.bronze), ("Silver", shown.silver, reached.silver), ("Gold", shown.gold, reached.gold)] {
        match reached {
            Some(_) => s.runtime.set(&k(&format!("Entry{tier}Coppers")), &shown.unwrap_or(0).to_string()),
            None => s.runtime.hide(&format!("Frame{tier}")),
        }
    }
    buttons(&mut s, &[("ButtonOk", "Ok")]);
    Some(place(base, s))
}

/// Step of the medal screen's medal change (500 ms per medal in the original).
pub const MEDAL_STEP_MS: u32 = 500;
/// The count of the medal total runs up for this long (1000 ms in the original).
pub const MEDAL_COUNT_MS: u32 = 1000;
/// Pause after the count reached the total, before the button appears (1000 ms in the original).
pub const MEDAL_HOLD_MS: u32 = 1000;

/// What the medal screen shows at one moment (see [`medal_timeline`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MedalRewardView {
    /// Medal in the big slot: 0 the empty slot, 1..=4 bronze to author.
    pub shown: u8,
    /// Medal leaving the slot while the next one comes in.
    pub leaving: Option<u8>,
    /// Progress of the change, 0..=1000 (thousandths).
    pub change: u32,
    /// Medal total as the counter shows it.
    pub count: u32,
    /// "+N" is shown beside the count.
    pub plus: bool,
    /// `ButtonOk` is shown.
    pub button: bool,
}

/// The medal screen over time: the big medal steps from the medal owned before (`old`, 0 none) up to the new
/// one (`new`), then the total counts from `total_before` up by the medal levels won, then the button shows. Order
/// and the 500/1000/1000 ms steps are the original's; the cross-fade of two medals is ours.
pub fn medal_timeline(old: u8, new: u8, total_before: u32, t_ms: u32) -> MedalRewardView {
    let n = u32::from(new.saturating_sub(old));
    let mut v = MedalRewardView { shown: old, count: total_before, ..Default::default() };
    if n > 0 {
        let step = (t_ms / MEDAL_STEP_MS).min(n - 1);
        v.shown = old + 1 + step as u8;
        v.leaving = Some(v.shown - 1);
        v.change = if t_ms >= n * MEDAL_STEP_MS { 1000 } else { (t_ms - step * MEDAL_STEP_MS) * 1000 / MEDAL_STEP_MS };
        if v.change >= 1000 {
            v.leaving = None;
        }
    }
    let count_at = n * MEDAL_STEP_MS;
    if t_ms >= count_at {
        let f = ((t_ms - count_at) as f32 / MEDAL_COUNT_MS as f32).min(1.0);
        v.count = if f >= 1.0 { total_before + n } else { (total_before + (n as f32 * f) as u32 + 1).min(total_before + n) };
    }
    let plus_at = count_at + MEDAL_COUNT_MS;
    v.plus = t_ms >= plus_at;
    v.button = t_ms >= plus_at + MEDAL_HOLD_MS;
    v
}

/// Time until the button of [`medal_timeline`] shows.
pub fn medal_timeline_ms(old: u8, new: u8) -> u32 {
    u32::from(new.saturating_sub(old)) * MEDAL_STEP_MS + MEDAL_COUNT_MS + MEDAL_HOLD_MS
}

/// The medal screen (`FrameDialogReward`, its medal variant) after a run that raised the track's best medal from
/// `old` to `new` (0 none .. 4 author): the big medal, "You won N medals !", the total below. The ranking card
/// and the rank line need the online account and stay hidden; `ButtonOk` leads on to the result.
pub fn medal_reward(set: &MenuSet, old: u8, new: u8, v: &MedalRewardView) -> Option<Screen> {
    let mut s = dialog(set, "FrameDialogReward")?;
    let gain = u32::from(new.saturating_sub(old));
    let title = if gain == 1 { tr(set, "You won 1 medal !") } else { tr(set, "You won %1 medals !").replace("%1", &gain.to_string()) };
    s.hide(&["FrameSkillPointsReward", "CardRanking", "LabelRankInc", "QuadSkillPoints"]);
    s.texts(&[
        ("/LabelReward", &title),
        ("/LabelTitle", &tr(set, "Total medal ranking")),
        ("/LabelScore", &v.count.to_string()),
        ("ButtonOk/EntryStrInt1", "Ok"),
    ]);
    if v.plus && gain > 0 {
        s.runtime.set("/LabelScoreInc", &format!("+{gain}"));
    } else {
        s.hide(&["LabelScoreInc"]);
    }
    if !v.button {
        s.hide(&["ButtonOk"]);
    }
    let name = |m: u8| if m == 0 { "MedalSlot" } else { POSITION_MEDALS[usize::from(m.min(4)) - 1] };
    let change = v.change as f32 / 1000.0;
    s.runtime.styles.insert("/QuadMedalNext".into(), "MedalsBig".into());
    s.runtime.icons.insert("/QuadMedalNext".into(), name(v.shown).into());
    s.runtime.effects.insert("/QuadMedalNext".into(), (0.7 + 0.3 * change, change.max(0.001)));
    match v.leaving {
        Some(m) => {
            s.runtime.styles.insert("/QuadMedalPrev".into(), "MedalsBig".into());
            s.runtime.icons.insert("/QuadMedalPrev".into(), name(m).into());
            s.runtime.effects.insert("/QuadMedalPrev".into(), (1.0 + 0.2 * change, 1.0 - change));
        }
        None => s.hide(&["QuadMedalPrev"]),
    }
    Some(s)
}

#[cfg(test)]
mod medal_tests {
    use super::*;

    #[test]
    fn medal_screen_steps_through_every_tier_then_counts() {
        // From nothing to gold: bronze, silver, gold at 500 ms each.
        let at = |t| medal_timeline(0, 3, 10, t);
        assert_eq!((at(0).shown, at(0).leaving), (1, Some(0)));
        assert_eq!((at(600).shown, at(600).leaving), (2, Some(1)));
        assert_eq!((at(1200).shown, at(1200).leaving), (3, Some(2)));
        assert_eq!((at(1500).shown, at(1500).leaving), (3, None));
        assert_eq!(at(1500).count, 11);
        assert_eq!(at(2500).count, 13);
        assert!(at(2500).plus && !at(2500).button);
        assert!(at(3500).button);
        assert_eq!(medal_timeline_ms(0, 3), 3500);
    }

    #[test]
    fn one_tier_gain_changes_once() {
        let v = medal_timeline(2, 3, 0, 250);
        assert_eq!((v.shown, v.leaving, v.change), (3, Some(2), 500));
    }
}

/// "Congratulations!" (`FrameDialogUnlock`): `what` is the headline (msgid, e.g. `Track unlocked.`), `name` the unlocked
/// thing, `note` the rule that was met (msgid) or empty.
pub fn unlock(base: Option<Screen>, set: &MenuSet, what: &str, name: &str, note: &str) -> Option<Screen> {
    let mut s = open(set, "FrameDialogUnlock")?;
    set_texts(&mut s, &[("LabelUnlock1", what), ("LabelUnlock2", name), ("LabelUnlockNote", note)]);
    if note.is_empty() {
        hide_ids(&mut s, &["LabelUnlockNote"]);
    }
    buttons(&mut s, &[("ButtonOk", "Ok")]);
    Some(place(base, s))
}

/// Race modes with an explanation in `FrameDialogRaceHelp`: the frames' ids.
pub const HELP_MODES: [&str; 6] = ["FrameRounds", "FrameCup", "FrameTimeAttack", "FrameTeam", "FrameStunts", "FrameLaps"];

/// Race help (`FrameDialogRaceHelp`) of one mode (an entry of [`HELP_MODES`]); the other explanations are hidden.
/// `ButtonOk` closes it; `ButtonIsDisplayRaceHelp` toggles "show this help again" (`show_again`).
pub fn race_help(base: Option<Screen>, set: &MenuSet, mode: &str, show_again: bool) -> Option<Screen> {
    let mut s = open(set, "FrameDialogRaceHelp")?;
    for m in HELP_MODES.iter().filter(|m| **m != mode) {
        s.runtime.hide(m);
    }
    buttons(&mut s, &[("ButtonOk", "Ok"), ("ButtonIsDisplayRaceHelp", "Display race help at startup")]);
    // The texts have words in colour and lines longer than the window.
    s.runtime.coded.insert(k("LabelExplaination"));
    s.runtime.tail.insert(k("LabelExplaination"), usize::MAX);
    if !show_again {
        s.runtime.hide("CheckIsDisplayRaceHelp");
    }
    Some(place(base, s))
}

/// "The game frame rate is low" (`FrameDialogLowFpsWarn`): `ButtonOk` takes the suggestion, `ButtonCancel` declines,
/// `ButtonNeverAskAgain` toggles the check mark.
pub fn low_fps(base: Option<Screen>, set: &MenuSet, never_ask: bool) -> Option<Screen> {
    let mut s = open(set, "FrameDialogLowFpsWarn")?;
    buttons(&mut s, &[("ButtonOk", "Ok"), ("ButtonCancel", "Cancel"), ("ButtonNeverAskAgain", "Never ask again")]);
    if !never_ask {
        s.runtime.hide("CheckNeverAskAgain");
    }
    Some(place(base, s))
}

// ------------------------------------------------------------------ general dialogs

/// Text entry (`FrameAskString`): the question, the text typed so far (`Entry`), `ButtonOk` and `ButtonCancel`.
pub fn ask_string(base: Option<Screen>, set: &MenuSet, message: &str, text: &str) -> Option<Screen> {
    let mut s = open(set, "FrameAskString")?;
    set_texts(&mut s, &[("LabelMessage", message)]);
    // A lone cursor ("_") would pass for a placeholder.
    s.runtime.set_literal(&k("Entry"), text);
    buttons(&mut s, &[("ButtonOk", "Ok"), ("ButtonCancel", "Cancel")]);
    arrange(&mut s, &[("LabelMessage", 0.0, 0.12), ("Entry", 0.0, 0.67), ("FrameButtons", 0.45, 1.27)]);
    let mut s = place(base, s);
    s.runtime.editable.insert(k("Entry"));
    Some(s)
}

/// "Save" (`FrameDialogSaveAs`) without the folder controls, for callers that draw their own file rows (the car
/// painter): the folder shown (`path`), the file name, `ButtonSave` and `ButtonCancel`; `ListFiles`, `ButtonUp` and
/// `ButtonRefresh` are hidden. The original's dialog is [`save_as_files`].
pub fn save_as(base: Option<Screen>, set: &MenuSet, title: &str, path: &str, name: &str) -> Option<Screen> {
    let mut s = save_as_files(base, set, title, path, name, &[], (0, 1))?;
    s.hide(&["ListFiles", "ButtonUp", "ButtonRefresh"]);
    Some(s)
}

/// Rows per page of the save dialog's `ListFiles` (list chunk 0700f007).
pub const SAVE_AS_ROWS: usize = 12;

/// "Save" (`FrameDialogSaveAs`): the folder shown (`path`,
/// `EntryPath` = `DialogSaveAs_Path`), the file name typed so far (`EntryFileName`), the rows of page `page.0` of
/// `page.1` in `ListFiles` (folders end in `\`; a click on a row is `ListFiles#<row>`, the list's select callback
/// `DialogSaveAs_OnSelect`), `ButtonUp` (`DialogSaveAs_HierarchyUp`), `ButtonSave` and `ButtonCancel`.
/// `ButtonRefresh` stays as the frame has it; the original binds nothing to it in this dialog.
pub fn save_as_files(base: Option<Screen>, set: &MenuSet, title: &str, path: &str, name: &str, rows: &[String], page: (usize, usize)) -> Option<Screen> {
    let mut s = open(set, "FrameDialogSaveAs")?;
    set_texts(&mut s, &[("LabelMessage", title)]);
    // Folder and file names are shown as they are, never looked up in the translations.
    s.runtime.set_literal(&k("EntryPath"), path);
    s.runtime.set_literal(&k("EntryFileName"), name);
    buttons(&mut s, &[("ButtonSave", "Save"), ("ButtonCancel", "Cancel")]);
    s.runtime.list_rows.insert("ListFiles".into(), rows.iter().map(|r| [r.clone(), String::new()]).collect());
    s.runtime.clickable.insert("/ListFiles".into());
    s.runtime.set_literal("/ListLabelPage", &format!("{}/{}", page.0 + 1, page.1.max(1)));
    if page.0 == 0 {
        s.runtime.disabled.insert("ListButtonPrev".into());
    }
    if page.0 + 1 >= page.1 {
        s.runtime.disabled.insert("ListButtonNext".into());
    }
    // One page needs no pager (reference `mediatracker/07`, `23`, `24` and `25`).
    if page.1 <= 1 {
        s.hide(&["ListButtonPrev", "ListButtonNext", "ListLabelPage"]);
    }
    // The name is an entry: strip and gold ink (reference `mediatracker/07` and `25`).
    s.runtime.editable.insert(k("EntryFileName"));
    Some(place(base, s))
}

/// "Open" (analysis of the original executable): the window of [`save_as_files`] without the file name, `ButtonSave`
/// reads "Open" (reference `mediatracker/23`).
pub fn open_files(set: &MenuSet, title: &str, path: &str, rows: &[String], page: (usize, usize)) -> Option<Screen> {
    let mut s = save_as_files(None, set, title, path, "", rows, page)?;
    let entry = k("EntryFileName");
    let field = s.root.find(entry.trim_start_matches('/')).and_then(scene::geometry);
    if let Some((c, half)) = field {
        let mut all = Vec::new();
        s.root.walk(&mut all);
        // The dark strip under the entry goes with it.
        let strip = all.into_iter().filter(|it| classes::is_kind_of(it.class, classes::CCONTROL_QUAD)).find_map(|it| {
            let (q, h) = scene::geometry(it)?;
            let around = (q[1] - c[1]).abs() < half[1] + h[1] && h[1] < 0.06 && h[0] > half[0] * 0.5;
            around.then(|| it.id.clone()).flatten()
        });
        s.runtime.hidden.extend(strip);
    }
    s.runtime.hidden.insert(entry.trim_start_matches('/').to_string());
    buttons(&mut s, &[("ButtonSave", "Open"), ("ButtonCancel", "Cancel")]);
    Some(s)
}

/// "Challenge other players" from the result (`FrameDialogSendScore`): the score link
/// (`EntryLink`, variable `TMTP_Score`) with "Copy to clipboard", the ghost file name (`EntryFileName`) with the
/// ghost export, and "Ok". The link is `tmtp://#score=...` with a checksum the client does not compute:
/// `link` stays empty (draft).
pub fn send_score(base: Option<Screen>, set: &MenuSet, link: &str, file: &str) -> Option<Screen> {
    let mut s = open(set, "FrameDialogSendScore")?;
    set_texts(&mut s, &[("EntryLink", link), ("EntryFileName", file)]);
    buttons(&mut s, &[("ButtonCopyToClipboard", "Copy to clipboard"), ("ButtonExportGhost", "Export ghost"), ("ButtonOk", "Ok")]);
    Some(place(base, s))
}

/// Waiting message (`FrameWaitMessage`) with an optional abort (`ButtonAbort`) and a progress bar (0..=1).
/// The frame has its window (`QuadBg`, 0.25 high around the centre) but stores the grid's rows a cell of 0.625 apart; the
/// original stacks them at run time. The rows with bar and button are measured on the original's shadow computation (1080x607:
/// 404.7 px per unit down); the arrangements without one of them have no reference image.
pub fn wait_message(base: Option<Screen>, set: &MenuSet, message: &str, progress: Option<f32>, abortable: bool) -> Option<Screen> {
    let mut s = open(set, "FrameWaitMessage")?;
    set_texts(&mut s, &[("LabelMessage", message)]);
    s.hide(&["Pager"]);
    match progress {
        Some(p) => {
            s.runtime.sliders.insert("/Progress".to_string(), p.clamp(0.0, 1.0));
        }
        None => s.runtime.hide("Progress"),
    }
    if abortable {
        buttons(&mut s, &[("ButtonAbort", "Cancel")]);
    } else {
        s.runtime.hide("ButtonAbort");
    }
    let rows: &[(&str, f32)] = match (progress.is_some(), abortable) {
        (true, true) => &[("LabelMessageDlg", 0.083), ("Progress", 0.006), ("ButtonAbort", -0.079)],
        (true, false) => &[("LabelMessageDlg", 0.04), ("Progress", -0.04)],
        (false, true) => &[("LabelMessageDlg", 0.045), ("ButtonAbort", -0.06)],
        (false, false) => &[("LabelMessageDlg", 0.0)],
    };
    for (id, y) in rows {
        s.center_at(id, [0.0, *y]);
    }
    // The label writes from the top of its box, which is as high as a grid cell.
    const HALF_LINE: f32 = 0.018;
    if let Some(l) = s.root.find_mut("LabelMessageDlg")
        && let Some(e) = l.extent()
    {
        l.translate(0.0, rows[0].1 + HALF_LINE - e[3]);
    }
    Some(place(base, s))
}

/// The busy marker in the corner (`FrameThrobber`): `frame` is the character of the spinner.
pub fn throbber(base: Option<Screen>, set: &MenuSet, frame: &str) -> Option<Screen> {
    let mut s = open(set, "FrameThrobber")?;
    s.runtime.set("/Throbber", frame);
    Some(place(base, s))
}

/// Message with a Cancel button (`FrameDialogPopUp`); the paging and the container are hidden.
pub fn popup(base: Option<Screen>, set: &MenuSet, message: &str, button: &str) -> Option<Screen> {
    let mut s = open(set, "FrameDialogPopUp")?;
    set_texts(&mut s, &[("LabelMessage", message)]);
    buttons(&mut s, &[("ButtonCancel", button)]);
    s.hide(&["FramePrevNext", "GridContainer"]);
    arrange(&mut s, &[("LabelMessage", -0.48, 0.0), ("ButtonCancel", -0.28, 0.02)]);
    Some(place(base, s))
}

/// Rows per column of [`popup_list`] (the original puts entry `i` into cell (i / 10, i % 10)).
pub const POPUP_LIST_ROWS: usize = 10;

/// A choice list in `FrameDialogPopUp` as the original's pop-up fills it: `title` (msgid) in `LabelMessage`, one
/// card per entry (msgids) in `GridContainer` in columns of ten, the page counter `p<page>/<pages>` and `ButtonCancel`.
/// The entries are cards `GridContainer#<i>`. The original disables the page buttons; they are hidden here as on the reference.
///
/// The original clones `MenuForever\Media\Cards\CardButtonMedium.Frame.Gbx` per entry: `ButtonSelection` and `EntryStrInt1`
/// with the same boxes and offsets as the dialog's own `ButtonCancel` card, which is cloned here.
/// The grid has no stored cell size and the window is sized at run time: cell, column and window measures are taken
/// from the reference images (1080x607: 540 px per unit across,
/// 404.7 down), measured with ten rows; fewer rows shrink the window by their pitch, centred like the reference.
pub fn popup_list(set: &MenuSet, title: &str, items: &[&str], page: (u32, u32)) -> Option<Screen> {
    const ROW: f32 = 0.07275;
    const COL: f32 = 0.4454;
    const TOP_TO_TITLE: f32 = 0.0395;
    const TITLE_TO_ROW: f32 = 0.0618;
    const ROW_TO_PAGER: f32 = 0.0642;
    const PAGER_TO_CANCEL: f32 = 0.0655;
    const CANCEL_TO_BOTTOM: f32 = 0.0556;
    let mut s = open(set, "FrameDialogPopUp")?;
    set_texts(&mut s, &[("LabelMessage", title), ("LabelCurPage", &format!("p{}/{}", page.0, page.1))]);
    buttons(&mut s, &[("ButtonCancel", "Cancel")]);
    s.hide(&["ButtonPrev", "ButtonNext"]);
    // Page counter colour measured on reference 08 (brightest pixels 24, 100, 219).
    s.runtime.colors.insert(k("LabelCurPage"), [24.0 / 255.0, 100.0 / 255.0, 219.0 / 255.0, 1.0]);
    // Reference 08 draws every entry as the same white pill as "Abbrechen"; our renderer gets that pill from the
    // card's `QuadBg` (`BgButton`), so the dialog's own card is the model, background included.
    let model = s.root.find("ButtonCancel")?.clone();
    let rows = items.len().clamp(1, POPUP_LIST_ROWS);
    let cols = items.len().div_ceil(POPUP_LIST_ROWS).max(1);
    let height = TOP_TO_TITLE + TITLE_TO_ROW + (rows - 1) as f32 * ROW + ROW_TO_PAGER + PAGER_TO_CANCEL + CANCEL_TO_BOTTOM;
    let top = height * 0.5;
    let title_y = top - TOP_TO_TITLE;
    let row0 = title_y - TITLE_TO_ROW;
    let pager_y = row0 - (rows - 1) as f32 * ROW - ROW_TO_PAGER;
    {
        let grid = s.root.find_mut("GridContainer")?;
        grid.children = (0..items.len())
            .map(|i| {
                let mut c = model.clone();
                c.id = Some(format!("GridContainer#{i}"));
                c
            })
            .collect();
    }
    for (i, text) in items.iter().enumerate() {
        let id = format!("GridContainer#{i}");
        s.runtime.set(&format!("{id}/EntryStrInt1"), text);
        // Menu x is mirrored: the first column (left on screen) has the larger x.
        let x = ((cols - 1) as f32 * 0.5 - (i / POPUP_LIST_ROWS) as f32) * COL;
        s.center_at(&id, [x, row0 - (i % POPUP_LIST_ROWS) as f32 * ROW]);
    }
    s.center_at("LabelMessageDlg", [0.0, title_y]);
    s.center_at("LabelCurPageDlg", [0.0, pager_y]);
    s.center_at("ButtonCancel", [0.0, pager_y - PAGER_TO_CANCEL]);
    // The frame stores `GridContent` at depth 0, behind the window quad (-0.01); reference 08 shows the content over
    // the window, so it is moved in front (the original's depth handling for this frame is not traced).
    s.root.find_mut("GridContent")?.shift_z(-0.02);
    // The window keeps its stored width and is grown to the content around the centre.
    let q = s.root.children.iter_mut().find(|c| c.id.as_deref() == Some("QuadBg"))?;
    let base_h = crate::scene::geometry(q).map_or(0.0, |(_, h)| h[1] * 2.0);
    let grow = height - base_h;
    q.translate(0.0, grow * 0.5);
    s.runtime.grow.insert("FrameDialogPopUp>QuadBg".into(), grow);
    s.runtime.backdrops.insert("FrameDialogPopUp>QuadBg".into());
    Some(s)
}

/// How large a new track of the editor "OpenTMF" is and what it lies on (own addition, **draft**): the game's choice list over the page. The
/// entries are the cards `GridContainer#<i>`.
pub fn choose_ground(base: Option<Screen>, set: &MenuSet, title: &str, items: &[&str]) -> Option<Screen> {
    let mut s = popup_list(set, title, items, (1, 1))?;
    set_texts(&mut s, &[("LabelCurPage", "")]);
    Some(place(base, s))
}

/// Confirmation over a list of files (`FrameDialogFilesListConfirm`): `ButtonOk` confirms, `ButtonCancel` declines.
/// The list control of the frame is not drawn by the client; the names are put into the message.
pub fn files_confirm(base: Option<Screen>, set: &MenuSet, message: &str) -> Option<Screen> {
    let mut s = open(set, "FrameDialogFilesListConfirm")?;
    set_texts(&mut s, &[("LabelTitle", message)]);
    buttons(&mut s, &[("ButtonOk", "Ok"), ("ButtonCancel", "Cancel")]);
    s.hide(&["ListFiles"]);
    Some(place(base, s))
}

// ------------------------------------------------------------------ editor

/// Editor choice (`FrameDialogChooseEditor`): `ButtonSimple` and `ButtonAdvanced`; a missing one is greyed. `own`: with
/// the editor of OpenTMF.
pub fn choose_editor(base: Option<Screen>, set: &MenuSet, simple: bool, advanced: bool, own: bool) -> Option<Screen> {
    let mut s = open(set, "FrameDialogChooseEditor")?;
    buttons(&mut s, &[("ButtonSimple", "Simple"), ("ButtonAdvanced", "Advanced")]);
    for (id, on) in [("ButtonSimple", simple), ("ButtonAdvanced", advanced)] {
        if !on {
            grey(&mut s, id);
        }
    }
    if own {
        add_own_editor(&mut s);
    }
    Some(place(base, s))
}

/// `ButtonOpenTmf`: the advanced editor with our additions. A copy of `ButtonAdvanced` in a row of its own below the
/// original's two, which the window grows by.
fn add_own_editor(s: &mut Screen) {
    let (Some(left), Some(right)) = (s.root.find("ButtonSimple").and_then(Item::extent), s.root.find("ButtonAdvanced").cloned()) else { return };
    let Some(e) = right.extent() else { return };
    let row = (e[3] - e[1]) * 1.4;
    let mut own = right;
    own.id = Some("ButtonOpenTmf".into());
    s.root.children.push(own);
    s.center_at("ButtonOpenTmf", [(left[0] + left[2] + e[0] + e[2]) * 0.25, (e[1] + e[3]) * 0.5 - row]);
    s.runtime.set("ButtonOpenTmf/EntryStrInt1", "|Modes|OpenTMF (preview)");
    s.runtime.grow.insert("FrameDialogChooseEditor>QuadBg".into(), row);
}

/// Leaving the editor (`FrameDialogQuitEditor`): `ButtonQuitAndKeep`, `ButtonQuitAndDelete` and, offline
/// unavailable, `ButtonQuitAndUpload` (greyed).
pub fn quit_editor(base: Option<Screen>, set: &MenuSet) -> Option<Screen> {
    let mut s = open(set, "FrameDialogQuitEditor")?;
    buttons(&mut s, &[("ButtonQuitAndKeep", "Keep the challenge"), ("ButtonQuitAndDelete", "Clear the challenge"), ("ButtonQuitAndUpload", "Upload the challenge")]);
    grey(&mut s, "ButtonQuitAndUpload");
    Some(place(base, s))
}

/// Editor menu (`FrameDialogEditorMenu`): help, erase all, helpers, comments, camera, shadows and `ButtonReturn`.
pub fn editor_menu(base: Option<Screen>, set: &MenuSet, helpers_shown: bool) -> Option<Screen> {
    let mut s = open(set, "FrameDialogEditorMenu")?;
    buttons(
        &mut s,
        &[
            ("ButtonHelp", "Help"),
            ("ButtonEraseAllBlocks", "Clear the challenge"),
            ("ButtonHelpers", if helpers_shown { "Hide helpers" } else { "Show helpers" }),
            ("ButtonEditComments", "Edit comments"),
            ("ButtonEditSnapCamera", "Edit snapshot camera"),
            ("ButtonComputeShadows", "Compute shadows"),
            ("ButtonReturn", "Return"),
        ],
    );
    Some(place(base, s))
}

/// The track's film sequences (`FrameDialogSequences`, analysis of the original executable), opened by the MediaTracker button of
/// the editor: rows Intro, In Game, End race with "Edit" and "Remove", "Record MediaTracker ghost", "Choose custom music"
/// and `ButtonOk`, which closes it. The original greys "Remove" while the clip does not exist; editing clips of
/// a track is not built, so all but the music and "Ok" are grey here.
pub fn sequences(base: Option<Screen>, set: &MenuSet) -> Option<Screen> {
    let mut s = open(set, "FrameDialogSequences")?;
    buttons(
        &mut s,
        &[
            ("ButtonIntroEdit", "Edit"),
            ("ButtonIntroRemove", "Remove"),
            ("ButtonInGameEdit", "Edit"),
            ("ButtonInGameRemove", "Remove"),
            ("ButtonEndRaceEdit", "Edit"),
            ("ButtonEndRaceRemove", "Remove"),
            ("ButtonRecordMediaTrackerGhost", "Record MediaTracker ghost"),
            ("ButtonChooseCustomMusic", "Choose custom music"),
            ("ButtonOk", "Ok"),
        ],
    );
    for id in [
        "ButtonIntroEdit",
        "ButtonIntroRemove",
        "ButtonInGameEdit",
        "ButtonInGameRemove",
        "ButtonEndRaceEdit",
        "ButtonEndRaceRemove",
        "ButtonRecordMediaTrackerGhost",
    ] {
        grey(&mut s, id);
    }
    Some(place(base, s))
}

/// Cards per page of [`choose_music`] (analysis of the original executable: `i & 1` is the column, `i >> 1` the row, eight per page).
pub const MUSIC_PAGE: usize = 8;

/// Music choice of the editor (analysis of the original executable in `FrameDialogGrid`): title "Select a music", one card per
/// entry, the page counter with its buttons and `ButtonCancel`. `None` is the card "Default" the original puts before the
/// first music (no own music). The cards are `GridContainer#<i>`. "Add item" (import with the system's file dialog) and
/// the text line are hidden.
///
/// The original lays the frame out at run time. **Draft**: card, row and column pitch are those measured for
/// [`popup_list`], which shows the same cards; no capture of this dialog exists.
pub fn choose_music(set: &MenuSet, entries: &[Option<&str>], chosen: Option<usize>, page: (u32, u32)) -> Option<Screen> {
    const FRAME: &str = "FrameDialogGrid";
    const ROW: f32 = 0.07275;
    const COL: f32 = 0.4454;
    const TOP_TO_TITLE: f32 = 0.0395;
    const TITLE_TO_ROW: f32 = 0.0718;
    const ROW_TO_PAGER: f32 = 0.0642;
    const PAGER_TO_CANCEL: f32 = 0.0655;
    const CANCEL_TO_BOTTOM: f32 = 0.0556;
    const ROWS: usize = MUSIC_PAGE / 2;
    let mut s = open(set, FRAME)?;
    set_texts(&mut s, &[("LabelTitle", "Select a music"), ("LabelCurPage", &format!("{}/{}", page.0, page.1))]);
    buttons(&mut s, &[("ButtonCancel", "Cancel")]);
    hide_ids(&mut s, &["LabelText", "LegendStyle", "AvatarStyle", "ButtonAddItem"]);
    if page.0 <= 1 {
        s.runtime.disabled.insert("ButtonPrev".into());
    }
    if page.0 >= page.1 {
        s.runtime.disabled.insert("ButtonNext".into());
    }
    let model = s.root.find("ButtonCancel")?.clone();
    let height = TOP_TO_TITLE + TITLE_TO_ROW + (ROWS - 1) as f32 * ROW + ROW_TO_PAGER + PAGER_TO_CANCEL + CANCEL_TO_BOTTOM;
    let title_y = height * 0.5 - TOP_TO_TITLE;
    let row0 = title_y - TITLE_TO_ROW;
    let pager_y = row0 - (ROWS - 1) as f32 * ROW - ROW_TO_PAGER;
    let shown = &entries[..entries.len().min(MUSIC_PAGE)];
    s.root.find_mut("GridContainer")?.children = (0..shown.len())
        .map(|i| {
            let mut c = model.clone();
            c.id = Some(format!("GridContainer#{i}"));
            c
        })
        .collect();
    for (i, name) in shown.iter().enumerate() {
        let id = format!("GridContainer#{i}");
        let text = format!("{id}/EntryStrInt1");
        match name {
            Some(n) => s.runtime.set_literal(&text, n),
            None => s.runtime.set(&text, "Default"),
        }
        if Some(i) == chosen {
            s.runtime.selected.insert(text);
        }
        // Menu x is mirrored: the first column (left on screen) has the larger x.
        let x = (0.5 - (i % 2) as f32) * COL;
        s.center_at(&id, [x, row0 - (i / 2) as f32 * ROW]);
    }
    s.center_at("QuadBgTitle", [0.0, title_y]);
    s.center_at("LabelTitleDlg", [0.0, title_y]);
    s.center_at("FramePrevNext", [0.0, pager_y]);
    s.center_at("ButtonCancel", [0.0, pager_y - PAGER_TO_CANCEL]);
    // The window is sized to the content around the centre.
    let q = s.root.children.iter_mut().find(|c| c.id.as_deref() == Some("QuadBg"))?;
    let (_, half) = crate::scene::geometry(q)?;
    let grow = height - half[1] * 2.0;
    q.translate(0.0, grow * 0.5);
    let wide = COL + 0.4063 + 0.04;
    s.runtime.grow.insert(format!("{FRAME}>QuadBg"), grow);
    s.runtime.widen.insert(format!("{FRAME}>QuadBg"), wide - half[0] * 2.0);
    s.runtime.widen.insert("Grid>QuadBgTitle".into(), wide - half[0] * 2.0);
    s.runtime.backdrops.insert(format!("{FRAME}>QuadBg"));
    Some(s)
}

/// Editor help (`FrameDialogEditorHelp`): the key table is in the frame; `ButtonOk` closes it.
pub fn editor_help(base: Option<Screen>, set: &MenuSet) -> Option<Screen> {
    let mut s = open(set, "FrameDialogEditorHelp")?;
    buttons(&mut s, &[("ButtonOk", "Ok")]);
    Some(place(base, s))
}
