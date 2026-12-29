//! What the original fills into each screen when it opens: card texts and
//! icons, parts it hides, grid entries. Texts are English msgids (translated at draw time).
//! Contents that come from the player's data (tracks, profile) are parameters.

use crate::archive::Value;
use crate::model::Item;
use crate::scene::{Assets, Runtime};
use crate::set::MenuSet;

mod checklist;
pub(crate) mod cup;
mod dialogs;
mod front;
pub(crate) mod keys;
mod net_race;
pub(crate) mod network;
pub use checklist::*;
pub use cup::*;
pub use dialogs::*;
pub use front::*;
pub use net_race::{NetMenuValues, PANELS_BUTTON, net_race_help, net_race_list, net_race_menu, net_race_menu_advanced, net_race_vote, texts as net_race_texts};
pub use network::*;

/// A frame ready to draw: the tree with its grids filled and the runtime values.
#[derive(Clone)]
pub struct Screen {
    pub root: Item,
    pub runtime: Runtime,
}

impl Screen {
    pub fn new(set: &MenuSet, frame: &str) -> Option<Screen> {
        Some(Screen { root: set.frame(frame)?.clone(), runtime: Runtime::default() })
    }

    /// Sets the text of the dialog's own `LabelTitle`; the page under it has labels of that id too.
    fn retitle(&mut self, dialog: &str, text: &str) {
        let Some(l) = self.root.find_mut(dialog).and_then(|d| d.find_mut("LabelTitle")) else { return };
        l.id = Some("LabelDialogTitle".into());
        self.runtime.set("/LabelDialogTitle", text);
    }

    /// Opens dialog frame `dialog` (from the dialogs file) over this screen.
    pub fn overlay(&mut self, set: &MenuSet, dialog: &str) -> bool {
        let Some(d) = set.frame(dialog) else { return false };
        let mut d = d.clone();
        d.shift_z(-1.0);
        self.runtime.backdrops.insert(format!("{dialog}>QuadBg"));
        self.runtime.modal = Some(dialog.to_string());
        self.root.children.push(d);
        true
    }

    fn texts(&mut self, kv: &[(&str, &str)]) {
        for (k, v) in kv {
            self.runtime.set(k, v);
        }
    }

    /// Marks texts already set as names from user data: they are shown as they are, not translated.
    fn literal(&mut self, keys: &[&str]) {
        for k in keys {
            self.runtime.literal.insert((*k).to_string());
        }
    }

    fn hide(&mut self, ids: &[&str]) {
        for id in ids {
            self.runtime.hide(id);
        }
    }

    /// Fills grid `grid` with `n` cards of model `model` from cell `first` on; returns the card
    /// ids (`<grid>#<i>`). `grid` may name its parent first (`FrameSkins>GridCards`) where ids
    /// repeat; the card ids then carry that path.
    pub fn fill_from(&mut self, grid: &str, n: usize, model: Option<&str>, first: usize) -> Vec<String> {
        self.fill_models(grid, &vec![model; n], first)
    }

    /// [`Screen::fill_from`] with a card model per entry.
    pub fn fill_models(&mut self, grid: &str, models: &[Option<&str>], first: usize) -> Vec<String> {
        self.fill_with(grid, |g| g.fill_grid_models(models, first))
    }

    /// [`Screen::fill_models`] for a file list ([`Item::fill_grid_rows`]).
    pub fn fill_rows(&mut self, grid: &str, models: &[Option<&str>]) -> Vec<String> {
        self.fill_with(grid, |g| g.fill_grid_rows(models, 0))
    }

    fn fill_with(&mut self, grid: &str, fill: impl FnOnce(&mut Item) -> usize) -> Vec<String> {
        let g = match grid.split_once('>') {
            Some((parent, id)) => self.root.find_mut(parent).and_then(|p| p.find_mut(id)),
            None => self.root.find_mut(grid),
        };
        let Some(g) = g else { return Vec::new() };
        let n = fill(g);
        let ids: Vec<String> = (0..n).map(|i| format!("{grid}#{i}")).collect();
        for (c, id) in g.children.iter_mut().zip(&ids) {
            c.id = Some(id.clone());
        }
        ids
    }
}

/// Main menu (`FrameMain`). The icons are names from the Icons128x128_1 index.
pub fn main_menu(set: &MenuSet) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameMain")?;
    s.texts(&[
        ("CardHeader/EntryStrInt1", "Welcome!"),
        ("CardHeader/EntryStrInt2", "Choose an activity"),
        ("CardSolo/EntryStrInt1", "Solo"),
        ("CardMultiplayer/EntryStrInt1", "Multiplayer"),
        ("CardMultiLocal/EntryStrInt1", "Party Play"),
        ("CardManialink/EntryStrInt1", "Explorer"),
        ("CardEditor/EntryStrInt1", "Editors"),
        ("CardProfile/EntryStrInt1", "Profile"),
        ("CardBack/EntryStrInt1", "Quit"),
        ("CardShare/EntryStrInt1", "Share!"),
        ("CardShare/EntryStrInt2", "Send this game to a friend"),
        ("CardInvite/EntryStrInt1", "Invite!"),
        ("CardInvite/EntryStrInt2", "Add a player to your buddy list"),
        // The header icon is chosen to match the reference shot.
        ("CardHeader/EnumNat1", "Vehicles"),
        ("CardSolo/EnumNat1", "Solo"),
        ("CardMultiplayer/EnumNat1", "Multiplayer"),
        ("CardMultiLocal/EnumNat1", "Hotseat"),
        ("CardManialink/EnumNat1", "Manialink"),
        ("CardEditor/EnumNat1", "Editor"),
        ("CardProfile/EnumNat1", "Profile"),
        ("CardBack/EnumNat1", "Quit"),
        ("CardShare/EnumNat1", "Share"),
        ("CardInvite/EnumNat1", "Invite"),
        ("ButtonDiscoverUnited/EntryStrInt1", "Discover"),
        ("ButtonDiscoverNations/EntryStrInt1", "Discover"),
    ]);
    // "Welcome in your zone, <nickname>" stays hidden without an online profile (reference shot).
    // An empty buddy list fits one page: no pager.
    s.hide(&["GridSubTitle", "PagerBuddies"]);
    // The client never connects, so the page is the original's one for a profile that is not connected (reference
    // shot of the offline original, main menu): the original clears the ManiaZones panel unless the account is connected
    // (and tests it again when the panel is toggled); no Explorer card, no Share/Invite cards in the buddy list.
    s.hide(&["FrameManialink", "CardManialink", "CardShare", "CardInvite", "QuadShareBlink"]);
    Some(s)
}

/// A track of a campaign group as the solo screen shows it.
#[derive(Debug, Clone, Default)]
pub struct TrackEntry {
    pub name: String,
    /// Thumbnail texture index ([`MenuSet::add_texture`]).
    pub thumbnail: Option<usize>,
    /// Best medal: 0 none, 1 bronze, 2 silver, 3 gold, 4 author.
    pub medal: u8,
    /// Skill points shown on the card; `None` hides the number.
    pub skill_points: Option<u32>,
}

/// Difficulty groups of a campaign: card id, msgid, icon of the Icons128x128_1 index.
pub const GROUPS: [(&str, &str, &str); 5] = [
    ("CardDifficultyStart", "White", "Beginner"),
    ("CardDifficultyEasy", "Green", "Easy"),
    ("CardDifficultyNormal", "Blue", "Medium"),
    ("CardDifficultyHard", "Red", "Hard"),
    ("CardDifficultyExtreme", "Black", "Extreme"),
];

const MEDAL_FRAMES: [&str; 5] = ["FrameNone", "FrameBronze", "FrameSilver", "FrameGold", "FrameAuthor"];

/// Solo campaign screen (`FrameSolo`): difficulty column, track grid of the selected group, the
/// medal ranking header. `group` indexes [`GROUPS`].
/// `zone` is the ranking card: zone name, player count line, rank.
/// Without `zone` (offline) the ranking card stays hidden instead of showing invented values.
pub fn solo(set: &MenuSet, group: usize, tracks: &[TrackEntry], medals: u32, zone: Option<(&str, &str, &str)>, page: (usize, usize)) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameSolo")?;
    s.texts(&[
        ("CardHeader/EntryStrInt1", "Solo"),
        ("CardHeader/EntryStrInt2", "Choose a difficulty"),
        ("CardHeader/EnumNat1", "Solo"),
        ("CardBack/EntryStrInt1", "Back"),
        ("CardBack/EnumNat1", "Back"),
        ("/EntryMedals", &medals.to_string()),
    ]);
    for (card, text, icon) in GROUPS {
        s.runtime.set(&format!("{card}/EntryStrInt1"), text);
        s.runtime.set(&format!("{card}/EnumNat1"), icon);
    }
    if let Some((card, _, _)) = GROUPS.get(group) {
        s.runtime.selected.insert(card.to_string());
    }
    // Shown only for a focused track, after a record, with buddies or in other modes (the
    // reference shot shows none of them).
    s.hide(&[
        "CardBrowse",
        "FrameRankings",
        "FrameFirst",
        "FrameChallenges>LabelTitle",
        "FrameMedalsTitle",
        "FrameLadder",
        "QuadBgChallengeList",
        "FrameContent>QuadBg",
    ]);
    // Only the groups with more than one page (United, Star Track) have the page arrows.
    if page.1 <= 1 {
        s.hide(&["FramePrevNext"]);
    } else {
        if page.0 <= 1 {
            s.runtime.disabled.insert("ButtonPrev".into());
        }
        if page.0 >= page.1 {
            s.runtime.disabled.insert("ButtonNext".into());
        }
    }
    match zone {
        Some(zone) => {
            if let Some(id) = s.fill_from("GridRankings", 1, Some("CardRankingBig"), 0).first() {
                s.runtime.set(&format!("{id}/EntryStrInt1"), zone.0);
                s.runtime.set(&format!("{id}/EntryStrInt2"), zone.1);
                s.runtime.set(&format!("{id}/EntryStrInt3"), zone.2);
            }
        }
        None => s.hide(&["GridRankings"]),
    }
    // The grid holds three pages of three rows; the shown page is the middle one.
    let cards = s.fill_from("GridChallenges", tracks.len(), Some("ChallengeInfoPicture"), 15);
    for (id, t) in cards.iter().zip(tracks) {
        s.runtime.set_literal(&format!("{id}/EntryName"), &t.name);
        // The card model's "remove" cross (`ButtonRemove`, icon Close) belongs to the editor's
        // lists; the campaign cards of the original show none.
        s.runtime.hide(&format!("{id}/ButtonRemove"));
        if let Some(img) = t.thumbnail {
            s.runtime.images.insert(format!("{id}/LabelThumbnail"), img);
        }
        if let Some(sp) = t.skill_points {
            s.runtime.set(&format!("{id}/EntryPlayerSkillScore"), &sp.to_string());
        }
        let keep = MEDAL_FRAMES[t.medal.min(4) as usize];
        for f in MEDAL_FRAMES {
            if f != keep {
                s.runtime.hide(&format!("{id}/{f}"));
            }
        }
    }
    Some(s)
}

/// Header of the solo page for the chosen track (analysis of the original executable): the medals make room for
/// the track's own window. Its zones and official times come from the master server; offline the original leaves them
/// empty (reference `abgleich/paare/07`). `training`: the player's best time.
pub fn solo_chosen(s: &mut Screen, assets: &Assets, track: &str, training: Option<&str>) {
    s.hide(&["FrameScores", "GridZones", "PagerGridZones", "GridRankings"]);
    s.runtime.hidden.remove("FrameRankings");
    s.runtime.set_literal("/LabelTitle", &assets.catalog.tr("Official time rankings for %1").replace("%1", track));
    let set = |s: &mut Screen, id: &str, time: Option<&str>| {
        let key = format!("CardPlayerRecord/{id}");
        match time {
            Some(t) => s.runtime.set_literal(&key, t),
            None => s.runtime.set(&key, "No record"),
        }
    };
    set(s, "EntryPlayerRecord", training);
    set(s, "EntryPlayerOfficialRecord", None);
}

/// Card on [`cup_next`] that goes on to the next list.
pub const CUP_LIST_CARD: &str = "CardDifficultyStart";
/// Card on [`cup_next`] that opens the track browser.
pub const CUP_SEARCH_CARD: &str = "CardDifficultyEasy";

/// Choice of the next track of a split-screen cup: the solo page with the tracks of one list on its picture cards, that
/// list on the first card of the difficulties, and none of the player's scores. `race`: "Race 2 / 4". An addition.
pub fn cup_next(set: &MenuSet, race: &str, list: &str, tracks: &[TrackEntry], page: (usize, usize)) -> Option<Screen> {
    let mut s = solo(set, usize::MAX, tracks, 0, None, page)?;
    s.runtime.set("CardHeader/EntryStrInt1", "Choose the next track");
    s.runtime.set_literal("CardHeader/EntryStrInt2", race);
    s.runtime.set("CardHeader/EnumNat1", "Inputs");
    for (card, ..) in GROUPS {
        if card != CUP_LIST_CARD && card != CUP_SEARCH_CARD {
            s.hide(&[card]);
        }
    }
    s.runtime.set(&format!("{CUP_SEARCH_CARD}/EntryStrInt1"), "|Cup|Search a track");
    s.runtime.set(&format!("{CUP_SEARCH_CARD}/EnumNat1"), "Browse");
    s.runtime.set_literal(&format!("{CUP_LIST_CARD}/EntryStrInt1"), list);
    s.runtime.set(&format!("{CUP_LIST_CARD}/EnumNat1"), "Browse");
    s.hide(&["FrameScores", "EntryMedals"]);
    // See the solo page: the second name of the card covers the first one.
    s.runtime.hide("FrameNone>EntryName");
    Some(s)
}

/// Track files of campaign group folders (`GameData\Tracks\Campaigns\Nations\Blue`; United and
/// Star Track have one folder per environment), sorted by path.
pub fn campaign_files(dirs: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    campaign_files_in(dirs, None)
}

/// [`campaign_files`]; `stunt_series`: United's Stunts mode keeps all tracks in one folder, the series letter
/// (`StuntA1` = A, the difficulty) picks the ones of a group.
pub fn campaign_files_in(dirs: &[std::path::PathBuf], stunt_series: Option<char>) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = dirs
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx"))
        .filter(|p| {
            stunt_series.is_none_or(|l| {
                let n = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                n.starts_with(&format!("stunt{}", l.to_ascii_lowercase()))
            })
        })
        .collect();
    files.sort();
    files
}

/// Tracks of [`campaign_files`] with their thumbnails decoded into `set`.
pub fn campaign_tracks(set: &mut MenuSet, dirs: &[std::path::PathBuf]) -> Vec<TrackEntry> {
    campaign_tracks_in(set, dirs, None)
}

/// [`campaign_tracks_in`] for a given list of track files.
pub fn campaign_tracks_of(set: &mut MenuSet, files: &[std::path::PathBuf]) -> Vec<TrackEntry> {
    campaign_tracks_from(set, campaign_track_previews(files))
}

/// Header and decoded thumbnail of each track file; needs no menu set, so it can run off the main thread.
pub fn campaign_track_previews(files: &[std::path::PathBuf]) -> Vec<(tmf_library::MapEntry, Option<crate::draw::Rgba>)> {
    let mut out = Vec::new();
    for p in files {
        let Ok(md) = std::fs::metadata(p) else { continue };
        let meta = tmf_library::FileMeta { path: p.to_string_lossy().into_owned(), size: md.len(), mtime_ns: 0 };
        let tmf_library::Record::Map(m) = tmf_library::read_record(meta) else { continue };
        let thumbnail = read_thumbnail(&m);
        out.push((m, thumbnail));
    }
    out
}

/// The cards of [`campaign_track_previews`] (thumbnails become textures of `set`).
pub fn campaign_tracks_from(set: &mut MenuSet, previews: Vec<(tmf_library::MapEntry, Option<crate::draw::Rgba>)>) -> Vec<TrackEntry> {
    previews
        .into_iter()
        .map(|(m, img)| TrackEntry { name: m.name_clean.clone(), thumbnail: img.map(|i| set.add_texture(i)), ..Default::default() })
        .collect()
}

pub fn campaign_tracks_in(set: &mut MenuSet, dirs: &[std::path::PathBuf], stunt_series: Option<char>) -> Vec<TrackEntry> {
    campaign_tracks_of(set, &campaign_files_in(dirs, stunt_series))
}

/// The JPEG thumbnail of a track header, turned upright (stored bottom-up).
fn read_thumbnail(m: &tmf_library::MapEntry) -> Option<crate::draw::Rgba> {
    use std::io::{Read, Seek, SeekFrom};
    let t = m.thumbnail?;
    let mut f = std::fs::File::open(&m.file.path).ok()?;
    f.seek(SeekFrom::Start(t.offset)).ok()?;
    let mut buf = vec![0u8; t.len as usize];
    f.read_exact(&mut buf).ok()?;
    let img = image::load_from_memory_with_format(&buf, image::ImageFormat::Jpeg).ok()?.flipv().to_rgba8();
    Some(crate::draw::Rgba { width: img.width(), height: img.height(), pixels: img.into_raw() })
}

/// Header and back card of the navigation bar every page has: (title, subtitle, icon).
fn nav(s: &mut Screen, header: (&str, &str, &str), back: &str) {
    s.texts(&[
        ("CardHeader/EntryStrInt1", header.0),
        ("CardHeader/EntryStrInt2", header.1),
        ("CardHeader/EnumNat1", header.2),
        ("CardBack/EntryStrInt1", back),
        ("CardBack/EnumNat1", "Back"),
    ]);
}

/// A navigation card: text and icon of the Icons128x128_1 index.
fn card(s: &mut Screen, id: &str, text: &str, icon: &str) {
    s.runtime.set(&format!("{id}/EntryStrInt1"), text);
    s.runtime.set(&format!("{id}/EnumNat1"), icon);
}

/// `msgid` translated with `%1` replaced (the original formats these before drawing).
fn tr1(set: &MenuSet, msgid: &str, arg: &str) -> String {
    set.assets.catalog.tr(msgid).replace("%1", arg)
}

/// A player of a ranking list: rank, name, score.
#[derive(Debug, Clone)]
pub struct RankEntry {
    pub rank: u32,
    pub name: String,
    pub score: u32,
}

/// Campaign choice (`FrameSoloCampaign`): campaigns as (name, icon), the skill point ranking
/// header and the best players of `zone`.
/// Cards per page of the campaign list (`GridCampaigns`, 1 x 5).
pub const CAMPAIGN_PAGE: usize = 5;

pub fn campaigns(
    set: &MenuSet,
    list: &[(&str, &str)],
    page: usize,
    skill_points: u32,
    rank: (&str, &str, &str),
    zone: &str,
    ladder: &[RankEntry],
) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameSoloCampaign")?;
    nav(&mut s, ("Solo", "Choose a campaign", "Solo"), "Back");
    card(&mut s, "CardBrowse", "Browse", "Browse");
    // `CControlPager`: the pager only from two pages on.
    let pages = list.len().div_ceil(CAMPAIGN_PAGE).max(1);
    let page = page.min(pages - 1);
    if pages < 2 {
        s.hide(&["PagerGridCampaigns"]);
    }
    if page == 0 {
        s.runtime.disabled.insert("PagerGridCampaigns>ButtonPrevPage".into());
    }
    if page + 1 >= pages {
        s.runtime.disabled.insert("PagerGridCampaigns>ButtonNextPage".into());
    }
    let list = &list[page * CAMPAIGN_PAGE..((page + 1) * CAMPAIGN_PAGE).min(list.len())];
    s.runtime.disabled.insert("PagerGridZones>ButtonPrevPage".into());
    // Game modes replace the campaigns only inside United; the medals title belongs to FrameSolo.
    s.hide(&["FrameGameModes", "FrameMedalsTitle"]);
    for (id, (name, icon)) in s.fill_from("GridCampaigns", list.len(), Some("Campaign"), 0).iter().zip(list) {
        card(&mut s, id, name, icon);
    }
    s.runtime.set("/EntryMedals", &skill_points.to_string());
    if rank == ("", "", "") {
        s.hide(&["GridRankings"]);
    } else {
        ranking_card(&mut s, rank);
    }
    if zone.is_empty() && ladder.is_empty() {
        s.hide(&["GridZones", "PagerGridZones", "LabelLadder", "GridLadder"]);
    } else {
        if let Some(id) = s.fill_from("GridZones", 1, None, 0).first() {
            s.runtime.set(&format!("{id}/EntryName"), zone);
        }
        s.runtime.set("/LabelLadder", &tr1(set, "Best Players of %1", zone));
        for (id, e) in s.fill_from("GridLadder", ladder.len(), None, 0).iter().zip(ladder) {
            s.runtime.set(&format!("{id}/EntryStrInt1"), &e.rank.to_string());
            s.runtime.set_literal(&format!("{id}/EntryStrInt2"), &e.name);
            s.runtime.set(&format!("{id}/EntryStrInt3"), &e.score.to_string());
        }
    }
    Some(s)
}

/// United's game modes (`FrameGameModes`): card, shown text, icon. Inside United they replace the campaign list.
pub const GAME_MODES: [(&str, &str, &str); 4] = [
    ("CardGameModeRace", "Race", "Race"),
    ("CardGameModePlatform", "Platform", "Platform"),
    ("CardGameModeStunts", "Stunts", "Stunts"),
    ("CardGameModePuzzle", "Puzzle", "Puzzle"),
];

/// `s` (the campaign page) with the game modes instead of the campaigns.
pub fn campaign_modes(mut s: Screen, allowed: &dyn Fn(&str) -> bool) -> Screen {
    s.runtime.hidden.remove("FrameGameModes");
    s.hide(&["GridCampaigns", "PagerGridCampaigns"]);
    s.runtime.set("CardHeader/EntryStrInt2", "Choose a Game Mode");
    for (id, text, icon) in GAME_MODES {
        card(&mut s, id, text, icon);
        // Locked, not hidden: the original greys what the edition does not offer.
        if !allowed(text) {
            s.runtime.disabled.insert(id.to_string());
        }
    }
    s
}

/// The zone ranking card of the score header (`GridRankings`): zone, player count line, rank.
fn ranking_card(s: &mut Screen, (zone, players, rank): (&str, &str, &str)) {
    if let Some(id) = s.fill_from("GridRankings", 1, Some("CardRankingBig"), 0).first() {
        s.runtime.set(&format!("{id}/EntryStrInt1"), zone);
        s.runtime.set(&format!("{id}/EntryStrInt2"), players);
        s.runtime.set(&format!("{id}/EntryStrInt3"), rank);
    }
}

/// Profile values shown on `FrameProfile2`. Only placeholders belong here in shots and tests:
/// the page shows login and e-mail.
#[derive(Debug, Clone, Default)]
pub struct ProfileData {
    pub nickname: String,
    pub horn: String,
    pub zone: String,
    pub login: String,
    pub email: String,
    pub description: String,
    pub groups: Vec<String>,
}

/// Profile page (`FrameProfile2`).
pub fn profile(set: &MenuSet, p: &ProfileData) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameProfile2")?;
    nav(&mut s, ("Profile", "Personal Settings and Data", "Profile"), "Back");
    card(&mut s, "CardSkins", "Vehicles", "ProfileVehicle");
    card(&mut s, "CardInputs", "Inputs", "Inputs");
    card(&mut s, "CardStats", "Statistics", "Statistics");
    card(&mut s, "CardAdvanced", "Advanced", "ProfileAdvanced");
    card(&mut s, "CardPlayerPage", "Player Page", "PlayerPage");
    card(&mut s, "CardCredits", "Credits", "Credits");
    s.texts(&[
        ("/EntryNickName", &p.nickname),
        ("/EntryHorn", &p.horn),
        ("CardLeague/EntryName", &p.zone),
        ("/EntryLogin", &p.login),
        ("/EntryPassword", "**********"),
        ("/EntryEMail", &p.email),
        ("/EntryDescription", &p.description),
        ("ButtonAddGroup/EntryStrInt1", "Add"),
        ("ButtonReceiveNews/EntryStrInt1", "Receive mail about Nadeo games"),
        ("ButtonAddToTagDisplayList/EntryStrInt1", "Add to tag display list"),
        ("ButtonClearTagDisplayList/EntryStrInt1", "Clear tag display list"),
        ("/LabelInstallType", "United"),
        // Account type 0 (not connected) prints the translated "Not Connected" (1 is
        // "Nations", 2 is "United").
        ("/LabelConnectionType", "Not Connected"),
    ]);
    s.literal(&["/EntryNickName"]);
    s.runtime.coded.insert("/EntryNickName".into());
    // The fields the player edits sit on a strip in the reference; login and password do not.
    s.runtime.editable.extend(["/EntryNickName", "/EntryEMail", "/EntryDescription"].map(String::from));
    // The edition values and the horn name are blue in the references (first text state of `TextValueSmall`;
    // `abgleich/orig/20-profil.png` offline and an online profile capture alike).
    for id in ["/LabelInstallType", "/LabelConnectionType", "/EntryHorn"] {
        s.runtime.colors.insert(id.into(), [0.102, 0.459, 1.0, 1.0]);
    }
    // Account upgrade and conversion exist only for older account types.
    s.hide(&["ButtonBuyAccountUpgrade", "ButtonConvertAccount", "LabelManageGroups", "PagerGridTags"]);
    // The tag-type quads (`TagTypeNone`, dark bars beside the avatar) are not drawn in the original's profile page
    // (in reference images: nothing beside the flag).
    s.hide(&["IconPlayerTagType1", "IconPlayerTagType2", "IconPlayerTagType3"]);
    if p.groups.len() <= 3 {
        s.hide(&["FrameGroups>FramePrevNext"]);
    }
    for (id, g) in s.fill_from("GridGroups", p.groups.len(), None, 0).iter().zip(&p.groups) {
        s.runtime.set(&format!("{id}/EntryName"), g);
    }
    // Not connected (the client never is): only the "Profile" panel stays (reference shot of the offline original, profile page).
    // The original switches the account fields off without a connected
    // account and shows the official tags only when it finds some; the data holds the account
    // fields, the groups and the zone in `FrameOnline` and `FrameLocation`.
    s.hide(&["FrameOnline", "FrameOfficialTags", "FrameLocation", "CardPlayerPage"]);
    Some(s)
}

/// Vehicle choice of the profile (`FrameVehicleProfile`): vehicles, the selected one, skins of
/// the selected vehicle (names) and the skin page counter. The 3D car is not drawn here.
pub fn vehicles(set: &MenuSet, list: &[&str], selected: usize, skins: &[&str], page: (u32, u32)) -> Option<Screen> {
    vehicles_with(set, list, selected, &[], skins, &[], Some(0), page, false)
}

/// [`vehicles`] with skin icons (textures of `set`) and the chosen skin of the shown page
/// (`None`: none on this page).
pub fn vehicles_with(
    set: &MenuSet,
    list: &[&str],
    selected: usize,
    vehicle_icons: &[Option<usize>],
    skins: &[&str],
    icons: &[Option<usize>],
    chosen: Option<usize>,
    page: (u32, u32),
    paint: bool,
) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameVehicleProfile")?;
    // The page header shows the profile icon (reference `screenshot_233141`), not the car of the card that opens it.
    // Opened by "Paint a Car" (`paint`): without a profile the original sets
    // "Editor" / "Paint" and the editor icon (reference `original-lackierung-auswahl-221028.png`).
    let title = if paint { ("Editor", "Paint", "Editor") } else { ("Profile", "Vehicles", "Profile") };
    nav(&mut s, title, "Back");
    card(&mut s, "CardPaint", "Paint", "Paint");
    s.hide(&["CardApplyAll", "LabelMessage", "FrameSelectedNotFocused"]);
    let ids = s.fill_from("FrameVehicles>GridCards", list.len(), None, 0);
    for (i, (id, name)) in ids.iter().zip(list).enumerate() {
        s.runtime.set(&format!("{id}/EntryName"), name);
        if let Some(&Some(img)) = vehicle_icons.get(i) {
            s.runtime.images.insert(format!("{id}/ButtonIcon"), img);
        }
        if i == selected {
            // The chosen car's card is framed like a chosen group (references 233141 and 221028).
            s.runtime.selected.insert(id.clone());
            s.runtime.selected.insert(format!("{id}/EntryName"));
        } else {
            s.runtime.hide(&format!("{id}/FrameSelectedFocused"));
        }
    }
    let ids = s.fill_from("FrameSkins>GridCards", skins.len(), None, 0);
    for (i, (id, name)) in ids.iter().zip(skins).enumerate() {
        s.runtime.set(&format!("{id}/EntryStrInt1"), name);
        if let Some(&Some(img)) = icons.get(i) {
            s.runtime.images.insert(format!("{id}/BaseNod1"), img);
        }
        if Some(i) == chosen {
            s.runtime.selected.insert(format!("{id}/EntryStrInt1"));
        } else {
            s.runtime.hide(&format!("{id}/FrameSelectedFocused"));
        }
    }
    pager_fast_buttons(&mut s, page.1);
    s.runtime.set("/LabelPageCounter", &format!("{} / {}", page.0, page.1));
    // Blue in the reference (`screenshot_233141`), unlike the white counters of the other pages.
    s.runtime.colors.insert("/LabelPageCounter".into(), [0.157, 0.478, 1.0, 1.0]);
    if page.0 <= 1 {
        s.runtime.disabled.extend(["ButtonPrevPage", "ButtonFastPrevPage", "ButtonFirstPage"].map(String::from));
    }
    if page.0 >= page.1 {
        s.runtime.disabled.extend(["ButtonNextPage", "ButtonFastNextPage", "ButtonLastPage"].map(String::from));
    }
    Some(s)
}

/// An entry of a file list: a folder (name ends with `\`) or a file with its time.
#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub time: Option<String>,
    /// Marked in the multi-selection of the replay browser.
    pub selected: bool,
}

/// Replay browser (`FrameViewReplay2`): the folders of the directory `path` (relative to `Tracks`), then replays
/// with their times; `total` replays in the directory, `page` = (shown page from 0, page count).
pub fn replays(set: &MenuSet, path: &str, total: usize, entries: &[FileEntry], page: (usize, usize)) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameViewReplay2")?;
    nav(&mut s, ("Replay", "Select a Replay", "Replay"), "Back");
    s.runtime.set("CardOk/EntryStrInt1", "Launch");
    s.runtime.set("/EntryPath", path);
    s.runtime.set("/EntryCount", &total.to_string());
    let models: Vec<_> = entries.iter().map(|e| Some(if e.time.is_some() { "Replay" } else { "ReplayDir" })).collect();
    let ids = s.fill_rows("GridReplays", &models);
    for (id, e) in ids.iter().zip(entries) {
        s.runtime.set_literal(&format!("{id}/EntryName"), &e.name);
        if let Some(t) = &e.time {
            s.runtime.set(&format!("{id}/EntryTime"), t);
        }
        if e.selected {
            s.runtime.selected.insert(id.clone());
        }
    }
    // The pager shows only with more than one page.
    if page.1 <= 1 {
        s.hide(&["PagerGridReplays"]);
    } else {
        pager_fast_buttons(&mut s, page.1 as u32);
        s.runtime.set("/LabelPageCounter", &format!("{} / {}", page.0 + 1, page.1));
        if page.0 == 0 {
            s.runtime.disabled.extend(["ButtonPrevPage", "ButtonFastPrevPage", "ButtonFirstPage"].map(String::from));
        }
        if page.0 + 1 >= page.1 {
            s.runtime.disabled.extend(["ButtonNextPage", "ButtonFastNextPage", "ButtonLastPage"].map(String::from));
        }
    }
    Some(s)
}

/// Editors page (`FrameEditors`).
pub fn editors(set: &MenuSet) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameEditors")?;
    nav(&mut s, ("Editors", "Choose an activity", "Editor"), "Back");
    card(&mut s, "CardCreateTrack", "New Track", "NewTrack");
    card(&mut s, "CardLoadTrack", "Load Track", "LoadTrack");
    card(&mut s, "CardUploadableTrack", "Upload Track", "Upload");
    card(&mut s, "CardSkinEditor", "Paint a Car", "Paint");
    card(&mut s, "CardReplayEditor", "Edit a Replay", "Replay");
    card(&mut s, "CardGhostEditor", "", "GhostEditor");
    s.hide(&["CardGhostEditor"]);
    Some(s)
}

/// Editors page with the environment choice open (`FrameDialogChooseCollection`), as after
/// "New Track". `envs`: environment name and picture texture.
pub fn editors_environment(set: &MenuSet, envs: &[(&str, Option<usize>)]) -> Option<Screen> {
    let mut s = editors(set)?;
    if !s.overlay(set, "FrameDialogChooseCollection") {
        return None;
    }
    s.runtime.set("ButtonCancel/EntryStrInt1", "Cancel");
    for (id, (name, pic)) in s.fill_from("GridCollection", envs.len(), None, 0).iter().zip(envs) {
        s.runtime.set(&format!("{id}/EntryName"), name);
        if let Some(t) = pic {
            s.runtime.images.insert(format!("{id}/ButtonIcon"), *t);
        }
    }
    // One page: no pager.
    s.hide(&["PagerGridCollection"]);
    Some(s)
}

/// Analog input values: each slider position (0..1) and the text shown next to it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputSettingsValues {
    pub sensitivity: (f32, String),
    pub dead_zone: (f32, String),
    pub rumble: (f32, String),
}

pub const INPUT_SETTINGS: &str = "FrameDialogInputSettings";

/// Actions per page of the key list (reference `steuerung-tastenbelegung-1.png`: 16 rows, "1/3").
pub const KEY_ROWS: usize = 16;

/// What the original writes under the title of the inputs page.
pub const CONTROLS_TITLE: &str = "Configure controls";
/// Instead of it over the keys of one player in split screen.
pub const LEFT_HALF: &str = "|Keys|Split screen: left half";
pub const RIGHT_HALF: &str = "|Keys|Split screen: right half";
/// On a seat of the split screen setup: opens its keys.
pub const SEAT_KEYS: &str = "|Keys|Keys";
/// Asked like the original's "already assigned" before Shift gets a job.
pub const STICKY_KEYS: &str = "|Keys|Windows opens its sticky keys\nwhen <%1> is pressed five times.\n Do you really want\n to assign it to <%2> ?";
/// Whose key it is, in the original's question: another player at the same keyboard.
pub const OF_LEFT: &str = "|Keys|%1 (left half)";
pub const OF_RIGHT: &str = "|Keys|%1 (right half)";

/// Inputs page (`FrameConfigureInputs`): `FrameInputs` with the header (`LabelActions`, `LabelKeys`),
/// the list `ListInputs` (rows from [`Runtime::list_rows`]) and its pager, `CardSetDefaults`.
/// `rows` are the actions of this page as (msgid, key names; empty = `<None>`); `page` of `pages` is 0-based. `title`: whose
/// keys these are.
pub fn controls_page(set: &MenuSet, title: &str, rows: &[(String, Vec<String>)], (page, pages): (usize, usize)) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameConfigureInputs")?;
    nav(&mut s, ("Inputs", title, "Inputs"), "Back");
    card(&mut s, "CardSetDefaults", "Reset to defaults", "Default");
    let none = set.assets.catalog.tr("<None>").to_string();
    let rows = rows
        .iter()
        .take(KEY_ROWS)
        .map(|(action, keys)| {
            let text = if keys.is_empty() { none.clone() } else { keys.join(" , ") };
            [set.assets.catalog.tr(action).to_string(), text]
        })
        .collect();
    s.runtime.list_rows.insert("ListInputs".into(), rows);
    // A click on a row starts the binding (the list's select callback).
    s.runtime.clickable.insert("/ListInputs".into());
    s.runtime.set("/ListLabelPage", &format!("{}/{pages}", page + 1));
    if page == 0 {
        s.runtime.disabled.insert("ListButtonPrev".into());
    }
    if page + 1 >= pages {
        s.runtime.disabled.insert("ListButtonNext".into());
    }
    Some(s)
}

/// Input settings dialog over the race (`DialogInputSettings`, opened from the race menu only):
/// the three sliders with their value entries, `ButtonApplyAll` and `ButtonQuit` ("Ok").
pub fn input_dialog(set: &MenuSet, v: &InputSettingsValues) -> Option<Screen> {
    let mut s = dialog(set, INPUT_SETTINGS)?;
    s.texts(&[
        ("/EntryAnalogSensitivity", &v.sensitivity.1),
        ("/EntryAnalogDeadZone", &v.dead_zone.1),
        ("/EntryRumbleIntensity", &v.rumble.1),
        ("ButtonApplyAll/EntryStrInt1", "Apply to all vehicles"),
        ("ButtonQuit/EntryStrInt1", "Ok"),
    ]);
    s.runtime.sliders.insert("/SliderAnalogSensitivity".into(), v.sensitivity.0);
    s.runtime.sliders.insert("/SliderAnalogDeadZone".into(), v.dead_zone.0);
    s.runtime.sliders.insert("/SliderRumbleIntensity".into(), v.rumble.0);
    Some(s)
}

/// Inputs page (`FrameConfigureInputs`) with the analog settings open (`FrameDialogInputSettings`):
/// `SliderAnalogSensitivity`, `SliderAnalogDeadZone`, `ButtonApplyAll` (here: the key bindings)
/// and `ButtonQuit` ("Ok"). The page's key list and rumble (no setting of ours) are hidden.
pub fn input_settings(set: &MenuSet, v: &InputSettingsValues) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameConfigureInputs")?;
    nav(&mut s, ("Inputs", "Input settings", "Inputs"), "Back");
    s.hide(&["FrameInputs", "CardSetDefaults"]);
    if !s.overlay(set, INPUT_SETTINGS) {
        return None;
    }
    s.texts(&[
        ("/EntryAnalogSensitivity", &v.sensitivity.1),
        ("/EntryAnalogDeadZone", &v.dead_zone.1),
        ("ButtonApplyAll/EntryStrInt1", "Apply to all vehicles"),
        ("ButtonQuit/EntryStrInt1", "Ok"),
    ]);
    s.runtime.sliders.insert("/SliderAnalogSensitivity".into(), v.sensitivity.0);
    s.runtime.sliders.insert("/SliderAnalogDeadZone".into(), v.dead_zone.0);
    s.hide(&["LabelRumbleIntensity", "SliderRumbleIntensity", "EntryRumbleIntensity"]);
    Some(s)
}

/// A series on [`playlist_choose`].
pub struct PlaylistRow {
    pub name: String,
    pub tracks: usize,
    /// Banner of the environment all its tracks share (analysis of the original executable); a mixed series has none.
    pub banner: Option<usize>,
}

/// Rows per page of [`playlist_choose`] (`GridCards`, 12 x 1).
pub const PLAYLIST_PAGE: usize = 12;

/// Series choice of the hot seat mode (`FramePlaylistChoose`, analysis of the original executable; reference
/// `nacht-2212/hs-04-serie-waehlen.png`): `rows` of page `page.0` (1-based) of `page.1`, `total` series.
pub fn playlist_choose(set: &MenuSet, rows: &[PlaylistRow], total: usize, page: (u32, u32)) -> Option<Screen> {
    let mut s = Screen::new(set, "FramePlaylistChoose")?;
    nav(&mut s, ("Hot Seat", "Select a series", "Hotseat"), "Back");
    for (id, text) in [("CardOfficialTracks", "Official Tracks"), ("CardMyTracks", "My Tracks"), ("CardDownloadedTracks", "Downloaded Tracks")] {
        card(&mut s, id, text, "Browse");
    }
    s.runtime.set("/EntryCount", &total.to_string());
    let models = vec![Some("MatchSettings"); rows.len()];
    let ids = s.fill_rows("GridCards", &models);
    for (id, r) in ids.iter().zip(rows) {
        s.runtime.set_literal(&format!("{id}/EntryName"), &r.name);
        s.runtime.set(&format!("{id}/EntryChallengesCount"), &r.tracks.to_string());
        s.runtime.set(&format!("{id}/EntryTracks"), if r.tracks == 1 { "Track" } else { "Tracks" });
        s.hide(&[&format!("{id}/EnumMedals")]);
        match r.banner {
            Some(t) => {
                s.runtime.images.insert(format!("{id}/ButtonBanner"), t);
            }
            None => s.hide(&[&format!("{id}/ButtonBanner")]),
        }
    }
    if page.1 <= 1 {
        s.hide(&["PagerGridCards"]);
    } else {
        pager(&mut s, page);
    }
    Some(s)
}

/// Header of the track choice as a part of `mode` (analysis of the original executable).
pub fn mode_header(s: &mut Screen, title: &str, icon: &str) {
    s.runtime.set("CardHeader/EntryStrInt1", title);
    s.runtime.set("CardHeader/EnumNat1", icon);
}

/// `msgid` with a player name for `$<%1$>` (TM colour push/pop around the name).
pub fn tr_name(set: &MenuSet, msgid: &str, name: &str) -> String {
    set.assets.catalog.tr(msgid).replace("$<%1$>", name).replace("%1", name)
}

/// Party play (`FrameMultiLocal`): hot seat ("On this computer"), split screen (our addition) and the LAN card, which
/// leads to `FrameNetworkLan`.
pub fn party(set: &MenuSet) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameMultiLocal")?;
    nav(&mut s, ("Party Play", "Choose a mode", "Hotseat"), "Back");
    card(&mut s, "CardHotSeat", "On this computer", "Hotseat");
    // Exe pairs the icon "Lan" with the text "On a local network" (de.mo: "Im lokalen Netzwerk").
    card(&mut s, "CardLan", "On a local network", "Lan");
    add_split_card(&mut s);
    card(&mut s, SPLIT_CARD, "Split screen", "Inputs");
    Some(s)
}

/// The split screen card of `FrameMultiLocal`.
pub const SPLIT_CARD: &str = "CardSplitScreen";

/// The original has no split screen: its card is a copy of `CardHotSeat` in the slot under it, one card pitch lower
/// (the pitch of `CardHotSeat` to `CardLan` in `FrameNavButtons`); the LAN card moves down by that pitch.
fn add_split_card(s: &mut Screen) {
    let (Some(hot), Some(lan)) = (s.root.find("CardHotSeat").cloned(), s.root.find("CardLan").map(|c| c.pos[1])) else { return };
    let pitch = hot.pos[1] - lan;
    let mut c = hot;
    c.translate(0.0, -pitch);
    c.id = Some(SPLIT_CARD.into());
    s.shift("CardLan", -pitch);
    if let Some(p) = s.root.find_mut("FrameNavButtons") {
        p.children.push(c);
    }
}

/// One seat of the split screen setup with a profile: its name (colour codes kept), avatar and the input device's
/// name (`None`: waiting for a device).
pub struct SplitSeat<'a> {
    pub name: &'a str,
    pub avatar: Option<usize>,
    pub device: Option<&'a str>,
    /// The device has keys to choose.
    pub keys: bool,
}

/// Settings of the split screen setup page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SplitSettings<'a> {
    /// Game mode, a msgid of the game's catalogue ("Time Attack", "Laps", "Race").
    pub mode: &'a str,
    /// "5:00"; `None` hides the row (a mode without a time limit).
    pub time_limit: Option<&'a str>,
    /// Label (msgid) and value of the mode's count ("Laps").
    pub count: Option<(&'a str, &'a str)>,
    /// Layout of the views (an own text, see [`own_texts`]); fixed for three and four players.
    pub layout: &'a str,
    pub layout_fixed: bool,
    /// Add-on modes of the match; `None` hides the row (no add-on that has a choice).
    pub extra: Option<&'a str>,
    /// Shown as it is under the seats.
    pub note: Option<&'a str>,
}

/// Two players share the keyboard, so only one of them has the mouse, with the driver's view and with portals.
/// Why an add-on cannot be ticked for a race (`tmf_mp::game::Clash`).
pub const NEEDS_OTHERS: &str = "|Modes|Needs a second player";
pub const NOT_TOGETHER: &str = "|Modes|Everybody starts at another time";
pub const NOT_FOR_POINTS: &str = "|Modes|Not with points against each other";
/// What items and co-op make of a time attack in split screen.
pub const ONE_RACE: &str = "|Modes|In a time attack everybody then starts together.";
pub const SPLIT_NOTE_LOOK: &str = "|Modes|The mouse belongs to player %1. The other one on the keyboard cannot look around; that takes a gamepad.";
pub const SPLIT_NOTE_AIM: &str = "|Modes|The mouse belongs to player %1. The other one on the keyboard cannot look around and cannot aim portals; that takes a gamepad.";

/// Distance of the added columns of the settings box to the data's column (`FrameGameMode`), to the left and right.
const SPLIT_COLUMN: f32 = 0.41;

/// Split screen setup, built from the hot seat page (`FrameHotSeatCreate`): game mode (`EnumGameMode`) and time limit
/// (`EntryTimeLimit`) in their rows of the settings box; left of them, as a copy of the mode's row, the player count
/// (`EnumSplitPlayers`, 2 to 4); right of them the screen layout (`EnumSplitLayout`, a copy too) and the mode's count
/// (`EntryRounds`, the data's "Tries" row with its own label); under the player count, only with add-ons, their modes
/// (`EnumSplitExtra`, a copy of the mode's row at the height of the time limit); one seat per player in `GridPlayerProfiles`. As on the
/// hot seat page a seat with a profile shows the model `Profile` (name, avatar, remove cross; the card opens the profile
/// choice), an empty one `ProfileAsk` ("Click to add a player"). Added: the account line reads "Input:" and the seat's
/// device ("Press a button to join" without one), and is a target of its own (`<card id>/EntryLogin`, the next free
/// device). A copy of it on the free left of the line (`<card id>/EntryKeys`) opens the keys of the device.
pub fn split_create(set: &MenuSet, seats: &[Option<SplitSeat>], v: &SplitSettings) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameHotSeatCreate")?;
    nav(&mut s, ("Split screen", "Register the Players", "Inputs"), "Back");
    let models: Vec<Option<&str>> = seats.iter().map(|c| Some(if c.is_some() { "Profile" } else { "ProfileAsk" })).collect();
    // One pitch for both models, only `Profile` is boxed.
    let ids = s.fill_rows("GridPlayerProfiles", &models);
    s.runtime.inner_buttons.insert("ButtonRemove".into());
    s.runtime.inner_buttons.insert("EntryLogin".into());
    s.runtime.inner_buttons.insert("EntryKeys".into());
    for (id, seat) in ids.iter().zip(seats) {
        match seat {
            Some(c) => {
                if c.keys {
                    add_seat_keys(&mut s, id);
                }
                s.runtime.set_literal(&format!("{id}/EntryNickname"), c.name);
                s.runtime.coded.insert(format!("{id}/EntryNickname"));
                match c.device {
                    Some(d) => s.runtime.set_literal(&format!("{id}/EntryLogin"), d),
                    None => s.runtime.set(&format!("{id}/EntryLogin"), "Press a button to join"),
                }
                s.runtime.set(&format!("{id}/LabelLogin"), if c.keys { "" } else { "Input:" });
                s.runtime.clickable.insert(format!("{id}/EntryLogin"));
                if let Some(t) = c.avatar {
                    s.runtime.images.insert(format!("{id}/ButtonAvatar"), t);
                }
            }
            None => {
                s.runtime.set(&format!("{id}/LabelClickToAdd"), "Click to add a player");
                s.runtime.hide(&format!("{id}/Login"));
            }
        }
    }
    if let Some(row) = s.root.find("FrameGameMode").cloned() {
        // Both frames stand at the same place in the data; their rows do not.
        let height = |id: &str| s.root.find(id).and_then(Item::extent).map_or(0.0, |e| (e[1] + e[3]) * 0.5);
        let lower = height("EntryTimeLimit") - height("EnumGameMode");
        let extra = v.extra.map(|_| ("SplitExtra", SPLIT_COLUMN, lower));
        for (name, dx, dy) in [("SplitPlayers", SPLIT_COLUMN, 0.0), ("SplitLayout", -SPLIT_COLUMN, 0.0)].into_iter().chain(extra) {
            let mut copy = row.clone();
            copy.translate(dx, dy);
            copy.id = Some(format!("Frame{name}"));
            for c in &mut copy.children {
                c.id = c.id.as_deref().map(|i| i.replace("GameMode", name));
            }
            if let Some(p) = s.root.find_mut("FrameSettings") {
                p.children.push(copy);
            }
        }
    }
    s.runtime.set("/LabelSplitPlayers", "Players");
    s.runtime.set_literal("/EnumSplitPlayers", &seats.len().to_string());
    s.runtime.clickable.insert("/EnumSplitPlayers".into());
    if let Some(f) = s.root.find_mut("FrameRounds") {
        f.translate(-SPLIT_COLUMN, 0.0);
    }
    s.runtime.set_literal("/EnumGameMode", &set.assets.catalog.tr(v.mode));
    s.runtime.clickable.insert("/EnumGameMode".into());
    match v.time_limit {
        Some(t) => {
            s.runtime.set_literal("/EntryTimeLimit", t);
            s.runtime.clickable.insert("/EntryTimeLimit".into());
        }
        None => s.hide(&["FrameTimeLimit"]),
    }
    match v.count {
        Some((label, n)) => {
            s.runtime.set("/LabelRounds", label);
            s.runtime.set_literal("/EntryRounds", n);
            s.runtime.clickable.insert("/EntryRounds".into());
        }
        None => s.hide(&["FrameRounds"]),
    }
    s.runtime.set("/LabelSplitLayout", "Layout");
    if let Some(extra) = v.extra {
        s.runtime.set("/LabelSplitExtra", "|Modes|Add-ons");
        s.runtime.set_literal("/EnumSplitExtra", extra);
        s.runtime.clickable.insert("/EnumSplitExtra".into());
        s.runtime.editable.insert("/EnumSplitExtra".into());
    }
    if let Some(note) = v.note
        && let Some(mut l) = set.frame("FrameDialogAskIncreaseCacheSize").and_then(|f| f.find("LabelMessage")).cloned()
        && let Some(p) = s.root.find_mut("FramePlayers")
        && let Some(grid) = p.find("GridPlayerProfiles").map(|g| g.pos[2])
    {
        l.shift_z(grid - l.pos[2]);
        l.id = Some("LabelSplitNote".into());
        p.children.push(l);
        // Free with up to four seats, which take two rows.
        s.center_at("LabelSplitNote", [-0.234, -0.3]);
        s.runtime.set_literal("/LabelSplitNote", note);
    }
    s.runtime.set_literal("/EnumSplitLayout", &set.assets.catalog.tr(v.layout));
    if v.layout_fixed {
        s.runtime.disabled.insert("EnumSplitLayout".into());
    } else {
        s.runtime.clickable.insert("/EnumSplitLayout".into());
    }
    s.runtime.editable.extend(["/EnumSplitPlayers", "/EnumGameMode", "/EntryTimeLimit", "/EntryRounds", "/EnumSplitLayout"].map(String::from));
    s.hide(&["LabelPlayerCount", "FrameNbPlayers", "QuadBgThumbnail"]);
    s.texts(&[("CardOk/EntryStrInt1", "Start")]);
    Some(s)
}

/// The card has no room beside the name of the device: the button stands where "Input:" is without it.
fn add_seat_keys(s: &mut Screen, card: &str) {
    fn copy(i: &mut Item) -> bool {
        let Some(mut c) = i.children.iter().find(|c| c.id.as_deref() == Some("EntryLogin")).cloned() else { return i.children.iter_mut().any(copy) };
        c.translate(SEAT_KEYS_LEFT, 0.0);
        c.id = Some("EntryKeys".into());
        // As wide as the free place: the rest would lie over the device and take its clicks.
        if let Some(mut b) = c.field("box").and_then(Value::as_floats).map(<[f32]>::to_vec) {
            let half = SEAT_KEYS_LEFT * 0.5;
            (b[0], b[3]) = (b[0] + b[3] - half, half);
            c.set_field("box", Value::Floats(b));
        }
        i.children.push(c);
        true
    }
    if s.root.find_mut(card).is_some_and(copy) {
        s.runtime.set(&format!("{card}/EntryKeys"), SEAT_KEYS);
        s.runtime.clickable.insert(format!("{card}/EntryKeys"));
    }
}

/// From the device's name to `LabelLogin`.
const SEAT_KEYS_LEFT: f32 = 0.117;

/// Split screen scoreboard: the hot seat result at the end of a match with all three of its buttons as the data
/// places them ("Revenge" and the right-hand button in a row, `ButtonQuit` below); the right-hand one changes the track.
pub fn split_result(set: &MenuSet, v: &HotSeatResultValues, avatar: Option<usize>) -> Option<Screen> {
    let mut s = hotseat_result(set, &HotSeatResultValues { last: true, ..v.clone() })?;
    // Buttons and winner's avatar as on the original's board (reference `hs-21-ergebnistafel.png`).
    s.texts(&[("ButtonNext/EntryStrInt1", "Next"), ("ButtonQuit/EntryStrInt1", "Quit")]);
    s.runtime.hidden.remove("ButtonQuit");
    if let Some(t) = avatar {
        s.runtime.hidden.remove("LabelAvatar");
        s.runtime.images.insert("/LabelAvatar".into(), t);
    }
    Some(s)
}

/// "Save Replay" (`ButtonReplay`) on [`split_result`], for races that are recorded: a copy of `ButtonQuit` in its place,
/// which moves down by the pitch of the two rows. The original has neither split screen nor such races.
pub fn add_save_replay(s: &mut Screen) {
    fn beside(it: &mut Item, id: &str, new: &Item) -> bool {
        if it.children.iter().any(|c| c.id.as_deref() == Some(id)) {
            it.children.push(new.clone());
            return true;
        }
        it.children.iter_mut().any(|c| beside(c, id, new))
    }
    let (Some(quit), Some(row)) = (s.root.find("ButtonQuit").cloned(), s.root.find("ButtonNext").map(|b| b.pos[1])) else { return };
    let pitch = row - quit.pos[1];
    let mut save = quit;
    save.id = Some("ButtonReplay".into());
    if beside(&mut s.root, "ButtonQuit", &save) {
        s.shift("ButtonQuit", -pitch);
        s.texts(&[("ButtonReplay/EntryStrInt1", "Save Replay")]);
    }
}

/// Result of a hot seat match (analysis of the original executable, reference `nacht-2212/hs-21`): the winner with picture,
/// the names in order, "Revenge" and "Next" in a row, "Quit" below.
pub fn hotseat_match_result(set: &MenuSet, headline: &str, ranking: &[&str], avatar: Option<usize>) -> Option<Screen> {
    let lines: Vec<String> = ranking.iter().enumerate().map(|(i, n)| format!("{}. {n}", i + 1)).collect();
    let mut s = hotseat_result(set, &HotSeatResultValues { headline: headline.into(), ranking: lines.join("\n"), last: true })?;
    s.texts(&[("ButtonNext/EntryStrInt1", "Next"), ("ButtonQuit/EntryStrInt1", "Quit")]);
    s.runtime.hidden.remove("ButtonQuit");
    s.runtime.hidden.remove("LabelAvatar");
    s.picture("LabelAvatar", avatar, [0.331, 0.223]);
    s.shift("LabelRanking", 0.018);
    Some(s)
}

/// Game mode of the hot seat page and the text of its entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotSeatLimit {
    Time(String),
    Tries(String),
}

/// Hot seat setup (`FrameHotSeatCreate`, "Register the Players"): game mode (`EnumGameMode`: "Time" with
/// `EntryTimeLimit`, or "Tries" with `EntryRounds`; analysis of the original executable), eight seats in `GridPlayerProfiles`
/// (`GridPlayerProfiles#<i>`) and `CardOk` ("Start"). A seat with a profile shows the card model
/// `Profile` (name, account, avatar, remove cross `ButtonRemove`), an empty seat the model `ProfileAsk` ("Click to
/// add a player"); both models are in the grid's data, the original keeps one profile per seat.
pub fn hotseat_create(set: &MenuSet, seats: &[Option<ProfileCard>], limit: &HotSeatLimit) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameHotSeatCreate")?;
    nav(&mut s, ("Hot Seat", "Register the Players", "Hotseat"), "Back");
    let models: Vec<Option<&str>> = seats.iter().map(|c| Some(if c.is_some() { "Profile" } else { "ProfileAsk" })).collect();
    // One pitch for both models, only `Profile` is boxed.
    let ids = s.fill_rows("GridPlayerProfiles", &models);
    s.runtime.inner_buttons.insert("ButtonRemove".into());
    for (id, seat) in ids.iter().zip(seats) {
        match seat {
            Some(c) => {
                s.runtime.set_literal(&format!("{id}/EntryNickname"), c.name);
                s.runtime.coded.insert(format!("{id}/EntryNickname"));
                match c.account {
                    Some(login) => s.runtime.set_literal(&format!("{id}/EntryLogin"), login),
                    None => s.runtime.set(&format!("{id}/EntryLogin"), "None"),
                }
                if let Some(t) = c.avatar {
                    s.runtime.images.insert(format!("{id}/ButtonAvatar"), t);
                }
            }
            None => {
                s.runtime.set(&format!("{id}/LabelClickToAdd"), "Click to add a player");
                // The model's `Login` frame lies outside the card (unused by the empty seat).
                s.runtime.hide(&format!("{id}/Login"));
            }
        }
    }
    // The player count buttons are not shown in the original (eight seats, `MenuHotSeatCreate_InitPlayerProfiles`).
    s.hide(&["LabelPlayerCount", "FrameNbPlayers"]);
    let (mode, entry, text, other) = match limit {
        HotSeatLimit::Time(t) => ("|HotSeat|Time", "/EntryTimeLimit", t, "FrameRounds"),
        HotSeatLimit::Tries(t) => ("|HotSeat|Tries", "/EntryRounds", t, "FrameTimeLimit"),
    };
    s.runtime.set_literal("/EnumGameMode", &set.assets.catalog.tr(mode));
    s.runtime.set_literal(entry, text);
    for id in ["/EnumGameMode", entry] {
        s.runtime.clickable.insert(id.to_string());
        s.runtime.editable.insert(id.to_string());
    }
    s.hide(&[other]);
    s.texts(&[("CardOk/EntryStrInt1", "Start")]);
    // As in the profile list: the avatar without the `BgIconBorder` frame.
    s.hide(&["QuadBgThumbnail"]);
    Some(s)
}

/// What the hot seat result shows between turns and at the end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HotSeatResultValues {
    /// "It's X's turn" between turns, "X wins the match!" at the end.
    pub headline: String,
    /// One line per player: rank, name, best time.
    pub ranking: String,
    /// End of the match: `ButtonRevenge` and `ButtonQuit` instead of `ButtonNext`.
    pub last: bool,
}

/// Gap the original leaves between the headline and the ranking (estimated: one line of the
/// ranking's `TextStaticMedium`, 0.06, plus a little air).
const RANKING_GAP: f32 = 0.07;

/// Hot seat scoreboard over the scene (`FrameDialogHotSeatResult`). The data has a small pair
/// on one row (`ButtonRevenge` left, `ButtonNext` right) and a large `ButtonQuit` below; showing
/// two of the three left them at different heights and widths. We use only the pair:
/// between turns "Quit" (left) and "Next" (right), at the end "Revenge" (left) and "Quit"
/// (right). The ranking label's box starts above the headline in the data (the original places its
/// text); it is moved to start one line below the headline.
pub fn hotseat_result(set: &MenuSet, v: &HotSeatResultValues) -> Option<Screen> {
    let mut s = dialog(set, "FrameDialogHotSeatResult")?;
    let (left, right) = if v.last { ("Revenge", "Quit") } else { ("Quit", "Next") };
    s.texts(&[
        ("/LabelWinner", &v.headline),
        ("/LabelRanking", &v.ranking),
        ("ButtonRevenge/EntryStrInt1", left),
        ("ButtonNext/EntryStrInt1", right),
    ]);
    s.hide(&["EnumCup", "LabelAvatar", "ButtonQuit"]);
    let headline = s.root.find("LabelWinner").map(|w| w.pos[1]);
    let top = s.root.find("LabelRanking").and_then(crate::scene::geometry).map(|(c, h)| c[1] + h[1]);
    if let (Some(w), Some(t)) = (headline, top) {
        s.shift("LabelRanking", w - RANKING_GAP - t);
    }
    Some(s)
}

/// Hot seat race menu (`FrameDialogHotSeatInGameMenu`): resume, give up the turn, quit.
pub fn hotseat_menu(set: &MenuSet) -> Option<Screen> {
    let mut s = dialog(set, "FrameDialogHotSeatInGameMenu")?;
    s.runtime.backdrops.insert("FrameDialogHotSeatInGameMenu>Quad".into());
    s.texts(&[("ButtonResume/EntryStrInt1", "Resume"), ("ButtonGiveUp/EntryStrInt1", "Give Up"), ("ButtonQuit/EntryStrInt1", "Quit")]);
    Some(s)
}

/// Options of the profile's "Advanced" page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdvancedValues {
    pub trail_hue: f32,
    pub solo_opponents: bool,
    pub show_avatars: bool,
    pub chat: bool,
    pub custom_car_models: bool,
    pub unlimited_horns: bool,
}

/// Check boxes of `FrameProfileAdvanced` (drawn checked through [`Runtime::selected`]).
pub const ADVANCED_CHECKS: [&str; 5] =
    ["ButtonAskOpponents", "ButtonEnableAvatars", "ButtonEnableChat", "ButtonCarSkinGeom", "ButtonUnlimitedHorns"];

/// Profile "Advanced" (`FrameProfileAdvanced`): trail colour (`BgColorTrailSlider` as a hue bar),
/// opponents in solo races and the multiplayer options as check boxes. Auto-connect and the
/// account button belong to the online account and are hidden.
pub fn profile_advanced(set: &MenuSet, v: &AdvancedValues) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameProfileAdvanced")?;
    nav(&mut s, ("Profile", "Advanced", "ProfileAdvanced"), "Back");
    s.hide(&["LabelAutoConnect", "ButtonAutoConnect", "ButtonDisconnectAccount"]);
    s.runtime.sliders.insert("/BgColorTrailSlider".into(), v.trail_hue);
    let on = [v.solo_opponents, v.show_avatars, v.chat, v.custom_car_models, v.unlimited_horns];
    for (id, on) in ADVANCED_CHECKS.iter().zip(on) {
        if on {
            s.runtime.selected.insert(id.to_string());
        }
    }
    Some(s)
}

/// A track in the editor's "Load Track" list: shown name and gold time (empty if none).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadEntry {
    pub name: String,
    pub gold: String,
}

/// Cards per page of `FrameDialogLoadChallenge` (its grid has 12 rows).
pub const LOAD_PAGE: usize = 12;

/// Editors page with the track choice open (`FrameDialogLoadChallenge`), as after "Load Track":
/// page `page` of `entries` in `GridChallenges` (`GridChallenges#<i>`), `CardOk`. The folder
/// tree, file tools and the preview card of the original are hidden.
pub fn editors_load(set: &MenuSet, folder: &str, entries: &[LoadEntry], page: usize) -> Option<Screen> {
    let mut s = editors(set)?;
    if !s.overlay(set, "FrameDialogLoadChallenge") {
        return None;
    }
    s.texts(&[("/EntryPath", folder), ("/EntryCount", &entries.len().to_string()), ("CardOk/EntryStrInt1", "Ok")]);
    let first = (page * LOAD_PAGE).min(entries.len());
    let shown = &entries[first..(first + LOAD_PAGE).min(entries.len())];
    for (id, e) in s.fill_rows("GridChallenges", &vec![Some("ClassicChallengeInfo"); shown.len()]).iter().zip(shown) {
        s.runtime.set_literal(&format!("{id}/EntryName"), &e.name);
        s.runtime.set(&format!("{id}/EntryGoldTime"), &e.gold);
    }
    s.hide(&[
        "FrameOptions",
        "SelectedChallengeCard",
        "ButtonUp",
        "ButtonRemove",
        "ButtonBanner",
        "ButtonBannerGrey",
        "EntryCopperString",
        "QuadIconMedal",
    ]);
    if entries.len() <= LOAD_PAGE {
        s.hide(&["PagerGridChallenges"]);
    } else {
        pager_fast_buttons(&mut s, entries.len().div_ceil(LOAD_PAGE) as u32);
        s.runtime.set("/LabelPageCounter", &format!("{}/{}", page + 1, entries.len().div_ceil(LOAD_PAGE)));
    }
    Some(s)
}

/// Solo race menu (`FrameDialogQuitRace`, Escape while racing): the five entries of the original
/// in the order of the reference (restart in official mode, challenge rankings, select
/// opponents, input settings, 3D glasses settings) and Resume / Quit below. The "Custom"
/// variants and the editor card of the frame are online or advanced-menu entries and stay
/// hidden. The window and its title are `Bgs1` (blurred scene), the buttons `Bgs1InRace`
/// (plain), as in the data.
pub fn race_menu(set: &MenuSet) -> Option<Screen> {
    race_menu_with(set, None)
}

/// `save_tries`: whether every attempt becomes a replay, with an own button for it ([`TRIES_BUTTON`]).
pub fn race_menu_with(set: &MenuSet, save_tries: Option<bool>) -> Option<Screen> {
    let mut s = dialog(set, RACE_MENU)?;
    // Labels come from the frame (`Restart in Official Mode`, `Select Opponents`, ... in the
    // player's language), as in the reference (`Gegner wählen`, `3D-Brillen-Einstellungen`).
    s.texts(&[
        ("ButtonOfficial/EntryStrInt1", "Restart in Official Mode"),
        ("ButtonChallengeRankings/EntryStrInt1", "View Challenge rankings"),
        ("ButtonSelectOpponents/EntryStrInt1", "Select Opponents"),
        ("ButtonInputSettings/EntryStrInt1", "Input Settings"),
        ("ButtonStereoscopySettings/EntryStrInt1", "3D Glasses Settings"),
        ("ButtonResume/EntryStrInt1", "Resume"),
        ("ButtonQuit/EntryStrInt1", "Quit"),
    ]);
    s.runtime.backdrops.insert("FrameDialogQuitRace>QuadBg_ 1".into());
    s.hide(&["ButtonOfficialCustom", "ButtonChallengeRankingsCustom", "ButtonEditor"]);
    // Official-mode restart and the challenge rankings need a connection: the original's offline menu has three
    // entries, the first at the second row of the five-entry stack (reference shot 14: rows y 278/303/328 at 1080x607).
    s.hide(&["ButtonOfficial", "ButtonChallengeRankings"]);
    // Opponents are offered when the track has ghosts (the client lifts this); the original shows
    // the card enabled, so it only looks greyed while there is nothing to choose.
    s.runtime.disabled.insert("ButtonSelectOpponents".to_string());
    // The disabled text colour of the style is dark blue: unreadable on the grey button.
    s.runtime.colors.insert("ButtonSelectOpponents/EntryStrInt1".to_string(), [0.72, 0.72, 0.72, 1.0]);
    if let Some(on) = save_tries {
        let grid = s.root.find_mut("Grid")?;
        let mut own = grid.children.iter().find(|c| c.id.as_deref() == Some("ButtonInputSettings"))?.clone();
        own.id = Some(TRIES_BUTTON.into());
        grid.children.push(own);
        s.texts(&[("ButtonSaveTries/EntryStrInt1", if on { "Save every attempt: on" } else { "Save every attempt: off" })]);
    }
    s.stack_cards("Grid", &["ButtonOfficial", "ButtonSelectOpponents", "ButtonInputSettings", "ButtonStereoscopySettings", TRIES_BUTTON]);
    for id in ["ButtonOfficial", "ButtonChallengeRankings", "ButtonSelectOpponents", "ButtonInputSettings", "ButtonStereoscopySettings", TRIES_BUTTON] {
        s.shift(id, -RACE_MENU_DROP);
    }
    Some(s)
}

/// Distance the entries sit below the top of their grid, in menu units (measured).
const RACE_MENU_DROP: f32 = 0.0694;

pub const RACE_MENU: &str = "FrameDialogQuitRace";

/// Own row of the race menu.
pub const TRIES_BUTTON: &str = "ButtonSaveTries";

/// What the 3D glasses dialog shows: stereo on or off and the four slider positions 0..1 (strength, separation,
/// screen distance, colour factor). The bindings `DialogStereoscopySettings_Strength` .. `_ColorFactor` name the
/// values only; their ranges are read off the one reference (`abgleich/orig/15-3d-brillen.png`, defaults
/// Stärke 100%, Trennung 0.05, Annäherung 8, Farbe 1 with the cursors at 0.49, 0.06, 0.78, 1.0 of their travel):
/// strength 0..200 %, separation 0..1, screen distance 1..10, colour 0..1. **Draft**: one picture, no exe values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StereoValues {
    pub on: bool,
    pub sliders: [f32; 4],
}

impl StereoValues {
    /// The defaults of the reference (button "Default values").
    pub const DEFAULT_SLIDERS: [f32; 4] = [0.5, 0.05, 7.0 / 9.0, 1.0];

    pub fn new() -> StereoValues {
        StereoValues { on: false, sliders: Self::DEFAULT_SLIDERS }
    }
}

impl Default for StereoValues {
    fn default() -> Self {
        Self::new()
    }
}

/// Slider ids of the 3D glasses dialog with their entries, in the order of [`StereoValues::sliders`].
pub const STEREO_SLIDERS: [(&str, &str); 4] =
    [("SliderStrength", "EntryStrength"), ("SliderSeparation", "EntrySeparation"), ("SliderScreenDist", "EntryScreenDist"), ("SliderColorFactor", "EntryColorFactor")];

/// Entry text of stereo slider `i` at position `pos` as the reference prints it ("100%", "0.05", "8", "1").
pub fn stereo_entry(i: usize, pos: f32) -> String {
    let p = pos.clamp(0.0, 1.0);
    match i {
        0 => format!("{:.0}%", p * 200.0),
        1 => format!("{:.2}", p),
        2 => format!("{:.0}", 1.0 + p * 9.0),
        _ => {
            let v = (p * 100.0).round() / 100.0;
            if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.2}") }
        }
    }
}

/// 3D glasses dialog (`FrameDialogStereoscopySettings`, `DialogStereoscopySettings`) from the race menu. The
/// original shows `ButtonEnable` while stereo is off and `ButtonDisable` while it is on; the reference shows the
/// advanced frame (separation, convergence, colour, head tracking, mode "Anaglyph") as well. Head tracking needs
/// tracking hardware: its button stays as drawn, without function. No stereo image is behind the buttons.
pub fn stereoscopy_settings(set: &MenuSet, v: &StereoValues) -> Option<Screen> {
    let mut s = dialog(set, "FrameDialogStereoscopySettings")?;
    s.texts(&[
        ("ButtonQuit/EntryStrInt1", "Resume"),
        ("ButtonDefaultValues/EntryStrInt1", "Default values"),
        ("ButtonEnable/EntryStrInt1", "Enable"),
        ("ButtonDisable/EntryStrInt1", "Disable"),
        ("ButtonHeadTrack/EntryStrInt1", "HeadTrack"),
    ]);
    // An enum with a text style shows its value as text only when it is literal.
    s.runtime.set_literal("/EnumMode", set.assets.catalog.tr("Anaglyph"));
    // Reference: the mode in the blue of `TextValueSmall` state 0, the values orange in dark fields (entry state 1).
    if let Some(c) = set.assets.styles.get("TextValueSmall").and_then(|st| st.text.first()) {
        s.runtime.colors.insert("/EnumMode".into(), c.color);
    }
    for (_, entry) in STEREO_SLIDERS {
        s.runtime.editable.insert(format!("/{entry}"));
    }
    s.hide(&[if v.on { "ButtonEnable" } else { "ButtonDisable" }]);
    for (i, ((slider, entry), value)) in STEREO_SLIDERS.iter().zip(v.sliders).enumerate() {
        s.runtime.sliders.insert(format!("/{slider}"), value);
        s.runtime.set_literal(&format!("/{entry}"), &stereo_entry(i, value));
    }
    Some(s)
}

/// What the race HUD shows in one frame; texts already formatted (`0:16.18`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RaceHudValues {
    pub time: String,
    pub speed: String,
    pub distance: Option<String>,
    pub challenge_name: String,
    pub author: String,
    /// 3, 2, 1 while counting down, 0 for "Go!".
    pub countdown: Option<u8>,
    /// Seconds since the current countdown quad appeared (its effect).
    pub countdown_age: f32,
    pub checkpoint: Option<CheckpointHud>,
    /// Lap being driven and lap count, on multi-lap tracks.
    pub laps: Option<(u32, u32)>,
    /// Stunts score, or the respawn count on Platform, in the score box.
    pub score: Option<String>,
    pub best: Option<String>,
    pub previous: Option<String>,
    /// Attempts on the track, a row below the best and the previous time (own option, off at first).
    pub tries: Option<String>,
    /// `LabelRaceMessage`.
    pub message: Option<String>,
    /// Cards of `FramePositions` (top left): the ghost or record raced against.
    pub positions: Vec<PositionCard>,
    /// Hot seat: a card per player in seat order (`FrameTimers`), empty otherwise.
    pub hotseat: Vec<HotSeatCard>,
    /// Time left in a mode with a time limit ("4:01"), the network interface's `FrameCountDownEndMatch`.
    pub time_left: Option<String>,
    pub net: Option<NetHud>,
    /// Drawn by the client over the interface.
    pub crosshair: Option<Crosshair>,
    /// Drawn by the client over the interface.
    pub item: Option<ItemHud>,
    /// The same.
    pub football: Option<FootballHud>,
    /// The same: life of the car on a track with towers, 0 to 1.
    pub life: Option<f32>,
}

/// The tank and the points of a player in car football.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FootballHud {
    /// Percent; `None`: no thrust in this match.
    pub tank: Option<u8>,
    pub boosting: bool,
    pub color: [f32; 3],
    /// What a key or button does and what is printed on it.
    pub keys: Vec<(String, Vec<String>)>,
    pub points: String,
    /// What the player just got points for, the newest last.
    pub praise: Vec<String>,
}

/// The item in hand and what comes at the car. Pictures are numbers in `tmf_modes::items::Item::ALL`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemHud {
    pub picture: Option<usize>,
    /// Of the picture; 1 = fills its field.
    pub size: f32,
    pub name: String,
    pub hint: Option<String>,
    /// What the key or button for it says.
    pub key: String,
    pub danger: Option<ItemDanger>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ItemDanger {
    pub picture: usize,
    /// Where it comes from: -1 left, 1 right.
    pub side: f32,
    /// 0 far, 1 there.
    pub near: f32,
    pub lit: bool,
}

/// What only a network race shows (manual p. 24, items 1 and 9).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetHud {
    /// Own rank, once there is one, and the number of players.
    pub rank: Option<(Option<usize>, usize)>,
    /// The ranking beside the clock, at most [`RANK_ROWS`].
    pub rows: Vec<RankRow>,
    pub chat: Option<ChatHud>,
    /// Line of a running or just ended vote, with format codes.
    pub vote: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatHud {
    /// All lines, oldest first, with format codes.
    pub text: String,
    /// The large window instead of the last lines.
    pub open: bool,
    /// What is being written.
    pub entry: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RankRow {
    pub rank: usize,
    pub name: String,
    pub score: String,
}

/// Where a player aims with portals: half a ring for each of the two.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Crosshair {
    pub colors: [[f32; 3]; 2],
    /// This one stands somewhere: its half is filled.
    pub stands: [bool; 2],
    /// A portal fits where the player looks.
    pub fits: bool,
}

/// Card of a hot seat player (`CardHotSeatPlayer<n>`, analysis of the original executable).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HotSeatCard {
    pub name: String,
    /// Best time, empty without one.
    pub score: String,
    /// Time or tries left (0..=1).
    pub left: f32,
}

/// Time left as the network race shows it (manual p. 24, item 6: "4:01"): minutes and seconds, a started second
/// counted in full so that 0:00 is the end.
pub fn time_left_clock(ms: u32) -> String {
    let s = ms.div_ceil(1000);
    format!("{}:{:02}", s / 60, s % 60)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PositionCard {
    pub name: String,
    pub score: String,
    /// The blue card of the player's own record (model `PositionActive`) instead of a grey one.
    pub active: bool,
    /// Medal shown on the card's round icon: 1 bronze .. 4 author.
    pub medal: Option<u8>,
    /// Picture for the round icon (a menu texture, e.g. the player's flag); a medal wins over it.
    pub icon: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CheckpointHud {
    pub time: String,
    /// Difference to the best run; `true` = ahead.
    pub delta: Option<(String, bool)>,
    pub lap_time: Option<String>,
}

/// Root of the solo race interface ([`crate::set::RACE_ROOT`]).
pub const RACE_HUD: &str = crate::set::RACE_ROOT.0;

/// The solo race HUD (`UiDriving2SingleRootCommon` with `FrameRaceCommon`): the parts a solo race
/// never shows are hidden; [`Screen::set_race_hud`] fills it each frame.
pub fn race_hud(set: &MenuSet) -> Option<Screen> {
    let mut s = Screen::new(set, RACE_HUD)?;
    // The remaining time is a part of the network interface only; it goes into the solo root at `FrameNet`'s place.
    if let Some(mut f) = set.frame(crate::set::NET_FRAME.0).and_then(|f| f.find(TIME_LEFT)).cloned() {
        let [x, y] = crate::set::NET_FRAME_POS;
        f.translate(x, y);
        s.root.children.push(f);
    }
    let [x, y] = crate::set::NET_FRAME_POS;
    if let Some(mut f) = set.frame(crate::set::NET_FRAME.0).and_then(|f| f.find(NET_INTERFACE)).cloned() {
        f.translate(x, y);
        s.root.children.push(f);
    }
    if let Some(mut f) = set.frame(crate::set::NET_FRAME.0).and_then(|f| f.find(VOTE_LINE)).cloned() {
        f.translate(x, y);
        s.root.children.push(f);
    }
    if let Some(mut f) = set.frame(CHAT).cloned() {
        let [x, y] = crate::set::CHAT_FRAME_POS;
        f.translate(x, y);
        s.root.children.push(f);
    }
    s.runtime.tail.extend([("/LabelHistory".into(), CHAT_LINES), ("/LabelHistoryUnfold".into(), CHAT_LINES_OPEN)]);
    if let Some(card) = set.frame(crate::set::RANK_CARD.0) {
        for i in 0..RANK_ROWS {
            let mut c = card.clone();
            // The list control clones the frame per row; as a card its texts have keys of their own.
            (c.id, c.class) = (Some(format!("{RANK_LIST}#{i}")), crate::classes::CGAME_CONTROL_CARD);
            c.translate(x + RANK_LIST_POS[0], y + RANK_LIST_POS[1] - i as f32 * RANK_ROW);
            s.root.children.push(c);
        }
    }
    if let Some(f) = s.root.find_mut("FrameLocalPlayerScores") {
        add_tries_rows(f);
    }
    s.set_race_hud(&RaceHudValues::default());
    Some(s)
}

/// Rows for the number of attempts in the form of "Best" and "Previous": one for each place that can be the first free
/// one. The original counts attempts in the hot seat only, so the place is ours.
fn add_tries_rows(frame: &mut Item) {
    let row = |f: &Item, id: &str| f.find(id).cloned();
    let (Some(label), Some(entry), Some(below)) =
        (row(frame, "LabelBestLocalPlayerScore"), row(frame, "EntryBestLocalPlayerScore"), row(frame, "EntryPrevLocalPlayerScore"))
    else {
        return;
    };
    let step = below.pos[1] - entry.pos[1];
    for i in 0..3 {
        for (item, id) in [(&label, "LabelTries"), (&entry, "EntryTries")] {
            let mut c = item.clone();
            c.id = Some(format!("{id}{i}"));
            c.translate(0.0, i as f32 * step);
            frame.children.push(c);
        }
    }
}

/// Remaining time of the match with its sand timer icon, in `FrameNet.Frame.Gbx`.
const TIME_LEFT: &str = "FrameCountDownEndMatch";

/// Own rank, number of spectators and the bar at the bottom, in `FrameNet.Frame.Gbx`.
const NET_INTERFACE: &str = "FrameRaceNetInterface";
const RANK_LIST: &str = "FrameCheckPointList";
const VOTE_LINE: &str = "CallVoteLabel";
const CHAT: &str = crate::set::CHAT_FRAME.0;
/// Lines of the small chat (analysis of the original executable shows the last five) and `MaxLine` of the large one.
const CHAT_LINES: usize = 5;
const CHAT_LINES_OPEN: usize = 28;
/// Place of `FrameCheckPointList` in `FrameNet`; its box is six cards high.
const RANK_LIST_POS: [f32; 2] = [-1.46875, -1.296875];
const RANK_ROW: f32 = 0.03125;
pub const RANK_ROWS: usize = 6;


/// Icon names of the medals on position cards (`BgsChallengeMedals`), bronze to author.
const POSITION_MEDALS: [&str; 4] = ["MedalBronze", "MedalSilver", "MedalGold", "MedalNadeo"];

/// Checkpoint delta colours: `$00d` ahead, `$d00` behind (analysis of the original executable).
const DELTA_AHEAD: [f32; 4] = [0.0, 0.0, 0.867, 1.0];
const DELTA_BEHIND: [f32; 4] = [0.867, 0.0, 0.0, 1.0];

impl Screen {
    /// Replaces the HUD's runtime values with `v`.
    pub fn set_race_hud(&mut self, v: &RaceHudValues) {
        let r = &mut self.runtime;
        r.texts.clear();
        r.hidden.clear();
        r.colors.clear();
        r.coded.retain(|k| !k.starts_with("GridPositions#") && !k.starts_with(RANK_LIST));
        self.hide(&[
            // Not in a solo race: downloads, pack info, links, multiplayer
            // positions, stunt names, official-race tag, race messages, the ad under the time.
            "FrameDownload",
            "FramePackDescInfo",
            "UrlLinks",
            "FrameStuntsInfo",
            "FrameOfficial",
            "LabelNoMoveMessage",
            "LabelDynAdvert",
            "EntryCheckPointPosition",
        ]);
        self.texts(&[
            ("/EntryRaceTime", &v.time),
            ("/EntrySpeed", &v.speed),
            ("/EntryChallengeName", &v.challenge_name),
            ("/EntryChallengeAuthor", &v.author),
        ]);
        self.literal(&["/EntryChallengeName", "/EntryChallengeAuthor"]);
        for (value, frame) in [(&v.time, "FrameRaceTime"), (&v.speed, "FrameSpeed")] {
            if value.is_empty() {
                self.hide(&[frame]);
            }
        }
        match &v.distance {
            Some(d) => self.runtime.set("/EntryDistance", d),
            None => self.hide(&["EntryDistance", "LabelMeters"]),
        }
        let digit = |n: u8| match n {
            0 => "QuadGo",
            1 => "Quad1",
            2 => "Quad2",
            _ => "Quad3",
        };
        let shown = v.countdown.map(digit);
        for q in ["Quad3", "Quad2", "Quad1", "QuadGo"] {
            if shown != Some(q) {
                self.runtime.hide(q);
            }
        }
        self.runtime.shown_for.clear();
        if let Some(q) = shown {
            self.runtime.shown_for.insert(format!("/{q}"), v.countdown_age);
        }
        match &v.checkpoint {
            Some(cp) => {
                self.runtime.set("/EntryCheckPointTime", &cp.time);
                match &cp.delta {
                    Some((d, ahead)) => {
                        self.runtime.set("/EntryCheckPointDeltaTime", d);
                        self.runtime.colors.insert("/EntryCheckPointDeltaTime".into(), if *ahead { DELTA_AHEAD } else { DELTA_BEHIND });
                    }
                    None => self.hide(&["EntryCheckPointDeltaTime"]),
                }
                match &cp.lap_time {
                    Some(t) => self.runtime.set("/LabelLapTime", t),
                    None => self.hide(&["LabelLapTime"]),
                }
            }
            None => self.hide(&["FrameCheckPointInfo"]),
        }
        match v.laps {
            Some((lap, count)) => self.texts(&[("/EntryLapIndex", &lap.to_string()), ("/EntryLapCount", &count.to_string())]),
            None => self.hide(&["FrameLaps"]),
        }
        match &v.time_left {
            Some(t) => self.runtime.set("/EntryCountDownEndMatch", t),
            None => self.hide(&[TIME_LEFT]),
        }
        // Nobody can only watch yet.
        self.hide(&["FrameSpectators"]);
        match v.net.as_ref().and_then(|n| n.rank) {
            Some((rank, of)) => {
                self.runtime.set("/EntryPlayerCount", &of.to_string());
                match rank {
                    Some(r) => self.runtime.set("/EntryPlayerPosition", &r.to_string()),
                    None => self.hide(&["EntryPlayerPosition"]),
                }
            }
            None => self.hide(&["FramePosition"]),
        }
        if v.net.is_none() {
            self.hide(&[NET_INTERFACE]);
        }
        match v.net.as_ref().and_then(|n| n.vote.as_ref()) {
            Some(line) => {
                self.runtime.set_literal("/CallVoteLabel", line);
                self.runtime.coded.insert("/CallVoteLabel".into());
            }
            None => self.hide(&[VOTE_LINE]),
        }
        match v.net.as_ref().and_then(|n| n.chat.as_ref()) {
            Some(c) => {
                // Paging and the pictures of who writes are not built.
                self.hide(&["ButtonChatNext", "ButtonChatPrevious", "ButtonChatFold", "ButtonChatFold2", "FrameChatBorder>QuadBgButton", "FrameChatUnfold>QuadBgButton", "FrameChatAvatarControl"]);
                self.hide(&[if c.open { "FrameChatBorder" } else { "FrameChatUnfold" }]);
                for key in ["/LabelHistory", "/LabelHistoryUnfold"] {
                    self.runtime.set_literal(key, &c.text);
                    self.runtime.coded.insert(key.into());
                }
                match &c.entry {
                    Some(t) => {
                        self.runtime.set_literal("/OverlayChatInput", t);
                        self.runtime.editable.insert("/OverlayChatInput".into());
                    }
                    None => self.hide(&["OverlayChatInput"]),
                }
            }
            None => self.hide(&[CHAT]),
        }
        for i in 0..RANK_ROWS {
            let id = format!("{RANK_LIST}#{i}");
            // The manual's picture shows the bars of empty rows too; without any time there are none (the original on a
            // server, 14.11.2026).
            match v.net.as_ref().filter(|n| !n.rows.is_empty()).map(|n| n.rows.get(i)) {
                Some(Some(row)) => {
                    self.runtime.set_literal(&format!("{id}/LabelRank"), &format!("{}.", row.rank));
                    self.runtime.set_literal(&format!("{id}/LabelPlayerName"), &row.name);
                    self.runtime.coded.insert(format!("{id}/LabelPlayerName"));
                    self.runtime.set_literal(&format!("{id}/LabelScore"), &row.score);
                    if i == 0 {
                        // White for the first only, as on p. 24 of the manual.
                        self.runtime.colors.insert(format!("{id}/LabelScore"), [1.0; 4]);
                    }
                }
                Some(None) => ["LabelRank", "LabelPlayerName", "LabelScore"].iter().for_each(|l| self.runtime.hide(&format!("{id}/{l}"))),
                None => self.runtime.hide(&id),
            }
        }
        match &v.score {
            Some(p) => self.runtime.set("/LabelTotalStuntPoints", p),
            None => self.hide(&["FrameTotalStuntsPoints"]),
        }
        if v.hotseat.is_empty() {
            self.hide(&["FrameTimers"]);
        }
        for k in 1..=if v.hotseat.is_empty() { 0 } else { 8 } {
            let id = format!("CardHotSeatPlayer{k}");
            match v.hotseat.get(k - 1) {
                Some(c) => {
                    self.runtime.set_literal(&format!("{id}/EntryPlayerName"), &c.name);
                    self.runtime.coded.insert(format!("{id}/EntryPlayerName"));
                    self.runtime.set(&format!("{id}/EntryPlayerBestScore"), &c.score);
                    self.runtime.sliders.insert(format!("{id}/RangeTimeLeft"), c.left);
                }
                None => self.runtime.hide(&id),
            }
        }
        if v.positions.is_empty() {
            self.hide(&["FramePositions"]);
        } else {
            let models: Vec<Option<&str>> = v.positions.iter().map(|p| Some(if p.active { "PositionActive" } else { "Position" })).collect();
            self.fill_models("GridPositions", &models, 0);
            for (i, p) in v.positions.iter().enumerate() {
                if p.medal.is_some() {
                    self.runtime.set(&format!("GridPositions#{i}/EntryStrInt1"), &p.name);
                } else {
                    self.runtime.set_literal(&format!("GridPositions#{i}/EntryStrInt1"), &p.name);
                    // A nickname keeps its colour codes (reference 426: the player card shows them).
                    self.runtime.coded.insert(format!("GridPositions#{i}/EntryStrInt1"));
                }
                // The cards keep the normal text state: white name with shadow, dark grey LED score (TMVS reference 426
                // and 0612b/000, /003). The blue bold text of screenshot_232735 comes from the mod running there.
                let score = format!("GridPositions#{i}/EntryStrInt2");
                // The note of a mode has no score: no empty field under it.
                if p.score.is_empty() { self.runtime.hide(&score) } else { self.runtime.set(&score, &p.score) }
                let icon = format!("GridPositions#{i}/QuadIcon");
                if !p.active {
                    self.runtime.hide(&format!("GridPositions#{i}/BaseNod2"));
                }
                // The card model's stand-in link/replay icon gives way to the medal or the player's picture.
                match (p.medal.and_then(|m| POSITION_MEDALS.get(usize::from(m).wrapping_sub(1))), p.icon) {
                    (Some(name), _) => {
                        self.runtime.styles.insert(icon.clone(), "MedalsBig".into());
                        self.runtime.icons.insert(icon, (*name).into());
                    }
                    (None, Some(tex)) => {
                        self.runtime.images.insert(icon, tex);
                    }
                    (None, None) => self.runtime.hide(&icon),
                }
            }
        }
        let free = usize::from(v.best.is_some()) + usize::from(v.previous.is_some());
        for i in 0..3 {
            match v.tries.as_ref().filter(|_| i == free) {
                Some(n) => {
                    self.runtime.set(&format!("/LabelTries{i}"), "|HotSeat|Tries");
                    self.runtime.set_literal(&format!("/EntryTries{i}"), n);
                }
                None => ["LabelTries", "EntryTries"].iter().for_each(|id| self.runtime.hide(&format!("{id}{i}"))),
            }
        }
        match &v.message {
            Some(m) => self.runtime.set("/LabelRaceMessage", m),
            None => self.hide(&["LabelRaceMessage"]),
        }
        if v.best.is_none() && v.previous.is_none() && v.tries.is_none() {
            self.hide(&["FrameLocalPlayerScores"]);
        }
        match &v.best {
            Some(b) => self.runtime.set("/EntryBestLocalPlayerScore", b),
            None => self.hide(&["EntryBestLocalPlayerScore", "LabelBestLocalPlayerScore"]),
        }
        match &v.previous {
            Some(p) => self.runtime.set("/EntryPrevLocalPlayerScore", p),
            None => self.hide(&["EntryPrevLocalPlayerScore", "LabelPrevLocalPlayerScore"]),
        }
    }
}

/// What the race result (`FrameDialogChallengeResult`) shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResultValues {
    /// The run just finished, formatted in the mode's unit.
    pub new_score: String,
    pub best_score: Option<String>,
    /// Medals owned on the track: 0 none, 1 bronze, 2 silver, 3 gold, 4 author ("Nadeo").
    pub medals: u8,
    pub track: String,
    pub author: String,
    /// Scores are points (stunts): the labels read "New score" / "Best score" instead of times.
    pub points: bool,
}

pub const RESULT: &str = "FrameDialogChallengeResult";
const RESULT_NEW_TIME: [f32; 4] = [0.102, 0.459, 1.0, 1.0];

/// The race result over the scene: times, medals, "Retry" (`ButtonRetry`) and "Quit"
/// (`ButtonQuit`), the replay controls, "Save Replay" (`ButtonReplay`) and "Challenge other players"
/// (`ButtonSendScore`, no frame behind it in our menu data, so it does nothing) as in the original; editing
/// and official races are hidden.
pub fn challenge_result(set: &MenuSet, v: &ResultValues) -> Option<Screen> {
    let mut s = dialog(set, RESULT)?;
    s.texts(&[
        ("/LabelNewTimeValue", &v.new_score),
        ("/LabelTrackName", &v.track),
        ("/LabelTrackAuthor", &v.author),
        ("ButtonRetry/EntryStrInt1", "Retry"),
        ("ButtonQuit/EntryStrInt1", "Quit"),
        ("ButtonReplay/EntryStrInt1", "Save Replay"),
        ("ButtonSendScore/EntryStrInt1", "Challenge other players"),
    ]);
    s.literal(&["/LabelTrackName", "/LabelTrackAuthor"]);
    // First state of `TextValueSmall` (26,117,255); the reference shot shows the new time in it, best time white.
    s.runtime.colors.insert("/LabelNewTimeValue".into(), RESULT_NEW_TIME);
    match &v.best_score {
        Some(b) => s.runtime.set("/LabelBestTimeValue", b),
        None => s.hide(&["LabelBestTime", "LabelBestTimeValue"]),
    }
    if v.points {
        s.texts(&[("/LabelNewTime", "New score"), ("/LabelBestTime", "Best score")]);
    }
    s.hide(&["ButtonEdit", "ButtonRetryOfficial", "LabelOfficialTime", "LabelOfficialTimeValue", "LabelDynAdvert"]);
    for (i, q) in ["QuadMedalBronze", "QuadMedalSilver", "QuadMedalGold", "QuadMedalNadeo"].into_iter().enumerate() {
        if v.medals <= i as u8 {
            s.runtime.hide(q);
        }
    }
    Some(s)
}

/// [`challenge_result`] of a race in a campaign made in a folder. The game's result has no way to the next track; the one
/// after a race of a hot seat series has ("Next", `ButtonNext`). That word stands here on the button that would send the
/// time to other players, which such a time is not for. `next`: there is another track.
pub fn campaign_result(set: &MenuSet, v: &ResultValues, next: bool) -> Option<Screen> {
    let mut s = challenge_result(set, v)?;
    if next {
        s.runtime.set("ButtonSendScore/EntryStrInt1", "Next");
    } else {
        s.hide(&["ButtonSendScore"]);
    }
    Some(s)
}

/// What the replay viewer shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplayViewValues {
    pub time: String,
    /// Playback speed as shown (`1x`, `0.5x`).
    pub speed: String,
    pub paused: bool,
    pub track: String,
    pub author: String,
}

/// The controls [`replay_viewer`] shows: texts of the top band, transport buttons, camera and quit.
pub const REPLAY_VIEWER_CONTROLS: [&str; 9] = [
    "LabelNewTime",
    "LabelNewTimeValue",
    "LabelBestTime",
    "LabelBestTimeValue",
    "LabelTrackName",
    "LabelTrackAuthor",
    "FrameReplayButtons",
    "ButtonRetry",
    "ButtonQuit",
];

/// Replay viewer over the scene, built from the race result frame (`FrameDialogChallengeResult`):
/// replay time and speed in the top bar, `FrameReplayButtons` (`ButtonRewind`, `ButtonPause`,
/// `ButtonPlay`), `ButtonRetry` as the camera switch and `ButtonQuit`. The original shows these
/// buttons over the replay of a finished run; speed and camera have no buttons of their own.
pub fn replay_viewer(set: &MenuSet, v: &ReplayViewValues) -> Option<Screen> {
    let mut s = dialog(set, RESULT)?;
    s.texts(&[
        ("/LabelNewTime", "Replay time"),
        ("/LabelBestTime", "Speed"),
        ("/LabelTrackName", &v.track),
        ("/LabelTrackAuthor", &v.author),
        ("ButtonRetry/EntryStrInt1", "Camera"),
        ("ButtonQuit/EntryStrInt1", "Quit"),
    ]);
    s.literal(&["/LabelTrackName", "/LabelTrackAuthor"]);
    s.hide(&[
        "FrameMedals",
        "ButtonEdit",
        "ButtonSendScore",
        "ButtonRetryOfficial",
        "ButtonReplay",
        "LabelOfficialTime",
        "LabelOfficialTimeValue",
        "LabelDynAdvert",
    ]);
    // Over the race the data's menu styles were grey on the translucent top band (and
    // `TextValueSmall` is not in the packs). The packs have white in-race variants of the same
    // size; which one the original picks is not in the data, so this is our choice.
    for (id, style) in [
        ("LabelNewTime", "TextRaceStaticSmall"),
        ("LabelBestTime", "TextRaceStaticSmall"),
        ("LabelNewTimeValue", "TextRaceValueSmall"),
        ("LabelBestTimeValue", "TextRaceValueSmall"),
        ("LabelTrackName", "TextRaceStaticSmall"),
        ("LabelTrackAuthor", "TextRaceStaticSmall"),
    ] {
        s.runtime.styles.insert(format!("/{id}"), style.to_string());
    }
    s.set_replay_view(v);
    Some(s)
}

impl Screen {
    /// Updates the changing values of [`replay_viewer`].
    pub fn set_replay_view(&mut self, v: &ReplayViewValues) {
        self.runtime.set("/LabelNewTimeValue", &v.time);
        self.runtime.set("/LabelBestTimeValue", &v.speed);
        let (off, on) = if v.paused { ("ButtonPause", "ButtonPlay") } else { ("ButtonPlay", "ButtonPause") };
        self.runtime.disabled.remove(on);
        // Play stays usable while playing: it steps the speed.
        if off == "ButtonPause" {
            self.runtime.disabled.insert(off.to_string());
        }
    }
}

/// Opens "Replay operations" (`FrameDialogViewReplay2`) over the replay browser: `ButtonView`,
/// `ButtonPlay` (race against the replay) and `ButtonBack`; editing, validation, export,
/// benchmark and video are hidden.
pub fn replay_operations(s: &mut Screen, set: &MenuSet, time: &str) -> bool {
    if !s.overlay(set, "FrameDialogViewReplay2") {
        return false;
    }
    s.texts(&[
        ("/EntryReplayTime", time),
        ("ButtonView/EntryStrInt1", "View"),
        ("ButtonEdit/EntryStrInt1", "Edit"),
        ("ButtonValidate/EntryStrInt1", "Validate"),
        ("ButtonExportToValidate/EntryStrInt1", "Export to validate"),
        ("ButtonPlay/EntryStrInt1", "Play"),
        ("ButtonBench/EntryStrInt1", "Bench"),
        ("ButtonShootVideo/EntryStrInt1", "Shoot video"),
        ("ButtonBack/EntryStrInt1", "Back"),
    ]);
    // Reference 105935: seven buttons in this order, "View" focused, the replay
    // list with "Start" visible behind the dialog. Rows are 0.0625 apart there, the grid height
    // (0.5) over its eight cards; the first row and x stay where the data puts them.
    s.hide(&["ButtonExportChallengeAndReplay"]);
    let shown = ["ButtonView", "ButtonEdit", "ButtonValidate", "ButtonExportToValidate", "ButtonPlay", "ButtonBench", "ButtonShootVideo"];
    // The buttons are centred on the grid (reference: centre at x 0); their quads sit 0.375 off the card origin in the data.
    if let Some(g) = s.root.find_mut("GridButtons")
        && let Some((gc, half)) = crate::scene::geometry(g)
    {
        let step = 2.0 * half[1] / g.children.len().max(1) as f32;
        let first = g.children.iter().find(|c| c.id.as_deref() == Some(shown[0]));
        let top = first.map(|c| c.pos[1]);
        let quad_x = first.and_then(|c| c.children.iter().find(|q| q.id.as_deref() == Some("QuadBg"))).and_then(crate::scene::geometry).map(|(qc, _)| qc[0]);
        if let (Some(top), Some(qx)) = (top, quad_x) {
            for (k, id) in shown.iter().enumerate() {
                if let Some(card) = g.children.iter_mut().find(|c| c.id.as_deref() == Some(*id)) {
                    let dy = top - k as f32 * step - card.pos[1];
                    card.translate(gc[0] - qx, dy);
                }
            }
        }
    }
    // No function of ours behind these yet: greyed like other unavailable entries.
    s.runtime.disabled.extend(["ButtonValidate", "ButtonExportToValidate", "ButtonBench"].map(String::from));
    s.runtime.focus = Some("ButtonView".into());
    true
}

/// Values of the video dialog (`FrameDialogShootVideo`, the fields of `CGameCtnMediaVideoParams`).
#[derive(Clone, Debug)]
pub struct VideoValues {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// `ButtonShootAudio` (`IsAudioStream`).
    pub audio: bool,
    /// `ButtonVideoHQ` (`VideoHq`).
    pub hq: bool,
    /// `EnumVideoHqAA` (`VideoHqSampleSize`, n = 1..=5 shown as 1x, 4x, 9x, 16x, 25x: the sample grid is n x n).
    pub samples: u32,
    /// `ButtonVideoHqMB` (`VideoHqMB`).
    pub motion_blur: bool,
    /// The entry that is being typed into (`EntryResX`, ...) and its text.
    pub typing: Option<(String, String)>,
    /// Rows below the original ones (TMVS' video page, an approved addition); `None` shows the original dialog.
    pub extra: Option<VideoExtra>,
}

/// Values of the added rows. Texts are msgids unless noted.
#[derive(Clone, Debug, Default)]
pub struct VideoExtra {
    /// Shutter angle in degrees (row shown with the motion blur check on).
    pub shutter: u16,
    /// Preset name (`YouTube`, `Best`, ..., `Custom settings`).
    pub preset: String,
    /// `MP4 (H.264)` and the like, or `PNG + WAV (ffmpeg not found)`.
    pub format: String,
    /// 0..=100; the slider sits there and the value shows next to it.
    pub quality: u8,
    /// Value text next to the slider (`80` or `8 Mbit/s` for a fixed bitrate).
    pub quality_text: String,
    pub ten_bit: bool,
    /// 10 bit is offered (HEVC, AV1).
    pub ten_bit_possible: bool,
    pub hardware: bool,
    pub hdr_blend: bool,
    /// Output folder, shown as it is.
    pub folder: String,
    /// No ffmpeg: format, quality, 10 bit and encoder rows are greyed.
    pub ffmpeg_missing: bool,
    /// A shader pack's own video page sets everything but the folder: only that row is added.
    pub folder_only: bool,
}

/// Row pitch of the dialog (`LabelResX` 0.227, `LabelResY` 0.180).
const VIDEO_ROW: f32 = 0.047;

/// Rows added under `LabelVideoHqMB`, in this order: (label id, label msgid, control id, template of the control).
/// The templates are the dialog's own controls, the slider is the input settings' (`FrameDialogInputSettings`).
const VIDEO_ROWS: [(&str, &str, &str, &str); 8] = [
    ("LabelVideoShutter", "Shutter angle", "EnumVideoShutter", "EnumVideoHqAA"),
    ("LabelVideoPreset", "Preset", "EnumVideoPreset", "EnumVideoHqAA"),
    ("LabelVideoFormat", "Format", "EnumVideoFormat", "EnumVideoHqAA"),
    ("LabelVideoQuality", "Quality", "SliderVideoQuality", "SliderRumbleIntensity"),
    ("LabelVideo10Bit", "10 bit", "ButtonVideo10Bit", "ButtonVideoHqMB"),
    ("LabelVideoHardware", "Graphics card encoder", "ButtonVideoHardware", "ButtonVideoHqMB"),
    ("LabelVideoHdrBlend", "HDR blend", "ButtonVideoHdrBlend", "ButtonVideoHqMB"),
    ("LabelVideoFolder", "Folder", "EntryVideoFolder", "EntryResX"),
];

/// Own texts of the added rows in the languages of the menu (the game's catalogue has `Preset`, `Best` and
/// `Custom settings`).
pub fn own_texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    match lang {
        "de" => &[
            ("Shutter angle", "Verschlusswinkel"),
            ("Format", "Format"),
            ("Quality", "Qualität"),
            ("10 bit", "10 Bit"),
            ("Graphics card encoder", "Grafikkarten-Encoder"),
            ("HDR blend", "HDR-Mischung"),
            ("Folder", "Ordner"),
            ("Editing", "Schnitt"),
            ("Small", "Klein"),
            ("PNG + WAV (ffmpeg not found)", "PNG + WAV (ffmpeg fehlt)"),
            ("Split screen", "Split-Screen"),
            ("Choose the next track", "Nächste Strecke wählen"),
            ("Press a button to join", "Zum Mitspielen eine Taste drücken"),
            ("Layout", "Aufteilung"),
            ("Side by side", "Nebeneinander"),
            ("Top and bottom", "Übereinander"),
            ("Four views", "Vier Bilder"),
            ("Keyboard", "Tastatur"),
            ("Input:", "Eingabe:"),
            ("Keyboard (W A S D)", "Tastatur (W A S D)"),
            ("Keyboard (arrow keys)", "Tastatur (Pfeiltasten)"),
            ("Gamepad %1", "Gamepad %1"),
            ("No free input device!", "Kein freies Eingabegerät!"),
            ("Not enough gamepads: one keyboard serves two players at most!", "Zu wenige Gamepads: Eine Tastatur reicht nur für zwei Spieler!"),
            ("Every player needs an input device!", "Jeder Spieler braucht ein Eingabegerät!"),
            ("Every player needs a profile!", "Jeder Spieler braucht ein Profil!"),
            ("|Keys|USE THE ITEM", "ITEM BENUTZEN"),
            ("|Keys|BOOST", "SCHUB"),
            ("Car Football", "Autofußball"),
            (
                "Two teams, one big ball, two goals. On tracks with a pitch, alone for practice, in split screen and online.",
                "Zwei Mannschaften, ein großer Ball, zwei Tore. Auf Strecken mit Spielfeld, allein zum Üben, im Splitscreen und online.",
            ),
            ("Two teams, one big ball, two goals, on a track with a pitch.", "Zwei Mannschaften, ein großer Ball, zwei Tore, auf einer Strecke mit Spielfeld."),
            ("|Modes|Match lasts", "Spielzeit"),
            ("|Modes|Goals to win", "Tore zum Sieg"),
            ("|Modes|Arena", "Arena"),
            ("|Modes|By the number of players", "Nach Spielerzahl"),
            ("|Modes|Small arena", "Klein"),
            ("|Modes|Large arena", "Groß"),
            ("|Modes|Blue", "Blau"),
            ("|Modes|Orange", "Orange"),
            ("|Modes|Boost", "Schub"),
            ("|Modes|Goal for Blue!", "Tor für Blau!"),
            ("|Modes|Goal for Orange!", "Tor für Orange!"),
            ("|Modes|The next goal wins", "Das nächste Tor entscheidet"),
            ("|Modes|No pitch on this track", "Kein Spielfeld auf dieser Strecke"),
            ("|Modes|Jump", "Sprung"),
            ("|Keys|JUMP", "SPRINGEN"),
            ("|Modes|Goal!", "Tor!"),
            ("|Modes|Assist!", "Vorlage!"),
            ("|Modes|Save!", "Parade!"),
            ("|Modes|Shot on goal!", "Schuss aufs Tor!"),
            ("|Modes|%1 points", "%1 Punkte"),
            ("|Modes|Goals", "Tore"),
            ("|Modes|Assists", "Vorlagen"),
            ("|Modes|Saves", "Paraden"),
            ("|Modes|Shots", "Schüsse"),
            ("|Modes|Points", "Punkte"),
            ("|Keys|FIRST PORTAL", "ERSTES PORTAL"),
            ("|Keys|SECOND PORTAL", "ZWEITES PORTAL"),
            ("|Keys|Left click", "Linksklick"),
            ("|Keys|Right click", "Rechtsklick"),
            ("|Keys|Arrow keys", "Pfeiltasten"),
            ("|Modes|Turbo", "Turbo"),
            ("|Modes|Brake Trap", "Klemme"),
            ("|Modes|Shield", "Schild"),
            ("|Modes|Red Hubcap", "Rote Radkappe"),
            ("|Modes|Green Hubcap", "Grüne Radkappe"),
            ("|Modes|Blue Hubcap", "Blaue Radkappe"),
            ("|Modes|Banana Peel", "Bananenschale"),
            ("|Modes|Star", "Stern"),
            ("|Modes|Extra items", "Extra-Items"),
            ("|Modes|Bomb", "Bombe"),
            ("|Modes|Blows up ahead of you. Keep away.", "Explodiert vor dir. Halte Abstand."),
            ("|Modes|Triple Hubcap", "Dreifach-Radkappe"),
            ("|Modes|Recoil", "Rückstoß"),
            ("|Modes|Winch", "Seilwinde"),
            ("|Modes|Fence", "Sperre"),
            ("|Modes|A strong push.", "Ein kräftiger Schub."),
            ("|Modes|Slows whoever drives over it.", "Bremst, wer darüberfährt."),
            ("|Modes|Stops the next hit.", "Hält den nächsten Treffer ab."),
            ("|Modes|Chases the car ahead of you.", "Jagt das Auto vor dir."),
            ("|Modes|Rolls straight on, bounces off walls.", "Rollt geradeaus, prallt an Wänden ab."),
            ("|Modes|Rolls to the leader.", "Rollt zum Ersten."),
            ("|Modes|Lies behind you. Who hits it spins.", "Liegt hinter dir. Wer drauffährt, dreht sich."),
            ("|Modes|Fast, and nothing can hit you.", "Schnell und unverwundbar."),
            ("|Modes|Three green hubcaps at once.", "Drei grüne Radkappen auf einmal."),
            ("|Modes|Shoots back and pushes you on.", "Schießt nach hinten und schiebt dich an."),
            ("|Modes|Pulls you to the car ahead.", "Zieht dich zum Auto vor dir."),
            ("|Modes|A wide trap across the road behind you.", "Eine breite Falle quer hinter dir."),
            ("|Modes|Team", "Team"),
            ("|Modes|Waiting for the others", "Warten auf die anderen"),
            ("|Modes|Gate closed", "Tor geschlossen"),
            ("|Modes|Gates open for you", "Tore für dich offen"),
            ("|Modes|No gates on this track", "Keine Tore auf dieser Strecke"),
            ("|Modes|Moving parts", "Bewegliche Teile"),
            ("|Modes|Add-ons", "Erweiterungen"),
            ("|Modes|Add-ons (preview)", "Erweiterungen (Vorschau)"),
            ("|Modes|OpenTMF (preview)", "OpenTMF (Vorschau)"),
            ("|Modes|Size of the track", "Größe der Strecke"),
            ("|Modes|32 x 32, stadium", "32 x 32, Stadion"),
            ("|Modes|32 x 32, open ground", "32 x 32, ohne Stadion"),
            ("|Modes|64 x 64, open ground", "64 x 64, ohne Stadion"),
            ("|Modes|128 x 128, open ground", "128 x 128, ohne Stadion"),
            ("|Modes|Ground of the track", "Boden der Strecke"),
            ("|Modes|Grass", "Gras"),
            ("|Modes|Asphalt", "Asphalt"),
            ("|Modes|Sand", "Sand"),
            ("|Modes|Moon", "Mond"),
            (NEEDS_OTHERS, "Ab zwei Spielern"),
            (NOT_TOGETHER, "Jeder startet zu anderer Zeit"),
            (NOT_FOR_POINTS, "Nicht bei Punkten gegeneinander"),
            (ONE_RACE, "Im Zeitrennen starten dann alle zusammen."),
            // The same words as in the launcher (`assets/addons/addons.json`); a test compares them.
            ("Item boxes on the track: drive through one and use what you get. On every track with checkpoints, alone, in split screen and online.", "Item-Boxen auf der Strecke: Fahr durch eine und setz ein, was du bekommst. Auf jeder Strecke mit Checkpoints, allein, im Splitscreen und online."),
            ("Place two linked gates on road or walls and drive in at one and out at the other, at full speed.", "Setz zwei verbundene Tore auf Straße oder Wände, fahr in das eine hinein und mit vollem Tempo aus dem anderen heraus."),
            ("Tracks for two: some ways only open when both players do their part.", "Strecken für zwei: Manche Wege öffnen sich nur, wenn beide mithelfen."),
            ("Cars in split screen touch and push each other. They only start to collide once they have driven apart.", "Die Wagen berühren und schieben sich im Splitscreen. Das beginnt erst, wenn sie einmal auseinandergefahren sind."),
            ("Item boxes on the track: drive through one and use what you get.", "Item-Boxen auf der Strecke: Fahr durch eine und setz ein, was du bekommst."),
            ("Place two linked portals and drive through at full speed.", "Setz zwei verbundene Portale und fahr mit vollem Tempo hindurch."),
            ("Some ways only open when both players do their part.", "Manche Wege öffnen sich nur, wenn beide mithelfen."),
            ("Add", "Hinzufügen"),
            ("Add %1?", "%1 hinzufügen?"),
            ("Choose", "Auswählen"),
            ("Switches the add-on on", "Schaltet die Erweiterung ein"),
            ("Party Play, split screen", "Party-Spiel, Splitscreen"),
            ("%1 (preview)", "%1 (Vorschau)"),
            ("New in %1", "Neu in %1"),
            ("OpenTMF %1 is available", "OpenTMF %1 ist da"),
            ("The launcher installs the new version.", "Die neue Version installiert der Launcher."),
            ("|News|Car Football", "Autofußball"),
            ("Two teams, one big ball, two goals: alone, in split screen and on servers.", "Zwei Mannschaften, ein großer Ball, zwei Tore: allein, im Splitscreen und auf Servern."),
            ("|News|Portal campaign", "Portal-Kampagne"),
            ("Tracks from easy to hard, over water, up towers and through gates.", "Strecken von leicht bis schwer, über Wasser, auf Türme und durch Tore."),
            ("|News|Tracks that move", "Strecken in Bewegung"),
            ("Gates, platforms, jump plates and switches, placed in the editor.", "Tore, Plattformen, Sprungplatten und Schalter, gesetzt im Editor."),
            ("|News|Public servers", "Öffentliche Server"),
            ("Join from the list, race for places and vote for the next track.", "Über die Liste beitreten, um Plätze fahren und über die nächste Strecke abstimmen."),
            ("|News|Eight ghosts at once", "Acht Geister zugleich"),
            ("Drop replays on the window to race them; all your tracks and medals in the launcher.", "Zieh Replays ins Fenster, um gegen sie zu fahren; alle Strecken und Medaillen im Launcher."),
            ("|Modes|%1 active", "%1 aktiv"),
            ("|Modes|3D Tracks", "3D-Strecken"),
            ("|Modes|None", "Keine"),
            ("|Modes|Normal", "Normal"),
            ("|Modes|Strong", "Stark"),
            ("|Modes|Never", "Nie"),
            ("|Modes|Unlimited", "Unbegrenzt"),
            ("|Modes|Quick choice", "Schnellauswahl"),
            ("|Modes|Own choice", "Eigene Auswahl"),
            ("|Modes|Which items", "Welche Items"),
            ("|Modes|All", "Alle"),
            ("|Modes|%1 of %2", "%1 von %2"),
            ("|Modes|Box returns after", "Kiste kommt wieder nach"),
            ("|Modes|Item boxes at", "Item-Kisten an"),
            ("|Modes|every checkpoint", "jedem Checkpoint"),
            ("|Modes|every %1. checkpoint", "jedem %1. Checkpoint"),
            ("|Modes|Reach", "Reichweite"),
            ("|Modes|Only own portals", "Nur eigene Portale"),
            ("|Modes|Fire and water", "Feuer und Wasser"),
            ("|Modes|Way opens after", "Weg wird frei nach"),
            ("|Modes|1 respawn", "1 Neustart"),
            ("|Modes|%1 respawns", "%1 Neustarts"),
            ("|Modes|Bounce", "Abprall"),
            (SPLIT_NOTE_LOOK, "Die Maus gehört Spieler %1. Der andere an der Tastatur kann sich nicht umsehen, dafür braucht er einen Controller."),
            (SPLIT_NOTE_AIM, "Die Maus gehört Spieler %1. Der andere an der Tastatur kann sich nicht umsehen und nicht mit Portalen zielen, dafür braucht er einen Controller."),
            ("|Modes|Spin", "Drehung"),
            ("|Modes|Restarts the run", "Startet den Lauf neu"),
            ("|Modes|The track has it", "Gehört zur Strecke"),
            ("|Modes|Changed", "Geändert"),
            ("|Modes|Restart the run", "Lauf neu starten"),
            ("|Modes|Discard", "Verwerfen"),
            ("|Modes|Done", "Fertig"),
            ("|Modes|First Person", "First Person"),
            ("|Modes|Graphics", "Grafik"),
            ("|Modes|Mods & Graphics", "Mods & Grafik"),
            ("|Modes|Horizon and external mods", "Horizon- und externe Mods"),
            ("|Modes|External mods", "Externe Mods"),
            ("|Modes|TM Vibrant Shaders is one of them. Your choices are kept.", "Auch TM Vibrant Shaders gehört dazu. Deine Auswahl bleibt erhalten."),
            ("|Menu|General", "Allgemein"),
            ("|Menu|Hotkeys", "Tasten"),
            ("|Menu|Log", "Protokoll"),
            ("|Menu|About", "Info"),
            ("|Menu|Menu", "Menü"),
            ("|Menu|Layout", "Anordnen"),
            ("|Menu|On", "An"),
            ("|Menu|Off", "Aus"),
            ("|Menu|Failed", "Fehler"),
            ("|Menu|Restart", "Neustart"),
            ("|Menu|Restart needed", "Neustart nötig"),
            ("|Menu|Safe mode", "Ohne Mods"),
            ("|Menu|No mods this start.", "Dieser Start läuft ohne Mods."),
            ("|Menu|Game: online", "Spiel: online"),
            ("|Menu|Game: offline", "Spiel: offline"),
            ("|Menu|Solo-only modules pause online.", "Mods nur für Solo pausieren online."),
            ("|Menu|Insert", "Einfg"),
            ("|Menu|Ins", "Einfg"),
            ("|Menu| or Esc", " oder Esc"),
            ("|Menu| closes", " schließt"),
            ("|Menu|Ctrl + wheel: text size ", "Strg + Mausrad: Textgröße "),
            ("|Menu|Close", "Schließen"),
            ("|Menu|Back", "Zurück"),
            ("|Menu|Ctrl", "Strg"),
            ("|Menu|+ Wheel  ·  text size ", "+ Mausrad  ·  Textgröße "),
            ("|Menu|This mod is off.", "Diese Mod ist aus."),
            ("|Menu|Preparing shaders", "Shader werden vorbereitet"),
            ("|Menu|The picture changes when they are ready.", "Das Bild wechselt, sobald sie fertig sind."),
            ("|Menu| on", " an"),
            ("|Menu|Online", "Online"),
            ("|Menu|Offline", "Offline"),
            ("|Modes|From the next start", "Ab dem nächsten Start"),
            ("|Modes|%1 from the next start", "%1 ab dem nächsten Start"),
            ("|Modes|Turn this mod on? It runs inside the game with these rights:", "Diese Mod einschalten? Sie läuft im Spiel mit diesen Rechten:"),
            ("|Modes|Connects to the internet, only to the hosts named here", "Verbindet sich mit dem Internet, nur mit den hier genannten Adressen"),
            ("|Modes|Connects to:", "Verbindet sich mit:"),
            ("|Modes|Draws its own windows and overlays in the game", "Zeichnet eigene Fenster und Anzeigen im Spiel"),
            ("|Modes|Keeps its own settings", "Speichert eigene Einstellungen"),
            ("|Modes|Reads what happens in the game (race, times, cars)", "Liest, was im Spiel passiert (Rennen, Zeiten, Autos)"),
            ("|Modes|Steers the game (starts tracks, replays and similar)", "Steuert das Spiel (startet Strecken, Replays und Ähnliches)"),
            ("|Modes|Changes the picture with shader passes", "Ändert das Bild mit Shadern"),
            ("|Modes|Adds menu entries (reserved, no effect yet)", "Fügt Menüeinträge hinzu (vorgesehen, noch ohne Wirkung)"),
            ("|Modes|No special rights.", "Keine besonderen Rechte."),
            ("|Modes|A native plugin is program code from its author and runs with the rights of the game. Rights are a promise of the plugin, not a lock.", "Ein natives Plugin ist Programmcode seines Autors und läuft mit den Rechten des Spiels. Die Rechte sind eine Zusage des Plugins, keine Sperre."),
            ("|Modes|Turn on", "Einschalten"),
            ("|Modes|Cancel", "Abbrechen"),
            ("|Modes|Off from the next start.", "Aus ab dem nächsten Start."),
            ("|Modes|This start is without mods (--safe-mode).", "Dieser Start läuft ohne Mods (--safe-mode)."),
            ("|Modes|Open", "Öffnen"),
            ("|Modes|Improved visuals", "Improved visuals"),
            ("|Modes|Replays", "Replays"),
            ("Save every attempt", "Jeden Versuch speichern"),
            ("All attempts", "Alle Versuche"),
            ("Save every attempt: on", "Jeden Versuch speichern: an"),
            ("Save every attempt: off", "Jeden Versuch speichern: aus"),
            ("|Modes|Paused while a shader pack is on", "Ruht, solange ein Shader-Paket an ist"),
            ("|Modes|Add-ons are added in the launcher.", "Erweiterungen werden im Launcher hinzugefügt."),
            ("|Modes|What changes the race is chosen before the start, or here while driving.", "Was das Rennen ändert, wählst du vor dem Start oder hier beim Fahren."),
            ("|Modes|These modes are set by the server.", "Diese Modi bestimmt der Server."),
            ("|Modes|What changes the race stays as it is during a cup.", "Was das Rennen ändert, bleibt während eines Cups, wie es ist."),
            ("|Modes|What changes the race cannot be chosen in hot seat.", "Was das Rennen ändert, lässt sich im Hot Seat nicht wählen."),
            ("|Modes|Fire", "Feuer"),
            ("|Modes|Water", "Wasser"),
            ("|Modes|Wrong colour: you slow down", "Falsche Farbe: du wirst langsamer"),
            ("|Modes|Hit 1 of 3", "Treffer 1 von 3"),
            ("|Modes|Hit 2 of 3", "Treffer 2 von 3"),
            ("|Modes|Hit 3 of 3: you are out", "Treffer 3 von 3: du bist raus"),
            ("|Modes|No fields on this track", "Keine Felder auf dieser Strecke"),
        ],
        _ => &[],
    }
}

/// Whether an own text has its translation, for tests of texts that are put together elsewhere.
pub fn has_own_text(lang: &str, msgid: &str) -> bool {
    own_text(lang, msgid).is_some()
}

pub fn own_text(lang: &str, msgid: &str) -> Option<&'static str> {
    own_texts(lang).iter().chain(network::texts(lang)).chain(net_race_texts(lang)).chain(cup::texts(lang)).chain(keys::texts(lang)).find(|(m, _)| *m == msgid).map(|(_, t)| *t)
}

/// Clones template `template` (searched in the screen, then in the other frames) as `id`, centred vertically at `y`
/// and placed at the x of `x_of` (the screen's control whose left edge the clone takes), into `parent`.
fn add_row_control(s: &mut Screen, set: &MenuSet, parent: &str, template: &str, id: &str, y: f32, left_of: Option<f32>, z: f32) {
    let found = s.root.find(template).cloned().or_else(|| set.frame("FrameDialogInputSettings").and_then(|f| f.find(template)).cloned());
    let Some(mut it) = found else { return };
    let Some(e) = it.extent() else { return };
    // Menu x is mirrored: the left edge is the larger x.
    let dx = left_of.map_or(0.0, |l| l - e[2]);
    it.translate(dx, y - (e[1] + e[3]) * 0.5);
    it.shift_z(z - it.pos[2]);
    it.id = Some(id.to_string());
    if let Some(p) = s.root.find_mut(parent) {
        p.children.push(it);
    }
}

fn add_video_rows(s: &mut Screen, set: &MenuSet, v: &VideoValues, x: &VideoExtra) {
    let Some((base_y, z)) = s.root.find("LabelVideoHqMB").and_then(|l| Some(((l.extent()?[1] + l.extent()?[3]) * 0.5, l.pos[2]))) else { return };
    let value_left = s.root.find("EntryResX").and_then(Item::extent).map(|e| e[2]);
    let rows = if x.folder_only { &VIDEO_ROWS[VIDEO_ROWS.len() - 1..] } else { &VIDEO_ROWS[..] };
    for (k, (label, msgid, control, template)) in rows.iter().enumerate() {
        let y = base_y - VIDEO_ROW * (k + 1) as f32;
        add_row_control(s, set, "FrameParameters", "LabelVideoHqMB", label, y, None, z);
        s.runtime.set(&format!("/{label}"), msgid);
        // Checks keep the column of the original checks; values and the slider start where the entries start.
        let left = if template.starts_with("Button") { None } else { value_left };
        add_row_control(s, set, "FrameParameters", template, control, y, left, z);
        if *template == "SliderRumbleIntensity" {
            let e = s.root.find(control).and_then(Item::extent);
            add_row_control(s, set, "FrameParameters", "EntryRumbleIntensity", "EntryVideoQuality", y, e.map(|e| e[0] - 0.02), z);
        }
    }
    s.runtime.set_literal("/EntryVideoFolder", &x.folder);
    // The window grows by the added rows; the buttons move down with it and the window stays centred.
    let extra = VIDEO_ROW * rows.len() as f32;
    for b in ["ButtonOk", "ButtonCancel"] {
        s.shift(b, -extra);
    }
    s.runtime.grow.insert("FrameDialogShootVideo>QuadBg".into(), extra);
    s.shift("FrameDialogShootVideo", extra * 0.5);
    if x.folder_only {
        return;
    }
    s.runtime.set_literal("/EnumVideoShutter", &format!("{}\u{b0}", x.shutter));
    // Enum values are drawn as they are: translated here.
    let tr = |m: &str| set.assets.catalog.tr(m).to_string();
    s.runtime.set_literal("/EnumVideoPreset", &tr(&x.preset));
    s.runtime.set_literal("/EnumVideoFormat", &tr(&x.format));
    s.runtime.sliders.insert("/SliderVideoQuality".into(), f32::from(x.quality.min(100)) / 100.0);
    s.runtime.set_literal("/EntryVideoQuality", &x.quality_text);
    for id in ["EnumVideoShutter", "EnumVideoPreset", "EnumVideoFormat"] {
        s.runtime.clickable.insert(format!("/{id}"));
    }
    for (on, id) in [(x.ten_bit && x.ten_bit_possible, "ButtonVideo10Bit"), (x.hardware, "ButtonVideoHardware"), (x.hdr_blend, "ButtonVideoHdrBlend")] {
        if on {
            s.runtime.selected.insert(id.to_string());
        }
    }
    if x.ffmpeg_missing {
        s.runtime.disabled.extend(["EnumVideoFormat", "SliderVideoQuality", "ButtonVideo10Bit", "ButtonVideoHardware"].map(String::from));
    } else if !x.ten_bit_possible {
        s.runtime.disabled.insert("ButtonVideo10Bit".into());
    }
    if !(v.hq && v.samples > 2 && v.motion_blur) {
        s.hide(&["LabelVideoShutter", "EnumVideoShutter"]);
    }
}

/// "Shoot the video" (`FrameDialogShootVideo`) over the replay browser. Visibility as in the original:
/// the antialias list shows with Video HQ, the motion blur check with Video HQ and a sample size
/// above 2; the 3D stereo list only when the original's stereo flag is set (it is not here).
pub fn video_dialog(s: &mut Screen, set: &MenuSet, v: &VideoValues) -> bool {
    if !s.overlay(set, "FrameDialogShootVideo") {
        return false;
    }
    s.hide(&["FrameReplays", "FrameNavButtons", "CardOk"]);
    fill_video_dialog(s, set, v);
    true
}

/// [`video_dialog`] without a page below it: the MediaTracker opens it over its own interface.
pub fn video_dialog_alone(set: &MenuSet, v: &VideoValues) -> Option<Screen> {
    let mut s = dialog(set, "FrameDialogShootVideo")?;
    fill_video_dialog(&mut s, set, v);
    Some(s)
}

fn fill_video_dialog(s: &mut Screen, set: &MenuSet, v: &VideoValues) {
    s.texts(&[("ButtonOk/EntryStrInt1", "Ok"), ("ButtonCancel/EntryStrInt1", "Cancel")]);
    for (id, value) in [("EntryResX", v.width), ("EntryResY", v.height), ("EntryFps", v.fps)] {
        let text = match &v.typing {
            Some((f, t)) if f == id => format!("{t}_"),
            _ => value.to_string(),
        };
        s.runtime.set_literal(&format!("/{id}"), &text);
        s.runtime.clickable.insert(format!("/{id}"));
    }
    s.runtime.set_literal("/EnumVideoHqAA", &format!("{}x", v.samples * v.samples));
    s.runtime.clickable.insert("/EnumVideoHqAA".into());
    for (on, id) in [(v.audio, "ButtonShootAudio"), (v.hq, "ButtonVideoHQ"), (v.motion_blur, "ButtonVideoHqMB")] {
        if on {
            s.runtime.selected.insert(id.to_string());
        }
    }
    s.hide(&["Label3dStereo", "Enum3dStereo"]);
    if !v.hq {
        s.hide(&["LabelVideoHqAA", "EnumVideoHqAA"]);
    }
    if !(v.hq && v.samples > 2) {
        s.hide(&["LabelVideoHqMB", "ButtonVideoHqMB"]);
    }
    if let Some(x) = &v.extra {
        add_video_rows(s, set, v, x);
    }
}

/// `16180` -> `0:16.18`: the race clock of the HUD (minutes, seconds, hundredths).
pub fn race_clock(ms: u32) -> String {
    format!("{}:{:02}.{:02}", ms / 60_000, (ms / 1000) % 60, (ms % 1000) / 10)
}

/// Signed clock for differences: `-0:00.12`, `+0:01.05`.
pub fn race_delta(ms: i64) -> String {
    let sign = if ms < 0 { '-' } else { '+' };
    format!("{sign}{}", race_clock(u32::try_from(ms.unsigned_abs()).unwrap_or(u32::MAX)))
}

/// Question with yes/no (`FrameAskYesNo`); `message` is an English msgid. Cards `ButtonYes`,
/// `ButtonNo`.
pub fn ask_yes_no(set: &MenuSet, message: &str) -> Option<Screen> {
    let mut s = dialog(set, "FrameAskYesNo")?;
    s.texts(&[("/LabelMessage", message), ("ButtonYes/EntryStrInt1", "Yes"), ("ButtonNo/EntryStrInt1", "No")]);
    s.hide(&["UrlLinks"]);
    // The original lays out the buttons under the text (stored far off the window): approximated.
    s.shift("LabelMessage", 0.05);
    let extra = s.fit_lines(set, "FrameAskYesNo", message, 1);
    s.center_at("ButtonYes", [0.23, -0.045 - extra]);
    s.center_at("ButtonNo", [-0.23, -0.045 - extra]);
    Some(s)
}

/// Before a co-op track is driven alone, not in the original: `ButtonYes` starts, `ButtonNo` goes back.
pub fn two_question(set: &MenuSet) -> Option<Screen> {
    let mut s = ask_yes_no(set, "|Modes|This track is made for two players. Alone, all gates are open.")?;
    s.texts(&[("ButtonYes/EntryStrInt1", "Start"), ("ButtonNo/EntryStrInt1", "Back")]);
    Some(s)
}

/// Message box (`FrameMessage`) with one page and an OK card (`ButtonOk`).
pub fn message(set: &MenuSet, message: &str) -> Option<Screen> {
    let mut s = dialog(set, "FrameMessage")?;
    s.texts(&[("/LabelMessage", message), ("ButtonOk/EntryStrInt1", "Ok")]);
    s.hide(&["Pager", "UrlLinks"]);
    s.shift("LabelMessage", 0.06);
    let extra = s.fit_lines(set, "FrameMessage", message, 2);
    s.center_at("ButtonOk", [0.0, -0.07 - extra]);
    Some(s)
}

/// Message box with a picture (`FrameMessageAvatar`, analysis of the original executable): the player's avatar, a text of one or
/// two lines, OK. The original fits window, picture and rows to the text; the sizes here are measured on the references
/// `nacht-2212/hs-06`, `hs-10` (one line) and `hs-17` (two).
pub fn message_avatar(set: &MenuSet, text: &str, avatar: Option<usize>) -> Option<Screen> {
    const LINE: f32 = 0.0355;
    let mut s = dialog(set, "FrameMessageAvatar")?;
    let extra = text.lines().count().saturating_sub(1) as f32 * LINE;
    s.runtime.set_literal("/LabelMessage", text);
    s.texts(&[("ButtonOk/EntryStrInt1", "Ok")]);
    s.hide(&["UrlLinks"]);
    if let Some(w) = s.root.children.iter_mut().find(|c| c.id.as_deref() == Some("QuadBg")) {
        w.translate(0.0, extra * 0.5);
    }
    s.runtime.grow.insert("FrameMessageAvatar>QuadBg".into(), 0.032 + extra);
    s.runtime.widen.insert("FrameMessageAvatar>QuadBg".into(), 0.031);
    s.picture("LabelAvatar", avatar, [0.0, 0.09 + extra * 0.5]);
    s.center_at("LabelMessage", [0.0, -0.189 + extra * 0.5]);
    if let Some(b) = s.root.find_mut("ButtonOk") {
        b.translate(0.203, 0.433 - extra * 0.5);
    }
    Some(s)
}

/// The binding prompt of the inputs page (`FrameMessage` with an empty
/// button text, so `ButtonOk` is hidden): "Press new key (or 'escape' to cancel)".
pub fn key_prompt(set: &MenuSet) -> Option<Screen> {
    let mut s = message(set, "Press new key\n(or 'escape' to cancel)")?;
    s.hide(&["ButtonOk"]);
    Some(s)
}

/// `msgid` with `%1`, `%2`, ... replaced by `args` (the original's formatting of these messages).
pub fn tr_args(set: &MenuSet, msgid: &str, args: &[&str]) -> String {
    let mut t = set.assets.catalog.tr(msgid).to_string();
    for (i, a) in args.iter().enumerate() {
        t = t.replace(&format!("%{}", i + 1), a);
    }
    t
}

/// A dialog frame as a screen of its own (drawn over the race or over a page by the caller).
fn dialog(set: &MenuSet, frame: &str) -> Option<Screen> {
    let mut s = Screen::new(set, frame)?;
    s.runtime.modal = Some(frame.to_string());
    Some(s)
}

impl Screen {
    /// Places the cards `ids` of the plain grid `grid` one cell apart from the top-left of the
    /// grid's box, as the original arranges the visible entries of a dialog's button list (the data
    /// stores them five rows apart, alternatives on the same row).
    fn stack_cards(&mut self, grid: &str, ids: &[&str]) {
        let Some(g) = self.root.find_mut(grid) else { return };
        let Some((c, half)) = crate::scene::geometry(g) else { return };
        let Some(cell) = g.grid.map(|g| g.cell[1]) else { return };
        // Menu x is mirrored: the left edge is the larger x.
        let (left, top) = (c[0] + half[0], c[1] + half[1]);
        for (k, id) in ids.iter().enumerate() {
            if let Some(card) = g.children.iter_mut().find(|x| x.id.as_deref() == Some(*id)) {
                let (dx, dy) = (left - card.pos[0], top - k as f32 * cell - card.pos[1]);
                card.translate(dx, dy);
            }
        }
    }

    /// Moves control `id` up by `dy`.
    fn shift(&mut self, id: &str, dy: f32) {
        if let Some(it) = self.root.find_mut(id) {
            it.translate(0.0, dy);
        }
    }

    /// Messages of more than `fits` lines: the dialog window grows downwards by the extra lines (the original sizes the
    /// window to its text; line pitch of `TextStaticSmall` as we draw it). Returns the extra height.
    fn fit_lines(&mut self, set: &MenuSet, frame: &str, message: &str, fits: usize) -> f32 {
        const LINE: f32 = 0.0475;
        let lines = self.message_lines(set, set.assets.catalog.tr(message));
        let extra = lines.saturating_sub(fits) as f32 * LINE;
        if extra > 0.0 {
            self.runtime.grow.insert(format!("{frame}>QuadBg"), extra);
        }
        extra
    }

    /// Lines of `text` in `LabelMessage`, those counted that break at its width.
    fn message_lines(&self, set: &MenuSet, text: &str) -> usize {
        let written = text.lines().count();
        let label = self.root.find("LabelMessage");
        let number = |k: &str| label.and_then(|l| l.field(k));
        let style = set.assets.styles.get("TextStaticSmall");
        let (Some(width), Some(most), Some(style)) = (number("text_max_width").and_then(Value::as_f32), number("text_128").and_then(Value::as_u32), style) else {
            return written;
        };
        let Some(font) = set.assets.font_or_main(style.font.as_deref()).filter(|_| width > 0.0 && (1..=64).contains(&most)) else { return written };
        let bold = style.normal_text().is_some_and(|t| t.bold());
        crate::scene::wrap_text(font, text, style.letters(), bold, width, most as usize).split('\n').count()
    }

    /// A player's picture centred at `at` (menu x runs right to left) on the avatar label `id`, two thirds of the label's height (measured on
    /// `nacht-2212/hs-06` and `hs-21`).
    fn picture(&mut self, id: &str, avatar: Option<usize>, at: [f32; 2]) {
        let Some(t) = avatar else { return self.hide(&[id]) };
        fn parent<'a>(it: &'a Item, id: &str) -> Option<&'a Item> {
            if it.children.iter().any(|c| c.id.as_deref() == Some(id)) { Some(it) } else { it.children.iter().find_map(|c| parent(c, id)) }
        }
        let holder = parent(&self.root, id).and_then(|p| p.id.clone()).unwrap_or_default();
        if let Some(i) = self.root.find_mut(id)
            && let Some((c, half)) = crate::scene::geometry(i)
        {
            // `grow` acts on the bottom edge.
            let less = half[1] * 2.0 / 3.0;
            i.translate(at[0] - c[0], at[1] - less * 0.5 - c[1]);
            self.runtime.grow.insert(format!("{holder}>{id}"), -less);
        }
        self.runtime.images.insert(format!("/{id}"), t);
    }

    /// Moves control `id` so the centre of its boxes lies at `c` (menu space).
    fn center_at(&mut self, id: &str, c: [f32; 2]) {
        let Some(it) = self.root.find_mut(id) else { return };
        let Some(e) = it.extent() else { return };
        it.translate(c[0] - (e[0] + e[2]) * 0.5, c[1] - (e[1] + e[3]) * 0.5);
    }

    /// Opens a dialog screen (e.g. [`ask_yes_no`]) over this screen's page.
    pub fn overlay_screen(&mut self, dialog: Screen) {
        let Screen { mut root, runtime } = dialog;
        root.shift_z(-1.0);
        if let Some(id) = root.id.clone() {
            self.runtime.backdrops.insert(format!("{id}>QuadBg"));
            self.runtime.modal = Some(id);
        }
        let r = &mut self.runtime;
        r.texts.extend(runtime.texts);
        r.hidden.extend(runtime.hidden);
        r.images.extend(runtime.images);
        r.selected.extend(runtime.selected);
        r.disabled.extend(runtime.disabled);
        r.styles.extend(runtime.styles);
        r.icons.extend(runtime.icons);
        r.colors.extend(runtime.colors);
        r.inner_buttons.extend(runtime.inner_buttons);
        r.inner_keys.extend(runtime.inner_keys);
        r.backdrops.extend(runtime.backdrops);
        r.clickable.extend(runtime.clickable);
        r.grow.extend(runtime.grow);
        r.widen.extend(runtime.widen);
        r.literal.extend(runtime.literal);
        self.root.children.push(root);
    }
}

/// Environments of the editor: shown name and collection folder in the packs.
pub const ENVIRONMENTS: [(&str, &str); 7] =
    [("Desert", "Speed"), ("Rally", "Rally"), ("Snow", "Alpine"), ("Island", "Island"), ("Coast", "Coast"), ("Bay", "Bay"), ("Stadium", "Stadium")];

/// Picture of an environment (`<Collection>\Media\Texture\IconEnv<Env>.Texture.gbx`, the
/// landscape of the reference shot; `IconCollection*` are car pictures). Stadium keeps it in
/// `Texture Icon`.
pub fn environment_picture(set: &mut MenuSet, packs: &tmf_pak::PackSet, collection: &str) -> Option<usize> {
    collection_texture(set, packs, collection, "IconEnv")
}

/// The car picture of a collection (`IconCollection<Env>`): the original shows it on the mod cards of mods without an
/// `Icon.dds` (reference `162536`: three of the mods have none and show the same car).
pub fn collection_picture(set: &mut MenuSet, packs: &tmf_pak::PackSet, collection: &str) -> Option<usize> {
    collection_texture(set, packs, collection, "IconCollection")
}

fn collection_texture(set: &mut MenuSet, packs: &tmf_pak::PackSet, collection: &str, prefix: &str) -> Option<usize> {
    let env = match collection {
        "Alpine" => "Snow",
        "Rally" => "Country",
        "Speed" => "Desert",
        c => c,
    };
    [env, collection].iter().find_map(|e| {
        ["Texture", "Texture Icon"]
            .iter()
            .find_map(|dir| set.add_pack_texture(packs, &format!(r"{collection}\Media\{dir}\{prefix}{e}.Texture.gbx")))
    })
}

/// Icon of a decoration (`<Collection>\ConstructionDecoration\<Collection>Base32x32<Mood>.TMDecoration.Gbx`, header
/// chunk 0x0301A004: 64x64 BGRA bottom-up). Only the 32x32 base is read,
/// the one size Stadium has.
pub fn decoration_icon(set: &mut MenuSet, packs: &tmf_pak::PackSet, collection: &str, mood: &str) -> Option<usize> {
    let path = format!(r"{collection}\ConstructionDecoration\{collection}Base32x32{mood}.TMDecoration.Gbx");
    let mut st = packs.open_stream(&path).ok()?;
    let mut head = [0u8; 17];
    st.read(&mut head).ok()?;
    if &head[..3] != b"GBX" || u16::from_le_bytes([head[3], head[4]]) < 6 {
        return None;
    }
    let n = u32::from_le_bytes(head[13..17].try_into().ok()?) as usize;
    if n > 1 << 20 {
        return None;
    }
    let mut user = vec![0u8; n];
    st.read(&mut user).ok()?;
    let u32_at = |o: usize| user.get(o..o + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
    let count = u32_at(0)? as usize;
    if count > 0x1000 {
        return None;
    }
    let mut pos = 4 + count * 8;
    let mut data = None;
    for i in 0..count {
        let len = (u32_at(8 + i * 8)? & 0x7fff_ffff) as usize;
        if u32_at(4 + i * 8)? == 0x0301_A004 {
            data = user.get(pos..pos + len);
            break;
        }
        pos += len;
    }
    let d = data?;
    let w = u16::from_le_bytes(d.get(0..2)?.try_into().ok()?) as usize;
    let h = u16::from_le_bytes(d.get(2..4)?.try_into().ok()?) as usize;
    if w == 0 || h == 0 || w > 512 || h > 512 {
        return None;
    }
    let px = d.get(4..4 + w * h * 4)?;
    let mut pixels = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let s = &px[((h - 1 - y) * w + x) * 4..][..4];
            pixels[(y * w + x) * 4..][..4].copy_from_slice(&[s[2], s[1], s[0], s[3]]);
        }
    }
    Some(set.add_texture(crate::draw::Rgba { width: w as u32, height: h as u32, pixels }))
}

/// Screen presets by name (`menu-demo --screen`), with offline data from the install.
/// Controls of the original pages that lead to online services or to features the client does
/// not have; greyed out (drawn disabled, not focusable) like the original greys what is not
/// available, instead of reacting with nothing. Inventory in §12.
pub const UNAVAILABLE: &[(&str, &[&str])] = &[
    ("FrameMain", &["ButtonDiscoverUnited", "ButtonDiscoverNations"]),
    (
        "FrameSoloCampaign",
        &[
            "PagerGridZones>ButtonPrevPage", "PagerGridZones>ButtonNextPage", "GridLadder#0", "GridLadder#1", "GridLadder#2", "GridLadder#3", "GridLadder#4",
            "GridLadder#5", "GridLadder#6", "GridLadder#7", "GridLadder#8", "GridZones#0", "GridRankings#0",
        ],
    ),
    ("FrameSolo", &["GridRankings#0"]),
    ("FrameEditors", &["CardUploadableTrack"]),
];

impl Screen {
    /// Greys out the [`UNAVAILABLE`] controls of page `frame`.
    pub fn grey_unavailable(&mut self, frame: &str) {
        for (_, ids) in UNAVAILABLE.iter().filter(|(f, _)| *f == frame) {
            self.runtime.disabled.extend(ids.iter().map(|id| id.to_string()));
        }
    }
}

/// Credits (`FrameCredits1`): the names are in the data; the back card's label is set here.
/// Values of the statistics page: per row (editing, racing, network, play time, resets,
/// finishes) the columns total, max and average; `None` cells show a dash.
#[derive(Debug, Clone, Default)]
pub struct StatisticsValues {
    pub rows: [[Option<String>; 3]; 6],
    pub most_edited: Option<String>,
    pub most_raced: Option<String>,
    pub most_netted: Option<String>,
    pub most_played: Option<String>,
    pub challenges: Option<String>,
}

/// Profile statistics (`FrameStatistics`): the table `Entry<col><row>` and the "most" lines.
pub fn statistics(set: &MenuSet, v: &StatisticsValues) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameStatistics")?;
    nav(&mut s, ("Profile", "Statistics", "Statistics"), "Back");
    let dash = |o: &Option<String>| o.clone().unwrap_or_else(|| "-".into());
    for (r, row) in v.rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            s.runtime.set(&format!("/Entry{}{}", c + 1, r + 1), &dash(cell));
        }
    }
    for (id, val) in [
        ("EntryMostEdited", &v.most_edited),
        ("EntryMostRaced", &v.most_raced),
        ("EntryMostNetted", &v.most_netted),
        ("EntryMostPlayed", &v.most_played),
        ("EntryNbChallenges", &v.challenges),
    ] {
        s.runtime.set(&format!("/{id}"), &dash(val));
    }
    Some(s)
}

/// Page count from which `CControlPager` shows the fast and first/last buttons
/// (10 by default; no chunk sets it).
const PAGER_FAST_FROM: u32 = 10;

/// Hides the fast and first/last buttons of the screen's pagers below [`PAGER_FAST_FROM`] pages.
fn pager_fast_buttons(s: &mut Screen, pages: u32) {
    if pages < PAGER_FAST_FROM {
        s.hide(&["ButtonFastPrevPage", "ButtonFastNextPage", "ButtonFirstPage", "ButtonLastPage"]);
    }
}

/// Pager of a choice dialog: counter and the buttons that lead nowhere disabled.
fn pager(s: &mut Screen, page: (u32, u32)) {
    pager_fast_buttons(s, page.1);
    s.runtime.set("/LabelPageCounter", &format!("{} / {}", page.0, page.1));
    if page.0 <= 1 {
        s.runtime.disabled.extend(["ButtonPrevPage", "ButtonFastPrevPage", "ButtonFirstPage"].map(String::from));
    }
    if page.0 >= page.1 {
        s.runtime.disabled.extend(["ButtonNextPage", "ButtonFastNextPage", "ButtonLastPage"].map(String::from));
    }
}

/// Avatars per page of [`choose_avatar`] (2 x 5 grid).
pub const AVATAR_PAGE: usize = 10;

/// Avatar choice (`FrameDialogChooseAvatar`) over `base`: name and picture per card of one page.
/// Importing own images is hidden (no file dialog).
pub fn choose_avatar(mut base: Screen, set: &MenuSet, items: &[(&str, Option<usize>)], chosen: Option<usize>, page: (u32, u32)) -> Option<Screen> {
    if !base.overlay(set, "FrameDialogChooseAvatar") {
        return None;
    }
    base.runtime.set("ButtonCancel/EntryStrInt1", "Cancel");
    base.hide(&["FrameImportAvatar"]);
    for (i, (id, (name, pic))) in base.fill_from("GridAvatars", items.len(), None, 0).iter().zip(items).enumerate() {
        base.runtime.set(&format!("{id}/EntryStrInt1"), name);
        if let Some(t) = pic {
            // The white card quad has the picture's depth and would cover it.
            base.runtime.images.insert(format!("{id}/BaseNod1"), *t);
            base.runtime.hide(&format!("{id}/QuadBgCard"));
        }
        if Some(i) == chosen {
            base.runtime.selected.insert(format!("{id}/EntryStrInt1"));
        }
    }
    pager(&mut base, page);
    Some(base)
}

/// Horns per page of [`choose_horn`].
pub const HORN_PAGE: usize = 6;

/// Horn choice over `base` in the generic skin dialog (`FrameDialogChooseSkin`, text cards);
/// painting, adding and removing skins are hidden, "Ok" closes.
pub fn choose_horn(mut base: Screen, set: &MenuSet, names: &[&str], chosen: Option<usize>, page: (u32, u32)) -> Option<Screen> {
    if !base.overlay(set, "FrameDialogChooseSkin") {
        return None;
    }
    base.hide(&["ButtonPaintSkin", "ButtonRemoveSkin", "ButtonAdd", "LabelText", "LegendStyle", "AvatarStyle", "EntryName"]);
    skin_dialog_title(&mut base, "Horn");
    base.runtime.set("ButtonOk/EntryStrInt1", "Ok");
    base.runtime.set("ButtonCancel/EntryStrInt1", "Cancel");
    let ids = base.fill_from("GridContainer", names.len(), Some("SkinWithIcon"), 0);
    for (i, (id, name)) in ids.iter().zip(names).enumerate() {
        base.runtime.set(&format!("{id}/EntryStrInt1"), name);
        // Without an icon the white card quad leaves the name unreadable.
        base.runtime.hide(&format!("{id}/QuadBgCard"));
        if Some(i) == chosen {
            base.runtime.selected.insert(format!("{id}/EntryStrInt1"));
        }
    }
    pager(&mut base, page);
    Some(base)
}

/// The skin dialog's title shares its id with the page's titles; the original hides the "Labels" one.
fn skin_dialog_title(base: &mut Screen, title: &str) {
    if let Some(content) = base.root.children.last_mut().and_then(|d| d.find_mut("FrameContent")) {
        content.children.retain(|c| !(c.id.as_deref() == Some("LabelTitle") && c.field("label").and_then(crate::archive::Value::as_str) == Some("Labels")));
        if let Some(t) = content.children.iter_mut().find(|c| c.id.as_deref() == Some("LabelTitle")) {
            t.id = Some("LabelDialogTitle".into());
        }
    }
    base.runtime.set("/LabelDialogTitle", title);
}

/// Mods per page of [`choose_mod`] (the grid's 1 x 6 cells; reference `162536`: six cards, pager "1 / 2").
pub const MOD_PAGE: usize = 6;

/// Mod choice for a new track (analysis of the original executable after the decoration
/// section 12) in `FrameDialogChooseSkin`: one `SkinWithIcon` card per mod of `Skins\<Env>\Mod` (name, picture), the
/// pager, "Select URL", "Ok", "Cancel" (reference capture of the original). Painting and removing
/// are hidden as there. "Select URL" downloads from the internet: greyed like the other online controls.
pub fn choose_mod(mut base: Screen, set: &MenuSet, cards: &[(&str, Option<usize>)], chosen: Option<usize>, page: (u32, u32)) -> Option<Screen> {
    if !base.overlay(set, "FrameDialogChooseSkin") {
        return None;
    }
    base.hide(&["ButtonPaintSkin", "ButtonRemoveSkin", "LabelText", "LegendStyle", "AvatarStyle", "EntryName"]);
    skin_dialog_title(&mut base, "Choose skin");
    base.texts(&[("ButtonAdd/EntryStrInt1", "Select URL"), ("ButtonOk/EntryStrInt1", "Ok"), ("ButtonCancel/EntryStrInt1", "Cancel")]);
    base.runtime.disabled.insert("ButtonAdd".into());
    let ids = base.fill_from("GridContainer", cards.len(), Some("SkinWithIcon"), 0);
    // The cards' frame quad lies at the depth of the list background (`QuadBgGridContainer`, a blur material) and
    // vanished under it; in front of it the cards look as in the reference (white frame, name below the picture).
    if let Some(g) = base.root.children.last_mut().and_then(|d| d.find_mut("GridContainer")) {
        for c in &mut g.children {
            c.shift_z(-0.01);
        }
    }
    for (i, (id, (name, pic))) in ids.iter().zip(cards).enumerate() {
        base.runtime.set_literal(&format!("{id}/EntryStrInt1"), name);
        if let Some(t) = pic {
            base.runtime.images.insert(format!("{id}/BaseNod1"), *t);
        }
        if Some(i) == chosen {
            base.runtime.selected.insert(format!("{id}/EntryStrInt1"));
        }
    }
    pager(&mut base, page);
    // Blue in the reference, as on the display dialog.
    base.runtime.colors.insert("/LabelPageCounter".into(), [0.157, 0.478, 1.0, 1.0]);
    Some(base)
}

/// Moods of the decoration choice in card order (reference: Morgen, Tag, Abend, Nacht).
pub const DECORATION_MOODS: [&str; 4] = ["Sunrise", "Day", "Sunset", "Night"];

/// Decoration choice for a new track (analysis of the original executable, frame
/// `FrameDialogCardGrid`, grid `CardsGrid`): title "Select a decoration", one card per mood with the decoration's icon,
/// "Cancel" (reference captures of the original).
/// The original lays the frame out at run time (the grid has no box and no card model in the data); the window, title,
/// card row and button are placed where the reference has them. **Draft**: the card model comes from the data type
/// (analysis of the original executable, not read); the skin dialog's `SkinWithIcon` stands in, its
/// cards are as high as the reference's (246 px of 1369) but 0.25 instead of 0.20 wide, so the row and window are wider.
pub fn choose_decoration(mut base: Screen, set: &MenuSet, icons: &[Option<usize>; 4]) -> Option<Screen> {
    const FRAME: &str = "FrameDialogCardGrid";
    // Menu units measured on the reference (2554 x 1369): window top/bottom, title and card row centres, card gap,
    // window margin beside the cards, title bar inset, button centre.
    const WIN_TOP: f32 = 0.2613;
    const WIN_BOTTOM: f32 = -0.2602;
    const TITLE_Y: f32 = 0.1923;
    const CARDS_Y: f32 = 0.0016;
    const CARD_GAP: f32 = 0.0157;
    const WIN_MARGIN: f32 = 0.0352;
    const TITLE_INSET: f32 = 0.0298;
    const CANCEL_Y: f32 = -0.1912;
    let model = set
        .frame("FrameDialogChooseSkin")?
        .find("GridContainer")?
        .template
        .as_deref()?
        .children
        .iter()
        .find(|c| c.id.as_deref() == Some("SkinWithIcon"))?
        .clone();
    if !base.overlay(set, FRAME) {
        return None;
    }
    base.retitle(FRAME, "Select a decoration");
    base.hide(&["PagerCardsGrid", "ButtonRefresh", "ButtonOk", "UrlLinks"]);
    base.runtime.set("ButtonCancel/EntryStrInt1", "Cancel");
    let d = base.root.children.last_mut()?;
    let frame_of = |it: &crate::model::Item| it.find("QuadBgCard").and_then(crate::model::Item::extent);
    let card_w = frame_of(&model).map_or(0.25, |e| e[2] - e[0]);
    let pitch = card_w + CARD_GAP;
    let win_w = 4.0 * card_w + 3.0 * CARD_GAP + 2.0 * WIN_MARGIN;
    let mut sizes = Vec::new();
    for (id, top, cy) in [("QuadBg", Some(WIN_TOP), None), ("QuadBgTitle", None, Some(TITLE_Y)), ("LabelDialogTitle", None, Some(TITLE_Y)), ("ButtonCancel", None, Some(CANCEL_Y))] {
        // The window is the frame's own `QuadBg`; buttons hold quads of that id too.
        let it = if id == "QuadBg" { d.children.iter_mut().find(|c| c.id.as_deref() == Some(id)) } else { d.find_mut(id) };
        let Some(it) = it else { continue };
        let Some(e) = it.extent() else { continue };
        let dy = match (top, cy) {
            (Some(t), _) => t - e[3],
            (_, Some(c)) => c - (e[1] + e[3]) * 0.5,
            _ => 0.0,
        };
        it.translate(-(e[0] + e[2]) * 0.5, dy);
        sizes.push((id, e[2] - e[0], e[3] - e[1]));
    }
    let size = |id: &str| sizes.iter().find(|s| s.0 == id).map(|s| (s.1, s.2));
    if let Some((w, h)) = size("QuadBg") {
        base.runtime.widen.insert(format!("{FRAME}>QuadBg"), win_w - w);
        base.runtime.grow.insert(format!("{FRAME}>QuadBg"), (WIN_TOP - WIN_BOTTOM) - h);
    }
    if let Some((w, _)) = size("QuadBgTitle") {
        base.runtime.widen.insert("GridContent>QuadBgTitle".into(), win_w - 2.0 * TITLE_INSET - w);
    }
    let d = base.root.children.last_mut()?;
    let grid = d.find_mut("CardsGrid")?;
    grid.children.clear();
    for (i, icon) in icons.iter().enumerate() {
        let mut c = model.clone();
        c.shift_z(-1.0);
        if let Some(e) = frame_of(&c) {
            // Menu x is mirrored: the first card is the leftmost, at the largest x.
            let x = (1.5 - i as f32) * pitch;
            c.translate(x - (e[0] + e[2]) * 0.5, CARDS_Y - (e[1] + e[3]) * 0.5);
        }
        let id = format!("CardsGrid#{i}");
        c.id = Some(id.clone());
        grid.children.push(c);
        base.runtime.set(&format!("{id}/EntryStrInt1"), &format!("|ArticleName|{}", DECORATION_MOODS[i]));
        if let Some(t) = icon {
            base.runtime.images.insert(format!("{id}/BaseNod1"), *t);
        }
    }
    Some(base)
}

/// Rows of the display settings lists (`FrameDialogGraphicSettings`): the resolution list holds 15 per page
/// (reference `28-optionen-monitor.png`: "640 x 480" .. "1440 x 1080", pager "1 / 2"), the other two 5 and 6.
pub const GRAPHIC_ROWS: [usize; 3] = [15, 5, 6];

/// Display settings dialog (`FrameDialogGraphicSettings`, `TrackManiaSystemDialogsUnited`): the entries of
/// the three lists (resolution: the shown page only, antialiasing, filtering) with the chosen row of each
/// (`usize::MAX`: none on this page) and the resolution page (1-based, count).
pub struct GraphicChoices<'a> {
    pub resolutions: &'a [String],
    pub antialias: &'a [String],
    pub filtering: &'a [String],
    pub chosen: [usize; 3],
    pub resolution_page: (u32, u32),
}

pub fn graphic_settings(set: &MenuSet, v: &GraphicChoices) -> Option<Screen> {
    let mut s = dialog(set, "FrameDialogGraphicSettings")?;
    s.texts(&[("ButtonApply/EntryStrInt1", "Apply"), ("ButtonCancel/EntryStrInt1", "Cancel")]);
    s.hide(&["PagerGridAntialias", "PagerGridFiltering"]);
    if v.resolution_page.1 > 1 {
        pager(&mut s, v.resolution_page);
        s.runtime.colors.insert("/LabelPageCounter".into(), [0.157, 0.478, 1.0, 1.0]);
    } else {
        s.hide(&["PagerGridResolution"]);
    }
    let lists = [("GridResolution", v.resolutions), ("GridAntialias", v.antialias), ("GridFiltering", v.filtering)];
    for (k, (grid, list)) in lists.into_iter().enumerate() {
        let list = &list[..list.len().min(GRAPHIC_ROWS[k])];
        for (i, id) in s.fill_from(grid, list.len(), None, 0).iter().enumerate() {
            s.runtime.set(&format!("{id}/EntryStrInt1"), &list[i]);
            if i == v.chosen[k] {
                // The whole row: dark with a blue frame (reference `28-optionen-monitor.png`).
                s.runtime.selected.insert(id.clone());
            }
        }
    }
    Some(s)
}

/// Profile cards per page of [`choose_profile`] (3 rows of 1).
pub const PROFILE_PAGE: usize = 3;

/// One profile of the choice dialog.
pub struct ProfileCard<'a> {
    pub name: &'a str,
    pub avatar: Option<usize>,
    /// The profile in use: its name takes the selection colour.
    pub active: bool,
    /// Online login of the original profile of the same name, shown only (`None` reads "None").
    pub account: Option<&'a str>,
}

/// Profile choice (`FrameDialogChooseProfile`) over `base`: one card per profile of the page, "Create a
/// profile" below, the account line reads "None" (offline). The remove cross of a card
/// (`ButtonRemove`) is a target of its own (`<card id>/ButtonRemove`, [`Runtime::inner_buttons`]).
pub fn choose_profile(mut base: Screen, set: &MenuSet, cards: &[ProfileCard], page: (u32, u32)) -> Option<Screen> {
    if !base.overlay(set, "FrameDialogChooseProfile") {
        return None;
    }
    base.retitle("FrameDialogChooseProfile", "Choose your profile");
    base.runtime.backdrops.insert("Frame>QuadBg".into());
    if page.1 <= 1 {
        base.hide(&["PagerGridProfiles"]);
    }
    base.runtime.set("ButtonAddProfile/EntryStrInt1", "Create a new Profile");
    base.runtime.set("ButtonCancel/EntryStrInt1", "Cancel");
    base.runtime.inner_buttons.insert("ButtonRemove".into());
    // The reference shows the avatar without the `BgIconBorder` frame in every state (its focus cell is opaque white).
    base.hide(&["QuadBgThumbnail"]);
    for (id, c) in base.fill_from("GridProfiles", cards.len(), Some("Profile"), 0).iter().zip(cards) {
        base.runtime.set_literal(&format!("{id}/EntryNickname"), c.name);
        base.runtime.coded.insert(format!("{id}/EntryNickname"));
        // The original shows "Account: None" for profiles without an online account.
        match c.account {
            Some(login) => base.runtime.set_literal(&format!("{id}/EntryLogin"), login),
            None => base.runtime.set(&format!("{id}/EntryLogin"), "None"),
        }
        if let Some(t) = c.avatar {
            base.runtime.images.insert(format!("{id}/ButtonAvatar"), t);
        }
        if c.active {
            base.runtime.selected.insert(format!("{id}/EntryNickname"));
        }
    }
    if page.0 <= 1 {
        base.runtime.disabled.insert("ButtonPrevPage".into());
    }
    if page.0 >= page.1 {
        base.runtime.disabled.insert("ButtonNextPage".into());
    }
    Some(base)
}

/// Profile choice shown when the game starts, before the main page: the dialog alone on the background
/// (reference `profilwahl-start-globus.png`), without the cancel button (there is no page to return to).
pub fn startup_profiles(set: &MenuSet, cards: &[ProfileCard], page: (u32, u32)) -> Option<Screen> {
    let mut base = Screen::new(set, "FrameMenuStartUp")?;
    base.root.children.clear();
    let mut s = choose_profile(base, set, cards, page)?;
    s.hide(&["ButtonCancel"]);
    Some(s)
}

/// Values of the system overlay.
pub struct SystemBarValues {
    pub sound: f32,
    pub music: f32,
    pub time: String,
}

impl Screen {
    pub fn remove_system_bar(&mut self) {
        self.root.children.retain(|c| c.id.as_deref() != Some(crate::interact::SYSTEM_OVERLAY));
    }

    /// Adds the system overlay (`FrameSystemOverlay`: sound and music sliders, display settings,
    /// stereoscopy, clock, window mode) on top. Money, messages and browser belong to the online game.
    pub fn add_system_bar(&mut self, set: &MenuSet, v: &SystemBarValues) -> bool {
        if self.root.find(crate::interact::SYSTEM_OVERLAY).is_none() {
            let Some(o) = set.frame(crate::interact::SYSTEM_OVERLAY) else { return false };
            let mut o = o.clone();
            o.shift_z(-2.0);
            self.root.children.push(o);
        }
        self.hide(&["FrameToolTip", "ButtonMessages", "EntryMessagesCount", "EntryMoney", "ButtonBrowser"]);
        self.runtime.sliders.insert("/SliderSoundVolume".into(), v.sound.clamp(0.0, 1.0));
        self.runtime.sliders.insert("/SliderMusicVolume".into(), v.music.clamp(0.0, 1.0));
        self.runtime.set("/EntryLocalTime", &v.time);
        true
    }
}

/// Question before a profile leaves the list (`FrameAskYesNo`, the game's text with the name for `%1` and `%2`)
/// or, for the profile in use, the game's refusal (`FrameMessage`), over `base`.
pub fn remove_profile(mut base: Screen, set: &MenuSet, name: &str, in_use: bool) -> Option<Screen> {
    let tr = |m: &str| set.assets.catalog.tr(m).to_string();
    let dialog = if in_use {
        message(set, "Can not delete profile of the current player!")?
    } else {
        let text = tr("Are you sure you want to delete %1?
 All the local scores made by %2 will be lost.").replace("%1", name).replace("%2", name);
        // The dialog frame has room for one line; the second one warns of lost scores, which stay on disk here.
        let text = text.lines().next().unwrap_or_default().to_string();
        ask_yes_no(set, &text)?
    };
    base.overlay_screen(dialog);
    Some(base)
}

/// Name entry (`FrameDialogCreateProfile`) over `base`; `text` is what has been typed. The avatar part
/// is hidden: the avatar is chosen on the profile page afterwards. The title stays the data's "Create a profile"
/// (`DialogCreateProfile` sets none), also for `rename`. `suggestion`: the name the arrow keys take next, shown under the entry
/// as "Suggested: <name>" (msgid `Suggested` of the game's catalogue; the game has no text for the keys).
pub fn create_profile(mut base: Screen, set: &MenuSet, text: &str, rename: bool, suggestion: Option<&str>) -> Option<Screen> {
    if !base.overlay(set, "FrameDialogCreateProfile") {
        return None;
    }
    base.runtime.set("/EntryNickname", &format!("{text}_"));
    base.runtime.set("ButtonOk/EntryStrInt1", "Ok");
    base.runtime.set("ButtonCancel/EntryStrInt1", "Cancel");
    let _ = rename;
    base.hide(&["LabelAvatarTitle", "LabelAvatar", "ButtonAvatar", "QuadBgAvatar"]);
    match suggestion {
        Some(name) => base.runtime.set("/LabelAvatarHelp", &format!("{}: {name}", set.assets.catalog.tr("Suggested"))),
        None => base.hide(&["LabelAvatarHelp"]),
    }
    Some(base)
}

/// A row of the track browser: a folder (`gold` empty) or a track.
pub struct BrowseRow {
    pub name: String,
    pub dir: bool,
    pub gold: String,
    /// `ButtonBanner` picture of the track's environment (`<Env>\Media\Texture_Menus\BannerChallenge`).
    pub banner: Option<usize>,
    /// Copper price from the track header, shown in the editor's list.
    pub price: Option<u32>,
}

/// Detail card of the focused track.
pub struct BrowsePreview {
    pub name: String,
    pub author: String,
    pub record: String,
    pub thumbnail: Option<usize>,
    /// Best medal on the track: 0 none, 1 bronze, 2 silver, 3 gold, 4 author.
    pub medal: u8,
    /// Copper price (editor list only; the original shows it beside the author).
    pub copper: Option<u32>,
}

/// Tracks per page of the browser (`GridChallenges` has 12 rows).
pub const BROWSE_PAGE: usize = 12;

/// Track browser (`FramePlayChallenge2`): the current folder as `path`, the rows of page `page.0` of
/// `page.1`, `total` tracks in the folder. Picking and playing is the client's.
/// `edit`: the same page as the editor's "Load Track" (reference `editor-challenge-auswahl.png`):
/// title "Editor", the remove cross and the copper price per row, "Edit" instead of "Play".
pub fn browse_tracks(set: &MenuSet, path: &str, total: usize, rows: &[BrowseRow], page: (usize, usize), edit: bool) -> Option<Screen> {
    let mut s = Screen::new(set, "FramePlayChallenge2")?;
    if edit {
        nav(&mut s, ("Editor", "Choose a Challenge", "Editor"), "Back");
    } else {
        nav(&mut s, ("Tracks", "Choose a Challenge", "Browse"), "Back");
    }
    s.runtime.set("ButtonOk/EntryStrInt1", if edit { "Edit" } else { "Play" });
    s.runtime.set("/EntryPath", path);
    s.runtime.set("/EntryCount", &total.to_string());
    let models: Vec<_> = rows.iter().map(|r| Some(if r.dir { "ClassicChallengeInfoDir" } else { "ClassicChallengeInfo" })).collect();
    let ids = s.fill_rows("GridChallenges", &models);
    for (id, r) in ids.iter().zip(rows) {
        s.runtime.set_literal(&format!("{id}/EntryName"), &r.name);
        if !r.dir {
            s.runtime.set(&format!("{id}/EntryGoldTime"), &r.gold);
            if r.gold.is_empty() {
                s.runtime.hide(&format!("{id}/QuadIconMedal"));
            }
        }
        s.hide(&[&format!("{id}/ButtonBannerGrey")]);
        match r.banner {
            Some(t) if !r.dir => {
                s.runtime.images.insert(format!("{id}/ButtonBanner"), t);
            }
            _ => s.hide(&[&format!("{id}/ButtonBanner")]),
        }
        match r.price.filter(|_| !r.dir) {
            Some(p) => {
                s.runtime.set_literal(&format!("{id}/EntryCopperString"), &format!("{p}C"));
                s.runtime.styles.insert(format!("{id}/EntryCopperString"), "TextPlayerCardScore".into());
            }
            None => s.hide(&[&format!("{id}/EntryCopperString")]),
        }
        if edit && !r.dir {
            s.runtime.inner_buttons.insert("ButtonRemove".into());
        } else {
            s.hide(&[&format!("{id}/ButtonRemove")]);
        }
    }
    s.hide(&["ButtonSaveSettings", "EntryComments", "ButtonMoodIcon"]);
    // Select all belongs to the multi-track choice; the single choice hides it (its visibility flag read in the
    // running original by TM Horizon's list search, browsersearch.cpp `placeBar`, which uses the free slot).
    s.hide(&["ButtonSelectAll"]);
    if page.1 <= 1 {
        s.hide(&["PagerGridChallenges"]);
    } else {
        pager_fast_buttons(&mut s, page.1 as u32);
        s.runtime.set("/LabelPageCounter", &format!("{} / {}", page.0 + 1, page.1));
        if page.0 == 0 {
            s.runtime.disabled.extend(["ButtonPrevPage", "ButtonFastPrevPage", "ButtonFirstPage"].map(String::from));
        }
        if page.0 + 1 >= page.1 {
            s.runtime.disabled.extend(["ButtonNextPage", "ButtonFastNextPage", "ButtonLastPage"].map(String::from));
        }
    }
    browse_preview(&mut s, None);
    Some(s)
}

/// Shows the detail card for `p`, or hides it (`None`); repeatable on a built screen.
pub fn browse_preview(s: &mut Screen, p: Option<&BrowsePreview>) {
    const C: &str = "SelectedChallengeCard";
    // The card stays in the window while nothing is chosen: selecting a null node drops the thumbnail
    // and the visual update leaves the medal slots (`FrameNone`).
    // Reference 105925 (nothing chosen): title "???", author icon without name, the frame's blank white
    // picture, "Training:" without a value.
    s.runtime.hidden.remove(C);
    let Some(p) = p else {
        s.runtime.set_literal(&format!("{C}/EntryName"), "???");
        for id in ["EntryAuthor", "EntryCopperString", "EntryPlayerRecord"] {
            s.runtime.set_literal(&format!("{C}/{id}"), "");
        }
        s.runtime.hidden.remove("FramePlayerRecord");
        for f in ["FrameBronze", "FrameSilver", "FrameGold", "FrameAuthor"] {
            s.runtime.hide(f);
        }
        s.runtime.hidden.remove("FrameNone");
        s.runtime.images.remove(&format!("{C}/LabelThumbnail"));
        // The button keeps its normal look (references 105925, `35-strecke-laden`); a click without a track does nothing.
        return;
    };
    s.runtime.hidden.remove("FramePlayerRecord");
    s.runtime.disabled.remove("ButtonOk");
    s.runtime.set_literal(&format!("{C}/EntryName"), &p.name);
    s.runtime.set_literal(&format!("{C}/EntryAuthor"), &p.author);
    // Reference `editor-challenge-auswahl.png`: "Training: Kein Rekord" (msgid `No record`) on a track without a time.
    s.runtime.set(&format!("{C}/EntryPlayerRecord"), if p.record.is_empty() { "No record" } else { &p.record });
    let copper = format!("{C}/EntryCopperString");
    match p.copper {
        Some(c) => {
            s.runtime.hidden.remove(&copper);
            s.runtime.set_literal(&copper, &format!("{c}C"));
        }
        None => s.runtime.hide(&copper),
    }
    // One frame per best medal shows the medals up to it; the slots behind stay.
    for (i, f) in ["FrameNone", "FrameBronze", "FrameSilver", "FrameGold", "FrameAuthor"].into_iter().enumerate() {
        if i == usize::from(p.medal.min(4)) {
            s.runtime.hidden.remove(f);
        } else {
            s.runtime.hide(f);
        }
    }
    match p.thumbnail {
        Some(t) => {
            s.runtime.images.insert(format!("{C}/LabelThumbnail"), t);
        }
        None => {
            s.runtime.images.remove(&format!("{C}/LabelThumbnail"));
        }
    }
}

/// The thumbnail of the track file `path` decoded into `set`.
pub fn track_thumbnail(set: &mut MenuSet, path: &std::path::Path) -> Option<usize> {
    let md = std::fs::metadata(path).ok()?;
    let meta = tmf_library::FileMeta { path: path.to_string_lossy().into_owned(), size: md.len(), mtime_ns: 0 };
    let tmf_library::Record::Map(m) = tmf_library::read_record(meta) else { return None };
    read_thumbnail(&m).map(|img| set.add_texture(img))
}

pub fn credits(set: &MenuSet) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameCredits1")?;
    s.texts(&[("ButtonBack/EntryStrInt1", "Back")]);
    if let Some(t) = set.credits_logo {
        s.runtime.images.insert("/LabelLogoNadeo".into(), t);
    }
    Some(s)
}

/// Picture of the solo key tips (`ImageLoadingTips`), for [`loading`].
pub const LOADING_TIPS: &str = r"MenuForever\Media\Texture\LoadingTips.Texture.gbx";

/// Loading picture of an environment (`<Collection>\Media\Texture\LoadScreen.Texture.gbx`; the
/// original's collection description names it as `LoadScreenFid`, one per environment pack).
pub fn loading_picture(set: &mut MenuSet, packs: &tmf_pak::PackSet, collection: &str) -> Option<usize> {
    set.add_pack_texture(packs, &format!(r"{collection}\Media\Texture\LoadScreen.Texture.gbx"))
}

/// Loading screen between menu and race (`FrameLoading`, solo tips). `tips` is the texture of
/// [`LOADING_TIPS`], `picture` the environment's loading picture. The original fills
/// `UiRangeLoadingProgress` (see [`Screen::set_progress`]); "Press any key" (shown after loading
/// in the original) is hidden. `show_tips` = false hides the key tips frame (the original shows it only for the
/// first loads of a profile).
pub fn loading(set: &MenuSet, tips: Option<usize>, picture: Option<usize>, show_tips: bool) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameLoading")?;
    s.hide(&["FrameTipsMulti", "FrameTipsEditor", "LabelPressKey", "LabelDynAdvert"]);
    if !show_tips {
        s.hide(&["FrameTips"]);
    }
    if let Some(t) = tips.filter(|_| show_tips) {
        s.runtime.images.insert("/ImageLoadingTips".to_string(), t);
    }
    s.runtime.background = picture;
    s.set_progress(0.0);
    Some(s)
}

/// Draft: up to [`LOADING_KEYS`] cards under the bar for the keys that the original has no tip for, in the look of its
/// tips: what it does (translated by the caller) and the key. More than four stand in two rows.
pub fn loading_keys(s: &mut Screen, keys: &[(String, String)]) {
    const STEP: f32 = 0.45;
    const ONE_ROW: [f32; 2] = [-0.612; 2];
    const TWO_ROWS: [f32; 2] = [-0.553, -0.676];
    let Some(card) = s.root.find("FrameTipsSolo").and_then(|t| t.find("TipRestart")).cloned() else { return };
    let Some(at) = card.find("QuadBgLabelTipKeys").map(|q| q.pos[0]).zip(card.find("LabelTipRestart").map(|l| l.pos[1])) else { return };
    let n = keys.len().min(LOADING_KEYS);
    let (wide, rows) = if n > 4 { (n.div_ceil(2), TWO_ROWS) } else { (n, ONE_ROW) };
    for (i, (what, key)) in keys.iter().take(n).enumerate() {
        let mut c = card.clone();
        let (row, column) = (i / wide, i % wide);
        let here = wide.min(n - row * wide);
        // x runs to the left.
        c.translate(((here - 1) as f32 * 0.5 - column as f32) * STEP - at.0, rows[row] - at.1);
        c.id = Some(format!("TipOwn{i}"));
        let label = format!("LabelTipOwn{i}");
        if let Some(l) = c.find_mut("LabelTipRestart") {
            l.id = Some(label.clone());
        }
        s.runtime.set_literal(&format!("/{label}"), &format!("{what}: {key}"));
        s.root.children.push(c);
    }
}

pub const LOADING_KEYS: usize = 8;

pub fn press_key_lit(waited: std::time::Duration) -> bool {
    waited.as_millis() / 500 % 2 == 0
}

/// Loading finished: the bar is full and reads "Press any key" (`LabelPressKey`); the key tips
/// are gone, as in the original's finished loading screen (reference 0612b/005). The label has no
/// style in the data, so it takes the white in-race message style.
///
/// `ready`: how long the game has waited for the key; its text is there and gone for half a second each
/// (analysis of the original executable).
pub fn set_loading_ready(s: &mut Screen, ready: Option<std::time::Duration>, show_tips: bool) {
    if let Some(waited) = ready {
        s.runtime.hidden.remove("LabelPressKey");
        s.runtime.hide("FrameTips");
        s.runtime.set("/LabelPressKey", "Press any key to continue");
        s.runtime.styles.insert("/LabelPressKey".into(), "TextRaceMessage".into());
        s.set_progress(1.0);
        if !press_key_lit(waited) {
            s.runtime.hide("LabelPressKey");
        }
    } else {
        s.runtime.hide("LabelPressKey");
        if show_tips {
            s.runtime.hidden.remove("FrameTips");
        }
    }
}

impl Screen {
    /// Fill of the loading bar, 0..=1.
    pub fn set_progress(&mut self, p: f32) {
        self.runtime.sliders.insert("/UiRangeLoadingProgress".to_string(), p.clamp(0.0, 1.0));
    }
}

/// Page `page` of the campaign list `list` (see [`campaign_list_with`]), without online ranking placeholders
/// (for the real client offline).
pub fn campaigns_page(set: &mut MenuSet, list: &[CampaignEntry], page: usize) -> Option<Screen> {
    let cards: Vec<(&str, &str)> = list.iter().map(|c| (c.name.as_str(), c.icon)).collect();
    let mut s = campaigns(set, &cards, page, 0, ("", "", ""), "", &[])?;
    // Names given by players are no msgids.
    for (i, c) in list.iter().skip(page * CAMPAIGN_PAGE).take(CAMPAIGN_PAGE).enumerate().filter(|(_, c)| c.file.is_some()) {
        s.runtime.set_literal(&format!("GridCampaigns#{i}/EntryStrInt1"), &c.name);
    }
    Some(s)
}

/// A solo campaign: its folder below `GameData\Tracks\Campaigns` (for a campaign of the player's
/// `Tracks\Campaigns` the file name without extension), the name the list shows, the icon and, for the
/// player's campaigns, the campaign file.
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignEntry {
    pub folder: String,
    pub name: String,
    pub icon: &'static str,
    pub file: Option<std::path::PathBuf>,
}

/// The campaign list in the original's order: the cards United (icon 0x2d)
/// and Nations (0x2e) first, then every other campaign file of the folder, icon `CustomStars` (0x32) when its id
/// holds "ManiaStar" and `Custom` (0x31) otherwise. Construction campaigns (the simple editor's,
/// `*.ConstructionCampaign.Gbx`) are not solo campaigns. The others are ordered by the index of their file
/// (chunk 0x0309000a: Highlands -8, Star Track 100), as reference 232817 shows them; equal indices by name (no source).
pub fn campaign_list(game_dir: &std::path::Path, allow: &dyn Fn(&str) -> bool) -> Vec<CampaignEntry> {
    tmf_paths::resolve_ci(game_dir, "GameData/Tracks/Campaigns").map_or_else(Vec::new, |root| campaign_list_in(&root, allow))
}

/// [`campaign_list`] below the campaigns folder `root`.
pub fn campaign_list_in(root: &std::path::Path, allow: &dyn Fn(&str) -> bool) -> Vec<CampaignEntry> {
    campaign_list_with(root, &[], allow)
}

/// [`campaign_list_in`] plus the campaign files `user` of the player's `Tracks\Campaigns`. The game loads
/// them after its own, so at an equal index they follow those (reference 232817: Star Track, then the
/// player's Infinity, both index 100).
pub fn campaign_list_with(root: &std::path::Path, user: &[std::path::PathBuf], allow: &dyn Fn(&str) -> bool) -> Vec<CampaignEntry> {
    let mut out: Vec<CampaignEntry> = ["United", "Nations"]
        .into_iter()
        .filter(|f| allow(f) && tmf_paths::resolve_ci(root, f).is_some_and(|p| p.is_dir()))
        .map(|f| CampaignEntry { folder: f.to_string(), name: f.to_string(), icon: if f == "United" { "United" } else { "Nations" }, file: None })
        .collect();
    let mut others: Vec<(i32, CampaignEntry)> = Vec::new();
    let mut dirs: Vec<_> = std::fs::read_dir(root).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).collect();
    dirs.sort_by_key(|e| e.file_name());
    for e in dirs {
        let folder = e.file_name().to_string_lossy().to_string();
        if folder.eq_ignore_ascii_case("United") || folder.eq_ignore_ascii_case("Nations") || !allow(&folder) {
            continue;
        }
        let file = std::fs::read_dir(e.path()).into_iter().flatten().flatten().map(|f| f.path()).find(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            (n.ends_with(".campaign.gbx") || n.ends_with(".gamectncampaign.gbx")) && !n.contains("constructioncampaign")
        });
        let Some(info) = file.and_then(|f| std::fs::read(f).ok()).and_then(|b| campaign_info(&b)) else { continue };
        let icon = if info.id.contains("ManiaStar") { "CustomStars" } else { "Custom" };
        let name = if info.name.is_empty() { folder.clone() } else { info.name };
        others.push((info.index, CampaignEntry { folder, name, icon, file: None }));
    }
    others.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    for f in user {
        let n = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if n.to_ascii_lowercase().contains("constructioncampaign") {
            continue;
        }
        let Some(info) = std::fs::read(f).ok().and_then(|b| campaign_info(&b)) else { continue };
        let folder = n.split('.').next().unwrap_or(&n).to_string();
        let icon = if info.id.contains("ManiaStar") { "CustomStars" } else { "Custom" };
        let name = if info.name.is_empty() { folder.clone() } else { info.name };
        others.push((info.index, CampaignEntry { folder, name, icon, file: Some(f.clone()) }));
    }
    others.sort_by_key(|o| o.0);
    out.extend(others.into_iter().map(|(_, c)| c));
    out
}

/// Name, id and list index of a `CGameCtnCampaign` file.
#[derive(Debug, Default, PartialEq)]
pub struct CampaignInfo {
    pub name: String,
    pub id: String,
    pub index: i32,
}

/// Reads [`CampaignInfo`] from the chunks that follow the map groups: 0x03090004 (name), 0x03090006 (id, a new
/// lookback string) and the skippable 0x0309000a (index). The chunks are found by their ids in the body.
pub fn campaign_info(bytes: &[u8]) -> Option<CampaignInfo> {
    let g = tmf_gbx::Gbx::parse(bytes).ok()?;
    let b = &g.body;
    let at = |id: u32| b.windows(4).rposition(|w| w == id.to_le_bytes()).map(|i| i + 4);
    let u32_at = |i: usize| b.get(i..i + 4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
    let string_at = |i: usize| -> Option<String> {
        let n = u32_at(i)? as usize;
        (n < 256).then(|| b.get(i + 4..i + 4 + n).map(|s| String::from_utf8_lossy(s).into_owned()))?
    };
    let mut info = CampaignInfo::default();
    if let Some(i) = at(0x0309_0004) {
        info.name = string_at(i).unwrap_or_default();
    }
    if let Some(i) = at(0x0309_0006)
        && u32_at(i).is_some_and(|f| f & 0x4000_0000 != 0)
    {
        info.id = string_at(i + 4).unwrap_or_default();
    }
    // Skippable chunk: id, "PIKS", size 4, value.
    if let Some(i) = at(0x0309_000a)
        && b.get(i..i + 4) == Some(b"PIKS".as_slice())
        && u32_at(i + 4) == Some(4)
    {
        info.index = u32_at(i + 8)? as i32;
    }
    Some(info)
}

fn campaign_entries(game_dir: &std::path::Path, allow: &dyn Fn(&str) -> bool) -> Vec<(String, &'static str)> {
    campaign_list(game_dir, allow).into_iter().map(|c| (c.name, c.icon)).collect()
}

pub fn by_name(set: &mut MenuSet, packs: &tmf_pak::PackSet, game_dir: &std::path::Path, name: &str) -> Option<Screen> {
    match name {
        "main" => main_menu(set),
        "solo" => {
            let dir = tmf_paths::resolve_ci(game_dir, "GameData/Tracks/Campaigns/Nations/Blue").unwrap_or_default();
            let mut tracks = campaign_tracks(set, &[dir]);
            // Plausible progress (not the player's): medals and skill points on some tracks.
            const MEDALS: [u8; 15] = [4; 15];
            const POINTS: [u32; 15] = [2547, 0, 0, 3673, 0, 1046, 1537, 0, 0, 0, 902, 0, 1031, 0, 0];
            for (i, t) in tracks.iter_mut().enumerate() {
                t.medal = MEDALS[i % 15];
                t.skill_points = Some(POINTS[i % 15]).filter(|p| *p > 0);
            }
            solo(set, 2, &tracks, 212, Some(("World", "1 000 000 players", "71.")), (1, 1))
        }
        "campaigns" => {
            let list = campaign_entries(game_dir, &|_| true);
            let list: Vec<(&str, &str)> = list.iter().map(|(n, i)| (n.as_str(), *i)).collect();
            let ladder: Vec<RankEntry> = (1..=9)
                .map(|i| RankEntry { rank: i, name: format!("Player {i}"), score: 350_000 / (i * i + 1) + 1000 })
                .collect();
            campaigns(set, &list, 0, 41_250, ("World", "1 000 000 players", "118."), "World", &ladder)
        }
        "campaign-modes" => by_name(set, packs, game_dir, "campaigns").map(|s| campaign_modes(s, &|_| true)),
        "profile" => profile(
            set,
            &ProfileData {
                nickname: "$o$09fK$fff7$09f#$z$09f :: $C03TestPlayer".into(),
                horn: "(default horns)".into(),
                zone: "World".into(),
                login: "player".into(),
                email: "player@example.org".into(),
                description: "Placeholder profile for layout tests.".into(),
                groups: vec!["Nations".into()],
            },
        ),
        "statistics" => {
            let t = |x: &str| Some(x.to_string());
            statistics(
                set,
                &StatisticsValues {
                    rows: [
                        [None, None, None],
                        [t("3:12:40"), t("4:05.21"), t("0:41.30")],
                        [None, None, None],
                        [t("5:02:11"), t("2:10:05"), t("1:00:26")],
                        [t("212"), None, None],
                        [t("68"), None, None],
                    ],
                    most_raced: t("A01-Race"),
                    most_played: t("A01-Race"),
                    challenges: t("24 (Author 2, Gold 9, Silver 6, Bronze 4)"),
                    ..Default::default()
                },
            )
        }
        "vehicles" => vehicles(
            set,
            &["American", "Rally", "SnowCar", "SportCar", "CoastCar", "BayCar", "StadiumCar"],
            6,
            &["ALG", "ANG", "ARG", "AUS", "AUT", "BAN", "BEL", "BIH", "BLR"],
            (1, 14),
        ),
        "replays" => {
            let mut e: Vec<FileEntry> = ["Autosaves\\", "Campaigns\\", "Challenges\\", "Downloaded\\"]
                .iter()
                .map(|n| FileEntry { name: n.to_string(), time: None, selected: false })
                .collect();
            for (n, t) in [("C01-Race", "0:23.71"), ("C04-Race", "0:31.02"), ("C07-Race", "0:28.45"), ("C11-Race", "0:41.60"), ("C15-Speed", "0:48.69")] {
                e.push(FileEntry { name: format!("{n} - Player"), time: Some(t.into()), selected: false });
            }
            replays(set, "", 5, &e, (0, 1))
        }
        // Rows as in reference 233211 (folders, then replays with times; names are stand-ins of similar length).
        "replays-233211" => {
            let mut e: Vec<FileEntry> = ["Campaigns\\", "Challenges\\", "Map1\\", "Replays\\", "TAS\\"]
                .iter()
                .map(|n| FileEntry { name: n.to_string(), time: None, selected: false })
                .collect();
            for (n, t) in [
                ("a cool map_PlayerName(00'30\"86)", "0:30.86"),
                ("jansu_47 - Weooo", "0:17.26"),
                ("Mini Hunt #27_[TAS]PlayerName(00'15\"73)", "0:15.73"),
                ("Out Of Place [Revamp]_[TAS]PlayerName(00'41\"76)", "0:41.76"),
            ] {
                e.push(FileEntry { name: n.into(), time: Some(t.into()), selected: false });
            }
            replays(set, "", 7, &e, (0, 1))
        }
        "video" => {
            let mut s = by_name(set, packs, game_dir, "replays")?;
            let extra = VideoExtra {
                shutter: 360,
                preset: "YouTube".into(),
                format: "MP4 (H.264)".into(),
                quality: 80,
                quality_text: "80".into(),
                hardware: true,
                hdr_blend: true,
                folder: "%LOCALAPPDATA%\\tmnf-rust\\video".into(),
                ..Default::default()
            };
            let v = VideoValues { width: 1920, height: 1080, fps: 60, audio: true, hq: true, samples: 3, motion_blur: true, typing: None, extra: Some(extra) };
            video_dialog(&mut s, set, &v).then_some(s)
        }
        "video-original" => {
            let mut s = by_name(set, packs, game_dir, "replays")?;
            let v = VideoValues { width: 512, height: 384, fps: 24, audio: false, hq: true, samples: 1, motion_blur: false, typing: None, extra: None };
            video_dialog(&mut s, set, &v).then_some(s)
        }
        "video-no-ffmpeg" => {
            let mut s = by_name(set, packs, game_dir, "replays")?;
            let extra = VideoExtra {
                shutter: 180,
                preset: "Custom settings".into(),
                format: "PNG + WAV (ffmpeg not found)".into(),
                quality: 80,
                quality_text: "80".into(),
                hdr_blend: true,
                folder: "%LOCALAPPDATA%\\tmnf-rust\\video".into(),
                ffmpeg_missing: true,
                ..Default::default()
            };
            let v = VideoValues { width: 1280, height: 720, fps: 30, audio: true, hq: true, samples: 4, motion_blur: true, typing: None, extra: Some(extra) };
            video_dialog(&mut s, set, &v).then_some(s)
        }
        "stereo" => stereoscopy_settings(set, &StereoValues::new()),
        "editors" => editors(set),
        "race-menu" => race_menu_with(set, Some(false)),
        "net-race-menu" | "net-race-menu-host" | "net-race-menu-admin" | "net-race-menu-advanced" | "net-race-menu-advanced-host" => {
            let host = name.ends_with("-host");
            let v = NetMenuValues { favourite: (!host).then_some(false), admin: host || name.ends_with("-admin"), host, lobby: true, invitation: Some(false), ballots: true, ballot: host, panels: (!host).then_some(true), sits: None };
            if name.contains("advanced") { net_race_menu_advanced(set, &v) } else { net_race_menu(set, &v) }
        }
        "net-race-help" => net_race_help(set, Some("FrameTimeAttack"), None),
        "net-race-rules" => {
            let tr = |m: &str| set.assets.catalog.tr(m).to_string();
            let line = |n: &str, about: &str| format!("$f00{}$fff\n{}", tr(n), tr(about));
            let text = [
                tr("Every track lasts %1 minutes.").replace("%1", "5"),
                String::new(),
                line("Kart Items", "Boxes on the track give items for and against the others."),
                line("Collisions", "Cars touch and push each other."),
                line("Portals", "In at one portal, out at the other at full speed."),
                line("Co-op", "Some ways only open when all help."),
            ];
            net_race_help(set, Some("FrameTimeAttack"), Some((&tr("Time Attack"), &text.join("\n"))))
        }
        "net-race-vote" => net_race_vote(set, set.assets.catalog.tr("Next challenge")),
        "net-race-manage" => {
            let rows = ["Next challenge", "End the race", "Remove a player", "Server settings"].map(|m| set.assets.catalog.tr(m).to_string());
            net_race_list(set, "Manage the server", &rows)
        }
        "net-race-players" => net_race_list(set, "Remove a player", &(1..=12).map(|n| format!("Player {n}")).collect::<Vec<_>>()),
        "input-settings" => input_settings(
            set,
            &InputSettingsValues { sensitivity: (0.0, "1.0".into()), dead_zone: (0.1, "10 %".into()), ..Default::default() },
        ),
        "party" => party(set),
        "hotseat-create" => {
            let card = |name| Some(ProfileCard { name, avatar: None, active: false, account: None });
            hotseat_create(set, &[card("Player 1"), card("Player 2"), None], &HotSeatLimit::Time("5:00".into()))
        }
        "split-create" => {
            let seat = |name, device| Some(SplitSeat { name, avatar: None, device: Some(device), keys: true });
            let seats = [seat("Player 1", "Tastatur (W A S D)"), seat("Player 2", "Tastatur (Pfeiltasten)"), seat("Player 3", "Gamepad 1"), seat("Player 4", "Gamepad 2")];
            split_create(set, &seats, &SplitSettings { mode: "Time Attack", time_limit: Some("5:00"), count: None, layout: "Four views", layout_fixed: true, extra: None, note: None })
        }
        "split-cup-next" => {
            let track = |n: usize| TrackEntry { name: if n <= 2 { format!("{n}. Sample track {n:02}") } else { format!("Sample track {n:02}") }, ..Default::default() };
            let tr = |m: &str| set.assets.catalog.tr(m).to_string();
            cup_next(set, &format!("{} 3 / 4", tr("|Net|Race")), &tr("My tracks"), &(1..=15).map(track).collect::<Vec<_>>(), (1, 3))
        }
        "split-cup" => cup::sample_cup(set, true),
        "split-cup-random" => cup::sample_cup(set, false),
        "split-cup-browse" => cup::sample_browser(set),
        "checklist" => {
            let tr = |m: &str| set.assets.catalog.tr(m).to_string();
            let row = |text: &str, value| CheckRow { text: tr(text), value };
            let text = |t: &str| CheckValue::Text(tr(t));
            let pick = |text: &str, on, chosen, why: Option<&str>| Pick { text: tr(text), on, chosen, why: why.map(tr) };
            let picked = [pick("Kart Items", true, true, None), pick("Portals", true, false, None), pick("Co-op", false, false, Some(NOT_FOR_POINTS)), pick("Collisions", true, false, None)];
            let settings = vec![
                row("|Modes|Which items", text("|Modes|All")),
                row("|Modes|Box returns after", text("5 s")),
                row("|Modes|Item boxes at", text("|Modes|every checkpoint")),
            ];
            let about = format!("{}\n{}", tr("Item boxes on the track: drive through one and use what you get. On every track with checkpoints, alone, in split screen and online."), tr(ONE_RACE));
            let quick = Some(row("|Modes|Quick choice", text("|Modes|Own choice")));
            picks(set, &Picks { title: "|Modes|Add-ons (preview)", quick, picks: picked.into(), about, settings, buttons: ["Ok", "Cancel"] })
        }
        "checklist-solo" => {
            let tr = |m: &str| set.assets.catalog.tr(m).to_string();
            let pick = |text: &str, on, chosen, why: Option<&str>| Pick { text: tr(text), on, chosen, why: why.map(tr) };
            let picked = vec![pick("Portals", true, true, None), pick("Co-op", false, false, Some(NEEDS_OTHERS)), pick("Collisions", false, false, Some(NEEDS_OTHERS))];
            let settings = vec![CheckRow { text: tr("|Modes|Reach"), value: CheckValue::Text(tr("|Modes|Unlimited")) }];
            let about = tr("Place two linked gates on road or walls and drive in at one and out at the other, at full speed.");
            picks(set, &Picks { title: "|Modes|Add-ons (preview)", quick: None, picks: picked, about, settings, buttons: ["Start", "Back"] })
        }
        "split-create-laps" => {
            let seat = |name, device| Some(SplitSeat { name, avatar: None, device: Some(device), keys: true });
            let seats = [seat("Player 1", "Tastatur (W A S D)"), seat("Player 2", "Tastatur (Pfeiltasten)")];
            let note = set.assets.catalog.tr(SPLIT_NOTE_AIM).replace("%1", "1");
            let v = SplitSettings { mode: "Laps", time_limit: Some("0:00"), count: Some(("Laps", "5")), layout: "Side by side", layout_fixed: false, extra: Some("Kart Items"), note: Some(&note) };
            split_create(set, &seats, &v)
        }
        "split-result" => {
            let icon = set.add_pack_texture(packs, r"Menu\Media\Texture\Image\Hotseat.dds");
            let v = HotSeatResultValues {
                headline: tr_name(set, "$<%1$> wins the match!", "Player 2"),
                ranking: format!("1. Player 2  {}\n2. Player 1  {}\n3. Player 3  --", race_clock(48_690), race_clock(51_020)),
                last: true,
            };
            split_result(set, &v, icon)
        }
        "hotseat-result" => hotseat_result(
            set,
            &HotSeatResultValues {
                headline: tr_name(set, "$<%1$> wins the match!", "Player 2"),
                ranking: format!("1.  Player 2  {}\n2.  Player 1  {}\n3.  Player 3  --", race_clock(48_690), race_clock(51_020)),
                last: true,
            },
        ),
        "hotseat-menu" => hotseat_menu(set),
        "profile-advanced" => profile_advanced(
            set,
            &AdvancedValues { trail_hue: 0.55, solo_opponents: true, show_avatars: true, ..Default::default() },
        ),
        "credits" => credits(set),
        // Lists of reference `28-optionen-monitor.png` (first resolution page of two).
        "graphics" => {
            let res: Vec<String> = [
                "640 x 480", "720 x 480", "720 x 576", "800 x 600", "1024 x 768", "1152 x 864", "1176 x 664", "1280 x 720",
                "1280 x 768", "1280 x 800", "1280 x 960", "1280 x 1024", "1360 x 768", "1366 x 768", "1440 x 1080",
            ]
            .map(String::from)
            .to_vec();
            graphic_settings(
                set,
                &GraphicChoices {
                    resolutions: &res,
                    antialias: &["|Antialiasing|None", "|Antialiasing| 2 samples", "|Antialiasing| 4 samples", "|Antialiasing| 8 samples"].map(String::from),
                    filtering: &[
                        "|MaxFiltering|Bilinear",
                        "|MaxFiltering|Trilinear",
                        "|MaxFiltering|Anisotropic  2x",
                        "|MaxFiltering|Anisotropic  4x",
                        "|MaxFiltering|Anisotropic  8x",
                        "|MaxFiltering|Anisotropic 16x",
                    ]
                    .map(String::from),
                    chosen: [0, usize::MAX, 5],
                    resolution_page: (1, 2),
                },
            )
        }
        "browse" => browse_tracks(
            set,
            "Challenges\\",
            3,
            &[
                BrowseRow { name: "My Challenges\\".into(), dir: true, gold: String::new(), banner: None, price: None },
                BrowseRow { name: "A01-Race".into(), dir: false, gold: "0:25.00".into(), banner: None, price: None },
                BrowseRow { name: "Test Track".into(), dir: false, gold: String::new(), banner: None, price: None },
            ],
            (0, 1),
            false,
        )
        .map(|mut s| {
            browse_preview(&mut s, Some(&BrowsePreview { name: "A01-Race".into(), author: "Nadeo".into(), record: "0:27.45".into(), thumbnail: None, medal: 3, copper: Some(957) }));
            s
        }),
        "browse-empty" => browse_tracks(set, "Challenges\\", 0, &[BrowseRow { name: "My Challenges\\".into(), dir: true, gold: String::new(), banner: None, price: None }], (0, 1), true),
        "startup-profiles" => {
            let cards = [
                ProfileCard { name: "TestPlayer", avatar: None, active: true, account: None },
                ProfileCard { name: "Second Driver", avatar: None, active: false, account: None },
                ProfileCard { name: "$o$09fK$fff7$09f#$z$09f :: $C03Third", avatar: None, active: false, account: None },
            ];
            let mut s = startup_profiles(set, &cards, (1, 1))?;
            s.add_system_bar(set, &SystemBarValues { sound: 0.6, music: 0.3, time: "19:03:21".into() });
            Some(s)
        }
        "choose-profile" | "create-profile" | "rename-profile" => {
            let base = profile(set, &ProfileData { nickname: "$o$09fK$fff7$09f#$z$09f :: $C03TestPlayer".into(), horn: "Standard".into(), zone: "World".into(), ..Default::default() })?;
            if name == "choose-profile" {
                let cards = [
                    ProfileCard { name: "TestPlayer", avatar: None, active: true, account: None },
                    ProfileCard { name: "Second Driver", avatar: None, active: false, account: None },
                ];
                choose_profile(base, set, &cards, (1, 1))
            } else {
                create_profile(base, set, if name == "create-profile" { "New Pla" } else { "TestPlayer" }, name == "rename-profile", Some("TestPlayer2"))
            }
        }
        // `loading:<Collection>:<progress>` for shots, e.g. `loading:Coast:0.4`.
        n if n == "loading" || n.starts_with("loading:") => {
            let mut parts = n.split(':').skip(1);
            let collection = parts.next().unwrap_or("Stadium");
            let progress: f32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0.0);
            let _ = parts.next();
            let tips = set.add_pack_texture(packs, LOADING_TIPS);
            let picture = loading_picture(set, packs, collection);
            let mut s = loading(set, tips, picture, true)?;
            s.set_progress(progress);
            // `loading:<collection>:<progress>:keys` with cards for the keys of added modes.
            if n.ends_with(":keys") {
                let keys = [("ITEM BENUTZEN", "Q / LB"), ("ERSTES PORTAL", "Linksklick"), ("ZWEITES PORTAL", "Rechtsklick"), ("FAHREN", "W A S D")];
                loading_keys(&mut s, &keys.map(|(a, b)| (a.to_string(), b.to_string())));
            }
            // `loading:<collection>:ready` shows the finished state.
            if n.ends_with(":ready") {
                set_loading_ready(&mut s, Some(Default::default()), true);
            }
            Some(s)
        }
        "replay-viewer" => replay_viewer(
            set,
            &ReplayViewValues {
                time: race_clock(16_180),
                speed: "2x".into(),
                paused: false,
                track: "C15-Speed".into(),
                author: "Nadeo".into(),
            },
        ),
        "replay-operations" => {
            let mut s = replays(set, "", 1, &[FileEntry { name: "Replay".into(), time: Some(race_clock(48_690)), selected: false }], (0, 1))?;
            replay_operations(&mut s, set, &race_clock(48_690)).then_some(s)
        }
        "editors-load" => {
            let entries: Vec<LoadEntry> =
                (1..=5).map(|i| LoadEntry { name: format!("Track {i}"), gold: race_clock(30_000 + i * 1_250) }).collect();
            editors_load(set, "Tracks", &entries, 0)
        }
        "result" => challenge_result(
            set,
            &ResultValues {
                new_score: race_clock(48_690),
                best_score: Some(race_clock(48_690)),
                medals: 3,
                track: "C15-Speed".into(),
                author: "Nadeo".into(),
                points: false,
            },
        ),
        "race-hud" => {
            let mut s = race_hud(set)?;
            s.set_race_hud(&RaceHudValues {
                time: race_clock(16_180),
                speed: "0".into(),
                distance: Some("0".into()),
                challenge_name: "C15-Speed".into(),
                author: "Nadeo".into(),
                ..Default::default()
            });
            Some(s)
        }
        "race-hud-net" | "race-hud-net-chat" => {
            let mut s = race_hud(set)?;
            let line = |n: usize, text: &str| format!("$z$s[$<Player {n}$>] {text}");
            let long = "this one is too long for the window and goes on in a line of its own, however wide the picture is";
            let text = [line(1, "hello"), line(2, "$f00red$g and not"), line(3, long), line(1, "go!")].join("\n");
            let open = name.ends_with("-chat");
            let chat = ChatHud { text, open, entry: open.then(|| "one more line".into()) };
            let next = set.assets.catalog.tr("Next challenge");
            let asks = set.assets.catalog.tr("$<%1$> asks: %2 ?").replace("%2", next).replace("%1", "Player 2");
            let vote = format!("$0F0{asks} [F1]{}=1, [F2]{}=0, {{25s}}", set.assets.catalog.tr("Yes"), set.assets.catalog.tr("No"));
            let row = |rank, name: &str, score: &str| RankRow { rank, name: name.into(), score: score.into() };
            s.set_race_hud(&RaceHudValues {
                time: race_clock(8_570),
                speed: "254".into(),
                distance: Some("0".into()),
                challenge_name: "C15-Speed".into(),
                author: "Nadeo".into(),
                previous: Some("0:58.43".into()),
                best: Some("0:58.43".into()),
                time_left: Some("4:01".into()),
                net: Some(NetHud { rank: Some((Some(1), 3)), rows: vec![row(1, "Player 1", "0:58.43"), row(2, "Player 2", "+0:00.10"), row(3, "Player 3", "+0:00.38")], chat: Some(chat), vote: Some(vote) }),
                ..Default::default()
            });
            Some(s)
        }
        "hotseat-message" => message_avatar(set, &tr_name(set, "It's $<%1$> turn to play!", "Player 1"), Some(0)),
        "hotseat-eliminated" => message_avatar(set, &tr_name(set, "$<%1$> is eliminated!\nTime expired!", "Player 1"), Some(0)),
        "hotseat-match-result" => {
            hotseat_match_result(set, &tr_name(set, "$<%1$> wins the match!", "Player 2"), &["Player 2", "Player 1", "Player 3"], Some(0))
        }
        "race-hud-hotseat" => {
            let mut s = race_hud(set)?;
            s.set_race_hud(&RaceHudValues {
                time: race_clock(16_180),
                speed: "0".into(),
                distance: Some("0".into()),
                challenge_name: "C15-Speed".into(),
                author: "Nadeo".into(),
                hotseat: vec![
                    HotSeatCard { name: "Player 1".into(), score: race_clock(48_690), left: 0.4 },
                    HotSeatCard { name: "Player 2".into(), score: String::new(), left: 1.0 },
                ],
                ..Default::default()
            });
            Some(s)
        }
        // TMVS reference 426 (A02-Race start against the author medal ghost); the nickname is a stand-in.
        "race-hud-426" => {
            let mut s = race_hud(set)?;
            s.set_race_hud(&RaceHudValues {
                time: race_clock(0),
                speed: "0".into(),
                distance: Some("0".into()),
                challenge_name: "A02-Race".into(),
                author: "Nadeo".into(),
                positions: vec![
                    PositionCard { name: "Author Medal".into(), score: race_clock(16_250), active: false, medal: Some(4), icon: None },
                    PositionCard { name: "$09fTest $fffPlayer $f00Name".into(), score: race_clock(16_330), active: true, medal: None, icon: None },
                ],
                ..Default::default()
            });
            Some(s)
        }
        "race-hud-all" => {
            let mut s = race_hud(set)?;
            s.set_race_hud(&RaceHudValues {
                time: race_clock(83_450),
                speed: "512".into(),
                distance: Some("1834".into()),
                challenge_name: "C15-Speed".into(),
                author: "Nadeo".into(),
                countdown: Some(2),
                countdown_age: 0.1,
                checkpoint: Some(CheckpointHud { time: race_clock(31_270), delta: Some((race_delta(-120), true)), lap_time: Some(race_clock(31_270)) }),
                laps: Some((2, 3)),
                score: Some("1250".into()),
                best: Some(race_clock(48_690)),
                previous: Some(race_clock(49_020)),
                positions: vec![
                    PositionCard { name: "Author Medal".into(), score: race_clock(48_000), active: false, medal: Some(4), icon: None },
                    PositionCard { name: "Player".into(), score: race_clock(48_690), active: true, medal: None, icon: None },
                ],
                ..Default::default()
            });
            Some(s)
        }
        // Own additions for record hunters: attempts, eight opponents, a message.
        "race-hud-records" | "race-hud-tries" => {
            let mut s = race_hud(set)?;
            let many = name == "race-hud-records";
            let ghost = |i: u32| PositionCard { name: format!("Opponent {i}"), score: race_clock(48_000 + i * 330), active: false, medal: None, icon: None };
            let me = PositionCard { name: "Player".into(), score: race_clock(50_020), active: true, medal: None, icon: None };
            s.set_race_hud(&RaceHudValues {
                time: race_clock(31_270),
                speed: "312".into(),
                distance: Some("1834".into()),
                challenge_name: "C15-Speed".into(),
                author: "Nadeo".into(),
                checkpoint: Some(CheckpointHud { time: race_clock(31_270), delta: Some((race_delta(-120), true)), lap_time: None }),
                best: many.then(|| race_clock(50_020)),
                previous: many.then(|| race_clock(51_480)),
                tries: Some(if many { "12 (345)" } else { "1" }.into()),
                message: many.then(|| "This replay belongs to another track.".into()),
                positions: if many { (1..=8).map(ghost).chain([me]).collect() } else { Vec::new() },
                ..Default::default()
            });
            Some(s)
        }
        "quick-ghosts" => {
            let card = |n: &str, t: &str, m: usize, a: bool| GhostCard { name: n.into(), time: t.into(), medal: Some(m), available: a };
            // Values of the reference capture of the original (over the loaded race, track author "Nadeo").
            let cards = [
                card("Nadeo", &race_clock(29_140), 3, true),
                card("Gold Medal", &race_clock(30_970), 2, true),
                card("Silver Medal", &race_clock(35_150), 1, true),
                card("Bronze Medal", &race_clock(43_240), 0, true),
            ];
            quick_choose_ghosts(None, set, &cards)
        }
        "choose-ghosts" => {
            let row = |n: &str, t: u32, p: bool| GhostRow { name: n.into(), time: race_clock(t), picked: p };
            // Rows of the reference capture of the in-race list (page 1 of 2), player names replaced.
            let rows = [
                row("Bronze Medal", 38_030, false),
                row("Player 1", 31_180, false),
                row("Player 2", 30_180, false),
                row("Silver Medal", 29_190, false),
                row("Gold Medal", 25_870, true),
                row("Author Medal", 24_540, false),
                row("Player 3", 24_500, false),
                row("Player 4", 24_390, false),
            ];
            choose_ghosts(None, set, &rows, (1, 2), false, GhostSwitches { own_ghost: true, names: true })
        }
        "use-ghost" => use_ghost(
            None,
            set,
            &UseGhostValues { medal: "Gold Medal".into(), author: "Player 2".into(), time: race_clock(52_870), target_time: race_clock(53_000) },
        ),
        "next-ghost" => next_ghost(
            None,
            set,
            "Bronze Medal",
            "Silver Medal",
            &GhostCard { name: "Player 3".into(), time: race_clock(55_000), medal: Some(1), available: true },
        ),
        "create-ghost" => create_ghost(
            None,
            set,
            &CreateGhostValues { medal: "Gold Medal".into(), window: "0:48.69 < Target Time < 0:53.00".into(), time: race_clock(54_100), too_slow: true },
        ),
        "replay-loaded" => replay_loaded(None, set),
        "gain-coppers" => gain_coppers(
            None,
            set,
            CopperGain { bronze: Some(25), silver: Some(50), gold: None },
            CopperGain { bronze: Some(25), silver: Some(50), gold: None },
        ),
        "medal" => medal_reward(set, 0, 3, &medal_timeline(0, 3, 40, 2500)),
        "medal-start" => medal_reward(set, 0, 3, &medal_timeline(0, 3, 40, 100)),
        "unlock" => unlock(None, set, "Track unlocked.", "A06-Race", "You need a bronze medal on the previous five tracks to unlock this track"),
        "race-help" => race_help(None, set, "FrameLaps", true),
        "low-fps" => low_fps(None, set, false),
        "network-online" | "network-favourites" | "network-suggested" | "network-online-join" | "network-online-details" | "network-online-search" | "network-online-silent" | "network-key"
        | "network-other-key" => {
            let row = |name: &str, players, locked, mode, light| OnlineRow { name: name.into(), players: Some(players), locked, mode: Some(mode), light: Some(light), foreign: false };
            let mut rows = vec![
                row("$06fSample$fff $o$f30Server", 12, false, "RT_Cup", Light::Green),
                row("Server 2", 7, true, "RT_TimeAttack", Light::Green),
                row("$iThe longest name there is", 4, false, "RT_Rounds", Light::Yellow),
                row("Server 4", 0, false, "RT_Team", Light::Red),
            ];
            let tab = match name {
                "network-favourites" => OnlineTab::Favourites,
                "network-suggested" => OnlineTab::Suggested,
                _ => OnlineTab::All,
            };
            match tab {
                OnlineTab::Suggested => rows.truncate(3),
                OnlineTab::Favourites => rows.push(OnlineRow { name: "Server 5".into(), ..Default::default() }),
                OnlineTab::All => {
                    rows.push(OnlineRow { name: "WIDE NAME WIDE NAME WIDE".into(), foreign: true, ..Default::default() });
                    rows.extend((7..=9).map(|n| row(&format!("Server {n}"), 0, false, "RT_TimeAttack", Light::Green)));
                }
            }
            let banner = set.add_pack_texture(packs, r"Stadium\Media\Texture_Menus\BannerChallenge.Texture.gbx");
            let (total, page) = if tab == OnlineTab::All { (83, (2, 11)) } else { (rows.len(), (1, 1)) };
            let search = if name == "network-online-search" { "Cup" } else { "" };
            let s = network_online(set, &OnlineValues { tab, rows, total, page, notes: Vec::new(), filter: "All", search: search.into(), without_list: name == "network-online-silent" })?;
            match name {
                "network-key" => network_key(s, set),
                "network-other-key" => network_other_key(s, set, 71, false),
                "network-online-join" | "network-online-details" => {
                    let game = set.assets.catalog.tr("Cup").to_string();
                    let mut v = JoinValues { name: "$06fSample$fff $o$f30Server".into(), game, players: (12, 16), said: true, ping_ms: Some(31), favourite: Some(false), ..Default::default() };
                    let track = |n: usize| JoinTrack { name: format!("Sample track {n:02}"), gold: format!("0:{:02}.00", 12 + n), banner };
                    v.tracks = vec![JoinTrack { gold: String::new(), banner: None, ..track(1) }];
                    if name == "network-online-details" {
                        v.game = set.assets.catalog.tr("Time Attack").to_string();
                        v.comment = "$fffThis is a $06fsample$fff text of a $f30server$fff, long enough for a second line $0c0in green$fff and one more word".into();
                        v.limit = Limit::Time("00:08:00".into());
                        let names = ["$900Ada", "Bob", "$00fThe longest name", "$0f0C$ff0a$f0fr$0ffl$f00a", "Emil", "$660Sample $f80Fred", "$iGina", "Hugo"];
                        v.names = Some((names.map(String::from).to_vec(), (1, 2)));
                        v.tracks = (1..=6).map(track).collect();
                        v.tracks_total = Some((6, (1, 1)));
                    }
                    network_join(s, set, &v)
                }
                "network-online-search" => network_search(s, set, "Cup_"),
                _ => Some(s),
            }
        }
        "network-online-empty" => network_online(
            set,
            &OnlineValues { page: (1, 1), notes: vec!["No server available...", "Create a server, or enter an address."], filter: "All", ..Default::default() },
        ),
        "network-address" => network_address(network_lan(set, &[], 0, (1, 1), &[])?, set, "_"),
        "ask-string" => ask_string(None, set, "Enter a name", "My track"),
        "send-score" => send_score(None, set, "", "C15-Speed_0'48''69.Replay.Gbx"),
        "save-as" => {
            let rows = ["Autosaves\\", "Season\\", "A01-Race_0'24''54", "A02-Race_0'23''10"].map(String::from);
            save_as_files(None, set, "Save Replay", "Replays\\", "A01-Race_0'24''54", &rows, (0, 1))
        }
        "wait-message" => wait_message(None, set, "Please wait", Some(0.4), true),
        "throbber" => throbber(None, set, "|"),
        "popup" => popup(None, set, "The track could not be loaded.", "Ok"),
        "files-confirm" => files_confirm(None, set, "Delete these replays?
A01-Race_0'48''69
A02-Race_1'02''11"),
        "choose-editor" => choose_editor(None, set, true, true, true),
        "quit-editor" => quit_editor(None, set),
        "editor-menu" => editor_menu(None, set, true),
        "editor-help" => editor_help(None, set),
        "sequences" => sequences(None, set),
        "choose-music" => choose_music(set, &[None, Some("Trackmania Forever - HeartBeat"), Some("My song"), Some("Another song with a long name")], Some(1), (1, 2)),
        "ask-quit" => {
            let mut s = main_menu(set)?;
            s.overlay_screen(ask_yes_no(set, "Are you sure you want to quit?")?);
            Some(s)
        }
        "message" => message(set, "No new replay."),
        "editors-decoration" => {
            let icons: Vec<Option<usize>> = DECORATION_MOODS.iter().map(|m| decoration_icon(set, packs, "Stadium", m)).collect();
            choose_decoration(editors(set)?, set, &[icons[0], icons[1], icons[2], icons[3]])
        }
        "editors-mod" => {
            let names = ["Sample mod 1", "Sample mod 2", "Sample mod 3", "Sample mod 4", "Sample mod 5", "Sample mod 6"];
            // Environment pictures stand in for the mods' icons; the third shows the fallback of a mod without one.
            let mut pics: Vec<Option<usize>> = ENVIRONMENTS.iter().take(6).map(|(_, coll)| environment_picture(set, packs, coll)).collect();
            pics[2] = collection_picture(set, packs, "Stadium");
            let cards: Vec<(&str, Option<usize>)> = names.iter().zip(pics).map(|(n, p)| (*n, p)).collect();
            choose_mod(editors(set)?, set, &cards, None, (1, 2))
        }
        "editors-environment" => {
            let envs: Vec<(&str, Option<usize>)> =
                ENVIRONMENTS.iter().map(|(name, coll)| (*name, environment_picture(set, packs, coll))).collect();
            editors_environment(set, &envs)
        }
        _ => Screen::new(set, name),
    }
}


/// Upload slots page (`FrameChallengeSlots`). `slots`: the track name of each of the
/// five slots, `None` for an empty one. An empty slot
/// shows "Slot %1" with the icon `NewTrack`, a filled one the track name with `LoadTrack`.
pub fn challenge_slots(set: &MenuSet, slots: &[Option<String>; 5]) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameChallengeSlots")?;
    // Same texts as the frame data (`CardHeader`, `CardBack`).
    s.texts(&[
        ("CardHeader/EntryStrInt1", "Uploadable Tracks"),
        ("CardHeader/EntryStrInt2", "Choose a Slot"),
        ("CardBack/EntryStrInt1", "Back"),
        ("CardBack/EnumNat1", "Back"),
    ]);
    for (i, slot) in slots.iter().enumerate() {
        let id = format!("CardSlot{}", i + 1);
        match slot {
            Some(name) => {
                s.runtime.set_literal(&format!("{id}/EntryStrInt1"), name);
                s.runtime.set(&format!("{id}/EnumNat1"), "LoadTrack");
            }
            None => {
                s.runtime.set(&format!("{id}/EntryStrInt1"), &format!("Slot {}", i + 1));
                s.runtime.set(&format!("{id}/EnumNat1"), "NewTrack");
            }
        }
    }
    Some(s)
}

/// Upload slots page with the environment choice (`FrameDialogChooseCollection`) open, as after a click on an
/// empty slot (the original opens it for an empty slot; reference
/// `orig\61-strecke-hochladen-offline.png`).
pub fn challenge_slots_environment(set: &MenuSet, slots: &[Option<String>; 5], envs: &[(&str, Option<usize>)]) -> Option<Screen> {
    let mut s = challenge_slots(set, slots)?;
    if !s.overlay(set, "FrameDialogChooseCollection") {
        return None;
    }
    s.runtime.set("ButtonCancel/EntryStrInt1", "Cancel");
    for (id, (name, pic)) in s.fill_from("GridCollection", envs.len(), None, 0).iter().zip(envs) {
        s.runtime.set(&format!("{id}/EntryName"), name);
        if let Some(t) = pic {
            s.runtime.images.insert(format!("{id}/ButtonIcon"), *t);
        }
    }
    s.hide(&["PagerGridCollection"]);
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::{campaign_files_in, press_key_lit};
    use crate::scene::Runtime;

    #[test]
    fn the_key_text_of_the_loading_screen_blinks() {
        let lit = |ms| press_key_lit(std::time::Duration::from_millis(ms));
        assert_eq!([0, 499, 500, 999, 1000, 1600].map(lit), [true, true, false, false, true, false]);
    }

    #[test]
    fn user_names_stay_literal() {
        let mut r = Runtime::default();
        r.set("a/EntryName", "Player");
        r.set_literal("b/EntryName", "Player");
        assert!(!r.is_literal("a/EntryName"));
        assert!(r.is_literal("b/EntryName"));
        assert_eq!(r.texts["b/EntryName"], "Player");
    }

    #[test]
    fn stunt_series_picks_files_by_letter() {
        let dir = std::env::temp_dir().join(format!("tmf-menu-stunts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["StuntA1.Challenge.Gbx", "StuntA2.Challenge.Gbx", "StuntB1.Challenge.Gbx", "StuntA1(235).Replay.gbx"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let names = |l: Option<char>| -> Vec<String> {
            campaign_files_in(std::slice::from_ref(&dir), l).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()
        };
        assert_eq!(names(Some('A')), ["StuntA1.Challenge.Gbx", "StuntA2.Challenge.Gbx"]);
        assert_eq!(names(Some('b')), ["StuntB1.Challenge.Gbx"]);
        assert_eq!(names(None).len(), 3, "replays are no tracks");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore]
    fn challenge_slots_page_from_data() {
        let dir = tmf_paths::find_packs(None).expect("Packs folder");
        let packs = tmf_pak::PackSet::open(dir.clone()).expect("packs");
        let set = crate::set::MenuSet::load(&packs, &tmf_paths::game_dir_of(&dir), "de").expect("menu set");
        let slots = [None, Some("My Track".to_string()), None, None, None];
        let s = super::challenge_slots(&set, &slots).expect("FrameChallengeSlots");
        for i in 1..=5 {
            assert!(s.root.find(&format!("CardSlot{i}")).is_some(), "CardSlot{i}");
        }
        assert_eq!(s.runtime.texts["CardSlot1/EntryStrInt1"], "Slot 1");
        assert_eq!(s.runtime.texts["CardSlot1/EnumNat1"], "NewTrack");
        assert!(s.runtime.is_literal("CardSlot2/EntryStrInt1"));
        assert_eq!(s.runtime.texts["CardSlot2/EnumNat1"], "LoadTrack");
        let envs = [("Desert", None), ("Snow", None), ("Stadium", None)];
        let e = super::challenge_slots_environment(&set, &[None, None, None, None, None], &envs).expect("with dialog");
        assert!(e.root.find("GridCollection#2").is_some() && e.root.find("CardSlot5").is_some());
    }

}
