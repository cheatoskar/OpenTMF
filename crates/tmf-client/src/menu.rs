//! Front-end with the original menus (`tmf_menu`): loads the menu set on a thread, builds the
//! screen of the navigator's current frame with the client's data, turns window input into menu
//! events and the menu's actions into client requests. No GPU (see `menu_gfx`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use crate::system_bar::SystemBar;
use tmf_menu::draw::{DrawList, Rgba};
use tmf_menu::effect::FocusClock;
use tmf_menu::interact::{Event, Input, Key, MenuAction, MenuState, Navigator};
use tmf_menu::scene::{self, ItemPath, Viewport, Visual};
use tmf_menu::screens::{self, FileEntry, Screen, TrackEntry};
use tmf_menu::set::MenuSet;
use tmf_scene::Ground;

use tmf_audio::UiSound;
use tmf_mp::secure::Id;
use tmf_ui::player_keys::{Job, Owner, PadId, PlayerAction, Seat, opens_sticky_keys};
use tmf_ui::settings::{BindDevice, GpButton, INPUT_ACTIONS, original_key_label, original_pad_label, page_actions};

use crate::catalog::Catalog;
use crate::ghost::GhostSource;
use crate::opponents::{self, Opponents};
use tmf_menu::screens::STEREO_SLIDERS;

#[path = "menu_series.rs"]
mod menu_series;
#[path = "menu_net.rs"]
mod menu_net;
#[path = "menu_race_net.rs"]
pub(crate) mod menu_race_net;
#[path = "menu_online.rs"]
mod menu_online;
#[cfg_attr(feature = "mods", path = "menu_cup.rs")]
#[cfg_attr(not(feature = "mods"), path = "original/menu_cup.rs")]
mod menu_cup;
#[cfg_attr(feature = "mods", path = "menu_campaigns.rs")]
#[cfg_attr(not(feature = "mods"), path = "original/menu_campaigns.rs")]
mod menu_campaigns;
#[cfg_attr(feature = "mods", path = "menu_modes.rs")]
#[cfg_attr(not(feature = "mods"), path = "original/menu_modes.rs")]
pub(crate) mod menu_modes;
#[cfg_attr(feature = "mods", path = "start_pages.rs")]
#[cfg_attr(not(feature = "mods"), path = "original/start_pages.rs")]
pub(crate) mod start_pages;
#[cfg(all(test, not(feature = "mods")))]
#[path = "original/menu_checks.rs"]
mod original_checks;
#[path = "menu_probe.rs"]
mod probe;

/// The split screen setup page (a copy of `FrameHotSeatCreate`, see `screens::split_create`) on the menu stack.
const SPLIT_FRAME: &str = "FrameSplitScreenCreate";

/// What the client has to do after a menu input.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Network play (`menu_net`).
    Net(crate::net_play::NetRequest),
    /// Profile dialog answers: use the profile, create one with this name, rename one.
    SelectProfile(usize),
    CreateProfile(String),
    /// Create a profile without switching to it (hot seat: "Create a new Profile" for a seat).
    AddProfile(String),
    RenameProfile(usize, String),
    /// Take the profile out of the list (its files stay on disk).
    RemoveProfile(usize),
    /// Modes for the race started by the next request.
    Extra(tmf_modes::options::RaceModes),
    /// The modes picked for the next races, for the settings file.
    RaceModes(tmf_ui::addons::RaceChoice),
    Play(PathBuf),
    PlayCampaign(crate::campaigns::Race),
    Replay(PathBuf),
    /// Start the track editor (`tmf-editor-app`).
    Editor(EditorStart),
    /// Tracks made of 3D models (`workshop.rs`).
    Workshop,
    /// Export a replay as video (`render-bench --video`, built on `tmf-video`).
    ShootVideo { replay: PathBuf, params: VideoParams, prefs: tmf_video::VideoPrefs, secs: f32 },
    /// Stop the running video export (Cancel or Escape in the wait dialog); the partial file is removed.
    AbortVideo,
    Quit,
    /// The plugin card of the main page (`plugin_card`).
    PluginMenu,
    /// Add this add-on, as the launcher does.
    #[cfg(feature = "mods")]
    AddAddon(&'static str),
    /// Script step `pause`: open the race menu as Escape would.
    Pause,
    /// Script step `item`: the item button of every player here, during a race.
    Item,
    /// Script steps `point:<x>/<y>` and `click:<x>/<y>` during a race, in parts of the window: the pointer comes there,
    /// and `true`: the left button goes down and up.
    Pointer([f32; 2], bool),
    /// Script step `shot:<file>`: picture of the next frame (PNG or JPEG by the extension).
    Shot(PathBuf),
    /// Result screen: save the run just driven as a replay under this name into this folder (inside our own
    /// replay folder, chosen in the save dialog).
    SaveRunAs(PathBuf, String),
    /// Race menu answers.
    Resume,
    Restart,
    /// Display settings dialog applied: window resolution, MSAA samples, anisotropy.
    Display { resolution: [u32; 2], msaa: u8, anisotropy: u8 },
    LeaveRace,
    /// Replay controls: pause, play (steps the speed while playing), next camera.
    ReplayPause,
    /// Every attempt is kept as a replay, or no longer.
    SaveTries,
    ReplayPlay,
    ReplayCamera,
    /// Result screen: play the run just driven again behind the result.
    WatchRun,
    /// Start a hot seat match on `path`.
    HotSeat { tracks: Vec<PathBuf>, players: Vec<String>, setup: crate::hotseat::Setup },
    /// The next track of the hot seat series.
    HotSeatNext,
    HotSeatGiveUp,
    /// OK on a message of the match.
    HotSeatConfirm,
    HotSeatRevenge,
    /// Start a split screen race on `path`.
    SplitScreen { path: PathBuf, setup: crate::split::Setup },
    /// The same on a track of a campaign for several players.
    SplitCampaign { race: crate::campaigns::Race, setup: crate::split::Setup },
    /// A cup over these tracks (Gbx files or 3D models). `each`: the others are chosen race by race.
    SplitCup { tracks: Vec<PathBuf>, setup: crate::split::Setup, each: bool },
    /// The next track of such a cup.
    SplitCupNext(PathBuf),
    /// Split screen scoreboard: leave the race for the track choice, or for the party play page.
    SplitChangeTrack,
    SplitBackToMenu,
    /// Race on a replay's track with the replay as the ghost, and with the others that were driven on the same track.
    PlayAgainst(Vec<PathBuf>),
    /// Race on a track with the chosen opponent ghosts (the first one sets the splits).
    PlayGhosts(PathBuf, Vec<GhostSource>),
    /// Swap the opponent ghosts of the running race and start it over (no reload of the track).
    SetGhosts(Vec<GhostSource>),
    /// Options changed on the original "Advanced" page (saved like the egui settings).
    Profile(tmf_ui::settings::Profile),
    /// Analog settings changed on the original inputs page (saved like the egui settings).
    Controls { sensitivity: f32, dead_zone: f32 },
    /// Bindings changed on the original inputs page (binding list and the driving maps of these controls).
    Bindings(tmf_ui::settings::Controls),
    /// Rumble intensity of the input settings dialog (0..1; no force feedback behind it yet).
    Rumble(f32),
    /// Sound and music sliders of the system overlay (0..1).
    Volumes { sound: f32, music: f32 },
    /// Window mode button of the system overlay.
    ToggleFullscreen,
    /// Update notice (Android, own feature): "Update" pressed.
    UpdateNow,
    /// Update notice: "Later" pressed for this version (it is not offered again).
    UpdateLater(String),
}

/// What the editor opens (`tmf-editor-app --new <collection>` / `--open <path>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorStart {
    /// New track of this collection, with the mood (`Sunrise`, `Day`, `Sunset`, `Night`) chosen for it.
    New(String, Option<String>),
    Open(PathBuf),
    /// The simple editor (`CTrackManiaEditorSimple`): new track of this collection / an existing track.
    NewSimple(String),
    OpenSimple(PathBuf),
    /// Car painter (`FramePaintVehicle`) for this collection, opening this skin zip (`None`: a new skin).
    Painter(String, Option<PathBuf>),
    /// Replay editor (MediaTracker) on this replay.
    Replay(PathBuf),
    /// Solo > Puzzle: the puzzle editor on this track; its test drives score like a race of the track.
    Puzzle(PathBuf),
}

/// Size, over-the-scene flag and control states of the last draw list.
type Drawn = ((u32, u32), bool, HashMap<ItemPath, Visual>);

/// Time between two lists of a running focus effect: the menu is built again no more often than a screen shows it.
const GLOW_STEP: std::time::Duration = std::time::Duration::from_millis(16);

/// The race menu (`FrameDialogQuitRace`) drawn over the 3D scene.
struct RaceDialog {
    screen: Screen,
    state: MenuState,
    kind: RaceKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RaceKind {
    /// Pause menu (`FrameDialogQuitRace`).
    Menu,
    /// The race result (`FrameDialogChallengeResult`).
    Finish,
    /// Replay controls while watching a replay.
    Viewer,
    /// File name entry of "Save Replay" (`FrameDialogSaveAs`) over the result.
    SaveAs,
    /// Coppers or unlock message (`FrameDialogGainMedalCoppers`, `FrameDialogUnlock`) over the result.
    Reward,
    /// Hot seat race menu (`FrameDialogHotSeatInGameMenu`).
    HotSeatMenu,
    /// Race menu of a network race (`FrameDialogInGameMenu`), its second page, and what opens from the first.
    NetMenu,
    NetAdvanced,
    NetHelp,
    NetFavourite,
    NetNote,
    NetRules,
    /// For who runs the server: what to do, whom to remove, how, and the questions before it.
    NetManage,
    NetPlayers,
    NetPlayer(Id),
    NetBan(Id),
    NetEnd,
    NetSettings,
    /// Whether to call a vote, and the vote itself (`FrameDialogVote`).
    NetCall,
    NetVote,
    /// The own server ends while others are on it.
    NetStop,
    /// Hot seat scoreboard at the end (`FrameDialogHotSeatResult`).
    HotSeatResult,
    /// "It's X turn to play!", "X is eliminated!" (`FrameMessageAvatar`).
    HotSeatMessage,
    /// Split screen scoreboard (`FrameDialogHotSeatResult` with three buttons).
    SplitResult,
    /// 3D glasses dialog (`FrameDialogStereoscopySettings`) from the race menu; no function.
    Stereo,
    /// Opponent choice (`FrameDialogQuickChooseGhostOpponents` and the list) from the race menu.
    Opponents,
    /// Input settings dialog (`FrameDialogInputSettings`) from the race menu.
    Input,
    /// "Challenge other players" (`FrameDialogSendScore`) over the result.
    SendScore,
}

impl RaceKind {
    /// A page of the menu of a network race.
    fn is_net(self) -> bool {
        use RaceKind::*;
        matches!(self, NetMenu | NetAdvanced | NetHelp | NetFavourite | NetNote | NetRules | NetManage | NetPlayers | NetPlayer(_) | NetBan(_) | NetEnd | NetSettings | NetCall | NetVote | NetStop)
    }

    /// The race HUD stays visible behind the dialog.
    fn over_hud(self) -> bool {
        // `Menu`, `Input`, `Stereo`: references `abgleich/paare/14` to `16`.
        self.is_net() || matches!(self, RaceKind::HotSeatMenu | RaceKind::HotSeatMessage | RaceKind::HotSeatResult | RaceKind::Menu | RaceKind::Input | RaceKind::Stereo)
    }
}

/// Dialogs shown over the running race (the race screen stays); the others belong to the pause menu.
fn kind_over_race(kind: RaceKind, start_hold: bool) -> bool {
    match kind {
        k if k.is_net() => false,
        RaceKind::Menu | RaceKind::HotSeatMenu | RaceKind::Stereo | RaceKind::Input => false,
        // The quick choice after loading comes over the race before the countdown; from the pause menu it is a page of it.
        RaceKind::Opponents => start_hold,
        _ => true,
    }
}

/// Characters a replay file name may not hold (Windows rules; the strictest set).
const FILE_NAME_FORBIDDEN: [char; 9] = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];
const MAX_FILE_NAME: usize = 64;

/// Resolutions the display settings dialog offers until the client hands over the monitor's modes
/// ([`MenuFront::set_video_modes`]); antialiasing and filtering levels.
const DISPLAY_RESOLUTIONS: [[u32; 2]; 9] =
    [[1024, 768], [1280, 720], [1280, 1024], [1366, 768], [1600, 900], [1920, 1080], [2560, 1080], [2560, 1440], [3840, 2160]];
const DISPLAY_ANTIALIAS: [u8; 4] = [1, 2, 4, 8];
/// Row of the antialiasing list for the setting: a value above the device's highest level (8 on a phone that has 4)
/// shows the level in effect.
fn msaa_row(levels: &[u8], msaa: u8) -> usize {
    levels.iter().rposition(|m| *m <= msaa).unwrap_or(0)
}

/// Rows of the filtering list (two fixed rows, then one per anisotropic
/// level of the adapter): Bilinear and Trilinear both mean "no anisotropy" here (the renderer has no such choice).
const DISPLAY_FILTERING: [u8; 6] = [1, 1, 2, 4, 8, 16];
/// Catalogue msgids of the filtering list (`de.mo`, antialiasing: `original_options::antialias_names`); the
/// assignment of the two fixed rows is a draft.
const FILTERING_NAMES: [&str; 6] = [
    "|MaxFiltering|Bilinear",
    "|MaxFiltering|Trilinear",
    "|MaxFiltering|Anisotropic  2x",
    "|MaxFiltering|Anisotropic  4x",
    "|MaxFiltering|Anisotropic  8x",
    "|MaxFiltering|Anisotropic 16x",
];

/// Vehicle folders below `Skins\Vehicles`, in the order of the garage list.
const VEHICLES: [&str; 7] = ["American", "Rally", "SnowCar", "SportCar", "CoastCar", "BayCar", "StadiumCar"];
/// Environment of each [`VEHICLES`] entry (the car painter is opened per environment).
const VEHICLE_ENVIRONMENTS: [&str; 7] = ["Desert", "Rally", "Snow", "Island", "Coast", "Bay", "Stadium"];
/// Open choice dialog of the profile page and its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Avatar(usize),
    Horn(usize),
}

/// Sizes of a new Stadium track in the editor "OpenTMF": text and, on open ground, cells per side
/// (`tmf_editor::map::OPEN_SIZES`).
const SIZES: [(&str, Option<u32>); 4] = [
    ("|Modes|32 x 32, stadium", None),
    ("|Modes|32 x 32, open ground", Some(32)),
    ("|Modes|64 x 64, open ground", Some(64)),
    ("|Modes|128 x 128, open ground", Some(128)),
];

/// What the open ground is made of.
const GROUNDS: [(&str, Ground); 4] =
    [("|Modes|Grass", Ground::Grass), ("|Modes|Asphalt", Ground::Asphalt), ("|Modes|Sand", Ground::Sand), ("|Modes|Moon", Ground::Moon)];

/// The new-track questions after the environment: `mood` (index of [`screens::DECORATION_MOODS`]) is `None` while
/// the decoration dialog is open, then the mod dialog shows `mods` page `page` with `chosen` marked.
struct NewTrack {
    collection: String,
    /// The question for the size comes first and is still open.
    ask_ground: bool,
    /// Cells per side on open ground, without the stadium.
    open_ground: Option<u32>,
    /// Asked next on open ground.
    ground: Option<Ground>,
    mood: Option<usize>,
    mods: Vec<PathBuf>,
    page: usize,
    chosen: Option<usize>,
}

/// One campaign group read by [`MenuFront::start_prewarm`]: the `tracks` key when its thumbnails were decoded.
struct Prewarmed {
    key: Option<PathBuf>,
    files: Vec<PathBuf>,
    previews: Vec<(tmf_library::MapEntry, Option<tmf_menu::draw::Rgba>)>,
}

/// Opponent choice before a solo race: the quick choice (medal ghost, none, more) or the list of
/// replays with its page. `picked` indexes `entries`.
struct GhostDialog {
    track: PathBuf,
    opponents: Opponents,
    /// Rows of the list (medal ghosts and replays, slowest first).
    entries: Vec<opponents::ListEntry>,
    picked: Vec<usize>,
    /// `None` shows the quick choice, `Some(page)` the list.
    list: Option<usize>,
    /// The page the dialog opens over; none inside a race.
    base: Option<Screen>,
    /// Target times of the medals, author first (labels of the cards).
    medals: [Option<u32>; 4],
    /// Card (author first) the dialog opens on: the next medal the player has not reached.
    preselect: usize,
    /// Login of the track's author, the name on the author card.
    author: String,
}

/// Control of the opponent dialogs an activation stands for: the display switches are cards whose inner button
/// (`ButtonSelection`) is the target, so they go by the card.
fn ghost_target<'a>(card: &'a str, base: &'a str) -> &'a str {
    if card.starts_with("ButtonDisplay") { card } else { base }
}

/// Key of a track in `Profile::chosen_opponents`.
fn track_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_ascii_lowercase()
}

/// A message over the result after a run.
#[derive(Clone, Debug)]
enum Reward {
    /// Coppers earned per medal (what to count up to) and what the counter shows now.
    Coppers { target: screens::CopperGain, shown: screens::CopperGain },
    /// A track that opened up: its name and the rule (a msgid).
    Unlock { name: String, note: &'static str },
    /// The medal screen (`FrameDialogReward`) before the result: best medal `old` -> `new`, the medal total before.
    Medal(MedalRun),
}

/// Running medal screen: what changed, since when it runs and what was last painted.
#[derive(Clone, Debug)]
struct MedalRun {
    old: u8,
    new: u8,
    total_before: u32,
    since: std::time::Instant,
    painted: screens::MedalRewardView,
}

/// What the running solo race can be restarted against: its track, the opponents on offer, medal times.
struct RaceOpponents {
    track: PathBuf,
    opponents: Opponents,
    medals: [Option<u32>; 4],
    preselect: usize,
    author: String,
    own_best: Option<PathBuf>,
}

/// Card the opponent choice opens on: the medal above the player's best (bronze without one); with the author medal
/// owned the top card (gap: no reference shows that case).
fn preselected_card(best_medal: u32) -> usize {
    if best_medal >= 4 { 0 } else { (3 - best_medal as usize).min(3) }
}

fn medal_times(catalog: &Catalog, track: &Path) -> [Option<u32>; 4] {
    let m = catalog
        .track_entry(track)
        .map(|t| t.medals)
        .or_else(|| crate::catalog::header_medals(track))
        .filter(|m| matches!(m.mode, tmf_rules::GameMode::Race | tmf_rules::GameMode::Puzzle));
    [m.and_then(|m| m.author_time_ms), m.and_then(|m| m.gold), m.and_then(|m| m.silver), m.and_then(|m| m.bronze)]
}

/// Skins per page of the garage (`FrameSkins>GridCards`).
const SKIN_PAGE: usize = 9;
/// The five upload slots, all empty: the profile's list is not read yet.
const UPLOAD_SLOTS_EMPTY: [Option<String>; 5] = [None, None, None, None, None];

struct Data {
    set: MenuSet,
    packs: tmf_pak::PackSet,
    game: PathBuf,
}

/// The copper and unlock dialogs after a run. Their conditions in the original are not proven (coppers come from the
/// account zone, and an account with everything unlocked never shows either), so they stay off.
const REWARD_DIALOGS: bool = false;

/// United's game modes in the order of `screens::GAME_MODES`: their folders below the United campaign folder.
const MODE_DIRS: [&str; 4] = ["Race", "Platform", "Stunts", "Puzzle"];
/// Folders of the difficulty groups, in the order of `screens::GROUPS`.
const GROUP_DIRS: [&str; 5] = ["White", "Green", "Blue", "Red", "Black"];
/// One page of the solo grid (3 rows of 5) and of the replay list.
const PAGE: usize = 15;

/// A replay card of the browser: shown name, file, finish time.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReplayRow {
    name: String,
    path: PathBuf,
    time_ms: Option<u32>,
}

fn shown_time(r: &tmf_library::ReplayEntry) -> Option<u32> {
    r.mods.as_ref().map_or(r.time_ms, |m| m.time_ms)
}

/// A card of the replay browser: a folder (name and path) or a replay.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReplayCard {
    dir: Option<(String, PathBuf)>,
    file: Option<ReplayRow>,
}

/// What the replay browser shows for its folder: the cards of the shown page and the totals.
struct ReplayView {
    cards: Vec<ReplayCard>,
    /// Every replay of the listing in list order (the multi-selection spans all pages).
    files: Vec<(PathBuf, Option<u32>)>,
    replays: usize,
    pages: usize,
    path: String,
    up: Option<PathBuf>,
}

/// Data of the menu background planet (`tmf_render::menu_bg`), loaded after the menu set.
#[cfg(feature = "fv")]
pub type PlanetData = tmf_render::menu_bg::MenuBackgroundData;
#[cfg(not(feature = "fv"))]
pub type PlanetData = ();

pub struct MenuFront {
    load: Option<Receiver<Result<Data, String>>>,
    planet_load: Option<Receiver<Option<PlanetData>>>,
    /// Track headers (and the shown group's thumbnails) of the chosen campaign, read on a thread after the menu
    /// loaded, so the first click into Solo does not parse and decode them.
    prewarm: Option<Receiver<Vec<Prewarmed>>>,
    /// The renderer draws the planet behind the pages (set by the client once it is loaded).
    planet: bool,
    data: Option<Data>,
    pub nav: Navigator,
    screen: Option<Screen>,
    state: MenuState,
    campaign: usize,
    group: usize,
    /// A difficulty was clicked on this solo page: the original preselects none and shows no grid before
    /// (`abgleich/paare/04`, `40`, `44`, `49`).
    group_open: bool,
    /// Card of the grid chosen by a first click; a second click on it starts the track (`abgleich/paare/07`).
    solo_sel: Option<usize>,
    solo_slide: Option<PageSlide>,
    /// Name and own best time of the shown tracks, for the header of the chosen one.
    solo_tracks: Vec<(String, Option<String>)>,
    /// Shown page of the solo track grid and the page count of the group.
    solo_page: usize,
    solo_pages: usize,
    /// Per group folder: cards and their maps (thumbnails are decoded once).
    tracks: HashMap<PathBuf, (Vec<TrackEntry>, Vec<tmf_library::MapEntry>)>,
    /// Map headers of a group's files, keyed by the files: the medal count reads every group of the campaign
    /// each time the solo pages are built, which parsed ~75 track headers on the click into Solo.
    group_maps: HashMap<Vec<PathBuf>, Vec<tmf_library::MapEntry>>,
    solo_paths: Vec<PathBuf>,
    /// Folder of the replay browser (`None` = the roots) and the folder `ButtonUp` goes to.
    replay_dir: Option<PathBuf>,
    replay_up: Option<PathBuf>,
    replay_page: usize,
    replay_cards: Vec<ReplayCard>,
    /// Replay multi-selection of the editor's browser: the marked files and the listing.
    replay_sel: HashSet<PathBuf>,
    replay_files: Vec<(PathBuf, Option<u32>)>,
    /// Catalog version the replay page was built from.
    replay_version: u64,
    /// Last focused replay card (index into `replay_cards`) for the launch button.
    replay_focus: Option<usize>,
    env_pictures: Option<Vec<Option<usize>>>,
    packs_dir: Option<PathBuf>,
    cursor: [f32; 2],
    size: (u32, u32),
    drawn: Option<Drawn>,
    /// Clock of the focus effects, its start, and when the next list is due while an effect runs.
    glow: FocusClock,
    glow_from: std::time::Instant,
    glow_due: Option<std::time::Instant>,
    /// The last list over the scene has `Bgs1` windows (they read the blurred scene).
    blur_wanted: bool,
    /// Page of the inputs list, the bindings it shows (from the settings), whether a pad is connected (its inputs
    /// are listed only then) and the binding dialog in progress.
    key_page: usize,
    /// Connected gamepads as the settings know them.
    key_pads: Vec<(usize, PadId)>,
    bindings: tmf_ui::settings::Controls,
    bindings_source: tmf_ui::settings::Controls,
    pad_present: bool,
    key_capture: Option<KeyCapture>,
    /// The track browser is the editor's "Load Track" page (reference `editor-challenge-auswahl.png`).
    browse_edit: bool,
    /// "Flat" view of the browsers (`ButtonFlat`): every file below the folder, no folder rows.
    browse_flat: bool,
    replay_flat: bool,
    /// Search field and order of the track and replay lists (TM Horizon's list search).
    search: crate::browser_search::Bar,
    /// Pictures of the crosshair among the menu's textures.
    crosshair: Option<[usize; 2]>,
    /// The field and the first picture of the items.
    item_art: Option<(usize, usize)>,
    plugin_card: bool,
    pages: start_pages::StartPages,
    banner_tex: HashMap<&'static str, Option<usize>>,
    race: Option<RaceDialog>,
    /// The original race HUD while racing, with the values it was last filled with.
    hud: Option<(Screen, screens::RaceHudValues)>,
    hud_on: bool,
    /// Name tags over the opponents, drawn with the HUD.
    name_tags: Vec<scene::NameTag>,
    /// The system overlay's times and slide, on every page and over the race.
    bar: SystemBar,
    /// Lift of the overlay in the last list.
    bar_lift: f32,
    /// System overlay over the race HUD with its own hover state.
    hud_bar: Option<MenuState>,
    /// Pixel rectangles of the replay viewer's controls in the last list ([`Self::viewer_rects`]).
    viewer_extents: Vec<[f32; 4]>,
    /// When the pointer last moved over the race.
    hud_moved: Option<std::time::Instant>,
    sounds: Vec<UiSound>,
    /// "Quit the game?" is open over the current page.
    asking_quit: bool,
    /// The update notice (Android) is open for this version.
    asking_update: Option<String>,
    /// Profile name per seat (eight seats), the seat whose profile is
    /// being chosen, and an open hot seat message.
    hotseat_seats: Vec<Option<String>>,
    hotseat_slot: Option<usize>,
    hotseat_message: bool,
    hotseat_setup: crate::hotseat::Setup,
    /// Settings entry being typed on the hot seat page: control id, text so far, still showing the old value.
    hotseat_typing: Option<(String, String, bool)>,
    /// Page of the campaign list (`FrameSoloCampaign`).
    campaign_page: usize,
    /// Campaigns of the player's `Tracks\Campaigns`, read when the campaign list first opens.
    user_campaigns: Option<Vec<(PathBuf, Vec<Vec<tmf_library::TrackRef>>)>>,
    /// Campaigns in folders, read each time the campaign list opens.
    own_campaigns: Option<Vec<crate::campaigns::Campaign>>,
    /// The race that runs or was last asked for is one of these.
    campaign_race: Option<crate::campaigns::Race>,
    lang: String,
    /// The game's campaign files (file, id, track files per group in file order), read when the solo pages first open.
    official_campaigns: Option<Vec<(PathBuf, String, Vec<Vec<PathBuf>>)>>,
    /// Garage: shown vehicle (index into `VEHICLES`) and skin page.
    vehicle: usize,
    skin_page: usize,
    choice: Option<Choice>,
    /// Avatar pictures decoded into the menu set, per game path.
    avatar_icons: HashMap<String, Option<usize>>,
    /// Shown on the statistics page; the app keeps it current.
    pub play_stats: crate::play_stats::PlayStats,
    /// The original's score table of the active profile (statistics page as in the original).
    pub original_scores: Option<tmf_account::scores::PlayerScores>,
    /// Skin icons decoded into the menu set, per zip path.
    skin_icons: HashMap<PathBuf, Option<usize>>,
    vehicle_icons: HashMap<usize, Option<usize>>,
    /// Skin zip of the garage's vehicle, set when the vehicle page is built.
    garage_zip: Option<PathBuf>,
    /// The 3D garage is drawn behind the page (the page then has a transparent background).
    garage_on: bool,
    hotseat_pick: bool,
    net: menu_net::NetMenu,
    /// The race menu is that of a network race.
    net_race: Option<menu_race_net::NetRace>,
    cup: menu_cup::CupMenu,
    /// Table of a cup over the race.
    cup_table: Option<crate::cup_table::Sheet>,
    server_panels: Option<crate::server_panels::View>,
    /// Their textures, once there were some.
    panel_art: Option<usize>,
    /// Split screen setup (`FrameSplitScreenCreate`): one seat per player with its input device, the layout of two
    /// views, the gamepads seen so far, and the track choice starting a split screen race.
    split_seats: Vec<Option<crate::split::Device>>,
    split_layout: crate::split::Layout,
    split_mode: crate::split_mode::Settings,
    /// Add-ons the player has and the choice for the next match, not saved.
    addons: tmf_ui::addons::Addons,
    race_modes: tmf_ui::addons::RaceChoice,
    /// The window in which they are picked.
    picker: Option<menu_modes::Picker>,
    /// The mode question before a race of a single player: its track. The answer is kept for the next track.
    asking_mode: Option<PathBuf>,
    /// Settings entry being typed on the setup page: control id, text so far, still showing the old value.
    split_typing: Option<(String, String, bool)>,
    split_pads: Vec<usize>,
    split_pick: bool,
    /// The track of a campaign the split screen page is open for.
    split_track: Option<crate::campaigns::Race>,
    /// Profile per split screen seat (as `hotseat_seats`, same length as `split_seats`), the seat whose profile is
    /// being chosen, the saved gamepad (1-based place) of seats waiting for it, and whether the seats came from
    /// `party-seats.txt` (then no defaults are filled in).
    split_profiles: Vec<Option<String>>,
    split_slot: Option<usize>,
    split_waiting: Vec<Option<usize>>,
    split_restored: bool,
    /// Text of `party-seats.txt` as last read or written.
    party_saved: String,
    /// Original loading screen (`FrameLoading`) while a track loads; drawn instead of the page.
    loading: Option<Screen>,
    loading_on: bool,
    /// Key tips of the running load shown; loads started per profile (memory only, like the original's counter).
    loading_tips_shown: bool,
    loading_counted: bool,
    tips_seen: HashMap<usize, u32>,
    /// Since when the loading screen waits for a key.
    loading_ready: Option<std::time::Instant>,
    loading_lit: bool,
    /// Environment (pack name) the loading screen was built for.
    loading_env: String,
    /// Loading pictures decoded into the set, per environment; a missing one is not retried.
    loading_pictures: HashMap<String, Option<usize>>,
    loading_progress: f32,
    /// Keys of the added modes for the next loading screen: what they do (msgid) and the key (msgid or a plain name).
    pub load_keys: Vec<(&'static str, String)>,
    /// Tips picture: `None` = not tried yet, `Some(None)` = missing.
    loading_tips: Option<Option<usize>>,
    /// Replay of the open "Replay operations" dialog.
    replay_pick: Option<ReplayRow>,
    /// The video dialog is open over the replay operations.
    video_dialog: bool,
    video: VideoParams,
    /// Entry of the video dialog being typed into (id, text, untouched: the first digit replaces the value) and
    /// the replay page under the dialog.
    video_typing: Option<(String, String, bool)>,
    /// The added rows of the video dialog (TMVS' video settings), stored in `video.cfg`.
    video_prefs: tmf_video::VideoPrefs,
    /// Codecs the found ffmpeg can write (probed when the dialog opens); `None`: no ffmpeg.
    video_codecs: Option<Vec<tmf_video::Codec>>,
    video_base: Option<Screen>,
    /// A video export runs (progress 0..=1): the wait dialog is up.
    video_wait: Option<f32>,
    /// The "video aborted" message is up.
    video_message: bool,
    /// Stick sensitivity and dead zone as in the settings ([`MenuFront::set_controls`]).
    controls: (f32, f32),
    graphics: tmf_ui::settings::Graphics,
    /// Chosen rows of the open display settings dialog (resolution, antialiasing, filtering).
    display_rows: [usize; 3],
    /// Shown page of the dialog's resolution list (0-based).
    display_page: usize,
    /// The monitor's video modes (sizes), empty until the client sets them.
    video_modes: Vec<[u32; 2]>,
    /// Sample counts of the antialiasing list ([`MenuFront::set_msaa_levels`]).
    msaa_levels: Vec<u8>,
    profile: tmf_ui::settings::Profile,
    /// Edition the install runs as; United until `set_entitlement` says otherwise.
    entitlement: tmf_account::Entitlement,
    /// Online logins of the original's profiles by lower-case profile name: shown on the profile choice, never saved.
    accounts: HashMap<String, String>,
    dirty: bool,
    script: VecDeque<String>,
    scripted: bool,
    /// Automated runs: replay names without player logins.
    anonymous: bool,
    pub error: Option<String>,
    pub script_failed: bool,
    /// The last control had no handler in [`MenuFront::control`] (script step `crawl`).
    probe_unbound: bool,
    /// A race was started from these menus: leaving it returns here.
    pub raced: bool,
    /// The race is a drive of the track editor.
    pub for_editor: bool,
    /// Track browser: the open folder, page and cards; `browse_focus` is the shown detail card (index into `browse_cards`).
    /// Folder shown by the track browser (`None` = the top, which joins the player's `Tracks` and ours).
    browse_dir: Option<PathBuf>,
    browse_up: Option<PathBuf>,
    playlists: Vec<crate::playlists::Playlist>,
    playlist_page: usize,
    track_collections: HashMap<PathBuf, Option<&'static str>>,
    browse_page: usize,
    browse_cards: Vec<BrowseCard>,
    browse_focus: Option<usize>,
    browse_version: u64,
    browse_thumbs: HashMap<PathBuf, Option<usize>>,
    /// Local profiles (name, avatar file) and the index of the one in use; kept by the app.
    profiles: Vec<ProfileRow>,
    profile_active: usize,
    profile_dialog: Option<ProfileDialog>,
    ghost_dialog: Option<GhostDialog>,
    /// Opponents of the race in progress as last chosen here (rows of the list start picked with them).
    active_ghosts: Vec<GhostSource>,
    race_opponents: Option<RaceOpponents>,
    /// A track was started that offers the quick opponent choice once it has loaded.
    ask_after_load: Option<PathBuf>,
    /// The quick choice after loading is open: the countdown waits for it.
    start_hold: bool,
    /// The editor choice (`FrameDialogChooseEditor`) is open over the editors page.
    choosing_editor: bool,
    /// The editor choice was opened by "Load Track" (the track browser follows), not by "New Track".
    choosing_load: bool,
    /// The simple editor was chosen (a flag of the original's app).
    editor_simple: bool,
    /// The next editor is the advanced one with our additions.
    editor_own: bool,
    /// The environment dialog answers with the car painter instead of a new track.
    choosing_painter: bool,
    /// Decoration and mod choice of a new track in the advanced editor, open between the environment and the editor.
    new_track: Option<NewTrack>,
    /// Mod the last new-track start chose (`Skins\<Env>\Mod\<name>.zip`), for the editor's `--mod`.
    new_track_mod: Option<String>,
    new_track_ground: Option<(u32, Ground)>,
    /// Card pictures of the decoration and mod dialogs, decoded once.
    new_track_icons: HashMap<String, Option<usize>>,
    /// The vehicle page was opened by "Paint a Car" (the vehicle page opens without a
    /// profile): title "Editor / Paint", and a chosen skin is only the one to paint, not the profile's.
    paint_editor: bool,
    /// Skin chosen per vehicle folder on that page.
    paint_skins: std::collections::BTreeMap<String, String>,
    /// United's game mode of the solo page (`None` until one is chosen); the modes replace the campaign list.
    solo_mode: Option<usize>,
    modes_open: bool,
    /// The profile choice of the game start is open: the page behind it is blank and it cannot be left unchosen.
    startup_choice: bool,
    /// System overlay values: sound and music slider positions, clock text.
    sound_vol: f32,
    music_vol: f32,
    /// Rumble intensity of the input settings dialog (a profile setting in the original; 1.0 without a profile).
    rumble: f32,
    /// Slider being dragged with the mouse (target id).
    drag: Option<String>,
    /// State of the 3D glasses dialog (no stereo mode behind it).
    stereo: screens::StereoValues,
    save_tries: bool,
    clock: String,
    /// Display settings open over a page (not over a race): the page to return to.
    display_base: Option<Screen>,
    /// The system overlay is shown (pointer at the top edge, game start, display settings open).
    bar_on: bool,
    /// The result shown over the race (reopened after the save dialog) and the file name typed into that dialog.
    finish_values: Option<screens::ResultValues>,
    /// Track name of a race with game modes whose replay can be saved (`mod_tape`).
    pub mod_run: Option<String>,
    /// The split screen scoreboard as shown, for coming back from the save dialog.
    split_values: Option<(screens::HotSeatResultValues, Option<usize>)>,
    save_over_split: bool,
    save_name: Option<String>,
    /// Folder the save dialog shows, its rows (name, is a folder) and the shown page of `ListFiles`.
    save_dir: PathBuf,
    save_rows: Vec<(String, bool)>,
    save_page: usize,
    /// Rewards of the run just finished, shown one after the other over the result; the first is on screen.
    rewards: VecDeque<Reward>,
    reward_tick: Option<std::time::Instant>,
    /// Logins of the original game's profiles, offered as names for a new profile.
    profile_suggestions: Vec<String>,
    /// Suggestion last taken into the name entry (`None` before the first arrow key).
    suggest_at: Option<usize>,
}

/// A track of the browser with what its rows and detail card show.
#[derive(Debug, Clone)]
struct BrowseFile {
    name: String,
    path: PathBuf,
    author: String,
    gold: String,
    record: String,
    medal: u8,
    /// Collection folder of the track's environment in the packs (`Stadium`, `Speed`, `Alpine` ...).
    collection: Option<&'static str>,
}

/// A card of the track browser: a folder (its path) or a track.
#[derive(Debug, Clone)]
struct BrowseCard {
    /// Folder cards: the name and the path.
    dir: Option<(String, PathBuf)>,
    file: Option<BrowseFile>,
}

/// What the browser shows for the current folder: the cards of the shown page and the totals.
struct BrowseView {
    cards: Vec<BrowseCard>,
    tracks: usize,
    pages: usize,
    path: String,
    up: Option<PathBuf>,
}

const SOLO_GRID: &str = "FrameAnimatedChallenges";

/// The tracks of the solo page move up to the next page and down to the one before: three rows in half a second
/// at one speed (analysis of the original executable).
struct PageSlide {
    /// The page that leaves.
    grid: tmf_menu::model::Item,
    runtime: scene::Runtime,
    from: std::time::Instant,
    next: bool,
}

impl PageSlide {
    const TIME: f32 = 0.5;
    const WAY: f32 = 0.890625;

    fn new(page: Screen, next: bool) -> Option<PageSlide> {
        let grid = page.root.find(SOLO_GRID)?.clone();
        Some(PageSlide { grid, runtime: page.runtime, from: std::time::Instant::now(), next })
    }

    /// How far the page that comes and the one that leaves are from the place, up in menu units; `None` once it is over.
    fn offsets(&self, now: std::time::Instant) -> Option<(f32, f32)> {
        let t = now.saturating_duration_since(self.from).as_secs_f32() / Self::TIME;
        let up = if self.next { Self::WAY } else { -Self::WAY };
        (t < 1.0).then(|| (up * (t - 1.0), up * t))
    }
}

fn united_edition() -> tmf_account::Entitlement {
    tmf_account::Entitlement::from_parts(tmf_account::InstallKind::Paying, Some(true))
}

#[cfg(test)]
fn nations_edition() -> tmf_account::Entitlement {
    tmf_account::Entitlement::from_parts(tmf_account::InstallKind::Free, None)
}

/// Pages the fast pager buttons jump (`CControlPager` default).
const FAST_PAGES: usize = 10;

pub use tmf_video::VideoParams;
use tmf_editor_app::video::{self, video_extra};

/// Sliders of the original frames: system overlay volumes, profile trail colour, input settings dialog; and the
/// quality slider added to the video dialog.
const SLIDERS: [&str; 11] = [
    "SliderVideoQuality",
    "SliderSoundVolume",
    "SliderMusicVolume",
    "BgColorTrailSlider",
    "SliderAnalogSensitivity",
    "SliderAnalogDeadZone",
    "SliderRumbleIntensity",
    "SliderStrength",
    "SliderSeparation",
    "SliderScreenDist",
    "SliderColorFactor",
];
/// Keyboard step of `CControlSlider` (0.1), taken as a tenth of the slider's range.
const SLIDER_STEP: f32 = 0.1;

/// Loads per profile and program start that show the key tips: analysis of the original executable
/// (United analysis of the original executable) creates the counter at 1 and shows, then shows while it is below 5 and
/// increments; the counter lives in the profile object only (never archived).
const TIPS_LOADS: u32 = 5;
/// The key tips picture is a keyboard: the phone has none, so it never shows there.
const TIPS_WITH_KEYBOARD: bool = !cfg!(target_os = "android");

/// One profile of the choice dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileRow {
    pub name: String,
    pub avatar: String,
}

/// The binding dialogs of the inputs page and the "Default" question.
#[derive(Clone, Debug, PartialEq)]
enum KeyCapture {
    /// "Press new key" for this row.
    Waiting(KeyRow),
    /// The input is bound to something else: assign it anyway? (a yes/no question in the original)
    Confirm { row: KeyRow, device: BindDevice, input: String, clash: Clash },
    /// The input is reserved: a message with "Ok".
    Reserved(String),
    /// "Default": restore the defaults of this page's player?
    Defaults(Seat),
}

/// What speaks against an input.
#[derive(Clone, Debug, PartialEq)]
enum Clash {
    Owner(Owner),
    StickyKeys,
}

/// A row of the inputs page: an action of the original's list, or an action of one player.
#[derive(Clone, Debug, PartialEq)]
enum KeyRow {
    Listed(&'static str, bool),
    Player(Seat, PlayerAction),
}

impl KeyRow {
    /// Msgid. Where the original has a name for it, that one.
    fn label(&self) -> String {
        match self {
            KeyRow::Listed(name, _) => name.to_string(),
            KeyRow::Player(_, a) => a.listed().map_or_else(|| format!("|Keys|{}", a.label()), String::from),
        }
    }
}

/// An input as the inputs page names it.
fn input_label(device: BindDevice, input: &str) -> String {
    match device {
        BindDevice::Keyboard => original_key_label(input),
        BindDevice::Pad => original_pad_label(input),
    }
}

/// The same in the rows of a player. The original's words for a gamepad tell neither its four directions nor its two
/// triggers apart, so they have those of the race display.
fn player_label(device: BindDevice, input: &str, tr: &dyn Fn(&str) -> String) -> String {
    match GpButton::from_name(input).filter(|_| device == BindDevice::Pad) {
        Some(b) => crate::key_page::word(b.label(), tr),
        None => input_label(device, input),
    }
}

/// Open profile dialog: the list (with its page) or the name entry (`rename`: index of the profile).
#[derive(Clone, Debug, PartialEq, Eq)]
enum ProfileDialog {
    Choose(usize),
    Entry { rename: Option<usize>, text: String },
    /// Question or refusal for the remove cross of profile `.0` of list page `.1`.
    Remove(usize, usize),
}

impl MenuFront {
    pub fn start(packs: Option<PathBuf>, lang: String, script: Option<&str>, anonymous: bool) -> MenuFront {
        let (tx, rx) = mpsc::channel();
        let (ptx, prx) = mpsc::channel();
        let dir = packs.clone();
        let own_lang = lang.clone();
        let spawned = std::thread::Builder::new().name("menu-load".into()).spawn(move || {
            let r = (|| {
                let dir = dir.clone().ok_or("Packs folder not found")?;
                let packs = tmf_pak::PackSet::open(&dir).map_err(|e| e.to_string())?;
                let game = tmf_paths::game_dir_of(&dir);
                let set = MenuSet::load(&packs, &game, &lang).map_err(|e| e.to_string())?;
                Ok(Data { set, packs, game })
            })();
            let ok = r.is_ok();
            let _ = tx.send(r);
            let planet = if ok { load_planet(dir.as_deref()) } else { None };
            let _ = ptx.send(planet);
        });
        let mut front = MenuFront {
            load: Some(rx),
            planet_load: Some(prx),
            prewarm: None,
            planet: false,
            data: None,
            nav: Navigator::new("FrameMain"),
            screen: None,
            state: MenuState::default(),
            campaign: 0,
            group: 0,
            group_open: false,
            solo_sel: None,
            solo_slide: None,
            solo_tracks: Vec::new(),
            solo_page: 0,
            solo_pages: 1,
            tracks: HashMap::new(),
            group_maps: HashMap::new(),
            solo_paths: Vec::new(),
            replay_dir: None,
            replay_up: None,
            replay_page: 0,
            replay_cards: Vec::new(),
            replay_sel: HashSet::new(),
            replay_files: Vec::new(),
            replay_version: 0,
            replay_focus: None,
            env_pictures: None,
            packs_dir: packs,
            cursor: [-1.0, -1.0],
            size: (1, 1),
            drawn: None,
            glow: FocusClock::default(),
            glow_from: std::time::Instant::now(),
            glow_due: None,
            blur_wanted: false,
            key_page: 0,
            key_pads: Vec::new(),
            bindings: tmf_ui::settings::Controls::default(),
            bindings_source: tmf_ui::settings::Controls::default(),
            pad_present: false,
            key_capture: None,
            browse_edit: false,
            browse_flat: false,
            replay_flat: false,
            crosshair: None,
            item_art: None,
            search: crate::browser_search::Bar::new(tmf_paths::data_dir().map(|d| d.join("list-order.txt"))),
            plugin_card: false,
            pages: Default::default(),
            banner_tex: HashMap::new(),
            race: None,
            hud: None,
            name_tags: Vec::new(),
            hud_on: false,
            bar: SystemBar::default(),
            bar_lift: 0.0,
            hud_bar: None,
            viewer_extents: Vec::new(),
            hud_moved: None,
            sounds: Vec::new(),
            asking_quit: false,
            asking_update: None,
            replay_pick: None,
            video_dialog: false,
            video: VideoParams::default(),
            video_typing: None,
            video_prefs: tmf_video::VideoPrefs::load(),
            video_codecs: None,
            video_base: None,
            video_wait: None,
            video_message: false,
            hotseat_seats: vec![None; 8],
            hotseat_slot: None,
            hotseat_message: false,
            hotseat_setup: crate::hotseat::Setup::default(),
            hotseat_typing: None,
            campaign_page: 0,
            user_campaigns: None,
            own_campaigns: None,
            campaign_race: None,
            lang: own_lang,
            official_campaigns: None,
            vehicle: VEHICLES.len() - 1,
            skin_page: 0,
            skin_icons: HashMap::new(),
            vehicle_icons: HashMap::new(),
            garage_zip: None,
            garage_on: false,
            play_stats: Default::default(),
            original_scores: None,
            choice: None,
            browse_dir: None,
            browse_up: None,
            playlists: Vec::new(),
            playlist_page: 0,
            track_collections: HashMap::new(),
            browse_page: 0,
            browse_cards: Vec::new(),
            browse_focus: None,
            browse_version: 0,
            browse_thumbs: HashMap::new(),
            profiles: Vec::new(),
            profile_active: 0,
            profile_dialog: None,
            ghost_dialog: None,
            active_ghosts: Vec::new(),
            race_opponents: None,
            ask_after_load: None,
            start_hold: false,
            choosing_editor: false,
            choosing_load: false,
            editor_simple: false,
            editor_own: false,
            choosing_painter: false,
            new_track: None,
            new_track_mod: None,
            new_track_ground: None,
            new_track_icons: HashMap::new(),
            paint_editor: false,
            paint_skins: Default::default(),
            solo_mode: None,
            modes_open: false,
            startup_choice: false,
            probe_unbound: false,
            sound_vol: 1.0,
            music_vol: 0.5,
            rumble: 1.0,
            drag: None,
            stereo: screens::StereoValues::new(),
            save_tries: false,
            clock: String::new(),
            display_base: None,
            bar_on: false,
            finish_values: None,
            mod_run: None,
            split_values: None,
            save_over_split: false,
            save_name: None,
            save_dir: PathBuf::new(),
            save_rows: Vec::new(),
            save_page: 0,
            rewards: VecDeque::new(),
            reward_tick: None,
            profile_suggestions: Vec::new(),
            suggest_at: None,
            avatar_icons: HashMap::new(),
            hotseat_pick: false,
            net: Default::default(),
            net_race: None,
            cup: menu_cup::CupMenu::default(),
            cup_table: None,
            server_panels: None,
            panel_art: None,
            split_seats: vec![None; 2],
            split_layout: crate::split::Layout::default(),
            split_mode: crate::split_mode::Settings::default(),
            addons: Default::default(),
            race_modes: Default::default(),
            picker: None,
            asking_mode: None,
            split_typing: None,
            split_pads: Vec::new(),
            split_pick: false,
            split_track: None,
            split_profiles: vec![None; 2],
            split_slot: None,
            split_waiting: vec![None; 2],
            split_restored: false,
            party_saved: String::new(),
            loading: None,
            loading_on: false,
            loading_tips_shown: true,
            loading_counted: false,
            tips_seen: HashMap::new(),
            loading_ready: None,
            loading_lit: false,
            loading_env: String::new(),
            loading_pictures: HashMap::new(),
            loading_progress: 0.0,
            load_keys: Vec::new(),
            loading_tips: None,
            controls: (tmf_ui::settings::DEFAULT_SENSITIVITY, tmf_ui::settings::DEFAULT_DEAD_ZONE),
            graphics: tmf_ui::settings::Graphics::default(),
            display_rows: [0; 3],
            display_page: 0,
            video_modes: Vec::new(),
            msaa_levels: DISPLAY_ANTIALIAS.to_vec(),
            profile: tmf_ui::settings::Profile::default(),
            entitlement: united_edition(),
            accounts: HashMap::new(),
            dirty: true,
            script: script.map(parse_script).unwrap_or_default(),
            scripted: script.is_some(),
            anonymous,
            error: None,
            script_failed: false,
            raced: false,
            for_editor: false,
        };
        if let Err(e) = spawned {
            front.error = Some(format!("Menu loader thread: {e}"));
            front.load = None;
        }
        // Automated runs neither read nor write the seats.
        if (!anonymous || crate::profiles::scratch_profiles()) && let Some(p) = crate::split::Party::load() {
            front.restore_party(&p);
        }
        front
    }

    /// The seats of the hot seat and split screen pages as saved ([`crate::split::Party`]).
    fn restore_party(&mut self, p: &crate::split::Party) {
        for (seat, name) in self.hotseat_seats.iter_mut().zip(&p.hotseat) {
            seat.clone_from(name);
        }
        self.hotseat_setup = p.hotseat_setup;
        self.split_mode = p.split_mode;
        if p.split.len() >= 2 {
            self.split_layout = p.split_layout;
            self.split_profiles = p.split.iter().map(|(n, _)| n.clone()).collect();
            self.split_seats = vec![None; p.split.len()];
            self.split_waiting = p
                .split
                .iter()
                .map(|(_, d)| match d {
                    Some(crate::split::SavedDevice::Pad(n)) => Some(*n),
                    _ => None,
                })
                .collect();
            for (seat, (_, d)) in self.split_seats.iter_mut().zip(&p.split) {
                *seat = d.and_then(|d| d.device(&[]));
            }
            self.split_restored = true;
        }
        self.party_saved = self.party().to_text();
    }

    fn party(&self) -> crate::split::Party {
        crate::split::Party {
            hotseat: self.hotseat_seats.clone(),
            hotseat_setup: self.hotseat_setup,
            split_layout: self.split_layout,
            split_mode: self.split_mode,
            split: self
                .split_profiles
                .iter()
                .zip(&self.split_seats)
                .zip(&self.split_waiting)
                .map(|((n, d), w)| {
                    // The keyboard of a waiting seat only stands in.
                    let dev = w.map(crate::split::SavedDevice::Pad).or(d.and_then(|d| crate::split::SavedDevice::of(d, &self.split_pads)));
                    (n.clone(), dev)
                })
                .collect(),
        }
    }

    /// Writes `party-seats.txt` when the seats changed (not in automated runs).
    fn save_party(&mut self) {
        if self.anonymous {
            return;
        }
        let text = self.party().to_text();
        if text != self.party_saved {
            match self.party().save() {
                Ok(()) => self.party_saved = text,
                Err(e) => eprintln!("Seats not saved: {e}"),
            }
        }
    }

    /// Takes the loaded menu set when ready; `true` once a screen is shown.
    pub fn poll(&mut self, catalog: &Catalog) -> bool {
        self.net_poll(catalog);
        if let Some(rx) = &self.load {
            match rx.try_recv() {
                Ok(Ok(d)) => {
                    if !d.set.warnings.is_empty() {
                        eprintln!("Menu: {} notes while loading (first: {})", d.set.warnings.len(), d.set.warnings[0]);
                    }
                    self.data = Some(d);
                    self.load = None;
                    self.build(catalog);
                    self.start_prewarm();
                    if self.startup_choice {
                        self.profile_choose(0);
                    }
                }
                Ok(Err(e)) => {
                    self.error = Some(e);
                    self.load = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.error = Some("Menu loader thread aborted".into());
                    self.load = None;
                }
            }
        }
        if let Some(rx) = &self.prewarm
            && let Ok(groups) = rx.try_recv()
        {
            self.prewarm = None;
            for g in groups {
                let maps: Vec<tmf_library::MapEntry> = g.previews.iter().map(|(m, _)| m.clone()).collect();
                if let Some(key) = g.key
                    && !self.tracks.contains_key(&key)
                    && let Some(d) = self.data.as_mut()
                {
                    let cards = screens::campaign_tracks_from(&mut d.set, g.previews);
                    self.tracks.insert(key, (cards, maps.clone()));
                }
                self.group_maps.entry(g.files).or_insert(maps);
            }
        }
        if let Some(l) = self.search.due() {
            self.search_rebuild(l, catalog);
        }
        self.screen.is_some()
    }

    /// The search or order of `list` changed: its page is built again from the first page.
    fn search_rebuild(&mut self, list: crate::browser_search::List, catalog: &Catalog) {
        self.dirty = true;
        if crate::browser_search::List::of_frame(self.nav.current()) != Some(list) || self.screen.is_none() {
            return;
        }
        match list {
            crate::browser_search::List::Tracks => self.browse_page = 0,
            crate::browser_search::List::Replays => self.replay_page = 0,
        }
        self.build(catalog);
    }

    /// '/' on a list page puts the cursor into the search field; `false` when the page has none.
    pub fn search_slash(&mut self) -> bool {
        let on = self.race.is_none() && self.search.focus();
        self.dirty |= on;
        on
    }

    /// Pointer and keys for the search bar first; `Some` when it took the input.
    fn search_input(&mut self, input: Input, catalog: &Catalog) -> Option<Vec<Request>> {
        use crate::browser_search::PointerResult;
        if self.race.is_some() || !self.search.shown() {
            return None;
        }
        match input {
            Input::PointerMove(p) | Input::PointerDown(p) | Input::PointerUp(p) => {
                let (taken, changed, redraw) = self.search.pointer(p, matches!(input, Input::PointerDown(_)), matches!(input, Input::PointerUp(_)));
                self.dirty |= redraw;
                if let Some(l) = changed {
                    self.search_rebuild(l, catalog);
                }
                (taken == PointerResult::Taken && !matches!(input, Input::PointerMove(_))).then(Vec::new)
            }
            // While the field has the cursor the keys are its own (Esc clears, then leaves).
            Input::Key(k) if self.search.focused() => {
                if k == Key::Back {
                    self.search.escape_key();
                    self.dirty = true;
                }
                Some(Vec::new())
            }
            Input::Key(_) => None,
        }
    }

    /// Reads the chosen campaign's track headers on a thread, with the thumbnails of the group the solo page opens on.
    fn start_prewarm(&mut self) {
        // Without the campaign files `group_files` falls back to the folder listing (alphabetical: Stadium last in
        // United White), and that order would stay cached under the group's key.
        self.load_official_campaigns();
        let Some(d) = self.data.as_ref() else { return };
        let root = tmf_paths::resolve_ci(&d.game, "GameData/Tracks/Campaigns").unwrap_or_else(|| d.game.join("GameData").join("Tracks").join("Campaigns"));
        let c = self.chosen_campaign(&root);
        let jobs: Vec<(Option<PathBuf>, Vec<PathBuf>)> = (0..GROUP_DIRS.len())
            .map(|g| ((g == self.group).then(|| self.group_key(&root, &c, g)), self.group_files(&root, &c, g)))
            .collect();
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("menu-prewarm".into()).spawn(move || {
            let groups = jobs
                .into_iter()
                .map(|(key, files)| {
                    let previews = if key.is_some() {
                        screens::campaign_track_previews(&files)
                    } else {
                        track_files_of(&files).into_iter().map(|m| (m, None)).collect()
                    };
                    Prewarmed { key, files, previews }
                })
                .collect();
            let _ = tx.send(groups);
        });
        if spawned.is_ok() {
            self.prewarm = Some(rx);
        }
    }

    /// Key of [`MenuFront::tracks`] for group `group` of campaign `c`.
    fn group_key(&self, root: &Path, c: &screens::CampaignEntry, group: usize) -> PathBuf {
        let mode = if c.file.is_none() && c.folder == "United" { MODE_DIRS[self.solo_mode.unwrap_or(0).min(MODE_DIRS.len() - 1)] } else { "" };
        let group_dir = GROUP_DIRS[group.min(GROUP_DIRS.len() - 1)];
        c.file.as_ref().map_or_else(|| root.join(&c.folder).join(mode).join(group_dir), |f| f.join(group_dir))
    }

    pub fn ready(&self) -> bool {
        self.screen.is_some()
    }

    /// The vehicle and skin zip of the garage scene while the vehicle page is shown (`FrameVehicleProfile`).
    pub fn garage_request(&self) -> Option<(usize, Option<PathBuf>)> {
        let shown = self.race.is_none() && self.screen.is_some() && self.nav.current() == "FrameVehicleProfile";
        shown.then(|| (self.vehicle.min(VEHICLES.len() - 1), self.garage_zip.clone()))
    }

    pub fn set_garage_on(&mut self, on: bool) {
        if self.garage_on != on {
            self.garage_on = on;
            self.dirty = true;
        }
    }

    pub fn script_done(&self) -> bool {
        self.script.is_empty()
    }

    /// Real pointer input is ignored in scripted runs (the desktop cursor must not change shots).
    pub fn takes_pointer(&self) -> bool {
        !self.scripted
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        self.size = (w.max(1), h.max(1));
    }

    fn viewport(&self) -> Viewport {
        Viewport::new(self.size.0, self.size.1)
    }

    pub fn input(&mut self, input: Input, catalog: &Catalog) -> Vec<Request> {
        if let Input::PointerMove(p) | Input::PointerDown(p) | Input::PointerUp(p) = input {
            self.cursor = p;
        }
        if self.screen.is_none() {
            return Vec::new();
        }
        if let Some(r) = self.search_input(input, catalog) {
            return r;
        }
        self.start_page_input(input);
        if matches!(input, Input::PointerMove(_)) {
            self.bar_pointer();
            self.refresh_bar();
        }
        if let Input::Key(k @ (Key::Up | Key::Down)) = input
            && self.text_entry_open()
        {
            self.cycle_suggestion(k == Key::Down);
            return Vec::new();
        }
        let vp = self.viewport();
        let before = self.active_state().focused().map(|t| t.id.clone());
        if matches!(input, Input::Key(Key::Left | Key::Right)) && let Some(r) = self.slider_input(&input) {
            return r;
        }
        let ev = self.active_state().handle(vp, input);
        if let Some(r) = self.slider_input(&input) {
            return r;
        }
        let after = self.active_state().focused().map(|t| t.id.clone());
        if after.is_some() && after != before {
            self.sounds.push(UiSound::Selection);
        }
        if let Input::Key(k @ (Key::Up | Key::Down | Key::Left | Key::Right)) = input
            && self.picker.is_some()
        {
            self.picker_moved(k, before.as_deref(), catalog);
        }
        let Some(ev) = ev else { return Vec::new() };
        if matches!(ev, Event::Activated(_)) {
            self.sounds.push(UiSound::Valid);
        }
        if self.race.is_some() {
            return self.race_event(ev);
        }
        self.note_focus();
        self.on_event(ev, catalog)
    }

    /// Interface sounds since the last call.
    pub fn take_sounds(&mut self) -> Vec<UiSound> {
        std::mem::take(&mut self.sounds)
    }

    pub fn packs(&self) -> Option<&tmf_pak::PackSet> {
        self.data.as_ref().map(|d| &d.packs)
    }

    fn active_state(&mut self) -> &mut MenuState {
        match self.race.as_mut() {
            Some(r) => &mut r.state,
            None => &mut self.state,
        }
    }

    pub fn race_menu_open(&self) -> bool {
        self.race.is_some()
    }

    /// Opens the race menu over the running race; `false` while the menus are not loaded.
    pub fn open_race_menu(&mut self, save_tries: bool) -> bool {
        self.save_tries = save_tries;
        self.open_race_menu_again()
    }

    /// The button of the race menu says what is set now.
    pub fn show_save_tries(&mut self, on: bool) {
        self.save_tries = on;
        self.back_to_race_menu();
    }

    pub(super) fn open_race_menu_again(&mut self) -> bool {
        let Some(mut s) = self.data.as_ref().and_then(|d| screens::race_menu_with(&d.set, (!self.for_editor).then_some(self.save_tries))) else { return false };
        // "Select Opponents" works when the track offers ghosts.
        if self.race_opponents.as_ref().is_some_and(|r| !r.opponents.is_empty()) {
            s.runtime.disabled.remove("ButtonSelectOpponents");
            s.runtime.colors.remove("ButtonSelectOpponents/EntryStrInt1");
        }
        self.net_race = None;
        self.show_race(s);
        self.refresh_bar();
        true
    }

    /// Ghosts the race that just loaded runs with.
    pub fn set_active_ghosts(&mut self, ghosts: Vec<GhostSource>) {
        self.active_ghosts = ghosts;
    }

    pub fn active_ghosts(&self) -> &[GhostSource] {
        &self.active_ghosts
    }

    /// The solo race that just loaded (`None` when leaving it): its opponents for the race menu.
    pub fn set_race_track(&mut self, track: Option<&Path>, catalog: &Catalog) {
        self.race_opponents = track.map(|p| {
            let best = track_files(&[p.parent().map(Path::to_path_buf).unwrap_or_default()])
                .into_iter()
                .find(|m| m.file.path() == p)
                .map_or(0, |m| catalog.medals(&[&m])[0] as u32);
            RaceOpponents {
                track: p.to_path_buf(),
                opponents: Opponents::collect(catalog.replays_for(p)),
                medals: medal_times(catalog, p),
                preselect: preselected_card(best),
                author: crate::race_hud::track_author(p, None),
                own_best: catalog.own_best_for(p),
            }
        });
        let ask = self.ask_after_load.take().filter(|a| track == Some(a.as_path()));
        if let (Some(_), Some(r)) = (ask, self.race_opponents.as_ref()) {
            self.ghost_dialog = Some(GhostDialog {
                track: r.track.clone(),
                opponents: r.opponents.clone(),
                entries: r.opponents.list(r.medals, r.own_best.as_deref()),
                picked: Vec::new(),
                list: None,
                base: None,
                medals: r.medals,
                preselect: r.preselect,
                author: r.author.clone(),
            });
            self.start_hold = true;
            self.ghost_quick();
        }
    }

    /// The quick choice after loading is open and the countdown has to wait.
    pub fn holds_start(&self) -> bool {
        self.start_hold && self.ghost_dialog.is_some()
    }

    fn open_race_opponents(&mut self) {
        let Some(r) = self.race_opponents.as_ref() else { return };
        let mut entries = r.opponents.list(r.medals, r.own_best.as_deref());
        opponents::add_racing(&mut entries, &self.active_ghosts);
        // The ghosts racing now are the list's selection.
        let picked = entries.iter().enumerate().filter(|(_, e)| self.active_ghosts.iter().any(|a| e.is(a))).map(|(i, _)| i).collect();
        self.ghost_dialog = Some(GhostDialog {
            track: r.track.clone(),
            opponents: r.opponents.clone(),
            entries,
            picked,
            list: None,
            base: None,
            medals: r.medals,
            preselect: r.preselect,
            author: r.author.clone(),
        });
        // The race menu's "Select Opponents" leads straight to the list (the original's main loop opens the opponent
        // dialog); the quick choice is only the one after loading.
        self.ghost_list(0);
    }

    fn opponents_event(&mut self, ev: &Event) -> Vec<Request> {
        match ev {
            // The quick choice after loading has no pause menu behind it: Back only closes it (draft, no source).
            Event::Back if self.holds_start() => {
                self.ghost_dialog = None;
                self.start_hold = false;
                self.close_race_menu();
            }
            Event::Back => {
                self.ghost_dialog = None;
                self.start_hold = false;
                self.close_race_menu();
                self.open_race_menu_again();
            }
            Event::Activated(id) => {
                let (card, inner) = id.split_once('/').map_or((id.as_str(), None), |(c, b)| (c, Some(b)));
                let base = inner.unwrap_or_else(|| card.split('#').next().unwrap_or(card));
                let index = card.split_once('#').and_then(|(_, i)| i.parse::<usize>().ok());
                return self.ghost_control(ghost_target(card, base), index, None);
            }
        }
        Vec::new()
    }

    /// The monitor's video modes for the display dialog. The original lists every size once, ascending, from
    /// 640 x 480 up (reference `28-optionen-monitor.png`), so refresh rates and depths collapse here.
    // Called by the window code once the monitor is known; until then the fixed list stands in.
    #[allow(dead_code)]
    pub fn set_video_modes(&mut self, modes: impl IntoIterator<Item = [u32; 2]>) {
        let mut v: Vec<[u32; 2]> = modes.into_iter().filter(|r| r[0] > 0 && r[1] > 0).collect();
        v.sort_unstable();
        v.dedup();
        self.video_modes = v;
    }

    /// The device's sample counts (ascending, starting with 1 = none): the original lists only those.
    pub fn set_msaa_levels(&mut self, levels: Vec<u8>) {
        if !levels.is_empty() {
            self.msaa_levels = levels;
        }
    }

    /// Resolutions of the dialog's list: the monitor's modes (or the fixed choice) plus the one in use.
    fn display_resolutions(&self) -> Vec<[u32; 2]> {
        let mut v = if self.video_modes.is_empty() { DISPLAY_RESOLUTIONS.to_vec() } else { self.video_modes.clone() };
        // The phone's list is complete (`original_options::phone_modes`); a PC value from the settings file would
        // only be ignored there (other aspect ratio).
        let phone = cfg!(target_os = "android") && !self.video_modes.is_empty();
        if !phone && !v.contains(&self.graphics.resolution) {
            v.push(self.graphics.resolution);
            v.sort_unstable();
        }
        v
    }

    fn display_pages(&self) -> usize {
        self.display_resolutions().len().div_ceil(screens::GRAPHIC_ROWS[0]).max(1)
    }

    fn open_input_settings(&mut self) {
        let (sens, dz) = self.controls;
        let (s0, s1) = tmf_ui::settings::SENSITIVITY_RANGE;
        let (d0, d1) = tmf_ui::settings::DEAD_ZONE_RANGE;
        let v = screens::InputSettingsValues {
            sensitivity: ((sens - s0) / (s1 - s0), format!("{sens:.1}")),
            dead_zone: ((dz - d0) / (d1 - d0), format!("{:.0} %", dz * 100.0)),
            rumble: (self.rumble, format!("{:.0} %", self.rumble * 100.0)),
        };
        let Some(s) = self.data.as_ref().and_then(|d| screens::input_dialog(&d.set, &v)) else { return };
        self.show_race(s);
        if let Some(r) = self.race.as_mut() {
            r.kind = RaceKind::Input;
        }
    }

    fn open_stereoscopy(&mut self) {
        let Some(s) = self.data.as_ref().and_then(|d| screens::stereoscopy_settings(&d.set, &self.stereo)) else { return };
        self.show_race(s);
        if let Some(r) = self.race.as_mut() {
            r.kind = RaceKind::Stereo;
        }
    }

    fn display_screen(&self) -> Option<Screen> {
        let rows = screens::GRAPHIC_ROWS[0];
        let pages = self.display_pages();
        let page = self.display_page.min(pages - 1);
        let resolutions: Vec<String> =
            self.display_resolutions().iter().skip(page * rows).take(rows).map(|r| format!("{} x {}", r[0], r[1])).collect();
        let antialias: Vec<String> =
            crate::original_options::antialias_names(&self.msaa_levels).into_iter().map(String::from).collect();
        let filtering: Vec<String> = FILTERING_NAMES.iter().map(|n| n.to_string()).collect();
        let mut chosen = self.display_rows;
        chosen[0] = chosen[0].checked_sub(page * rows).filter(|r| *r < rows).unwrap_or(usize::MAX);
        let choices = screens::GraphicChoices {
            resolutions: &resolutions,
            antialias: &antialias,
            filtering: &filtering,
            chosen,
            resolution_page: (page as u32 + 1, pages as u32),
        };
        self.data.as_ref().and_then(|d| screens::graphic_settings(&d.set, &choices))
    }

    /// Display settings over the current page (system overlay button).
    fn open_display_page(&mut self) {
        if self.display_base.is_some() {
            return;
        }
        self.display_base = if self.startup_choice { self.profile_base() } else { self.screen.clone() };
        let res = self.display_resolutions();
        self.display_rows = [
            // Not in the phone's list: the screen's own size (the last entry) is what is drawn.
            res.iter().position(|r| *r == self.graphics.resolution).unwrap_or(res.len().saturating_sub(1)),
            msaa_row(&self.msaa_levels, self.graphics.msaa),
            DISPLAY_FILTERING.iter().position(|a| *a == self.graphics.anisotropy).unwrap_or(0),
        ];
        self.display_page = self.display_rows[0] / screens::GRAPHIC_ROWS[0];
        self.paint_display_page();
    }

    fn paint_display_page(&mut self) {
        let (Some(dialog), Some(mut base)) = (self.display_screen(), self.display_base.clone()) else { return };
        base.overlay_screen(dialog);
        let keep = self.display_base.take();
        self.show(base);
        self.display_base = keep;
        self.sounds.push(UiSound::DialogShown);
    }

    fn close_display_page(&mut self) {
        if let Some(b) = self.display_base.take() {
            match self.profile_dialog {
                Some(ProfileDialog::Choose(page)) if self.startup_choice => self.profile_choose(page),
                _ => self.show(b),
            }
            self.sounds.push(UiSound::DialogHidden);
        }
    }

    fn display_page_control(&mut self, base: &str, index: Option<usize>) -> Vec<Request> {
        match base {
            "ButtonApply" => {
                let res = self.display_resolutions();
                let r = self.display_rows;
                let resolution = res.get(r[0]).copied().unwrap_or(self.graphics.resolution);
                let msaa = self.msaa_levels.get(r[1]).copied().unwrap_or(self.graphics.msaa);
                let anisotropy = DISPLAY_FILTERING.get(r[2]).copied().unwrap_or(self.graphics.anisotropy);
                self.close_display_page();
                return vec![Request::Display { resolution, msaa, anisotropy }];
            }
            "ButtonCancel" => self.close_display_page(),
            "ButtonPrevPage" | "ButtonNextPage" => {
                let last = self.display_pages() - 1;
                let p = self.display_page.min(last);
                self.display_page = if base == "ButtonPrevPage" { p.saturating_sub(1) } else { (p + 1).min(last) };
                self.paint_display_page();
            }
            grid => {
                let Some(row) = index else { return Vec::new() };
                match grid {
                    "GridResolution" if self.display_page * screens::GRAPHIC_ROWS[0] + row < self.display_resolutions().len() => {
                        self.display_rows[0] = self.display_page * screens::GRAPHIC_ROWS[0] + row
                    }
                    "GridAntialias" if row < self.msaa_levels.len() => self.display_rows[1] = row,
                    "GridFiltering" if row < DISPLAY_FILTERING.len() => self.display_rows[2] = row,
                    _ => return Vec::new(),
                }
                self.paint_display_page();
            }
        }
        Vec::new()
    }

    /// Clock of the system overlay (`EntryLocalTime`); repaints when the text changes.
    pub fn set_clock(&mut self, text: &str) {
        if self.clock != text {
            self.clock = text.to_string();
            if self.bar_on {
                self.sync_bar();
            }
            if self.hud_bar.is_some()
                && let Some((s, _)) = self.hud.as_mut()
            {
                s.runtime.set("/EntryLocalTime", text);
                self.dirty = true;
            }
        }
    }

    fn sync_bar(&mut self) {
        if let Some(s) = self.screen.as_mut() {
            s.runtime.sliders.insert("/SliderSoundVolume".into(), self.sound_vol);
            s.runtime.sliders.insert("/SliderMusicVolume".into(), self.music_vol);
            s.runtime.set("/EntryLocalTime", &self.clock);
            self.dirty = true;
        }
    }

    pub fn close_race_menu(&mut self) {
        if self.race.take().is_some() {
            self.sounds.push(UiSound::DialogHidden);
            self.dirty = true;
        }
    }

    fn show_race(&mut self, s: Screen) {
        let mut state = MenuState::with_runtime(&s.root, &s.runtime);
        state.focus_default(&s.root, &s.runtime);
        if self.takes_pointer() {
            state.handle(self.viewport(), Input::PointerMove(self.cursor));
        }
        if self.race.is_none() {
            self.sounds.push(UiSound::DialogShown);
        }
        self.race = Some(RaceDialog { screen: s, state, kind: RaceKind::Menu });
        self.dirty = true;
    }

    /// Shows the race result over the scene; `false` while the menus are not loaded.
    pub fn open_finish(&mut self, v: &screens::ResultValues, jingle: UiSound) -> bool {
        if !self.show_finish(v) {
            return false;
        }
        self.sounds.push(jingle);
        true
    }

    /// The medal screen that precedes the result when the run raised the track's best medal from `old` to `new`
    /// (0 none .. 4 author); `false` while the menus are not loaded. The result follows its button.
    pub fn open_medal_reward(&mut self, v: &screens::ResultValues, jingle: UiSound, (old, new): (u8, u8), track: Option<&Path>, catalog: &Catalog) -> bool {
        if self.data.is_none() {
            return false;
        }
        let total_before = self.medal_total_before(track, old, catalog);
        self.finish_values = Some(v.clone());
        self.sounds.push(jingle);
        self.rewards.push_front(Reward::Medal(MedalRun {
            old,
            new,
            total_before,
            since: std::time::Instant::now(),
            painted: screens::medal_timeline(old, new, total_before, 0),
        }));
        self.show_reward();
        true
    }

    /// Medal levels owned over all campaigns before the run. The records may already hold the run, so what the track
    /// gained since `old` is taken off again.
    fn medal_total_before(&self, track: Option<&Path>, old: u8, catalog: &Catalog) -> u32 {
        if let Some(c) = &self.campaign_race {
            return self.campaign_total_before(c, track, old, catalog);
        }
        let Some(d) = self.data.as_ref() else { return 0 };
        let root = tmf_paths::resolve_ci(&d.game, "GameData/Tracks/Campaigns").unwrap_or_else(|| d.game.join("GameData").join("Tracks").join("Campaigns"));
        let total: u32 = campaigns(&root, &self.entitlement).into_iter().map(|name| campaign_total(&root.join(name), catalog)).sum();
        let now = track
            .and_then(|t| track_files(&[t.parent().map(Path::to_path_buf).unwrap_or_default()]).into_iter().find(|m| m.file.path() == t))
            .map_or(0, |m| catalog.medals(&[&m])[0] as u32);
        total.saturating_sub(now.saturating_sub(u32::from(old)))
    }

    /// The scene is letterboxed behind the result, not behind the medal screen (draft: no reference shows it).
    pub fn letterbox(&self) -> bool {
        self.finish_open() && !(matches!(self.race.as_ref().map(|r| r.kind), Some(RaceKind::Reward)) && matches!(self.rewards.front(), Some(Reward::Medal(_))))
    }

    fn show_finish(&mut self, v: &screens::ResultValues) -> bool {
        let of_result = |d: &Data| match &self.campaign_race {
            Some(c) => screens::campaign_result(&d.set, v, !c.last),
            None => screens::challenge_result(&d.set, v),
        };
        let Some(mut s) = self.data.as_ref().and_then(of_result) else { return false };
        if self.for_editor {
            // `ButtonEdit` lies on the slot of `ButtonSendScore`. A track that is being built has no replays yet.
            s.runtime.hidden.remove("ButtonEdit");
            s.runtime.set("ButtonEdit/EntryStrInt1", "Edit");
            s.runtime.hide("ButtonSendScore");
            s.runtime.disabled.insert("ButtonReplay".into());
        }
        self.show_race(s);
        self.finish_values = Some(v.clone());
        if let Some(r) = self.race.as_mut() {
            r.kind = RaceKind::Finish;
        }
        true
    }

    /// The result bar itself (not a medal, coppers or unlock screen over it).
    pub fn result_bar_open(&self) -> bool {
        self.race.as_ref().is_some_and(|r| r.kind == RaceKind::Finish)
    }

    pub fn finish_open(&self) -> bool {
        self.race.as_ref().is_some_and(|r| matches!(r.kind, RaceKind::Finish | RaceKind::SaveAs | RaceKind::SendScore | RaceKind::Reward))
    }

    /// Old whole-scene blur switch of the renderer; the blur belongs inside the windows only
    /// ([`MenuFront::windows_blur_wanted`]), so this stays off.
    pub fn backdrop_wanted(&self) -> bool {
        false
    }

    /// A dialog over the scene whose windows are `Bgs1` (`BackgroundLayerBlur`): the renderer must
    /// provide the blurred scene (`MenuPainter::set_backdrop`). The race HUD does not ask for it.
    pub fn windows_blur_wanted(&self) -> bool {
        self.race.is_some() && self.blur_wanted
    }

    pub fn race_overlay_open(&self) -> bool {
        self.race.as_ref().is_some_and(|r| kind_over_race(r.kind, self.holds_start()))
    }

    /// The hot seat race menu instead of the solo one.
    pub fn open_hotseat_menu(&mut self) -> bool {
        let Some(s) = self.data.as_ref().and_then(|d| screens::hotseat_menu(&d.set)) else { return false };
        self.show_race(s);
        if let Some(r) = self.race.as_mut() {
            r.kind = RaceKind::HotSeatMenu;
        }
        true
    }

    /// Message of a hot seat match over the scene, with the picture of `player`; `msgid` has the name as `%1`.
    pub fn open_hotseat_message(&mut self, msgid: &str, player: &str) -> bool {
        let icon = self.player_icon(player);
        let Some(d) = self.data.as_ref() else { return false };
        let text = screens::tr_name(&d.set, msgid, player);
        let Some(s) = screens::message_avatar(&d.set, &text, icon) else { return false };
        self.show_race(s);
        if let Some(r) = self.race.as_mut() {
            r.kind = RaceKind::HotSeatMessage;
        }
        true
    }

    /// Picture of the profile `player`.
    fn player_icon(&mut self, player: &str) -> Option<usize> {
        let avatar = self.profiles.iter().find(|p| p.name == player).map(|p| p.avatar.clone()).unwrap_or_default();
        self.seat_icon(&avatar)
    }

    /// The picture on a name tag ("Enable avatars" of the profile's advanced page turns them off).
    pub fn tag_icon(&mut self, avatar: &crate::name_tag::Avatar) -> Option<usize> {
        use crate::name_tag::Avatar;
        if !self.profile.show_avatars {
            return None;
        }
        match avatar {
            Avatar::None => None,
            // A split screen seat without a profile.
            Avatar::Profile(name) if name.is_empty() => None,
            Avatar::Profile(name) => self.player_icon(name),
            Avatar::File(rel) => self.avatar_icon(rel),
        }
    }

    /// Result of a hot seat match; `ranking` = the names, the winner first.
    pub fn open_hotseat_result(&mut self, ranking: &[&str]) -> bool {
        let Some(winner) = ranking.first() else { return false };
        let icon = self.player_icon(winner);
        let Some(d) = self.data.as_ref() else { return false };
        let headline = screens::tr_name(&d.set, "$<%1$> wins the match!", winner);
        let Some(s) = screens::hotseat_match_result(&d.set, &headline, ranking, icon) else { return false };
        self.show_race(s);
        if let Some(r) = self.race.as_mut() {
            r.kind = RaceKind::HotSeatResult;
        }
        true
    }

    /// Goes back down the page stack to `frame` (if it is on it).
    pub fn back_to_frame(&mut self, frame: &str, catalog: &Catalog) {
        if let Some(k) = self.nav.stack.iter().position(|f| f == frame) {
            self.nav.stack.truncate(k + 1);
            self.build(catalog);
        }
    }

    /// Split screen scoreboard at the end of a match: `ranking` (name, score text; `None` = nothing achieved), the
    /// winner first; a `draw` names no winner.
    pub fn open_split_result(&mut self, ranking: &[(String, Option<String>)], draw: bool) -> bool {
        // The winner's avatar, as on the hot seat board.
        let avatar = ranking.first().filter(|_| !draw).and_then(|(w, _)| self.profiles.iter().find(|r| r.name == *w)).map(|r| r.avatar.clone());
        let avatar = avatar.and_then(|a| self.seat_icon(&a));
        let Some(d) = self.data.as_ref() else { return false };
        let headline = match ranking.first() {
            Some((w, Some(_))) if !draw => screens::tr_name(&d.set, "$<%1$> wins the match!", w),
            _ => String::new(),
        };
        // The table of a cup has the players in it.
        let lines: Vec<String> = ranking
            .iter()
            .filter(|_| self.cup_table.is_none())
            .enumerate()
            .map(|(i, (n, t))| format!("{}. {n}  {}", i + 1, t.as_deref().unwrap_or("--")))
            .collect();
        let v = screens::HotSeatResultValues { headline, ranking: lines.join("\n"), last: true };
        self.split_values = Some((v, avatar));
        self.show_split_result()
    }

    fn show_split_result(&mut self) -> bool {
        let (Some(d), Some((v, avatar))) = (self.data.as_ref(), &self.split_values) else { return false };
        let Some(mut s) = screens::split_result(&d.set, v, *avatar) else { return false };
        if self.mod_run.is_some() {
            screens::add_save_replay(&mut s);
        }
        self.show_race(s);
        if let Some(r) = self.race.as_mut() {
            r.kind = RaceKind::SplitResult;
        }
        true
    }

    /// The split screen setup page is shown (gamepad presses join there instead of steering the menu).
    pub fn split_setup_open(&self) -> bool {
        self.nav.current() == SPLIT_FRAME && self.race.is_none() && self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_none())
    }

    /// Connected gamepads (gilrs ids): a disconnected one frees its seat, a new one takes the first empty seat.
    pub fn split_sync_pads(&mut self, pads: &[usize], catalog: &Catalog) {
        if pads == self.split_pads.as_slice() {
            return;
        }
        for s in &mut self.split_seats {
            if matches!(s, Some(crate::split::Device::Pad(id)) if !pads.contains(id)) {
                *s = None;
            }
        }
        self.split_pads = pads.to_vec();
        for k in 0..self.split_seats.len() {
            let Some(n) = self.split_waiting.get(k).copied().flatten() else { continue };
            let Some(d) = crate::split::SavedDevice::Pad(n).device(pads) else { continue };
            if !self.split_seats.contains(&Some(d)) {
                crate::split::end_stand_in(&mut self.split_seats, k, d);
                self.split_waiting[k] = None;
            }
        }
        // Before the page is first opened the defaults are made from all pads (`screens::SPLIT_CARD`).
        if self.split_setup_open() {
            self.split_fill_pads();
            self.build(catalog);
        }
    }

    /// A button press of a gamepad that has no seat: it joins on the first empty seat. `true` if it joined.
    pub fn split_join(&mut self, pad: usize, catalog: &Catalog) -> bool {
        let d = crate::split::Device::Pad(pad);
        if self.split_seats.contains(&Some(d)) {
            return false;
        }
        let Some(k) = self.split_join_seat() else { return false };
        crate::split::end_stand_in(&mut self.split_seats, k, d);
        self.split_waiting[k] = None;
        self.sounds.push(UiSound::Valid);
        self.build(catalog);
        true
    }

    /// The seat a joining gamepad takes: the first that waits for one, with a profile and no device, or without a device.
    fn split_join_seat(&self) -> Option<usize> {
        if let Some(k) = self.split_waiting.iter().position(Option::is_some) {
            return Some(k);
        }
        let free = |k: &usize| self.split_seats[*k].is_none();
        (0..self.split_seats.len()).filter(free).find(|k| self.split_profiles.get(*k).is_some_and(Option::is_some)).or_else(|| (0..self.split_seats.len()).find(free))
    }

    /// Gamepads without a seat take the empty seats (seats with a profile first), in connection order. A seat waiting
    /// for its saved gamepad is kept for it.
    fn split_fill_pads(&mut self) {
        for &id in &self.split_pads.clone() {
            let d = crate::split::Device::Pad(id);
            if self.split_seats.contains(&Some(d)) {
                continue;
            }
            let open = (0..self.split_seats.len())
                .filter(|k| self.split_seats[*k].is_none() && self.split_waiting.get(*k).is_none_or(Option::is_none))
                .min_by_key(|k| self.split_profiles.get(*k).is_none_or(Option::is_none));
            match open {
                Some(k) => self.split_seats[k] = Some(d),
                None => break,
            }
        }
        crate::split::stand_in(&mut self.split_seats, &self.split_waiting, &self.split_pads);
    }

    /// The profiles of the split screen seats (a seat whose profile no longer exists counts as empty).
    fn split_rows(&self) -> Vec<Option<ProfileRow>> {
        self.split_profiles.iter().map(|s| s.as_ref().and_then(|name| self.profiles.iter().find(|r| r.name == *name).cloned())).collect()
    }

    fn open_split_setup(&mut self, catalog: &Catalog) {
        // First use: devices by default, and the first seat takes the profile in use (as on the hot seat page).
        if !self.split_restored && self.split_seats.iter().all(Option::is_none) {
            let n = self.split_seats.len().max(2);
            self.split_seats = crate::split::default_devices(n, &self.split_pads)
                .map(|d| d.into_iter().map(Some).collect())
                .unwrap_or_else(|_| vec![None; n]);
        }
        let active = self.profiles.get(self.profile_active).map(|r| Some(r.name.clone()));
        if let Some(a) = active
            && self.split_profiles.iter().all(Option::is_none)
        {
            self.split_profiles[0] = a;
        }
        self.split_fill_pads();
        self.nav.stack.push(SPLIT_FRAME.into());
        self.build(catalog);
    }

    fn split_setup(&self) -> crate::split::Setup {
        let (mode, extra) = self.split_play();
        let devices = self.split_seats.iter().flatten().copied().collect();
        let names = self.split_rows().into_iter().map(|r| r.map(|r| r.name).unwrap_or_default()).collect();
        crate::split::Setup { layout: self.split_layout, devices, names, mode, extra, stagger_ms: 0 }
    }

    fn split_screen(&mut self) -> Option<Screen> {
        let rows = self.split_rows();
        let icons: Vec<Option<usize>> = rows.iter().map(|r| r.as_ref().and_then(|r| self.seat_icon(&r.avatar))).collect();
        let d = self.data.as_ref()?;
        let tr = |m: &str| d.set.assets.catalog.tr(m).to_string();
        let map = crate::input::KeyMap::with_settings(crate::input::Layout::from_env(), &self.bindings);
        let labels: Vec<Option<(String, Option<String>)>> = rows
            .iter()
            .zip(&self.split_seats)
            .map(|(r, dev)| {
                let r = r.as_ref()?;
                let name = crate::profiles::coded_of(&r.name).unwrap_or_else(|| r.name.clone());
                let label = |dev| crate::split::device_label(dev, &crate::modes::keys::driving(dev, &map), &self.split_pads, &tr);
                Some((name, dev.map(label)))
            })
            .collect();
        let keys = |k: usize| self.split_seats.get(k).copied().flatten().is_some_and(|d| self.key_seat(d).is_some());
        let seats: Vec<Option<screens::SplitSeat>> = labels
            .iter()
            .zip(&icons)
            .enumerate()
            .map(|(k, (l, icon))| l.as_ref().map(|(n, dev)| screens::SplitSeat { name: n, avatar: *icon, device: dev.as_deref(), keys: keys(k) }))
            .collect();
        let fixed = self.split_seats.len() > 2;
        let layout = match (fixed, self.split_layout) {
            (true, _) => "Four views",
            (false, crate::split::Layout::SideBySide) => "Side by side",
            (false, crate::split::Layout::Stacked) => "Top and bottom",
        };
        let shown = |id: &str, value: String| match &self.split_typing {
            Some((f, t, _)) if f == id => format!("{t}_"),
            _ => value,
        };
        let mode = self.split_play().0;
        let limit = mode.time_limit_ms().map(|ms| shown("EntryTimeLimit", crate::split_mode::limit_text(ms)));
        let count = mode.count().map(|(label, n)| (label, shown("EntryRounds", n.to_string())));
        let count = count.as_ref().map(|(label, n)| (*label, n.as_str()));
        let own = self.split_track.is_some();
        let modes = self.split_extra();
        let extra = (own || !crate::experiment::choices(&self.addons).is_empty()).then(|| menu_modes::field_text(&modes, &tr));
        let note = menu_modes::mouse_note(&self.split_seats, &self.addons, &modes, &tr);
        let v = screens::SplitSettings { mode: mode.mode.title(), time_limit: limit.as_deref(), count, layout, layout_fixed: fixed, extra: extra.as_deref(), note: note.as_deref() };
        let mut s = screens::split_create(&d.set, &seats, &v)?;
        if own {
            for id in ["EnumGameMode", "EnumSplitExtra"] {
                s.runtime.clickable.remove(&format!("/{id}"));
                s.runtime.disabled.insert(id.into());
            }
        }
        Some(s)
    }

    /// Takes the typed text of a settings entry of the split screen setup page.
    fn commit_split_typing(&mut self) {
        match self.split_typing.take() {
            Some((f, text, _)) if f == "EntryTimeLimit" => self.split_mode.set_time_limit(&text),
            Some((_, text, _)) => self.split_mode.set_count(&text),
            None => {}
        }
    }

    fn paint_split_setup(&mut self) {
        if let Some(s) = self.split_screen() {
            self.show(s);
        }
    }

    /// Replay controls over the scene (`None` closes them). They do not replace an open pause
    /// menu or result; `false` while the menus are not loaded.
    pub fn set_viewer(&mut self, v: Option<&screens::ReplayViewValues>) -> bool {
        let open = self.race.as_ref().map(|r| r.kind);
        let Some(v) = v else {
            if open == Some(RaceKind::Viewer) {
                self.race = None;
                self.dirty = true;
            }
            return false;
        };
        match open {
            Some(RaceKind::Viewer) => {
                let r = self.race.as_mut().expect("open");
                let before = (r.screen.runtime.texts.clone(), r.screen.runtime.disabled.clone());
                r.screen.set_replay_view(v);
                if before != (r.screen.runtime.texts.clone(), r.screen.runtime.disabled.clone()) {
                    let off = &r.screen.runtime.disabled;
                    for t in &mut r.state.targets {
                        t.enabled = !off.contains(&t.id) && !off.contains(&t.button);
                    }
                    self.dirty = true;
                }
                true
            }
            Some(_) => false,
            None => {
                let Some(s) = self.data.as_ref().and_then(|d| screens::replay_viewer(&d.set, v)) else { return false };
                let mut state = MenuState::with_runtime(&s.root, &s.runtime);
                if self.takes_pointer() {
                    state.handle(self.viewport(), Input::PointerMove(self.cursor));
                }
                self.race = Some(RaceDialog { screen: s, state, kind: RaceKind::Viewer });
                self.dirty = true;
                true
            }
        }
    }

    fn race_event(&mut self, ev: Event) -> Vec<Request> {
        match (self.race.as_ref().map(|r| r.kind), &ev) {
            (Some(RaceKind::Opponents), _) => return self.opponents_event(&ev),
            (Some(RaceKind::SaveAs), _) => return self.save_as_event(&ev),
            (Some(RaceKind::SendScore), _) => return self.send_score_event(&ev),
            (Some(RaceKind::Reward), _) => return self.reward_event(&ev),
            (Some(RaceKind::Menu), Event::Activated(id)) if id == "ButtonSelectOpponents" => {
                self.open_race_opponents();
                return Vec::new();
            }
            // Controls of the system overlay ([`Self::refresh_race_bar`]).
            (Some(RaceKind::Menu | RaceKind::NetMenu), Event::Activated(id)) if id == "SliderSoundVolume" || id == "SliderMusicVolume" => {
                let id = id.clone();
                return self.slider_fraction(&id).map(|f| self.slider_set(&id, f)).unwrap_or_default();
            }
            (Some(RaceKind::Menu | RaceKind::NetMenu), Event::Activated(id)) if id == "ButtonWindowed" => return vec![Request::ToggleFullscreen],
            (Some(RaceKind::Menu | RaceKind::NetMenu), Event::Activated(id)) if id == "ButtonStereoscopy" => return self.toggle_stereo(),
            (Some(k), _) if k.is_net() => return self.net_race_event(&ev).unwrap_or_default(),
            (Some(RaceKind::HotSeatMenu), _) => {
                let answer = match &ev {
                    Event::Activated(id) if id == "ButtonGiveUp" => Request::HotSeatGiveUp,
                    Event::Activated(id) if id == "ButtonQuit" => Request::LeaveRace,
                    Event::Activated(id) if id != "ButtonResume" => return Vec::new(),
                    _ => Request::Resume,
                };
                self.close_race_menu();
                return vec![answer];
            }
            (Some(RaceKind::HotSeatResult), Event::Activated(id)) => {
                let answer = match id.as_str() {
                    "ButtonRevenge" => Request::HotSeatRevenge,
                    "ButtonNext" => Request::HotSeatNext,
                    "ButtonQuit" => Request::SplitBackToMenu,
                    _ => return Vec::new(),
                };
                self.close_race_menu();
                return vec![answer];
            }
            (Some(RaceKind::HotSeatResult), Event::Back) => return Vec::new(),
            (Some(RaceKind::HotSeatMessage), _) => {
                if matches!(&ev, Event::Activated(id) if id != "ButtonOk") {
                    return Vec::new();
                }
                self.close_race_menu();
                return vec![Request::HotSeatConfirm];
            }
            (Some(RaceKind::SplitResult), Event::Activated(id)) if id == "ButtonReplay" => {
                self.open_save_as();
                return Vec::new();
            }
            (Some(RaceKind::SplitResult), Event::Activated(id)) => {
                let answer = match id.as_str() {
                    "ButtonRevenge" => Request::HotSeatRevenge,
                    "ButtonNext" => Request::SplitChangeTrack,
                    "ButtonQuit" => Request::SplitBackToMenu,
                    _ => return Vec::new(),
                };
                self.close_race_menu();
                return vec![answer];
            }
            (Some(RaceKind::SplitResult), Event::Back) => return Vec::new(),
            _ => {}
        }
        if self.race.as_ref().is_some_and(|r| r.kind == RaceKind::Viewer) {
            return match &ev {
                Event::Activated(id) => match id.as_str() {
                    "ButtonRewind" => vec![Request::Restart],
                    "ButtonPause" => vec![Request::ReplayPause],
                    "ButtonPlay" => vec![Request::ReplayPlay],
                    "ButtonRetry" => vec![Request::ReplayCamera],
                    "ButtonQuit" => {
                        self.close_race_menu();
                        vec![Request::LeaveRace]
                    }
                    _ => Vec::new(),
                },
                Event::Back => vec![Request::Pause],
            };
        }
        if self.finish_open() {
            let answer = match &ev {
                Event::Activated(id) if id == "ButtonRetry" => Request::Restart,
                Event::Activated(id) if id == "ButtonQuit" || id == "ButtonEdit" => Request::LeaveRace,
                Event::Back if self.for_editor => Request::LeaveRace,
                // The replay controls drive the run shown behind the result, which stays open.
                Event::Activated(id) if id == "ButtonRewind" => return vec![Request::WatchRun],
                Event::Activated(id) if id == "ButtonPause" => return vec![Request::ReplayPause],
                Event::Activated(id) if id == "ButtonPlay" => return vec![Request::ReplayPlay],
                Event::Activated(id) if id == "ButtonReplay" => {
                    self.open_save_as();
                    return Vec::new();
                }
                Event::Activated(id) if id == "ButtonSendScore" && self.campaign_race.is_some() => {
                    let Some(next) = self.next_in_campaign() else { return Vec::new() };
                    self.sounds.push(UiSound::StartChallenge);
                    Request::PlayCampaign(next)
                }
                Event::Activated(id) if id == "ButtonSendScore" => {
                    self.open_send_score();
                    return Vec::new();
                }
                _ => return Vec::new(),
            };
            self.close_race_menu();
            return vec![answer];
        }
        if self.race.as_ref().is_some_and(|r| r.kind == RaceKind::Input) {
            match &ev {
                Event::Activated(id) if SLIDERS.contains(&id.as_str()) => {
                    if let Some(f) = self.slider_fraction(id) {
                        return self.slider_set(id, f);
                    }
                }
                // Settings are global here, so "apply to all" has nothing left to copy to.
                Event::Activated(id) if id == "ButtonApplyAll" => {}
                Event::Activated(id) if id == "ButtonQuit" => {
                    self.back_to_race_menu();
                }
                Event::Back => {
                    self.back_to_race_menu();
                }
                _ => {}
            }
            return Vec::new();
        }
        if self.race.as_ref().is_some_and(|r| r.kind == RaceKind::Stereo) {
            // The dialog has no stereo mode behind it: the buttons and sliders only keep their state; `ButtonQuit`
            // and Escape go back to the race menu.
            match &ev {
                Event::Activated(id) if STEREO_SLIDERS.iter().any(|(s, _)| s == id) => {
                    if let Some(f) = self.slider_fraction(id) {
                        return self.slider_set(id, f);
                    }
                }
                Event::Activated(id) if id == "ButtonEnable" || id == "ButtonDisable" => {
                    self.stereo.on = id == "ButtonEnable";
                    self.open_stereoscopy();
                }
                Event::Activated(id) if id == "ButtonDefaultValues" => {
                    self.stereo = screens::StereoValues { on: self.stereo.on, sliders: screens::StereoValues::DEFAULT_SLIDERS };
                    self.open_stereoscopy();
                }
                Event::Back => {
                    self.back_to_race_menu();
                }
                Event::Activated(id) if id == "ButtonQuit" => {
                    self.back_to_race_menu();
                }
                _ => {}
            }
            return Vec::new();
        }
        let id = match &ev {
            Event::Activated(id) => id.as_str(),
            Event::Back => "ButtonResume",
        };
        if id == "ButtonStereoscopySettings" {
            self.open_stereoscopy();
            return Vec::new();
        }
        if id == "ButtonInputSettings" {
            self.open_input_settings();
            return Vec::new();
        }
        // The original leaves the race at once: its race menu frame carries no confirmation.
        let answer = match id {
            "ButtonResume" => Request::Resume,
            "ButtonOfficial" => Request::Restart,
            // The menu stays open.
            screens::TRIES_BUTTON => return vec![Request::SaveTries],
            "ButtonQuit" => Request::LeaveRace,
            _ => return Vec::new(),
        };
        self.close_race_menu();
        vec![answer]
    }

    /// Merges the data taken over from an original profile into the menu's profile; the returned
    /// `Request::Profile` makes the app store it.
    pub fn apply_seed(&mut self, seed: crate::profiles::OriginalSeed) -> Vec<Request> {
        seed.apply_advanced(&mut self.profile);
        let p = &mut self.profile;
        p.nickname = seed.coded.unwrap_or(seed.name);
        if !seed.avatar.is_empty() {
            p.avatar = seed.avatar;
        }
        if !seed.horn.is_empty() {
            p.horn = seed.horn;
        }
        for (folder, skin) in seed.skins {
            p.skins.entry(folder).or_insert(skin);
        }
        vec![Request::Profile(p.clone())]
    }

    /// Runs the next step of `--menu-script` (one per frame).
    pub fn step_script(&mut self, catalog: &Catalog, racing: bool) -> Vec<Request> {
        // The profile took over the original's data on this first start: the app's copy gets it once.
        // `main.rs` may call [`Self::apply_seed`] itself right after `OfflineProfiles::open`; then nothing is left here.
        if let Some(seed) = crate::profiles::take_seeded() {
            return self.apply_seed(seed);
        }
        if racing
            && let Some((verb @ ("point" | "click"), at)) = self.script.front().and_then(|s| s.split_once(':'))
        {
            let at = at.split_once('/').and_then(|(x, y)| Some([x.parse().ok()?, y.parse().ok()?]));
            let click = verb == "click";
            self.script.pop_front();
            return at.map(|p| Request::Pointer(p, click)).into_iter().collect();
        }
        if self.screen.is_none() && self.race.is_none() {
            // A direct race start has no menu page: only race-level steps run there.
            if racing {
                match self.script.front().map(String::as_str) {
                    Some("pause") => {
                        self.script.pop_front();
                        return vec![Request::Pause];
                    }
                    Some("item") => {
                        self.script.pop_front();
                        return vec![Request::Item];
                    }
                    Some("wait" | "") => {
                        self.script.pop_front();
                    }
                    Some(s) if s.starts_with("wait:") => {
                        let n = s[5..].parse::<usize>().unwrap_or(1);
                        self.script.pop_front();
                        for _ in 1..n {
                            self.script.push_front("wait".into());
                        }
                    }
                    Some(s) if s.starts_with("shot:") => {
                        let file = PathBuf::from(&s[5..]);
                        self.script.pop_front();
                        return vec![Request::Shot(file)];
                    }
                    _ => {}
                }
            }
            return Vec::new();
        }
        let Some(step) = self.script.pop_front() else { return Vec::new() };
        let key = |k| Input::Key(k);
        let input = match step.split_once(':') {
            Some(("type", text)) => {
                self.type_text(text);
                return Vec::new();
            }
            Some(("shot", file)) => return vec![Request::Shot(PathBuf::from(file))],
            // A page by its frame, also one that otherwise needs a server.
            Some(("page", frame)) => {
                self.nav.stack.push(frame.into());
                self.build(catalog);
                return Vec::new();
            }
            Some(("crawl", file)) => return self.crawl(Path::new(file), catalog),
            Some(("wait", n)) => {
                for _ in 1..n.parse::<usize>().unwrap_or(1) {
                    self.script.push_front("wait".into());
                }
                return Vec::new();
            }
            Some((verb @ ("go" | "focus"), id)) => {
                if !self.active_state().focus_id(id) {
                    let st = self.race.as_ref().map_or(&self.state, |r| &r.state);
                    let ids: Vec<&str> = st.targets.iter().map(|t| t.id.as_str()).collect();
                    eprintln!("Menu script: '{id}' missing on {} (targets: {})", self.nav.current(), ids.join(", "));
                    self.script_failed = true;
                    self.script.clear();
                    return Vec::new();
                }
                self.dirty = true;
                self.note_focus();
                if verb == "focus" {
                    return Vec::new();
                }
                key(Key::Activate)
            }
            _ => match step.as_str() {
                "up" => key(Key::Up),
                "down" => key(Key::Down),
                "left" => key(Key::Left),
                "right" => key(Key::Right),
                "activate" | "enter" => key(Key::Activate),
                "back" | "esc" => key(Key::Back),
                "pause" => return vec![Request::Pause],
                "item" => return vec![Request::Item],
                "confirm" => return self.confirm_text(catalog),
                "backspace" => {
                    self.backspace();
                    return Vec::new();
                }
                "wait" | "" => return Vec::new(),
                "slash" => {
                    self.search_slash();
                    return Vec::new();
                }
                // Takes window pointer events from here on: for tests that post mouse messages to this window.
                "pointer" => {
                    self.scripted = false;
                    return Vec::new();
                }
                other => {
                    eprintln!("Menu script: unknown step '{other}' (item in a race, up, down, left, right, activate, back, wait, wait:<n>, pause, confirm, backspace, slash, pointer, type:<text>, shot:<file>, page:<frame>, go:<id>, focus:<id>)");
                    self.script_failed = true;
                    self.script.clear();
                    return Vec::new();
                }
            },
        };
        self.input(input, catalog)
    }

    /// The video dialog over the replay page: from the stored page, so typing repaints without a catalog.
    fn paint_video_dialog(&mut self) {
        let p = self.video;
        let v = screens::VideoValues {
            width: p.width,
            height: p.height,
            fps: p.fps,
            audio: p.audio,
            hq: p.hq,
            samples: p.samples,
            motion_blur: p.motion_blur,
            typing: self.video_typing.clone().map(|(f, t, _)| (f, t)),
            extra: Some(video_extra(&self.video_prefs, self.video_codecs.is_none(), crate::pack_video().is_some())),
        };
        if let (Some(d), Some(mut s)) = (self.data.as_ref(), self.video_base.clone())
            && screens::video_dialog(&mut s, &d.set, &v)
        {
            self.show(s);
        }
    }

    /// Takes the typed text of a video entry into the parameters.
    fn commit_video_typing(&mut self) {
        if let Some((field, text, _)) = self.video_typing.take()
            && let Ok(v) = text.parse::<u32>()
        {
            self.video.set_entry(&field, v);
        }
    }

    fn video_control(&mut self, base: &str, catalog: &Catalog) -> Vec<Request> {
        self.commit_video_typing();
        match base {
            "EntryResX" | "EntryResY" | "EntryFps" => {
                self.video_typing = Some((base.to_string(), self.video.entry(base).to_string(), true));
            }
            "ButtonOk" | "ButtonCancel" => {
                self.video_dialog = false;
                self.video_base = None;
                let pick = self.replay_pick.take();
                self.build(catalog);
                if let Some(r) = pick
                    && base == "ButtonOk"
                {
                    let secs = r.time_ms.map_or(60.0, |t| t as f32 / 1000.0 + 1.0);
                    return vec![Request::ShootVideo { replay: r.path, params: self.video, prefs: self.video_prefs.clone(), secs }];
                }
                return Vec::new();
            }
            _ => video::press(base, &mut self.video, &mut self.video_prefs, self.video_codecs.as_deref().unwrap_or_default()),
        }
        self.paint_video_dialog();
        Vec::new()
    }

    /// The running export's state: `Some(progress)` shows the wait dialog, `None` returns to the replay page
    /// (`aborted`: with the message of the original).
    pub fn video_progress(&mut self, progress: Option<f32>, aborted: bool, catalog: &Catalog) {
        let Some(p) = progress else {
            self.video_wait = None;
            self.build(catalog);
            if aborted
                && let Some(s) = self.data.as_ref().and_then(|d| screens::message(&d.set, "Videoshoot aborted"))
            {
                self.video_message = true;
                self.show(s);
            }
            return;
        };
        if self.video_wait.is_none() {
            self.build(catalog);
            self.video_base = self.screen.clone();
            if let Some(b) = self.video_base.as_mut() {
                for id in ["FrameReplays", "FrameNavButtons", "CardOk"] {
                    b.runtime.hide(id);
                }
            }
        }
        self.video_wait = Some(p);
        if let (Some(d), Some(base)) = (self.data.as_ref(), self.video_base.clone())
            && let Some(s) = screens::wait_message(Some(base), &d.set, "Shoot the video to an avi file:", Some(p), true)
        {
            self.show(s);
        }
    }

    fn note_focus(&mut self) {
        if let Some(i) = self.state.focused().and_then(|t| t.id.strip_prefix("GridReplays#")).and_then(|i| i.parse().ok()) {
            self.replay_focus = Some(i);
        }
    }

    fn on_event(&mut self, ev: Event, catalog: &Catalog) -> Vec<Request> {
        if let Some(r) = self.net_event(&ev, catalog) {
            return r;
        }
        let modal = self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some());
        let frame = self.nav.current().to_string();
        if ev == Event::Back && self.hotseat_typing.take().is_some() {
            self.paint_hotseat_setup();
            return Vec::new();
        }
        self.commit_hotseat_typing();
        if modal && ev == Event::Back && self.video_typing.is_some() {
            self.video_typing = None;
            self.paint_video_dialog();
            return Vec::new();
        }
        if ev == Event::Back && self.split_typing.take().is_some() {
            self.paint_split_setup();
            return Vec::new();
        }
        self.commit_split_typing();
        if modal && ev == Event::Back && self.video_wait.is_some() {
            return vec![Request::AbortVideo];
        }
        if modal && ev == Event::Back && self.video_message {
            self.video_message = false;
            self.build(catalog);
            return Vec::new();
        }
        if modal && ev == Event::Back && self.picker.is_some() {
            self.picker_back(catalog);
            return Vec::new();
        }
        if modal && ev == Event::Back && self.display_base.is_some() {
            self.close_display_page();
            return Vec::new();
        }
        if modal && ev == Event::Back && self.startup_choice {
            // No page to fall back to: the list stays (Back in its sub-dialogs returns to it).
            match self.profile_dialog {
                Some(ProfileDialog::Remove(_, page)) => self.profile_choose(page),
                Some(ProfileDialog::Entry { .. }) => self.profile_choose(0),
                _ => {}
            }
            return Vec::new();
        }
        if modal && ev == Event::Back && self.key_capture.is_some() {
            self.build(catalog);
            return Vec::new();
        }
        // The inputs page is its dialog: Back leaves the page instead of closing the dialog.
        if modal && ev == Event::Back && frame != "FrameConfigureInputs" {
            self.build(catalog);
            return Vec::new();
        }
        let back = ev == Event::Back || ev == Event::Activated("CardBack".into());
        if back && frame == "FrameSoloCampaign" && self.modes_open {
            self.modes_open = false;
            self.build(catalog);
            return Vec::new();
        }
        if back && frame == menu_cup::NEXT_FRAME && self.ask_end_of_cup() {
            return Vec::new();
        }
        if back && frame == "FrameViewReplay2" && self.replay_dir.is_some() {
            self.replay_dir = self.replay_up.clone();
            self.replay_page = 0;
            self.replay_focus = None;
            self.replay_sel.clear();
            self.build(catalog);
            return Vec::new();
        }
        // In the hot seat mode the card leads back to the series (analysis of the original executable).
        // So does the card of a choice for a cup; Escape goes up there.
        let leaves = self.hotseat_pick || self.cup_pick().is_some() && ev != Event::Back;
        if back && frame == "FramePlayChallenge2" && self.browse_dir.is_some() && !leaves {
            self.browse_dir = self.browse_up.clone();
            self.browse_page = 0;
            self.browse_focus = None;
            self.build(catalog);
            return Vec::new();
        }
        match self.nav.apply(&ev) {
            Some(a) => self.on_action(a, catalog),
            None => Vec::new(),
        }
    }

    fn on_action(&mut self, action: MenuAction, catalog: &Catalog) -> Vec<Request> {
        match action {
            MenuAction::Opened(f) => match f.as_str() {
                "FrameSoloCampaign" => {
                    self.forget_own_campaigns();
                    self.build(catalog);
                }
                "FramePlayChallenge2" => {
                    // "Load track" opens `Challenges\My Challenges\` directly (reference `editor-challenge-auswahl`, header path).
                    self.browse_dir = if self.browse_edit && !self.anonymous {
                        tmf_paths::tracks_dirs_for(self.packs_dir.as_deref()).into_iter().map(|d| d.join("Challenges").join("My Challenges")).find(|d| d.is_dir())
                    } else {
                        None
                    };
                    self.browse_flat = false;
                    self.browse_page = 0;
                    self.browse_focus = None;
                    self.build(catalog);
                }
                "FrameVehicleProfile" => {
                    // The original clears the selected vehicle, so
                    // the first card (American) is taken on both ways in (profile and painter).
                    // Back from the painter is no `Opened`, so the painted vehicle stays.
                    self.vehicle = 0;
                    self.skin_page = 0;
                    self.build(catalog);
                }
                "FrameViewReplay2" => {
                    self.replay_dir = None;
                    self.replay_flat = false;
                    self.replay_page = 0;
                    self.replay_sel.clear();
                    self.build(catalog);
                }
                _ => self.build(catalog),
            },
            MenuAction::Closed(f) => {
                // Back from a United solo page returns to the game modes it came from.
                if f == "FrameSoloCampaign" && self.solo_mode.take().is_some() {
                    self.modes_open = true;
                }
                self.build(catalog);
            }
            MenuAction::SelectCampaign(i) => {
                let i = self.campaign_page * screens::CAMPAIGN_PAGE + i;
                self.campaign = i;
                self.group = 0;
                self.group_open = false;
                self.solo_sel = None;
                self.solo_page = 0;
                self.solo_mode = None;
                let united = self.data.as_ref().is_some_and(|d| {
                    let root = tmf_paths::resolve_ci(&d.game, "GameData/Tracks/Campaigns").unwrap_or_else(|| d.game.join("GameData").join("Tracks").join("Campaigns"));
                    self.campaign_choices(&root).get(i).is_some_and(|c| c.file.is_none() && c.folder == "United")
                });
                if united && !self.split_pick {
                    // The solo page of United follows the game mode: the modes take the campaign list's place first.
                    self.nav.stack.pop();
                    self.modes_open = true;
                }
                self.build(catalog);
            }
            MenuAction::SelectGroup(g) => {
                self.group = g;
                self.group_open = true;
                self.solo_sel = None;
                self.solo_page = 0;
                self.build(catalog);
            }
            MenuAction::StartTrack(i) => {
                if i < self.solo_paths.len() && self.solo_sel != Some(i) {
                    self.solo_select(i);
                } else if let Some(p) = self.solo_paths.get(i).cloned() {
                    if self.split_pick {
                        self.raced = true;
                        self.sounds.push(UiSound::StartChallenge);
                        return vec![Request::SplitScreen { path: p, setup: self.split_setup() }];
                    }
                    return self.start_track(p, catalog);
                }
            }
            MenuAction::Quit => {
                let ask = self.data.as_ref().and_then(|d| screens::ask_yes_no(&d.set, "Are you sure you want to quit?"));
                match (self.screen.clone(), ask) {
                    (Some(mut s), Some(ask)) => {
                        s.overlay_screen(ask);
                        self.show(s);
                        self.asking_quit = true;
                        self.sounds.push(UiSound::DialogShown);
                    }
                    _ => return vec![Request::Quit],
                }
            }
            // The original asks for a master server login first (`CGameMasterServer`); OpenTMF servers need none.
            MenuAction::Online => self.net_open_online(catalog),
            MenuAction::Explorer => {
                self.probe_unbound = true;
                eprintln!("Menu: online and explorer do not exist in the client yet")
            }
            MenuAction::Control { frame, id } => return self.control(&frame, &id, catalog),
        }
        Vec::new()
    }

    /// Skin zips of a vehicle folder: the game's, then (not in anonymous runs) the player's.
    fn skin_files(&self, folder: &str) -> Vec<String> {
        self.skin_paths(folder).into_iter().map(|(n, _)| n).collect()
    }

    /// Entries and paths of [`Self::skin_files`]: the vehicle's own skins, then those of `CarCommon` (valid for every
    /// vehicle; the original's position in the list is not evidenced, draft). An entry is the file name, or
    /// `CarCommon\<file>` for common skins ([`crate::profiles::skin_rel`]).
    fn skin_paths(&self, folder: &str) -> Vec<(String, PathBuf)> {
        let mut out = self.skin_dir_files(folder, "");
        if !folder.eq_ignore_ascii_case(crate::profiles::COMMON_SKIN_FOLDER) {
            out.extend(self.skin_dir_files(crate::profiles::COMMON_SKIN_FOLDER, &format!("{}\\", crate::profiles::COMMON_SKIN_FOLDER)));
        }
        out
    }

    /// The zips of one folder below `Skins\Vehicles`, sorted; entries get `prefix`.
    fn skin_dir_files(&self, folder: &str, prefix: &str) -> Vec<(String, PathBuf)> {
        let Some(d) = self.data.as_ref() else { return Vec::new() };
        let mut roots = vec![tmf_paths::child_ci(&d.game, "GameData")];
        if !self.anonymous {
            roots.extend(tmf_paths::user_dirs_for(self.packs_dir.as_deref()));
        }
        let mut out: Vec<(String, PathBuf)> = Vec::new();
        let mut dirs: Vec<PathBuf> = roots
            .into_iter()
            .map(|root| ["Skins", "Vehicles", folder].iter().fold(root, |p, c| tmf_paths::child_ci(&p, c)))
            .collect();
        // Skins saved by our car painter (`tmf_skin::own_skins_root`); an explicit data folder shows them in
        // automated runs too.
        if !self.anonymous || std::env::var_os("TMF_DATA_DIR").is_some() {
            dirs.extend(tmf_skin::own_skins_root().map(|r| r.join(folder)));
        }
        for dir in dirs {
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            for e in rd.flatten() {
                let name = format!("{prefix}{}", e.file_name().to_string_lossy());
                if name.to_ascii_lowercase().ends_with(".zip") && !out.iter().any(|(o, _)| o.eq_ignore_ascii_case(&name)) {
                    out.push((name, e.path()));
                }
            }
        }
        out.sort_by_key(|(n, _)| n.to_ascii_lowercase());
        out
    }

    /// The vehicle's collector icon as a menu texture, decoded once.
    fn vehicle_icon(&mut self, vehicle: usize) -> Option<usize> {
        if let Some(&i) = self.vehicle_icons.get(&vehicle) {
            return i;
        }
        let d = self.data.as_mut()?;
        let i = crate::vehicle_icon::icon(&tmf_paths::child_ci(&d.game, "GameData"), vehicle).map(|img| d.set.add_texture(img));
        self.vehicle_icons.insert(vehicle, i);
        i
    }

    /// The skin's `Icon.dds` as a menu texture, decoded once per zip.
    fn skin_icon(&mut self, zip: &std::path::Path) -> Option<usize> {
        if let Some(&i) = self.skin_icons.get(zip) {
            return i;
        }
        let img = ["Icon.dds", "icon.dds"]
            .iter()
            .find_map(|n| tmf_lightmap::locate::read_zip_entry(zip, n).ok())
            .and_then(|b| tmf_menu::texture::decode_rgba(&b));
        let i = match (img, self.data.as_mut()) {
            (Some(img), Some(d)) => Some(d.set.add_texture(img)),
            _ => None,
        };
        self.skin_icons.insert(zip.to_path_buf(), i);
        i
    }

    /// Garage (`FrameVehicleProfile`): the vehicles and the skins of the shown one; the chosen
    /// skin is the profile's.
    fn vehicles_screen(&mut self) -> Option<Screen> {
        let folder = VEHICLES[self.vehicle.min(VEHICLES.len() - 1)];
        let files = self.skin_paths(folder);
        let pages = files.len().div_ceil(SKIN_PAGE).max(1);
        self.skin_page = self.skin_page.min(pages - 1);
        let shown: Vec<&(String, PathBuf)> = files.iter().skip(self.skin_page * SKIN_PAGE).take(SKIN_PAGE).collect();
        let names: Vec<&str> = shown.iter().map(|(f, _)| crate::profiles::skin_title(f)).collect();
        let icons: Vec<Option<usize>> = shown.iter().map(|(_, p)| self.skin_icon(p)).collect();
        let vehicle_icons: Vec<Option<usize>> = (0..VEHICLES.len()).map(|v| self.vehicle_icon(v)).collect();
        // A vehicle without a skin takes the first one of the list.
        let chosen_skins = if self.paint_editor { &self.paint_skins } else { &self.profile.skins };
        let current = chosen_skins.get(folder).map(String::as_str).or_else(|| files.first().map(|(f, _)| f.as_str()));
        let chosen = shown.iter().position(|(f, _)| current.is_some_and(|c| c.eq_ignore_ascii_case(f)));
        self.garage_zip = current.and_then(|c| files.iter().find(|(f, _)| c.eq_ignore_ascii_case(f))).map(|(_, p)| p.clone());
        let d = self.data.as_ref()?;
        let page = (self.skin_page as u32 + 1, pages as u32);
        screens::vehicles_with(&d.set, &VEHICLES, self.vehicle, &vehicle_icons, &names, &icons, chosen, page, self.paint_editor)
    }

    /// Game files below `GameData\<dir>` with the extension, as game paths (`Skins\Horns\hornA1.wav`), sorted.
    fn game_files(&self, dirs: &[&str], ext: &str) -> Vec<String> {
        let Some(d) = self.data.as_ref() else { return Vec::new() };
        let mut out = Vec::new();
        for rel in dirs {
            let dir = rel.split('\\').fold(tmf_paths::child_ci(&d.game, "GameData"), |p, c| tmf_paths::child_ci(&p, c));
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            let mut names: Vec<String> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.to_ascii_lowercase().ends_with(ext))
                .collect();
            names.sort_by_key(|n| n.to_ascii_lowercase());
            out.extend(names.into_iter().map(|n| format!("{rel}\\{n}")));
        }
        out
    }

    fn avatar_files(&self) -> Vec<String> {
        self.game_files(&["Skins\\Avatars\\Smileys", "Skins\\Avatars\\Flags"], ".dds")
    }

    fn horn_files(&self) -> Vec<String> {
        self.game_files(&["Skins\\Horns"], ".wav")
    }

    /// An avatar picture (game path) as a menu texture, decoded once.
    fn avatar_icon(&mut self, rel: &str) -> Option<usize> {
        if rel.is_empty() {
            return None;
        }
        if let Some(&i) = self.avatar_icons.get(rel) {
            return i;
        }
        let d = self.data.as_mut()?;
        let path = tmf_editor_app::tags::avatar_file(&d.game, rel)?;
        let i = std::fs::read(path).ok().and_then(|b| tmf_menu::texture::decode_rgba(&b)).map(|img| d.set.add_texture(img));
        self.avatar_icons.insert(rel.to_string(), i);
        i
    }

    /// The picture of a player of a local match. A profile without one gets what the original stores in a new
    /// profile (analysis of the original executable).
    fn seat_icon(&mut self, avatar: &str) -> Option<usize> {
        let default = if self.entitlement.united() { "Skins\\Avatars\\Smileys\\Smiley01.dds" } else { "Skins\\Avatars\\Flags\\other.dds" };
        self.avatar_icon(avatar).or_else(|| self.avatar_icon(default))
    }

    fn file_stem(rel: &str) -> &str {
        let name = rel.rsplit('\\').next().unwrap_or(rel);
        name.split('.').next().unwrap_or(name)
    }

    /// Profile page from our settings: nickname, horn, avatar; no account data (offline).
    fn profile_screen(&mut self) -> Option<Screen> {
        let p = &self.profile;
        let data = screens::ProfileData {
            nickname: if self.anonymous { "Player 1".into() } else { p.nickname.clone() },
            horn: if p.horn.is_empty() { "(default horns)".into() } else { Self::file_stem(&p.horn).to_string() },
            zone: "World".into(),
            // From the original profile's header (`GetLoginOrNickName`); shown only, never stored.
            login: if self.anonymous { String::new() } else { self.accounts.get(&tmf_ui::colorcode::strip(&p.nickname).to_ascii_lowercase()).cloned().unwrap_or_default() },
            ..Default::default()
        };
        let avatar = p.avatar.clone();
        let icon = self.avatar_icon(&avatar);
        let d = self.data.as_ref()?;
        let mut s = screens::profile(&d.set, &data)?;
        s.runtime.clickable.insert("/EntryNickName".into());
        // Drawn blue in the original (state 0 of `TextValueSmall`: an enabled entry); chooses the horn like the button beside it.
        s.runtime.clickable.insert("/EntryHorn".into());
        if let Some(i) = icon {
            s.runtime.images.insert("/IconPlayerAvatar".into(), i);
        }
        Some(s)
    }

    /// A track was chosen: asks for opponent ghosts first when the profile wants that and the track
    /// has any, else the race starts without ghosts.
    /// Starts a track; with an add-on that works alone the player picks its mode first, unless the track brings its own.
    fn start_track(&mut self, path: PathBuf, catalog: &Catalog) -> Vec<Request> {
        if let Some(race) = self.own_campaigns.iter().flatten().find_map(|c| crate::campaigns::Race::of(c, &path)).filter(|r| self.shows_campaign(&r.campaign)) {
            return self.start_campaign_track(race, catalog);
        }
        let ask = crate::experiment::asks_alone(&self.addons)
            && track_mode(&path) != "Puzzle"
            && self.entitlement.allows_mode(&track_mode(&path))
            && !crate::course::brings_modes(&path);
        if ask && self.open_picker(menu_modes::Purpose::Solo(path.clone()), catalog) {
            return Vec::new();
        }
        if crate::course::is_for_two(&path) && self.show_two_question(catalog) {
            self.asking_mode = Some(path);
            return Vec::new();
        }
        self.start_track_now(path, catalog)
    }

    /// A co-op track driven alone, where all gates are open.
    fn show_two_question(&mut self, catalog: &Catalog) -> bool {
        self.build(catalog);
        let dialog = self.data.as_ref().and_then(|d| screens::two_question(&d.set));
        let (Some(mut s), Some(d)) = (self.screen.clone(), dialog) else { return false };
        s.overlay_screen(d);
        self.show(s);
        self.sounds.push(UiSound::DialogShown);
        true
    }

    fn show_race_only_note(&mut self) {
        let text = self.data.as_ref().map(|d| d.set.assets.catalog.tr(tmf_account::msgid::NATIONS_RACE_ONLY).to_string());
        let note = text.zip(self.data.as_ref()).and_then(|(t, d)| screens::message(&d.set, &t));
        if let (Some(mut s), Some(note)) = (self.screen.clone(), note) {
            s.overlay_screen(note);
            self.show(s);
            self.sounds.push(UiSound::DialogShown);
        }
    }

    fn start_track_now(&mut self, path: PathBuf, catalog: &Catalog) -> Vec<Request> {
        // Without United only race tracks start (`ChallengeMainLoop`).
        if !self.entitlement.allows_mode(&track_mode(&path)) {
            self.show_race_only_note();
            return Vec::new();
        }
        // A puzzle opens the puzzle editor, not the race: the solo card sets challenge type 1
        // (analysis of the original executable) and `GetEditorTypeFromChallengeType` maps it to
        // editor type 3, `CTrackManiaEditorPuzzle`.
        if track_mode(&path) == "Puzzle" {
            self.ask_after_load = None;
            self.active_ghosts.clear();
            self.sounds.push(UiSound::StartChallenge);
            return vec![Request::Editor(EditorStart::Puzzle(path))];
        }
        // `TMF_ASK_OPPONENTS=1` forces the quick choice (scripted layout checks; automated runs use default settings).
        // The original asks after loading, over the race (`ChallengeMainLoop` calls `DialogQuickChooseGhostOpponents`
        // when "Ask for opponents" is on and all four medal ghosts exist); the question is opened by `set_race_track`.
        self.ask_after_load = None;
        // Opponents chosen from the list earlier come back without a question (`HasCustomGhostsSelected`).
        let saved: Vec<GhostSource> = self
            .profile
            .chosen_opponents
            .get(&track_key(&path))
            .into_iter()
            .flatten()
            .map(|k| GhostSource::from_saved(k))
            .filter(|s| s.path.is_file())
            .collect();
        if !saved.is_empty() {
            self.raced = true;
            self.sounds.push(UiSound::StartChallenge);
            self.active_ghosts = saved.clone();
            return vec![Request::PlayGhosts(path, saved)];
        }
        self.active_ghosts.clear();
        if self.profile.solo_opponents || std::env::var_os("TMF_ASK_OPPONENTS").is_some() {
            let opponents = Opponents::collect(catalog.replays_for(&path));
            if opponents.medals.iter().all(|m| *m) {
                self.ask_after_load = Some(path.clone());
            }
        }
        self.raced = true;
        self.sounds.push(UiSound::StartChallenge);
        vec![Request::Play(path)]
    }

    /// The profiles of the shown seats (seats whose profile no longer exists count as empty, as
    /// the original clears them).
    fn hotseat_rows(&self) -> Vec<Option<ProfileRow>> {
        self.hotseat_seats
            .iter()
            .map(|s| s.as_ref().and_then(|name| self.profiles.iter().find(|r| r.name == *name).cloned()))
            .collect()
    }

    /// Names of the players of a match: the seats with a profile, in seat order.
    fn hotseat_names(&self) -> Vec<String> {
        self.hotseat_rows().into_iter().flatten().map(|r| r.name).collect()
    }

    fn hotseat_screen(&mut self) -> Option<Screen> {
        let rows = self.hotseat_rows();
        let icons: Vec<Option<usize>> = rows.iter().map(|r| r.as_ref().and_then(|r| self.seat_icon(&r.avatar))).collect();
        let coded: Vec<Option<String>> =
            rows.iter().map(|r| r.as_ref().map(|r| crate::profiles::coded_of(&r.name).unwrap_or_else(|| r.name.clone()))).collect();
        let seats: Vec<Option<screens::ProfileCard>> = rows
            .iter()
            .zip(&icons)
            .zip(&coded)
            .map(|((r, icon), name)| {
                let (r, name) = r.as_ref().zip(name.as_ref())?;
                Some(screens::ProfileCard {
                    name,
                    avatar: *icon,
                    active: false,
                    account: self.accounts.get(&r.name.to_ascii_lowercase()).map(String::as_str),
                })
            })
            .collect();
        let shown = |id: &str, value: String| match &self.hotseat_typing {
            Some((f, t, _)) if f == id => format!("{t}_"),
            _ => value,
        };
        let v = match self.hotseat_setup.mode {
            crate::hotseat::Mode::Time => screens::HotSeatLimit::Time(shown("EntryTimeLimit", self.hotseat_setup.time_limit_text())),
            crate::hotseat::Mode::Tries => screens::HotSeatLimit::Tries(shown("EntryRounds", self.hotseat_setup.rounds.to_string())),
        };
        self.data.as_ref().and_then(|d| screens::hotseat_create(&d.set, &seats, &v))
    }

    fn paint_hotseat_setup(&mut self) {
        if let Some(s) = self.hotseat_screen() {
            self.show(s);
        }
    }

    /// Takes the typed text of a settings entry of the hot seat page.
    fn commit_hotseat_typing(&mut self) {
        match self.hotseat_typing.take() {
            Some((id, text, _)) if id == "EntryRounds" => self.hotseat_setup.set_rounds(&text),
            Some((_, text, _)) => self.hotseat_setup.set_time_limit(&text),
            None => {}
        }
    }

    /// A profile already on a seat is refused with a message.
    fn hotseat_assign(&mut self, seat: usize, name: String, catalog: &Catalog) {
        if self.hotseat_seats.contains(&Some(name.clone())) {
            self.show_hotseat_message("Player already selected!", catalog);
        } else {
            if let Some(s) = self.hotseat_seats.get_mut(seat) {
                *s = Some(name);
            }
            self.build(catalog);
        }
    }

    /// A profile already on a split screen seat is refused with the hot seat's message.
    fn split_assign(&mut self, seat: usize, name: String, catalog: &Catalog) {
        if self.split_profiles.contains(&Some(name.clone())) {
            self.show_hotseat_message("Player already selected!", catalog);
        } else {
            if let Some(s) = self.split_profiles.get_mut(seat) {
                *s = Some(name);
            }
            self.build(catalog);
        }
    }

    /// A message over the hot seat page (OK button).
    fn show_hotseat_message(&mut self, msg: &str, catalog: &Catalog) {
        self.build(catalog);
        let dialog = self.data.as_ref().and_then(|d| screens::message(&d.set, msg));
        if let (Some(mut s), Some(d)) = (self.screen.clone(), dialog) {
            s.overlay_screen(d);
            self.show(s);
            self.hotseat_message = true;
            self.sounds.push(UiSound::DialogShown);
        }
    }

    /// A message over the page in view (OK button), e.g. a link that cannot be
    /// opened. Back and OK close it (the `video_message` handling, which rebuilds the page).
    pub fn show_note(&mut self, msg: &str, catalog: &Catalog) {
        self.build(catalog);
        let dialog = self.data.as_ref().and_then(|d| screens::message(&d.set, msg));
        if let (Some(mut s), Some(d)) = (self.screen.clone(), dialog) {
            s.overlay_screen(d);
            self.show(s);
            self.video_message = true;
            self.sounds.push(UiSound::DialogShown);
        }
    }

    /// The editor could not open the chosen track: the list goes on choosing for the same editor.
    pub fn choose_for_editor(&mut self, simple: bool, own: bool) {
        if self.nav.current() == "FramePlayChallenge2" {
            self.browse_edit = true;
            self.editor_simple = simple;
            self.editor_own = own;
        }
    }

    /// The plugin host runs: the main page gets the plugin card where that is switched on.
    pub fn set_plugin_card(&mut self, host_on: bool, catalog: &Catalog) {
        let on = host_on && crate::plugin_card::enabled();
        let modal = self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some());
        if on != self.plugin_card && !modal && self.nav.current() == "FrameMain" {
            self.plugin_card = on;
            self.build(catalog);
        }
    }

    /// Update notice (Android, own feature): the original yes/no question (`FrameAskYesNo`) with "Update" and
    /// "Later", only over the main page with no dialog open and no race. `false`: not shown now, ask again later.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn ask_update(&mut self, version: &str) -> bool {
        let modal = self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some());
        if self.race.is_some() || modal || self.scripted || self.nav.current() != "FrameMain" {
            return false;
        }
        // Own texts, not in the game's catalogue: German when the catalogue is German, English otherwise.
        let german = self.data.as_ref().is_some_and(|d| d.set.assets.catalog.tr("Yes") == "Ja");
        let (text, yes) = if german {
            (format!("OpenTMF {version} ist verfügbar."), "Aktualisieren")
        } else {
            (format!("OpenTMF {version} is available."), "Update")
        };
        let ask = self.data.as_ref().and_then(|d| screens::ask_yes_no(&d.set, &text));
        let (Some(mut s), Some(mut ask)) = (self.screen.clone(), ask) else { return false };
        ask.runtime.set("ButtonYes/EntryStrInt1", yes);
        ask.runtime.set("ButtonNo/EntryStrInt1", "Later");
        s.overlay_screen(ask);
        self.show(s);
        self.asking_update = Some(version.to_string());
        self.sounds.push(UiSound::DialogShown);
        true
    }

    /// Name of a list row: medal rows keep their msgid, replays their player (none in automated runs).
    fn entry_name(&self, e: &opponents::ListEntry, n: usize) -> String {
        if e.source.medal.is_some() {
            e.name.clone()
        } else if self.anonymous {
            format!("Player {n}")
        } else {
            tmf_ui::colorcode::strip(&e.name)
        }
    }

    /// Opens or repaints the quick choice: the author ghost of the campaign, the medals below it
    /// (their ghosts are not readable yet, so the cards stay greyed) and none.
    fn ghost_quick(&mut self) {
        let Some(g) = self.ghost_dialog.as_mut() else { return };
        g.list = None;
        let (base, medals, preselect) = (g.base.clone(), g.medals, g.preselect);
        let g = self.ghost_dialog.as_ref().expect("open");
        let time = |t: Option<u32>| t.map(screens::race_clock).unwrap_or_default();
        let card = |medal: usize, name: &str, t: Option<u32>, avail: bool| screens::GhostCard {
            name: name.into(),
            time: time(t),
            medal: Some(medal),
            available: avail,
        };
        let have = g.opponents.medals;
        let cards = [
            // The original names the author card after the track's author ("Nadeo"), not "Author Medal".
            card(3, if g.author.is_empty() { "Author Medal" } else { &g.author }, medals[0], have[0]),
            card(2, "Gold Medal", medals[1], have[1]),
            card(1, "Silver Medal", medals[2], have[2]),
            card(0, "Bronze Medal", medals[3], have[3]),
        ];
        let s = self.data.as_ref().and_then(|d| screens::quick_choose_ghosts(base, &d.set, &cards));
        match s {
            Some(s) => {
                self.show_ghost(s);
                let id = screens::QUICK_CARDS[preselect];
                self.active_state().focus_id(id);
                self.sounds.push(UiSound::DialogShown);
            }
            None => self.ghost_dialog = None,
        }
    }

    /// Draws a dialog of the opponent choice: over the page, or over the race inside one.
    fn show_ghost(&mut self, s: Screen) {
        if self.ghost_dialog.as_ref().is_some_and(|g| g.base.is_none()) {
            self.show_race(s);
            if let Some(r) = self.race.as_mut() {
                r.kind = RaceKind::Opponents;
            }
        } else {
            self.show(s);
        }
    }

    /// Opens or repaints the list of replays at `page`.
    fn ghost_list(&mut self, page: usize) {
        let Some(g) = self.ghost_dialog.as_mut() else { return };
        let pages = opponents::pages(g.entries.len());
        let page = page.min(pages - 1);
        g.list = Some(page);
        let g = self.ghost_dialog.as_ref().expect("open");
        let rows: Vec<screens::GhostRow> = g
            .entries
            .iter()
            .enumerate()
            .skip(page * opponents::LIST_PAGE)
            .take(opponents::LIST_PAGE)
            .map(|(i, e)| screens::GhostRow { name: self.entry_name(e, i + 1), time: screens::race_clock(e.time_ms), picked: g.picked.contains(&i) })
            .collect();
        let pages = (page as u32 + 1, pages as u32);
        let base = g.base.clone();
        let switches = screens::GhostSwitches { own_ghost: self.profile.show_ghosts, names: self.profile.show_opponent_names };
        let s = self.data.as_ref().and_then(|d| screens::choose_ghosts(base, &d.set, &rows, pages, g.entries.is_empty(), switches));
        match s {
            Some(s) => self.show_ghost(s),
            None => self.ghost_dialog = None,
        }
    }

    fn ghost_control(&mut self, base: &str, index: Option<usize>, catalog: Option<&Catalog>) -> Vec<Request> {
        let Some(g) = self.ghost_dialog.as_ref() else { return Vec::new() };
        let (track, list) = (g.track.clone(), g.list);
        let go = |me: &mut Self, ghosts: Vec<GhostSource>| {
            me.active_ghosts = ghosts.clone();
            me.ghost_dialog = None;
            me.start_hold = false;
            me.raced = true;
            me.sounds.push(UiSound::StartChallenge);
            match catalog {
                Some(c) => {
                    me.build(c);
                    vec![Request::PlayGhosts(track.clone(), ghosts)]
                }
                None => {
                    me.close_race_menu();
                    vec![Request::SetGhosts(ghosts)]
                }
            }
        };
        match (list, base) {
            (None, "CardNadeo" | "CardGold" | "CardSilver" | "CardBronze") => {
                let medal = ["CardNadeo", "CardGold", "CardSilver", "CardBronze"].iter().position(|c| *c == base).unwrap_or(0);
                let Some(ghost) = g.opponents.medal_source(medal) else { return Vec::new() };
                go(self, vec![ghost])
            }
            (None, "CardNone") => go(self, Vec::new()),
            (Some(page), "GridReplays") => {
                let Some(i) = index.map(|i| page * opponents::LIST_PAGE + i).filter(|i| *i < g.entries.len()) else { return Vec::new() };
                if let Some(g) = self.ghost_dialog.as_mut() {
                    opponents::toggle(&mut g.picked, i, opponents::MAX_GHOSTS);
                }
                self.ghost_list(page);
                Vec::new()
            }
            (Some(page), "ButtonNextPage") => {
                self.ghost_list(page + 1);
                Vec::new()
            }
            (Some(page), "ButtonPrevPage") => {
                self.ghost_list(page.saturating_sub(1));
                Vec::new()
            }
            (Some(page), "ButtonDisplayPlayerGhost" | "ButtonDisplayPlayerGhost2" | "ButtonDisplayGhostNames" | "ButtonDisplayGhostNames2") => {
                // `DialogChooseGhostOpponents` binds the pairs to `IsBestRaceGhostVisible` and
                // `ForceDisplayNames` of the race.
                if base.starts_with("ButtonDisplayPlayerGhost") {
                    self.profile.show_ghosts = !self.profile.show_ghosts;
                } else {
                    self.profile.show_opponent_names = !self.profile.show_opponent_names;
                }
                self.ghost_list(page);
                vec![Request::Profile(self.profile.clone())]
            }
            (Some(_), "ButtonOk") => {
                // Fastest first: that ghost sets the splits.
                let mut picked: Vec<&opponents::ListEntry> = g.picked.iter().filter_map(|&i| g.entries.get(i)).collect();
                picked.sort_by_key(|e| e.time_ms);
                let ghosts: Vec<GhostSource> = picked.iter().map(|e| e.source.clone()).collect();
                // The list is the custom choice: the original keeps it per track, an empty list forgets it.
                let key = track_key(&track);
                let paths: Vec<String> = ghosts.iter().map(GhostSource::saved_key).collect();
                let changed = if paths.is_empty() { self.profile.chosen_opponents.remove(&key).is_some() } else { self.profile.chosen_opponents.insert(key, paths.clone()).as_ref() != Some(&paths) };
                let mut reqs = go(self, ghosts);
                if changed {
                    reqs.push(Request::Profile(self.profile.clone()));
                }
                reqs
            }
            _ => Vec::new(),
        }
    }

    /// Opens or repaints the profile list over the profile page.
    fn profile_choose(&mut self, page: usize) {
        let pages = self.profiles.len().div_ceil(screens::PROFILE_PAGE).max(1);
        let page = page.min(pages - 1);
        let startup = self.startup_choice;
        let base = self.profile_base();
        let shown: Vec<(usize, ProfileRow)> =
            self.profiles.iter().cloned().enumerate().skip(page * screens::PROFILE_PAGE).take(screens::PROFILE_PAGE).collect();
        let icons: Vec<Option<usize>> = shown.iter().map(|(_, r)| self.avatar_icon(&r.avatar)).collect();
        // Names with colour codes are drawn in those colours (the index keeps the coded name next to the plain one).
        let coded: Vec<String> = shown.iter().map(|(_, r)| crate::profiles::coded_of(&r.name).unwrap_or_else(|| r.name.clone())).collect();
        let cards: Vec<screens::ProfileCard> = shown
            .iter()
            .zip(&icons)
            .zip(&coded)
            .map(|(((i, r), icon), name)| screens::ProfileCard {
                name,
                avatar: *icon,
                active: *i == self.profile_active,
                account: self.accounts.get(&r.name.to_ascii_lowercase()).map(String::as_str),
            })
            .collect();
        let s = base.zip(self.data.as_ref()).and_then(|(b, d)| {
            if startup {
                screens::startup_profiles(&d.set, &cards, (page as u32 + 1, pages as u32))
            } else {
                screens::choose_profile(b, &d.set, &cards, (page as u32 + 1, pages as u32))
            }
        });
        match s {
            Some(s) => {
                self.profile_dialog = Some(ProfileDialog::Choose(page));
                self.show(s);
                if startup && let Some(k) = shown.iter().position(|(i, _)| *i == self.profile_active) {
                    // The profile in use starts focused (blue frame in the original's shot).
                    self.state.focus_id(&format!("GridProfiles#{k}"));
                }
                self.sounds.push(UiSound::DialogShown);
            }
            None => self.profile_dialog = None,
        }
    }

    /// The page under the profile dialogs: the profile page, the hot seat page while a seat's profile is chosen, or
    /// nothing at the game start.
    fn profile_base(&mut self) -> Option<Screen> {
        if self.hotseat_slot.is_some() {
            self.hotseat_screen()
        } else if self.split_slot.is_some() {
            self.split_screen()
        } else if self.startup_choice {
            let mut s = Screen::new(&self.data.as_ref()?.set, "FrameMenuStartUp")?;
            s.root.children.clear();
            Some(s)
        } else {
            self.profile_screen()
        }
    }

    /// Opens the profile choice before the main page (game start).
    pub fn ask_profile_first(&mut self) {
        self.startup_choice = true;
    }

    /// Opens or repaints the name entry over the profile page.
    fn profile_entry(&mut self, rename: Option<usize>, text: String) {
        let base = self.profile_base();
        // Down takes the next name of the list; the hint shows it.
        let next = (!self.profile_suggestions.is_empty() && rename.is_none())
            .then(|| self.profile_suggestions[self.suggest_at.map_or(0, |i| (i + 1) % self.profile_suggestions.len())].clone());
        let s = base.zip(self.data.as_ref()).and_then(|(b, d)| screens::create_profile(b, &d.set, &text, rename.is_some(), next.as_deref()));
        match s {
            Some(s) => {
                self.profile_dialog = Some(ProfileDialog::Entry { rename, text });
                self.show(s);
            }
            None => self.profile_dialog = None,
        }
    }

    /// A name typed into the open entry dialog (printable characters only).
    pub fn type_text(&mut self, text: &str) {
        if self.search.focused() {
            self.search.type_text(text);
            self.dirty = true;
            return;
        }
        if self.net_type(text) {
            return;
        }
        if let Some((id, t, fresh)) = self.hotseat_typing.as_mut() {
            if std::mem::take(fresh) {
                t.clear();
            }
            let time = id == "EntryTimeLimit";
            t.extend(text.chars().filter(|c| c.is_ascii_digit() || time && *c == ':').take(5usize.saturating_sub(t.len())));
            self.paint_hotseat_setup();
            return;
        }
        if let Some((_, t, fresh)) = self.video_typing.as_mut() {
            if std::mem::take(fresh) {
                t.clear();
            }
            t.extend(text.chars().filter(char::is_ascii_digit).take(5usize.saturating_sub(t.len())));
            self.paint_video_dialog();
            return;
        }
        if let Some((_, t, fresh)) = self.split_typing.as_mut() {
            if std::mem::take(fresh) {
                t.clear();
            }
            t.extend(text.chars().filter(|c| c.is_ascii_digit() || *c == ':').take(5usize.saturating_sub(t.len())));
            self.paint_split_setup();
            return;
        }
        if let Some(name) = self.save_name.as_mut() {
            name.extend(text.chars().filter(|c| !c.is_control() && !FILE_NAME_FORBIDDEN.contains(c)).take(MAX_FILE_NAME.saturating_sub(name.chars().count())));
            self.paint_save_as();
            return;
        }
        let Some(ProfileDialog::Entry { rename, text: cur }) = self.profile_dialog.clone() else { return };
        let mut t = cur;
        for c in text.chars().filter(|c| !c.is_control()) {
            if t.chars().count() < crate::profiles::MAX_NAME_CHARS {
                t.push(c);
            }
        }
        self.profile_entry(rename, t);
    }

    /// Enter in the name entry: the same as the OK button.
    pub fn confirm_text(&mut self, catalog: &Catalog) -> Vec<Request> {
        if self.search.focused() {
            self.search.enter_key();
            self.dirty = true;
            return Vec::new();
        }
        if let Some(r) = self.net_confirm(catalog) {
            return r;
        }
        if self.hotseat_typing.is_some() {
            self.commit_hotseat_typing();
            self.build(catalog);
            return Vec::new();
        }
        if self.video_typing.is_some() {
            self.commit_video_typing();
            self.paint_video_dialog();
            return Vec::new();
        }
        if self.split_typing.is_some() {
            self.commit_split_typing();
            self.build(catalog);
            return Vec::new();
        }
        if self.save_name.is_some() {
            return self.save_as_event(&Event::Activated("ButtonSave".into()));
        }
        self.profile_control("ButtonOk", None, catalog)
    }

    pub fn backspace(&mut self) {
        if self.search.focused() {
            self.search.backspace();
            self.dirty = true;
            return;
        }
        if self.net_backspace() {
            return;
        }
        if let Some((_, t, fresh)) = self.hotseat_typing.as_mut() {
            *fresh = false;
            t.pop();
            self.paint_hotseat_setup();
            return;
        }
        if let Some((_, t, fresh)) = self.video_typing.as_mut() {
            *fresh = false;
            t.pop();
            self.paint_video_dialog();
            return;
        }
        if let Some((_, t, fresh)) = self.split_typing.as_mut() {
            *fresh = false;
            t.pop();
            self.paint_split_setup();
            return;
        }
        if let Some(name) = self.save_name.as_mut() {
            name.pop();
            self.paint_save_as();
            return;
        }
        let Some(ProfileDialog::Entry { rename, mut text }) = self.profile_dialog.clone() else { return };
        text.pop();
        self.profile_entry(rename, text);
    }

    /// The name entry is open: typing goes there, not to the menu keys.
    pub fn text_entry_open(&self) -> bool {
        matches!(self.profile_dialog, Some(ProfileDialog::Entry { .. })) || self.hotseat_typing.is_some() || self.save_name.is_some() || self.video_typing.is_some() || self.split_typing.is_some() || self.search.focused() || self.net_typing_open()
    }

    /// Coppers and tracks the finished run earned, queued over the result and shown at once. `before_medal` is the
    /// best medal on the track before this run (0..=4). Returns the profile when it changed (coppers, claims).
    pub fn run_rewards(&mut self, track: &Path, run_medal: u8, before_medal: u8, catalog: &Catalog) -> Option<tmf_ui::settings::Profile> {
        use crate::progress::{self, BRONZE, GOLD, SILVER};
        let mut profile = self.profile.clone();
        let mut gain = screens::CopperGain::default();
        // Coppers are an account feature (the original passes the amounts from the account zone to the dialog); the
        // condition is not proven offline, so there are none until an online mode exists.
        if REWARD_DIALOGS
            && progress::is_campaign_track(track)
            && let Some(price) = progress::track_price(track)
        {
            for medal in BRONZE..=run_medal.min(GOLD) {
                let key = progress::claim_key(track, medal);
                if profile.copper_claims.contains(&key) {
                    continue;
                }
                let coppers = progress::copper_reward(price, medal);
                profile.copper_claims.push(key);
                profile.coppers += coppers;
                match medal {
                    BRONZE => gain.bronze = Some(coppers),
                    SILVER => gain.silver = Some(coppers),
                    _ => gain.gold = Some(coppers),
                }
            }
        }
        if gain != screens::CopperGain::default() {
            self.rewards.push_back(Reward::Coppers { target: gain, shown: screens::CopperGain { bronze: gain.bronze.map(|_| 0), silver: gain.silver.map(|_| 0), gold: gain.gold.map(|_| 0) } });
        }
        if REWARD_DIALOGS && run_medal > before_medal {
            self.queue_unlocks(track, run_medal, before_medal, &mut profile, catalog);
        }
        let changed = (profile != self.profile).then(|| profile.clone());
        self.profile = profile;
        if !self.rewards.is_empty() {
            self.reward_tick = Some(std::time::Instant::now());
            self.show_reward();
        }
        changed
    }

    /// Tracks of the series that open because this run lifted the track's medal from `before_medal`.
    fn queue_unlocks(&mut self, track: &Path, run_medal: u8, before_medal: u8, profile: &mut tmf_ui::settings::Profile, catalog: &Catalog) {
        let (Some(dir), Some(campaign)) = (track.parent(), track.parent().and_then(Path::parent)) else { return };
        let dir_name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(series) = GROUP_DIRS.iter().position(|g| g.eq_ignore_ascii_case(&dir_name)).filter(|s| *s < 4) else { return };
        let maps = track_files(&group_dirs(campaign, series));
        let refs: Vec<&tmf_library::MapEntry> = maps.iter().collect();
        let after: Vec<u8> = catalog.medals(&refs).into_iter().map(|m| m as u8).collect();
        let Some(at) = maps.iter().position(|m| m.file.path() == track) else { return };
        // The record file may not be re-read yet: this run's medal counts.
        let mut after = after;
        after[at] = after[at].max(run_medal);
        let mut before = after.clone();
        before[at] = before_medal;
        let note = match crate::progress::target_medal(series) {
            crate::progress::BRONZE => "You need a bronze medal on the previous five tracks to unlock this track",
            crate::progress::SILVER => "You need a silver medal on the previous five tracks to unlock this track",
            _ => "You need a gold medal on the previous five tracks to unlock this track",
        };
        let mut opened = Vec::new();
        for i in crate::progress::newly_unlocked(series, &before, &after) {
            let key = crate::progress::claim_key(maps[i].file.path(), 0);
            if !profile.unlock_seen.contains(&key) {
                profile.unlock_seen.push(key);
                opened.push(tmf_ui::colorcode::strip(&maps[i].name_raw));
            }
        }
        // One message per run: the block of five that opened, named by its first and last track.
        let name = match (opened.first(), opened.last()) {
            (Some(a), Some(b)) if opened.len() > 1 => format!("{a} - {b}"),
            (Some(a), _) => a.clone(),
            _ => return,
        };
        self.rewards.push_back(Reward::Unlock { name, note });
    }

    /// Paints the first queued reward over the result.
    fn show_reward(&mut self) {
        let (Some(reward), Some(v), Some(d)) = (self.rewards.front().cloned(), self.finish_values.clone(), self.data.as_ref()) else { return };
        let base = screens::challenge_result(&d.set, &v);
        let s = match reward {
            Reward::Coppers { target, shown } => screens::gain_coppers(base, &d.set, shown, target),
            Reward::Unlock { name, note } => screens::unlock(base, &d.set, "Track unlocked.", &name, note),
            Reward::Medal(m) => screens::medal_reward(&d.set, m.old, m.new, &m.painted),
        };
        let first = !matches!(self.race.as_ref().map(|r| r.kind), Some(RaceKind::Reward));
        if let Some(s) = s {
            self.show_race(s);
            if let Some(r) = self.race.as_mut() {
                r.kind = RaceKind::Reward;
            }
            if first {
                self.sounds.push(UiSound::DialogShown);
            }
        }
    }

    /// Counts the coppers up while their dialog is open (one step per tick, a tone each).
    pub fn tick(&mut self) {
        if self.search.blink() {
            self.dirty = true;
        }
        let Some(RaceKind::Reward) = self.race.as_ref().map(|r| r.kind) else { return };
        if let Some(Reward::Medal(m)) = self.rewards.front_mut() {
            let v = screens::medal_timeline(m.old, m.new, m.total_before, u32::try_from(m.since.elapsed().as_millis()).unwrap_or(u32::MAX));
            if v != m.painted {
                let prev = std::mem::replace(&mut m.painted, v);
                if v.shown != prev.shown && v.shown > 0 {
                    self.sounds.push(match v.shown {
                        1 => UiSound::MedalBronze,
                        2 => UiSound::MedalSilver,
                        3 => UiSound::MedalGold,
                        _ => UiSound::MedalNadeo,
                    });
                }
                if v.count != prev.count {
                    self.sounds.push(UiSound::ScoreIncrease);
                }
                if v.plus && !prev.plus {
                    self.sounds.push(UiSound::ScoreIncreaseTotal);
                }
                self.show_reward();
            }
            return;
        }
        let Some(Reward::Coppers { target, shown }) = self.rewards.front_mut() else { return };
        if self.reward_tick.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(35)) {
            return;
        }
        let step = |s: &mut Option<u32>, t: Option<u32>| -> bool {
            match (s.as_mut(), t) {
                (Some(s), Some(t)) if *s < t => {
                    *s = (*s + (t / 40).max(1)).min(t);
                    true
                }
                _ => false,
            }
        };
        let moved = [step(&mut shown.bronze, target.bronze), step(&mut shown.silver, target.silver), step(&mut shown.gold, target.gold)];
        if moved.contains(&true) {
            self.reward_tick = Some(std::time::Instant::now());
            let done = shown == target;
            self.sounds.push(if done { UiSound::ScoreIncreaseTotal } else { UiSound::ScoreIncrease });
            self.show_reward();
        }
    }

    fn reward_event(&mut self, ev: &Event) -> Vec<Request> {
        if !matches!(ev, Event::Back) && !matches!(ev, Event::Activated(id) if id == "ButtonOk") {
            return Vec::new();
        }
        // The medal screen's button only exists at the end; a key before that jumps there.
        if let Some(Reward::Medal(m)) = self.rewards.front_mut()
            && !m.painted.button
        {
            m.since = std::time::Instant::now() - std::time::Duration::from_millis(u64::from(screens::medal_timeline_ms(m.old, m.new)));
            return Vec::new();
        }
        // A click while the numbers still run jumps to the end first.
        if let Some(Reward::Coppers { target, shown }) = self.rewards.front_mut()
            && shown != target
        {
            *shown = *target;
            self.show_reward();
            return Vec::new();
        }
        self.rewards.pop_front();
        if self.rewards.is_empty() {
            if let Some(v) = self.finish_values.clone() {
                self.show_finish(&v);
            }
        } else {
            self.show_reward();
        }
        Vec::new()
    }

    /// Key "Save replay" (action 14): the same entry as the result's button, only while the result bar is open.
    pub fn key_save_replay(&mut self) {
        let split = self.mod_run.is_some() && self.race.as_ref().is_some_and(|r| r.kind == RaceKind::SplitResult);
        if (self.finish_open() || split) && self.save_name.is_none() {
            self.open_save_as();
        }
    }

    /// "Save Replay" on the result (the original's save dialog): the
    /// file name entry with the track and the time as the proposal, over the list of the folder `Replays\`.
    fn open_save_as(&mut self) {
        let Some(name) = self.replay_proposal() else { return };
        let Some(root) = save_root() else { return };
        self.save_over_split = self.race.as_ref().is_some_and(|r| r.kind == RaceKind::SplitResult);
        self.save_name = Some(name);
        self.save_dir = root;
        self.list_save_dir();
        self.paint_save_as();
    }

    /// The rows of the shown folder, from the first page.
    fn list_save_dir(&mut self) {
        self.save_rows = save_listing(&self.save_dir);
        self.save_page = 0;
    }

    /// File name proposal of the result's replay: the track and the time.
    fn replay_proposal(&self) -> Option<String> {
        let plain = match (&self.mod_run, self.race.as_ref().map(|r| r.kind)) {
            // Several players have several times.
            (Some(track), Some(RaceKind::SplitResult)) => track.clone(),
            _ => {
                let v = self.finish_values.as_ref()?;
                format!("{}_{}", tmf_ui::colorcode::strip(&v.track), v.new_score)
            }
        };
        let cut = |n: usize| plain.chars().map(|c| if FILE_NAME_FORBIDDEN.contains(&c) { '-' } else { c }).take(n).collect::<String>();
        #[cfg(feature = "mods")]
        if self.mod_run.is_some() {
            return Some(crate::mod_tape::marked(&cut(MAX_FILE_NAME - 6)));
        }
        Some(cut(MAX_FILE_NAME))
    }

    /// "Challenge other players" (hands over to the send-score dialog):
    /// link and ghost file name; the buttons other than "Ok" do nothing here (see `screens::send_score`).
    fn open_send_score(&mut self) {
        let Some(name) = self.replay_proposal() else { return };
        let file = format!("{name}.Replay.Gbx");
        let Some(s) = self.data.as_ref().and_then(|d| screens::send_score(None, &d.set, "", &file)) else { return };
        self.show_race(s);
        if let Some(r) = self.race.as_mut() {
            r.kind = RaceKind::SendScore;
        }
    }

    fn send_score_event(&mut self, ev: &Event) -> Vec<Request> {
        if matches!(ev, Event::Back) || matches!(ev, Event::Activated(id) if id == "ButtonOk") {
            self.close_race_menu();
            if let Some(v) = self.finish_values.clone() {
                self.show_finish(&v);
            }
        }
        Vec::new()
    }

    fn paint_save_as(&mut self) {
        let Some(name) = self.save_name.clone() else { return };
        let path = save_path_text(save_root().as_deref(), &self.save_dir);
        let pages = self.save_rows.len().div_ceil(screens::SAVE_AS_ROWS).max(1);
        self.save_page = self.save_page.min(pages - 1);
        let rows: Vec<String> = self
            .save_rows
            .iter()
            .skip(self.save_page * screens::SAVE_AS_ROWS)
            .take(screens::SAVE_AS_ROWS)
            .map(|(n, dir)| if *dir { format!("{n}\\") } else { n.clone() })
            .collect();
        let page = (self.save_page, pages);
        let Some(s) = self.data.as_ref().and_then(|d| screens::save_as_files(None, &d.set, "Save Replay", &path, &name, &rows, page)) else { return };
        self.show_race(s);
        if let Some(r) = self.race.as_mut() {
            r.kind = RaceKind::SaveAs;
        }
    }

    fn save_as_event(&mut self, ev: &Event) -> Vec<Request> {
        let id = match ev {
            Event::Activated(id) => id.as_str(),
            Event::Back => "ButtonCancel",
        };
        let root = save_root();
        match id.split_once('#') {
            // The list's select callback: a folder is entered, a file puts its name into `EntryFileName`.
            Some(("ListFiles", k)) => {
                let row = k.parse::<usize>().ok().map(|k| self.save_page * screens::SAVE_AS_ROWS + k);
                match row.and_then(|r| self.save_rows.get(r)).cloned() {
                    Some((n, true)) => {
                        self.save_dir.push(n);
                        self.list_save_dir();
                    }
                    Some((n, false)) => self.save_name = Some(n),
                    None => return Vec::new(),
                }
                self.paint_save_as();
                return Vec::new();
            }
            Some(_) => return Vec::new(),
            None => {}
        }
        match id {
            // One folder up. The original goes up to
            // the `Tracks` folder; ours stops at our replay folder, which stands for `Tracks\Replays\` (we never
            // list or write the game's user folder).
            "ButtonUp" => {
                if root.as_deref().is_some_and(|r| self.save_dir.starts_with(r) && self.save_dir != r) {
                    self.save_dir.pop();
                    self.list_save_dir();
                    self.paint_save_as();
                }
                return Vec::new();
            }
            "ListButtonPrev" | "ListButtonNext" => {
                let pages = self.save_rows.len().div_ceil(screens::SAVE_AS_ROWS).max(1);
                self.save_page = if id == "ListButtonNext" { (self.save_page + 1).min(pages - 1) } else { self.save_page.saturating_sub(1) };
                self.paint_save_as();
                return Vec::new();
            }
            _ => {}
        }
        // Saving needs a name; `ButtonRefresh` has no handler in the original
        // (it binds only Save, Cancel, Up, the list and the two entries).
        let name = self.save_name.clone().unwrap_or_default();
        let save = id == "ButtonSave";
        if (save && name.trim().is_empty()) || !(save || id == "ButtonCancel") {
            return Vec::new();
        }
        self.save_name = None;
        self.close_race_menu();
        if self.save_over_split {
            self.show_split_result();
        } else if let Some(v) = self.finish_values.clone() {
            self.show_finish(&v);
        }
        if save { vec![Request::SaveRunAs(self.save_dir.clone(), name.trim().to_string())] } else { Vec::new() }
    }

    pub fn set_rumble(&mut self, r: f32) {
        self.rumble = r.clamp(0.0, 1.0);
    }

    pub fn set_entitlement(&mut self, e: tmf_account::Entitlement) {
        self.entitlement = e;
    }

    /// `(profile name, login)` of the original's profiles that have an online account; display only.
    pub fn set_accounts(&mut self, logins: Vec<(String, String)>) {
        self.accounts = logins.into_iter().map(|(n, l)| (n.to_ascii_lowercase(), l)).collect();
    }

    pub fn set_profile_suggestions(&mut self, names: Vec<String>) {
        self.profile_suggestions = names;
    }

    fn cycle_suggestion(&mut self, forward: bool) {
        let Some(ProfileDialog::Entry { rename: None, .. }) = self.profile_dialog else { return };
        let n = self.profile_suggestions.len();
        if n == 0 {
            return;
        }
        let at = match (self.suggest_at, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        self.suggest_at = Some(at);
        let name = self.profile_suggestions[at].chars().take(crate::profiles::MAX_NAME_CHARS).collect();
        self.profile_entry(None, name);
    }

    /// Rebuilds the shown page (after the profile or its data changed).
    pub fn rebuild_page(&mut self, catalog: &Catalog) {
        match self.profile_dialog {
            Some(ProfileDialog::Choose(page)) => self.profile_choose(page),
            _ => self.build(catalog),
        }
    }

    /// Profile list and the profile in use, from the app (also repaints an open dialog's page).
    pub fn set_profiles(&mut self, rows: Vec<ProfileRow>, active: usize) {
        self.profiles = rows;
        self.profile_active = active.min(self.profiles.len().saturating_sub(1));
    }

    fn profile_control(&mut self, base: &str, index: Option<usize>, catalog: &Catalog) -> Vec<Request> {
        let Some(dialog) = self.profile_dialog.clone() else { return Vec::new() };
        match (dialog, base) {
            (ProfileDialog::Choose(page), "GridProfiles") => {
                let Some(i) = index.map(|i| page * screens::PROFILE_PAGE + i).filter(|i| *i < self.profiles.len()) else { return Vec::new() };
                if let Some(seat) = self.hotseat_slot.take() {
                    self.profile_dialog = None;
                    let name = self.profiles[i].name.clone();
                    self.hotseat_assign(seat, name, catalog);
                    return Vec::new();
                }
                if let Some(seat) = self.split_slot.take() {
                    self.profile_dialog = None;
                    let name = self.profiles[i].name.clone();
                    self.split_assign(seat, name, catalog);
                    return Vec::new();
                }
                if self.startup_choice {
                    self.startup_choice = false;
                    self.profile_dialog = None;
                    self.build(catalog);
                    vec![Request::SelectProfile(i)]
                } else {
                    // Selecting a profile; the dialog has no rename: the create-profile dialog
                    // is only reached from the add button and the start-up dialog.
                    self.profile_dialog = None;
                    vec![Request::SelectProfile(i)]
                }
            }
            (ProfileDialog::Choose(page), "ButtonRemove") => {
                let Some(i) = index.map(|i| page * screens::PROFILE_PAGE + i).filter(|i| *i < self.profiles.len()) else { return Vec::new() };
                let (name, in_use) = (self.profiles[i].name.clone(), i == self.profile_active);
                let s = self.profile_base().zip(self.data.as_ref()).and_then(|(b, d)| screens::remove_profile(b, &d.set, &name, in_use));
                if let Some(s) = s {
                    self.profile_dialog = Some(ProfileDialog::Remove(i, page));
                    self.show(s);
                    self.sounds.push(UiSound::DialogShown);
                }
                Vec::new()
            }
            (ProfileDialog::Remove(i, page), "ButtonYes") => {
                self.profile_choose(page);
                vec![Request::RemoveProfile(i)]
            }
            (ProfileDialog::Remove(_, page), _) => {
                self.profile_choose(page);
                Vec::new()
            }
            (ProfileDialog::Choose(_), "ButtonAddProfile") => {
                self.profile_entry(None, String::new());
                Vec::new()
            }
            (ProfileDialog::Choose(page), "ButtonNextPage") => {
                self.profile_choose(page + 1);
                Vec::new()
            }
            (ProfileDialog::Choose(page), "ButtonPrevPage") => {
                self.profile_choose(page.saturating_sub(1));
                Vec::new()
            }
            (ProfileDialog::Entry { rename, text }, "ButtonOk") => {
                let name = match crate::profiles::clean_name(&text) {
                    Ok(n) if !self.profiles.iter().enumerate().any(|(i, r)| Some(i) != rename && r.name.eq_ignore_ascii_case(&n)) => n,
                    _ => return Vec::new(),
                };
                self.profile_dialog = None;
                if rename.is_none()
                    && let Some(seat) = self.hotseat_slot.take()
                {
                    self.hotseat_assign(seat, name.clone(), catalog);
                    return vec![Request::AddProfile(name)];
                }
                if rename.is_none()
                    && let Some(seat) = self.split_slot.take()
                {
                    self.split_assign(seat, name.clone(), catalog);
                    return vec![Request::AddProfile(name)];
                }
                if self.startup_choice && rename.is_none() {
                    self.startup_choice = false;
                    self.build(catalog);
                }
                match rename {
                    Some(i) => vec![Request::RenameProfile(i, name)],
                    None => vec![Request::CreateProfile(name)],
                }
            }
            (ProfileDialog::Entry { .. }, "ButtonCancel") => {
                self.profile_choose(0);
                Vec::new()
            }
            (ProfileDialog::Choose(_), "ButtonCancel") => {
                self.build(catalog);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Opens or repaints the avatar or horn dialog over the profile page.
    fn choice_dialog(&mut self, choice: Choice) {
        let base = self.profile_screen();
        let s = match choice {
            Choice::Avatar(page) => {
                let files = self.avatar_files();
                let pages = files.len().div_ceil(screens::AVATAR_PAGE).max(1);
                let page = page.min(pages - 1);
                let shown: Vec<String> = files.iter().skip(page * screens::AVATAR_PAGE).take(screens::AVATAR_PAGE).cloned().collect();
                let icons: Vec<Option<usize>> = shown.iter().map(|f| self.avatar_icon(f)).collect();
                let items: Vec<(&str, Option<usize>)> = shown.iter().zip(&icons).map(|(f, i)| (Self::file_stem(f), *i)).collect();
                let chosen = shown.iter().position(|f| f.eq_ignore_ascii_case(&self.profile.avatar));
                self.choice = Some(Choice::Avatar(page));
                let d = self.data.as_ref();
                base.zip(d).and_then(|(b, d)| screens::choose_avatar(b, &d.set, &items, chosen, (page as u32 + 1, pages as u32)))
            }
            Choice::Horn(page) => {
                let files = self.horn_files();
                let pages = files.len().div_ceil(screens::HORN_PAGE).max(1);
                let page = page.min(pages - 1);
                let shown: Vec<&String> = files.iter().skip(page * screens::HORN_PAGE).take(screens::HORN_PAGE).collect();
                let names: Vec<&str> = shown.iter().map(|f| Self::file_stem(f)).collect();
                let chosen = shown.iter().position(|f| f.eq_ignore_ascii_case(&self.profile.horn));
                self.choice = Some(Choice::Horn(page));
                let d = self.data.as_ref();
                base.zip(d).and_then(|(b, d)| screens::choose_horn(b, &d.set, &names, chosen, (page as u32 + 1, pages as u32)))
            }
        };
        match s {
            Some(s) => self.show(s),
            None => self.choice = None,
        }
    }

    /// Statistics page from the play statistics and the medals of the records.
    fn statistics_screen(&self, catalog: &Catalog) -> Option<Screen> {
        let d = self.data.as_ref()?;
        if let Some(scores) = &self.original_scores {
            return screens::statistics(&d.set, &original_statistics(scores));
        }
        let st = &self.play_stats;
        let clock = |ms: u64| {
            let s = ms / 1000;
            format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
        };
        let run = |ms: u64| tmf_ui::format_time(u32::try_from(ms).unwrap_or(u32::MAX));
        let avg = |total: u64, n: u32| (n > 0).then(|| total / u64::from(n));
        let finished = catalog.tracks.iter().filter(|t| t.best().is_some()).count();
        // The statistics page binds EntryNbChallenges to the profile's ChallengesCount: a plain number.
        let challenges = finished.to_string();
        let most = st.most_raced().map(str::to_string);
        let v = screens::StatisticsValues {
            rows: [
                [None, None, None],
                [Some(clock(st.racing_ms)), (st.runs > 0).then(|| run(st.longest_run_ms)), avg(st.racing_ms, st.runs).map(run)],
                [None, None, None],
                [Some(clock(st.play_ms)), Some(clock(st.longest_session_ms)), avg(st.play_ms, st.sessions).map(clock)],
                [Some(st.resets.to_string()), None, None],
                [Some(st.finishes.to_string()), None, None],
            ],
            most_raced: most.clone(),
            most_played: most,
            challenges: Some(challenges),
            ..Default::default()
        };
        screens::statistics(&d.set, &v)
    }

    fn control(&mut self, frame: &str, id: &str, catalog: &Catalog) -> Vec<Request> {
        let modal = self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some());
        // `<card id>/<button id>`: a button inside a card that is a target of its own.
        let (card, inner) = id.split_once('/').map_or((id, None), |(c, b)| (c, Some(b)));
        let base = inner.unwrap_or_else(|| card.split('#').next().unwrap_or(card));
        let index = card.split_once('#').and_then(|(_, i)| i.parse::<usize>().ok());
        match (frame, base) {
            _ if modal && self.key_capture.is_some() => return self.key_capture_control(base, catalog),
            // Before every page: some take all controls of their frame.
            _ if modal && self.video_message => {
                self.video_message = false;
                self.build(catalog);
            }
            _ if self.asking_quit => {
                self.build(catalog);
                if base == "ButtonYes" {
                    return vec![Request::Quit];
                }
            }
            _ if modal && self.asking_mode.is_some() => {
                let path = self.asking_mode.take().unwrap_or_default();
                self.build(catalog);
                if base == "ButtonYes" {
                    return self.start_track_now(path, catalog);
                }
            }
            _ if modal && self.start_page_asks() => return self.start_page_answer(base == "ButtonYes", catalog),
            _ if modal && self.asking_update.is_some() => {
                let version = self.asking_update.take().unwrap_or_default();
                self.build(catalog);
                return vec![if base == "ButtonYes" { Request::UpdateNow } else { Request::UpdateLater(version) }];
            }
            (_, b) if SLIDERS.contains(&b) => {
                let Some(f) = self.slider_fraction(b) else { return Vec::new() };
                return self.slider_set(b, f);
            }
            ("FrameMain", screens::FRONT_CARD | screens::FRONT_PREV | screens::FRONT_NEXT) => return self.start_page_control(base, catalog),
            ("FrameMain", crate::plugin_card::ID) => return vec![Request::PluginMenu],
            (_, "ButtonWindowed") => return vec![Request::ToggleFullscreen],
            (_, "ButtonStereoscopy") => return self.toggle_stereo(),
            (_, "ButtonGraphicSettings") => self.open_display_page(),
            _ if modal && self.picker.is_some() => return self.picker_control(base, index, catalog),
            _ if modal && self.display_base.is_some() => return self.display_page_control(base, index),
            _ if modal && self.new_track.is_some() => return self.new_track_control(base, index, catalog),
            ("FrameSoloCampaign", "ButtonPrevPage" | "ButtonNextPage") if !self.modes_open => {
                // Clamped to the list's last page when the page is built.
                self.campaign_page = if base == "ButtonPrevPage" { self.campaign_page.saturating_sub(1) } else { self.campaign_page + 1 };
                self.build(catalog);
            }
            ("FrameSoloCampaign", b) if b.starts_with("CardGameMode") => {
                if let Some(m) = screens::GAME_MODES.iter().position(|(id, _, _)| *id == b) {
                    self.solo_mode = Some(m);
                    self.group_open = false;
                    self.solo_sel = None;
                    self.modes_open = false;
                    self.nav.stack.push("FrameSolo".into());
                    self.build(catalog);
                }
            }
            ("FrameProfile2", "EntryNickName") => self.profile_choose(0),
            _ if modal && self.profile_dialog.is_some() => return self.profile_control(base, index, catalog),
            _ if modal && self.ghost_dialog.is_some() => return self.ghost_control(ghost_target(card, base), index, Some(catalog)),
            _ if modal && self.hotseat_message => self.build(catalog),
            ("FrameMultiLocal", screens::SPLIT_CARD) => self.open_split_setup(catalog),
            // A track of a campaign says how it is played.
            (SPLIT_FRAME, "EnumGameMode" | "EnumSplitExtra") if self.split_track.is_some() => {}
            (SPLIT_FRAME, "EnumGameMode") => {
                self.split_mode.mode = self.split_mode.mode.next();
                self.build(catalog);
            }
            (SPLIT_FRAME, "EnumSplitExtra") => {
                self.open_picker(menu_modes::Purpose::Split, catalog);
            }
            (SPLIT_FRAME, "EntryTimeLimit") => {
                let text = crate::split_mode::limit_text(self.split_mode.time_limit_ms().unwrap_or(0));
                self.split_typing = Some((base.to_string(), text, true));
                self.paint_split_setup();
            }
            (SPLIT_FRAME, "EntryRounds") => {
                let text = self.split_mode.count().map_or_else(String::new, |(_, n)| n.to_string());
                self.split_typing = Some((base.to_string(), text, true));
                self.paint_split_setup();
            }
            (SPLIT_FRAME, "EnumSplitPlayers") => {
                let n = (self.split_seats.len() % crate::split::MAX_PLAYERS + 1).max(self.split_track.as_ref().map_or(2, |r| r.players));
                self.split_seats.resize(n, None);
                self.split_profiles.resize(n, None);
                self.split_waiting.resize(n, None);
                self.split_fill_pads();
                // A further seat takes a keyboard half when no free gamepad is left; it could not join by a key.
                match crate::split::keyboard_for_open_seats(&mut self.split_seats, &self.split_waiting, &self.split_pads) {
                    Ok(()) => self.build(catalog),
                    Err(_) => self.show_hotseat_message("Not enough gamepads: one keyboard serves two players at most!", catalog),
                }
            }
            (SPLIT_FRAME, "EnumSplitLayout") => {
                self.split_layout = match self.split_layout {
                    crate::split::Layout::SideBySide => crate::split::Layout::Stacked,
                    crate::split::Layout::Stacked => crate::split::Layout::SideBySide,
                };
                self.build(catalog);
            }
            // A seat card opens the profile choice for it (as on the hot seat page).
            (SPLIT_FRAME, "GridPlayerProfiles") if index.is_some() => {
                self.split_slot = index;
                self.profile_choose(0);
            }
            // The device line: the seat takes the next free device (`split::choose_device`).
            (SPLIT_FRAME, "EntryLogin") if index.is_some() => {
                let seat = index.unwrap_or(0);
                if let Some(w) = self.split_waiting.get_mut(seat) {
                    *w = None;
                }
                if crate::split::choose_device(&mut self.split_seats, seat, &self.split_pads) {
                    self.build(catalog);
                } else {
                    self.show_hotseat_message("No free input device!", catalog);
                }
            }
            // The inputs page at the keys of the seat's device; "Back" leads here again.
            (SPLIT_FRAME, "EntryKeys") => {
                let seat = index.and_then(|i| self.split_seats.get(i).copied().flatten()).and_then(|d| self.key_seat(d));
                if let Some(page) = seat.and_then(|s| self.key_pages().iter().position(|(p, _)| *p == s)) {
                    self.key_page = page;
                    self.nav.stack.push("FrameConfigureInputs".into());
                    self.build(catalog);
                }
            }
            (SPLIT_FRAME, "ButtonRemove") => {
                if let Some(i) = index.filter(|i| *i < self.split_seats.len()) {
                    self.split_seats[i] = None;
                    self.split_profiles[i] = None;
                    self.split_waiting[i] = None;
                }
                self.build(catalog);
            }
            (SPLIT_FRAME, "CardOk") => {
                if self.split_rows().iter().any(Option::is_none) {
                    self.show_hotseat_message("Every player needs a profile!", catalog);
                    return Vec::new();
                }
                if self.split_seats.iter().any(Option::is_none) {
                    self.show_hotseat_message("Every player needs an input device!", catalog);
                    return Vec::new();
                }
                if let Some(out) = self.start_split_track() {
                    return out;
                }
                if self.split_mode.mode == crate::split_mode::Mode::Cup {
                    self.open_cup_page(catalog);
                    return Vec::new();
                }
                self.split_pick = true;
                self.nav.stack.push("FrameSoloCampaign".into());
                self.build(catalog);
            }
            (menu_cup::CUP_FRAME, _) => return self.cup_control(base, index, catalog),
            (menu_cup::NEXT_FRAME, _) => return self.cup_next_control(base, index, catalog),
            ("FrameMultiLocal", "CardHotSeat") => {
                // The first seat takes the profile in use unless
                // another seat has it.
                let active = self.profiles.get(self.profile_active).map(|r| Some(r.name.clone()));
                if let Some(a) = active
                    && self.hotseat_seats[0].is_none()
                    && !self.hotseat_seats.contains(&a)
                {
                    self.hotseat_seats[0] = a;
                }
                self.nav.stack.push("FrameHotSeatCreate".into());
                self.build(catalog);
            }
            // A seat card opens the profile choice for it.
            ("FrameHotSeatCreate", "GridPlayerProfiles") if index.is_some() => {
                self.hotseat_slot = index;
                self.profile_choose(0);
            }
            ("FrameHotSeatCreate", "EnumGameMode") => {
                self.hotseat_setup.mode = match self.hotseat_setup.mode {
                    crate::hotseat::Mode::Time => crate::hotseat::Mode::Tries,
                    crate::hotseat::Mode::Tries => crate::hotseat::Mode::Time,
                };
                self.build(catalog);
            }
            ("FrameHotSeatCreate", "EntryTimeLimit" | "EntryRounds") => {
                let text = if base == "EntryRounds" { self.hotseat_setup.rounds.to_string() } else { self.hotseat_setup.time_limit_text() };
                self.hotseat_typing = Some((base.to_string(), text, true));
                self.paint_hotseat_setup();
            }
            // The seat is emptied.
            ("FrameHotSeatCreate", "ButtonRemove") => {
                if let Some(seat) = index.and_then(|i| self.hotseat_seats.get_mut(i)) {
                    *seat = None;
                }
                self.build(catalog);
            }
            ("FrameHotSeatCreate", "CardOk") => {
                // The original counts the seats with a profile.
                if self.hotseat_names().len() < 2 {
                    self.show_hotseat_message("You need to select at least two players!", catalog);
                    return Vec::new();
                }
                self.hotseat_pick = true;
                self.playlist_page = 0;
                self.nav.stack.push("FramePlaylistChoose".into());
                self.build(catalog);
            }
            ("FramePlaylistChoose", _) => return self.playlist_control(base, index, catalog),
            ("FrameProfileAdvanced", b) if screens::ADVANCED_CHECKS.contains(&b) => {
                let p = &mut self.profile;
                let flag = match b {
                    "ButtonAskOpponents" => &mut p.solo_opponents,
                    "ButtonEnableAvatars" => &mut p.show_avatars,
                    "ButtonEnableChat" => &mut p.chat,
                    "ButtonCarSkinGeom" => &mut p.custom_car_models,
                    _ => &mut p.unlimited_horns,
                };
                *flag = !*flag;
                self.build(catalog);
                return vec![Request::Profile(self.profile.clone())];
            }
            ("FrameConfigureInputs", "ListButtonNext" | "ListButtonPrev") => {
                let last = self.key_pages().len().saturating_sub(1);
                self.key_page = if base == "ListButtonNext" { (self.key_page + 1).min(last) } else { self.key_page.saturating_sub(1) };
                self.build(catalog);
            }
            ("FrameConfigureInputs", "ListInputs") => {
                if let Some(row) = index.and_then(|k| self.page_rows().get(k).cloned()) {
                    self.show_key_capture(KeyCapture::Waiting(row));
                }
            }
            ("FrameConfigureInputs", "CardSetDefaults") => {
                let seat = self.key_pages().get(self.key_page).map_or(Seat::Keyboard, |(s, _)| s.clone());
                self.show_key_capture(KeyCapture::Defaults(seat));
            }
            ("FrameConfigureInputs", _) => return self.on_event(Event::Back, catalog),
            _ if modal && self.video_wait.is_some() => {
                if base == "ButtonAbort" {
                    return vec![Request::AbortVideo];
                }
            }
            _ if modal && self.replay_pick.is_some() && self.video_dialog => return self.video_control(base, catalog),
            _ if modal && self.replay_pick.is_some() && base == "ButtonShootVideo" => {
                let pick = self.replay_pick.clone();
                self.build(catalog);
                self.replay_pick = pick;
                self.video_base = self.screen.clone();
                self.video_typing = None;
                self.video_dialog = true;
                self.video_codecs = tmf_video::FfmpegInfo::locate(None).ok().map(|i| i.available_codecs());
                self.paint_video_dialog();
            }
            _ if modal && self.replay_pick.is_some() => {
                let pick = self.replay_pick.take().map(|r| r.path);
                let marked: Vec<PathBuf> = self.replay_files.iter().map(|(p, _)| p).filter(|p| self.replay_sel.contains(*p)).cloned().collect();
                self.build(catalog);
                if let Some(p) = pick
                    && matches!(base, "ButtonView" | "ButtonPlay" | "ButtonEdit")
                {
                    if base == "ButtonEdit" {
                        return vec![Request::Editor(EditorStart::Replay(p))];
                    }
                    self.raced = true;
                    self.sounds.push(UiSound::StartChallenge);
                    return vec![if base == "ButtonView" { Request::Replay(p) } else { Request::PlayAgainst(if marked.contains(&p) { marked } else { vec![p] }) }];
                }
            }
            _ if modal && self.choice.is_some() => {
                let Some(choice) = self.choice else { return Vec::new() };
                let (page, per, files) = match choice {
                    Choice::Avatar(p) => (p, screens::AVATAR_PAGE, self.avatar_files()),
                    Choice::Horn(p) => (p, screens::HORN_PAGE, self.horn_files()),
                };
                let last = files.len().div_ceil(per).max(1) - 1;
                let turn = |p: usize| match choice {
                    Choice::Avatar(_) => Choice::Avatar(p),
                    Choice::Horn(_) => Choice::Horn(p),
                };
                match base {
                    "GridAvatars" | "GridContainer" => {
                        if let Some(f) = index.and_then(|i| files.get(page * per + i)).cloned() {
                            match choice {
                                Choice::Avatar(_) => self.profile.avatar = f,
                                Choice::Horn(_) => self.profile.horn = f,
                            }
                            self.build(catalog);
                            return vec![Request::Profile(self.profile.clone())];
                        }
                    }
                    b if b.ends_with("Page") => {
                        let p = match b {
                            "ButtonFirstPage" => 0,
                            "ButtonLastPage" => last,
                            "ButtonPrevPage" => page.saturating_sub(1),
                            "ButtonFastPrevPage" => page.saturating_sub(FAST_PAGES),
                            "ButtonFastNextPage" => (page + FAST_PAGES).min(last),
                            _ => (page + 1).min(last),
                        };
                        self.choice_dialog(turn(p));
                    }
                    _ => self.build(catalog),
                }
            }
            ("FrameProfile2", "ButtonChooseAvatar") => {
                let at = self.avatar_files().iter().position(|f| f.eq_ignore_ascii_case(&self.profile.avatar));
                self.choice_dialog(Choice::Avatar(at.map_or(0, |i| i / screens::AVATAR_PAGE)));
            }
            ("FrameProfile2", "ButtonChooseHorn" | "EntryHorn") => {
                let at = self.horn_files().iter().position(|f| f.eq_ignore_ascii_case(&self.profile.horn));
                self.choice_dialog(Choice::Horn(at.map_or(0, |i| i / screens::HORN_PAGE)));
            }
            _ if modal && self.choosing_editor => {
                // Both buttons are always enabled in the original (the dialog only sets
                // their texts); the choice sets the simple-editor flag of the app.
                if matches!(base, "ButtonSimple" | "ButtonAdvanced" | "ButtonOpenTmf") {
                    self.choosing_editor = false;
                    self.editor_simple = base == "ButtonSimple";
                    self.editor_own = cfg!(feature = "mods") && base == "ButtonOpenTmf";
                    if std::mem::take(&mut self.choosing_load) {
                        self.browse_edit = true;
                        self.nav.stack.push("FramePlayChallenge2".into());
                        return self.on_action(MenuAction::Opened("FramePlayChallenge2".into()), catalog);
                    }
                    // The next dialog opens over the page, not over this one.
                    self.build(catalog);
                    return self.environment_choice(false);
                }
            }
            _ if modal => {
                let painter = self.choosing_painter;
                self.build(catalog);
                if base == "GridCollection"
                    && let Some((_, collection)) = index.and_then(|i| screens::ENVIRONMENTS.get(i))
                {
                    let c = collection.to_string();
                    return self.start_new_track(painter, c);
                }
            }
            ("FrameEditors", crate::workshop_page::CARD) => return vec![Request::Workshop],
            // The skin editor opens the vehicle page without a profile.
            ("FrameEditors", "CardSkinEditor") => {
                self.paint_editor = true;
                // The original clears the selected vehicle index: the first card (American). Back from the
                // painter keeps the painted one.
                self.vehicle = 0;
                self.skin_page = 0;
                self.nav.stack.push("FrameVehicleProfile".into());
                return self.on_action(MenuAction::Opened("FrameVehicleProfile".into()), catalog);
            }
            // The original loads into the advanced editor without asking. Deviation with mods: with a third editor it uses
            // the question the original has for loading but never asks (analysis of the original executable).
            ("FrameEditors", "CardCreateTrack" | "CardLoadTrack") => {
                let asks = cfg!(feature = "mods") || base == "CardCreateTrack";
                let s = self.screen.clone().zip(self.data.as_ref()).filter(|_| asks).and_then(|(b, d)| screens::choose_editor(Some(b), &d.set, true, true, cfg!(feature = "mods")));
                match s {
                    Some(s) => {
                        self.show(s);
                        // Reference pair 31: the original opens the choice with "Simple" focused.
                        self.state.focus_id("ButtonSimple");
                        self.choosing_editor = true;
                        self.choosing_load = base == "CardLoadTrack";
                        self.sounds.push(UiSound::DialogShown);
                    }
                    None if base == "CardLoadTrack" => {
                        self.editor_simple = false;
                        self.browse_edit = true;
                        self.nav.stack.push("FramePlayChallenge2".into());
                        return self.on_action(MenuAction::Opened("FramePlayChallenge2".into()), catalog);
                    }
                    None => return self.environment_choice(false),
                }
            }
            ("FrameEditors", "CardUploadableTrack") => {
                self.nav.stack.push("FrameChallengeSlots".into());
                return self.on_action(MenuAction::Opened("FrameChallengeSlots".into()), catalog);
            }
            // An empty slot opens the environment choice over
            // the slots page (reference `orig\61-strecke-hochladen-offline.png`), like the new-track button
            // after the editor choice, but without one and keeping the simple flag; a filled
            // slot opens the track for editing.
            // Slots are never filled here: the profile's upload list is not read yet.
            ("FrameChallengeSlots", "CardSlot1" | "CardSlot2" | "CardSlot3" | "CardSlot4" | "CardSlot5") => {
                self.choosing_painter = false;
                self.slot_environment_dialog();
            }
            ("FramePlayChallenge2", "GridChallenges" | "ButtonOk" | "SelectedChallengeCard") => {
                let pick = if base == "GridChallenges" { index } else { self.browse_focus };
                // A row of a track is chosen first; the card button or a second click on the chosen row starts it
                // (the second click is ours: the original starts through `ButtonOk`).
                if base == "GridChallenges"
                    && let Some(i) = pick.filter(|i| Some(*i) != self.browse_focus && self.browse_cards.get(*i).is_some_and(|c| c.file.is_some()))
                {
                    self.browse_select(i);
                    return Vec::new();
                }
                match pick.and_then(|i| self.browse_cards.get(i)).cloned() {
                    Some(BrowseCard { dir: Some((_, d)), .. }) => {
                        self.browse_dir = Some(d);
                        self.browse_page = 0;
                        self.browse_focus = None;
                        self.build(catalog);
                    }
                    Some(BrowseCard { file: Some(f), .. }) => {
                        if self.browse_edit {
                            self.browse_edit = false;
                            return vec![Request::Editor(if std::mem::take(&mut self.editor_simple) {
                                EditorStart::OpenSimple(f.path)
                            } else {
                                EditorStart::Open(f.path)
                            })];
                        }
                        if self.hotseat_pick {
                            return self.start_series(vec![f.path], catalog);
                        }
                        match self.cup_pick() {
                            Some(menu_cup::Pick::Chosen) => {
                                self.cup_choose(pick.unwrap_or_default(), catalog);
                                return Vec::new();
                            }
                            Some(menu_cup::Pick::Next) => {
                                self.nav.stack.pop();
                                return self.cup_start_next(f.path, catalog);
                            }
                            None => {}
                        }
                        return self.start_track(f.path, catalog);
                    }
                    _ => {}
                }
            }
            ("FramePlayChallenge2", "ButtonSelectAll") => {
                self.browse_dir = None;
                self.browse_page = 0;
                self.browse_focus = None;
                self.build(catalog);
            }
            ("FramePlayChallenge2", "ButtonFlat") => {
                self.browse_flat = !self.browse_flat;
                self.browse_page = 0;
                self.browse_focus = None;
                self.build(catalog);
            }
            ("FramePlayChallenge2", "ButtonUp") => {
                self.browse_dir = if self.browse_dir.is_some() { self.browse_up.clone() } else { None };
                self.browse_page = 0;
                self.browse_focus = None;
                self.build(catalog);
            }
            ("FramePlayChallenge2", "ButtonRefresh") => self.build(catalog),
            ("FramePlayChallenge2", b) if b.ends_with("Page") => {
                let pages = self.browse_view(catalog).pages;
                self.browse_page = match b {
                    "ButtonFirstPage" => 0,
                    "ButtonLastPage" => pages - 1,
                    "ButtonPrevPage" => self.browse_page.saturating_sub(1),
                    "ButtonFastPrevPage" => self.browse_page.saturating_sub(FAST_PAGES),
                    "ButtonFastNextPage" => (self.browse_page + FAST_PAGES).min(pages - 1),
                    _ => (self.browse_page + 1).min(pages - 1),
                };
                self.browse_focus = None;
                self.build(catalog);
            }
            ("FrameViewReplay2", "GridReplays") => match index.or(self.replay_focus).and_then(|i| self.replay_cards.get(i)).cloned() {
                Some(ReplayCard { dir: Some((_, d)), .. }) => {
                    self.replay_dir = Some(d);
                    self.replay_page = 0;
                    self.replay_focus = None;
                    self.replay_sel.clear();
                    self.build(catalog);
                }
                // In the replay editor's browser a click marks or unmarks the replay.
                Some(ReplayCard { file: Some(r), .. }) => {
                    if !self.replay_sel.remove(&r.path) {
                        self.replay_sel.insert(r.path);
                    }
                    let page = self.replay_page;
                    self.build(catalog);
                    self.replay_page = page;
                }
                _ => {}
            },
            // The first marked replay of the listing opens the replay dialog; none marked: message.
            ("FrameViewReplay2", "CardOk") => {
                let first = self.replay_files.iter().find(|(p, _)| self.replay_sel.contains(p)).cloned();
                let Some((path, time_ms)) = first else {
                    if let Some(s) = self.data.as_ref().and_then(|d| screens::message(&d.set, "You must select at least one replay!")) {
                        self.video_message = true;
                        self.show(s);
                    }
                    return Vec::new();
                };
                let name = path.file_name().map(|n| strip_suffix_ci(&n.to_string_lossy(), ".replay.gbx").to_string()).unwrap_or_default();
                let r = ReplayRow { name, path, time_ms };
                let time = r.time_ms.map(replay_time).unwrap_or_default();
                if let (Some(d), Some(mut s)) = (self.data.as_ref(), self.screen.clone())
                    && screens::replay_operations(&mut s, &d.set, &time)
                {
                    self.show(s);
                    self.replay_pick = Some(r);
                    self.sounds.push(UiSound::DialogShown);
                } else {
                    self.raced = true;
                    self.sounds.push(UiSound::StartChallenge);
                    return vec![Request::Replay(r.path)];
                }
            }
            ("FrameViewReplay2", "ButtonUp") => {
                self.replay_dir = if self.replay_dir.is_some() { self.replay_up.clone() } else { None };
                self.replay_page = 0;
                self.replay_focus = None;
                self.replay_sel.clear();
                self.build(catalog);
            }
            ("FrameViewReplay2", "ButtonRefresh") => {
                self.replay_sel.clear();
                self.build(catalog);
            }
            ("FrameViewReplay2", b) if b.ends_with("Page") => {
                let pages = self.replay_view(catalog).pages;
                self.replay_page = match b {
                    "ButtonFirstPage" => 0,
                    "ButtonLastPage" => pages - 1,
                    "ButtonPrevPage" => self.replay_page.saturating_sub(1),
                    "ButtonFastPrevPage" => self.replay_page.saturating_sub(FAST_PAGES),
                    "ButtonFastNextPage" => (self.replay_page + FAST_PAGES).min(pages - 1),
                    _ => (self.replay_page + 1).min(pages - 1),
                };
                self.replay_focus = None;
                self.build(catalog);
            }
            // The first replay decides, all are marked or all are cleared.
            ("FrameViewReplay2", "ButtonSelectAll") => {
                let all_marked = self.replay_files.first().is_some_and(|(p, _)| self.replay_sel.contains(p));
                self.replay_sel.clear();
                if !all_marked {
                    self.replay_sel.extend(self.replay_files.iter().map(|(p, _)| p.clone()));
                }
                let page = self.replay_page;
                self.build(catalog);
                self.replay_page = page;
            }
            ("FrameViewReplay2", "ButtonFlat") => {
                self.replay_flat = !self.replay_flat;
                self.replay_page = 0;
                self.replay_focus = None;
                self.replay_sel.clear();
                self.build(catalog);
            }
            ("FrameVehicleProfile", "CardPaint") => {
                // The painter opens the chosen skin of the shown vehicle.
                let env = VEHICLE_ENVIRONMENTS[self.vehicle.min(VEHICLES.len() - 1)];
                return vec![Request::Editor(EditorStart::Painter(env.to_string(), self.garage_zip.clone()))];
            }
            ("FrameVehicleProfile", "FrameVehicles>GridCards") => {
                self.vehicle = index.unwrap_or(0).min(VEHICLES.len() - 1);
                self.skin_page = 0;
                self.build(catalog);
            }
            ("FrameVehicleProfile", "FrameSkins>GridCards") => {
                let folder = VEHICLES[self.vehicle.min(VEHICLES.len() - 1)];
                let pick = index.and_then(|i| self.skin_files(folder).into_iter().nth(self.skin_page * SKIN_PAGE + i));
                if let Some(f) = pick {
                    if self.paint_editor {
                        self.paint_skins.insert(folder.to_string(), f);
                        self.build(catalog);
                        return Vec::new();
                    }
                    self.profile.skins.insert(folder.to_string(), f);
                    self.build(catalog);
                    return vec![Request::Profile(self.profile.clone())];
                }
            }
            ("FrameVehicleProfile", b) if b.ends_with("Page") => {
                let folder = VEHICLES[self.vehicle.min(VEHICLES.len() - 1)];
                let last = self.skin_files(folder).len().div_ceil(SKIN_PAGE).max(1) - 1;
                self.skin_page = match b {
                    "ButtonFirstPage" => 0,
                    "ButtonLastPage" => last,
                    "ButtonPrevPage" => self.skin_page.saturating_sub(1),
                    "ButtonFastPrevPage" => self.skin_page.saturating_sub(FAST_PAGES),
                    "ButtonFastNextPage" => (self.skin_page + FAST_PAGES).min(last),
                    _ => (self.skin_page + 1).min(last),
                };
                self.build(catalog);
            }
            ("FrameSolo", "ButtonPrev" | "ButtonNext") => {
                // analysis of the original executable takes no page while one is moving.
                if self.solo_slide.is_some() {
                    return Vec::new();
                }
                let last = self.solo_pages.max(1) - 1;
                let next = base == "ButtonNext";
                let page = if next { (self.solo_page + 1).min(last) } else { self.solo_page.saturating_sub(1) };
                let left = self.screen.as_ref().filter(|_| page != self.solo_page).cloned();
                self.solo_page = page;
                self.solo_sel = None;
                self.build(catalog);
                self.solo_slide = left.and_then(|s| PageSlide::new(s, next));
            }
            _ => {
                self.probe_unbound = true;
                eprintln!("Menu: {frame}/{id} is not bound in the client yet")
            }
        }
        Vec::new()
    }

    /// Current stick settings (sensitivity, dead zone) and profile options, for the original
    /// inputs and "Advanced" pages.
    pub fn set_settings(&mut self, s: &tmf_ui::Settings) {
        self.controls = (s.controls.sensitivity, s.controls.dead_zone);
        if self.bindings_source != s.controls {
            // Another settings screen may have changed only the maps: the list follows them.
            self.bindings_source = s.controls.clone();
            self.bindings = s.controls.clone();
            self.bindings.sync_list();
        }
        self.net_addresses(&s.network.last_addresses);
        self.net_list(s.network.server_list.as_deref());
        self.graphics = s.graphics.clone();
        (self.sound_vol, self.music_vol) = (s.audio.effects, s.audio.music);
        #[cfg(feature = "mods")]
        if self.addons != s.addons {
            self.addons = s.addons.clone();
        }
        #[cfg(feature = "mods")]
        if self.race_modes != s.race_modes {
            self.race_modes = s.race_modes.clone();
        }
        if self.profile != s.profile {
            self.profile = s.profile.clone();
        }
    }

    /// Connected gamepads as the settings know them; each has a page of its own among the inputs.
    pub fn set_key_pads(&mut self, pads: Vec<(usize, PadId)>, catalog: &Catalog) {
        if self.key_pads == pads {
            return;
        }
        let shown = self.key_pages().into_iter().nth(self.key_page);
        self.key_pads = pads;
        let pages = self.key_pages();
        self.key_page = shown.and_then(|s| pages.iter().position(|p| *p == s)).unwrap_or(0);
        let modal = self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some());
        let same = |s: &Seat| pages.iter().any(|(p, _)| p == s);
        let gone = matches!(&self.key_capture, Some(KeyCapture::Waiting(KeyRow::Player(s, _)) | KeyCapture::Confirm { row: KeyRow::Player(s, _), .. } | KeyCapture::Defaults(s)) if !same(s) && *s != Seat::Pads);
        if self.nav.current() == "FrameConfigureInputs" && self.race.is_none() && (!modal || gone) {
            self.build(catalog);
        }
    }

    /// The keys were changed outside the game: the open page that names them shows the new ones.
    pub fn keys_changed(&mut self, s: &tmf_ui::Settings, catalog: &Catalog) {
        self.set_settings(s);
        let modal = self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some());
        if matches!(self.nav.current(), "FrameConfigureInputs" | "FrameSplitScreenCreate") && self.race.is_none() && !modal {
            self.build(catalog);
        }
    }

    /// Whose keys the device of a split-screen seat has.
    fn key_seat(&self, d: crate::split::Device) -> Option<Seat> {
        match d {
            crate::split::Device::Pad(id) => self.key_pads.iter().find(|(i, _)| *i == id).map(|(_, p)| Seat::Pad(p.clone())),
            d => d.seat(),
        }
    }

    /// The rows of a player: first the original's list with its own actions in the original's order, then the pages of the
    /// halves of the keyboard and of the gamepads. The keys of the game modes show once one is added.
    fn key_rows(&self, seat: &Seat) -> Vec<KeyRow> {
        let modes = self.addons.any();
        let own = |a: &PlayerAction| modes || !a.of_modes();
        match seat {
            Seat::Keyboard => {
                let listed = page_actions().map(|(name, analog)| KeyRow::Listed(name, analog));
                listed.chain(PlayerAction::MODES.into_iter().filter(own).map(|a| KeyRow::Player(Seat::Keyboard, a))).collect()
            }
            _ => PlayerAction::ALL.into_iter().filter(own).map(|a| KeyRow::Player(seat.clone(), a)).collect(),
        }
    }

    /// The pages of the inputs: whose keys, and the first row.
    fn key_pages(&self) -> Vec<(Seat, usize)> {
        let mut seats = vec![Seat::Keyboard];
        // The phone has no split screen.
        if !cfg!(target_os = "android") {
            seats.extend([Seat::Left, Seat::Right]);
        }
        seats.extend(self.key_pads.iter().map(|(_, p)| Seat::Pad(p.clone())));
        seats.into_iter().flat_map(|s| (0..self.key_rows(&s).len()).step_by(screens::KEY_ROWS).map(move |r| (s.clone(), r)).collect::<Vec<_>>()).collect()
    }

    fn page_rows(&self) -> Vec<KeyRow> {
        let Some((seat, first)) = self.key_pages().into_iter().nth(self.key_page) else { return Vec::new() };
        self.key_rows(&seat).into_iter().skip(first).take(screens::KEY_ROWS).collect()
    }

    /// The original's inputs page: the actions and their inputs from the settings' binding list, in the original's order
    /// (`Controls::shown_bindings`), and after them the same page for each player of a split screen.
    fn controls_screen(&mut self) -> Option<Screen> {
        let pages = self.key_pages();
        self.key_page = self.key_page.min(pages.len() - 1);
        let set = &self.data.as_ref()?.set;
        let tr = |m: &str| set.assets.catalog.tr(m).to_string();
        let shown = |row: &KeyRow| match row {
            KeyRow::Listed(name, _) => self.bindings.shown_bindings(name, self.pad_present).iter().map(|b| input_label(b.device, &b.input)).collect(),
            KeyRow::Player(seat, a) => {
                let of = |s: &Seat| self.bindings.player_inputs(s, *a).iter().map(|i| player_label(s.device(), i, &tr)).collect::<Vec<_>>();
                let pads = if *seat == Seat::Keyboard && self.pad_present { of(&Seat::Pads) } else { Vec::new() };
                of(seat).into_iter().chain(pads).collect()
            }
        };
        let rows: Vec<(String, Vec<String>)> = self.page_rows().iter().map(|r| (r.label(), shown(r))).collect();
        let title = match &pages[self.key_page].0 {
            Seat::Left => screens::LEFT_HALF,
            Seat::Right => screens::RIGHT_HALF,
            Seat::Pad(p) => &p.name,
            Seat::Keyboard | Seat::Pads => screens::CONTROLS_TITLE,
        };
        screens::controls_page(set, title, &rows, (self.key_page, pages.len()))
    }

    /// The inputs page with a binding dialog over it.
    fn show_key_capture(&mut self, c: KeyCapture) {
        let Some(mut page) = self.controls_screen() else { return };
        let Some(set) = self.data.as_ref().map(|d| &d.set) else { return };
        let dialog = match &c {
            KeyCapture::Waiting(_) => screens::key_prompt(set),
            KeyCapture::Confirm { row, device, input, clash } => {
                let tr = |m: &str| set.assets.catalog.tr(m).to_string();
                let label = if matches!(row, KeyRow::Player(..)) { player_label(*device, input, &tr) } else { input_label(*device, input) };
                let row = tr(&row.label());
                let text = match clash {
                    Clash::Owner(o) => {
                        let does = match o.job {
                            Job::Listed(name) => tr(name),
                            Job::Player(a) => tr(&KeyRow::Player(Seat::Left, a).label()),
                            Job::Fixed(what) => tr(&format!("|Keys|{what}")),
                        };
                        let does = match o.player {
                            Some(Seat::Left) => tr(screens::OF_LEFT).replace("%1", &does),
                            Some(_) => tr(screens::OF_RIGHT).replace("%1", &does),
                            None => does,
                        };
                        screens::tr_args(set, "The input <%1>\nis already assigned to <%2>.\n Do you really want\n to assign it to <%3> ?", &[&label, &does, &row])
                    }
                    Clash::StickyKeys => screens::tr_args(set, screens::STICKY_KEYS, &[&label, &row]),
                };
                screens::ask_yes_no(set, &text)
            }
            KeyCapture::Reserved(label) => screens::message(set, &screens::tr_args(set, "The input <%1> is reserved.\n You can't use it.", &[label])),
            KeyCapture::Defaults(_) => screens::ask_yes_no(set, "Restore default controls\nand discard your current settings ?"),
        };
        let Some(dialog) = dialog else { return };
        page.overlay_screen(dialog);
        self.show(page);
        self.key_capture = Some(c);
        self.sounds.push(UiSound::DialogShown);
    }

    /// The inputs page waits for an input ("Press new key"): the client hands every key and pad input to
    /// [`MenuFront::capture_input`] instead of the menu navigation.
    pub fn capturing_input(&self) -> bool {
        matches!(self.key_capture, Some(KeyCapture::Waiting(_)))
    }

    /// A key (winit name) or pad input (gilrs name; `analog` for an axis past 0.75) while
    /// [`MenuFront::capturing_input`]. As in the original Escape on the
    /// keyboard cancels and an input of the other kind (axis for a button action and back) is ignored; then
    /// the assignment check decides: free or the action's own input -> assigned,
    /// a keyboard input of a hidden (`_`) action -> reserved, an input of another action -> question.
    /// The keys of one player wait for that player's device only; `pad` is the settings' id of the pad.
    pub fn capture_input(&mut self, device: BindDevice, pad: Option<&str>, input: &str, analog: bool, catalog: &Catalog) -> Vec<Request> {
        let Some(KeyCapture::Waiting(row)) = self.key_capture.clone() else { return Vec::new() };
        if device == BindDevice::Keyboard && input == "Escape" {
            self.build(catalog);
            return Vec::new();
        }
        let owner = |job, reserved| Owner { player: None, job, reserved };
        let (row, owner) = match row {
            KeyRow::Listed(_, is_analog) if is_analog != analog => return Vec::new(),
            KeyRow::Listed(name, _) => {
                let listed = self.bindings.binding_owner(device, input).filter(|o| *o != name).and_then(|o| INPUT_ACTIONS.iter().map(|(n, _)| *n).find(|n| *n == o));
                let chosen = self.bindings.chosen_owner(device, input).map(|a| owner(Job::Player(a), false));
                let reserved = |o: &str| o.starts_with('_') && device == BindDevice::Keyboard;
                (row, listed.map(|o| owner(Job::Listed(o), reserved(o))).or(chosen))
            }
            KeyRow::Player(seat, a) => {
                let seat = match (&seat, device) {
                    (Seat::Keyboard, BindDevice::Pad) => Seat::Pads,
                    (Seat::Pad(p), BindDevice::Pad) if Some(p.id.as_str()) != pad => return Vec::new(),
                    _ if seat.device() != device => return Vec::new(),
                    _ => seat,
                };
                if analog {
                    return Vec::new();
                }
                let owner = self.bindings.player_owner(&seat, a, input, false);
                (KeyRow::Player(seat, a), owner)
            }
        };
        let clash = match owner {
            Some(o) if o.reserved => {
                self.show_key_capture(KeyCapture::Reserved(input_label(device, input)));
                return Vec::new();
            }
            Some(o) => Some(Clash::Owner(o)),
            None if matches!(row, KeyRow::Player(..)) && opens_sticky_keys(input) => Some(Clash::StickyKeys),
            None => None,
        };
        match clash {
            Some(clash) => {
                self.show_key_capture(KeyCapture::Confirm { row, device, input: input.to_string(), clash });
                Vec::new()
            }
            None => self.assign_binding(&row, device, input, catalog),
        }
    }

    fn assign_binding(&mut self, row: &KeyRow, device: BindDevice, input: &str, catalog: &Catalog) -> Vec<Request> {
        match row {
            KeyRow::Listed(name, _) => self.bindings.assign(name, device, input),
            KeyRow::Player(seat, a) => self.bindings.assign_player(seat, *a, input),
        }
        self.build(catalog);
        vec![Request::Bindings(self.bindings.clone())]
    }

    /// Buttons of the binding dialogs.
    fn key_capture_control(&mut self, base: &str, catalog: &Catalog) -> Vec<Request> {
        match (self.key_capture.clone(), base) {
            (Some(KeyCapture::Confirm { row, device, input, .. }), "ButtonYes") => return self.assign_binding(&row, device, &input, catalog),
            (Some(KeyCapture::Defaults(seat)), "ButtonYes") => {
                match seat {
                    Seat::Keyboard | Seat::Pads => self.bindings.restore_defaults(),
                    _ => self.bindings.reset_player(&seat),
                }
                self.build(catalog);
                return vec![Request::Bindings(self.bindings.clone())];
            }
            (Some(KeyCapture::Waiting(_)), _) => {}
            _ => self.build(catalog),
        }
        Vec::new()
    }

    /// Whether a pad is connected (the page lists pad inputs only then, as the original lists connected devices only).
    pub fn set_pad_present(&mut self, on: bool) {
        self.pad_present = on;
    }

    /// The state the pointer works on: the race dialog, the overlay over the race HUD, or the page.
    fn ui_state(&self) -> &MenuState {
        match (&self.race, &self.hud_bar) {
            (Some(r), _) => &r.state,
            (None, Some(b)) if self.hud_on => b,
            _ => &self.state,
        }
    }

    /// Pointer input over the race HUD: opens and works the system overlay (sound and music sliders, display, window
    /// mode, clock), see [`SystemBar`].
    pub fn hud_pointer(&mut self, input: Input) -> Vec<Request> {
        let (Input::PointerMove(p) | Input::PointerDown(p) | Input::PointerUp(p)) = input else { return Vec::new() };
        if !self.hud_on || self.race.is_some() || self.data.is_none() || !self.takes_pointer() {
            return Vec::new();
        }
        self.cursor = p;
        self.hud_moved = Some(std::time::Instant::now());
        self.bar_pointer();
        self.refresh_bar();
        let vp = self.viewport();
        let Some(st) = self.hud_bar.as_mut() else { return Vec::new() };
        let ev = st.handle(vp, input);
        self.dirty = true;
        if let Some(r) = self.slider_input(&input) {
            return r;
        }
        let Some(Event::Activated(id)) = ev else { return Vec::new() };
        self.sounds.push(UiSound::Valid);
        match id.as_str() {
            "ButtonWindowed" => vec![Request::ToggleFullscreen],
            "ButtonStereoscopy" => self.toggle_stereo(),
            b if SLIDERS.contains(&b) => match self.slider_fraction(b) {
                Some(f) => self.slider_set(b, f),
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    fn hud_bar_open(&mut self) {
        let (Some((s, _)), Some(d)) = (self.hud.as_mut(), self.data.as_ref()) else { return };
        let v = screens::SystemBarValues { sound: self.sound_vol, music: self.music_vol, time: self.clock.clone() };
        s.add_system_bar(&d.set, &v);
        self.hud_bar = Some(MenuState::with_runtime(&s.root, &s.runtime));
        self.dirty = true;
    }

    fn hud_bar_close(&mut self) {
        if self.hud_bar.take().is_some() {
            if let Some((s, _)) = self.hud.as_mut() {
                s.remove_system_bar();
            }
            self.drag = None;
            self.dirty = true;
        }
    }

    /// Timers of the system overlay, once per frame.
    pub fn hud_tick(&mut self) {
        self.refresh_bar();
    }

    fn bar_pointer(&mut self) {
        let at = [self.cursor[0] / self.size.0 as f32, self.cursor[1] / self.size.1 as f32];
        self.bar.pointer(at, std::time::Instant::now());
    }

    /// The pointer is shown over the race: it moved in the last 10 s (the overlay's idle time) or the overlay is open.
    pub fn hud_cursor(&self) -> bool {
        self.hud_on && self.race.is_none() && (self.hud_bar.is_some() || self.hud_moved.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(10)))
    }

    /// A script moves the pointer: shown as after a movement of the real one, which scripted runs do not follow.
    pub fn show_pointer(&mut self) {
        self.hud_moved = Some(std::time::Instant::now());
    }

    /// Where the pointer is on the slider `id` (0 = left .. 1 = right), if it is over it or the slider is being dragged.
    fn slider_fraction(&self, id: &str) -> Option<f32> {
        let st = self.ui_state();
        let t = st.targets.iter().find(|t| t.id == id)?;
        let p = self.viewport().menu(self.cursor[0], self.cursor[1]);
        let r = t.rect;
        let dragging = self.drag.as_deref() == Some(id);
        let inside = p[0] >= r[0] && p[0] <= r[2] && p[1] >= r[1] - 0.02 && p[1] <= r[3] + 0.02;
        // Menu x is mirrored: the left end is the larger x. The cursor centre moves over the inset travel.
        let half = [(r[2] - r[0]) * 0.5, (r[3] - r[1]) * 0.5];
        // The trail colour bar is a quad with a travel of its own.
        let travel = if id == "BgColorTrailSlider" { half[0] * tmf_menu::scene::HUE_TRAVEL } else { tmf_menu::scene::slider_travel(half) };
        let left = (r[0] + r[2]) * 0.5 + travel;
        (inside || dragging).then(|| ((left - p[0]) / (2.0 * travel).max(1e-6)).clamp(0.0, 1.0))
    }

    /// Slider position (0..1) the setting behind `id` has now.
    fn slider_value(&self, id: &str) -> Option<f32> {
        let (s0, s1) = tmf_ui::settings::SENSITIVITY_RANGE;
        let (d0, d1) = tmf_ui::settings::DEAD_ZONE_RANGE;
        Some(match id {
            "SliderSoundVolume" => self.sound_vol,
            "SliderMusicVolume" => self.music_vol,
            "BgColorTrailSlider" => self.profile.trail_hue,
            "SliderAnalogSensitivity" => (self.controls.0 - s0) / (s1 - s0),
            "SliderAnalogDeadZone" => (self.controls.1 - d0) / (d1 - d0),
            "SliderRumbleIntensity" => self.rumble,
            "SliderVideoQuality" => tmf_video::prefs::quality_to_slider(self.video_prefs.quality),
            _ => self.stereo_slot(id).map(|i| self.stereo.sliders[i])?,
        })
    }

    /// Sets the setting behind slider `id` to position `f` (0..1) and redraws the slider and its value entry.
    pub fn slider_set(&mut self, id: &str, f: f32) -> Vec<Request> {
        let f = f.clamp(0.0, 1.0);
        let (s0, s1) = tmf_ui::settings::SENSITIVITY_RANGE;
        let (d0, d1) = tmf_ui::settings::DEAD_ZONE_RANGE;
        let mut entry = None;
        let req = match id {
            "SliderVideoQuality" => {
                video::set_quality(&mut self.video_prefs, f);
                self.paint_video_dialog();
                return Vec::new();
            }
            _ if self.stereo_slot(id).is_some() => {
                let i = self.stereo_slot(id).unwrap_or(0);
                self.stereo.sliders[i] = f;
                entry = Some((screens::STEREO_SLIDERS[i].1, screens::stereo_entry(i, f)));
                None
            }
            "SliderSoundVolume" | "SliderMusicVolume" => {
                if id == "SliderSoundVolume" {
                    self.sound_vol = f;
                } else {
                    self.music_vol = f;
                }
                self.sync_bar();
                Some(Request::Volumes { sound: self.sound_vol, music: self.music_vol })
            }
            "BgColorTrailSlider" => {
                self.profile.trail_hue = f;
                Some(Request::Profile(self.profile.clone()))
            }
            "SliderAnalogSensitivity" => {
                self.controls.0 = s0 + f * (s1 - s0);
                entry = Some(("EntryAnalogSensitivity", format!("{:.1}", self.controls.0)));
                Some(Request::Controls { sensitivity: self.controls.0, dead_zone: self.controls.1 })
            }
            "SliderAnalogDeadZone" => {
                self.controls.1 = d0 + f * (d1 - d0);
                entry = Some(("EntryAnalogDeadZone", format!("{:.0} %", self.controls.1 * 100.0)));
                Some(Request::Controls { sensitivity: self.controls.0, dead_zone: self.controls.1 })
            }
            "SliderRumbleIntensity" => {
                self.rumble = f;
                entry = Some(("EntryRumbleIntensity", format!("{:.0} %", f * 100.0)));
                Some(Request::Rumble(f))
            }
            _ => return Vec::new(),
        };
        let over_hud = self.race.is_none() && self.hud_bar.is_some() && self.hud_on;
        let rt = match (self.race.as_mut(), self.hud.as_mut().filter(|_| over_hud), self.screen.as_mut()) {
            (Some(r), _, _) => Some(&mut r.screen.runtime),
            (None, Some((s, _)), _) => Some(&mut s.runtime),
            (None, None, Some(s)) => Some(&mut s.runtime),
            _ => None,
        };
        if let Some(rt) = rt {
            rt.sliders.insert(format!("/{id}"), f);
            if let Some((e, text)) = entry {
                rt.set(&format!("/{e}"), &text);
            }
            self.dirty = true;
        }
        req.into_iter().collect()
    }

    /// The overlay's glasses button: the exe binds `ButtonStereoscopy` to the action `StereoscopyEnable` (strings at
    /// analysis of the original executable, pushed analysis of the original executable), and the reference copy switched the whole picture to red/cyan
    /// on the click and back on the next (`abgleich/orig/29-systemleiste-3d.png`, `t-3doff.png`); it opens no dialog.
    /// The state is kept (the race menu's 3D dialog shows it); the renderer has no anaglyph image yet.
    fn toggle_stereo(&mut self) -> Vec<Request> {
        self.stereo.on = !self.stereo.on;
        Vec::new()
    }

    /// Index of a slider of the 3D glasses dialog.
    fn stereo_slot(&self, id: &str) -> Option<usize> {
        screens::STEREO_SLIDERS.iter().position(|(s, _)| *s == id)
    }

    /// Mouse drag and arrow keys of the sliders. `CControlSlider`: Left/Right add the
    /// step `-0.1`/`+0.1` to the value, a button press sets the drag flag and follows the
    /// pointer until release. The colour chooser (`CControlColorChooser`) is mouse only.
    fn slider_input(&mut self, input: &Input) -> Option<Vec<Request>> {
        match input {
            Input::PointerDown(_) => {
                let st = self.ui_state();
                self.drag = st.pressed.and_then(|i| st.targets.get(i)).map(|t| t.id.clone()).filter(|id| SLIDERS.contains(&id.as_str()));
                let id = self.drag.clone()?;
                let f = self.slider_fraction(&id)?;
                Some(self.slider_set(&id, f))
            }
            Input::PointerUp(_) => {
                self.drag = None;
                None
            }
            Input::PointerMove(_) => {
                let id = self.drag.clone()?;
                let f = self.slider_fraction(&id)?;
                (self.slider_value(&id).is_none_or(|v| (v - f).abs() > 0.004)).then(|| self.slider_set(&id, f))
            }
            Input::Key(k @ (Key::Left | Key::Right)) => {
                let st = self.ui_state();
                let id = st.focused().map(|t| t.id.clone()).filter(|id| SLIDERS.contains(&id.as_str()) && id != "BgColorTrailSlider")?;
                let step = if *k == Key::Right { SLIDER_STEP } else { -SLIDER_STEP };
                let now = self.slider_value(&id)?;
                Some(self.slider_set(&id, now + step))
            }
            _ => None,
        }
    }

    /// After the environment: the advanced editor asks for the decoration and then the mod (analysis of the original executable
    /// state 0x1362); the painter and the simple editor start at once.
    fn start_new_track(&mut self, painter: bool, collection: String) -> Vec<Request> {
        self.new_track_mod = None;
        self.new_track_ground = None;
        if painter || self.editor_simple {
            return vec![Request::Editor(self.new_start(painter, collection))];
        }
        self.new_track = Some(NewTrack { ask_ground: self.editor_own && collection == "Stadium", open_ground: None, ground: None, collection, mood: None, mods: Vec::new(), page: 0, chosen: None });
        self.paint_new_track();
        Vec::new()
    }

    /// The decoration dialog, or the mod dialog once a decoration is chosen, over the editors page.
    fn paint_new_track(&mut self) {
        let Some(t) = self.new_track.as_ref() else { return };
        let ask_kind = t.open_ground.is_some() && t.ground.is_none();
        let (collection, ask_ground, mood, page, chosen, mods) = (t.collection.clone(), t.ask_ground, t.mood, t.page, t.chosen, t.mods.clone());
        let Some(base) = self.screen.clone() else { return };
        let s = if ask_ground {
            self.data.as_ref().and_then(|d| screens::choose_ground(Some(base), &d.set, "|Modes|Size of the track", &SIZES.map(|g| g.0)))
        } else if ask_kind {
            self.data.as_ref().and_then(|d| screens::choose_ground(Some(base), &d.set, "|Modes|Ground of the track", &GROUNDS.map(|g| g.0)))
        } else if mood.is_none() {
            let mut icons = [None; 4];
            for (i, m) in screens::DECORATION_MOODS.iter().enumerate() {
                icons[i] = self.new_track_icon(&format!("deco:{collection}:{m}"), |set, packs| screens::decoration_icon(set, packs, &collection, m));
            }
            self.data.as_ref().and_then(|d| screens::choose_decoration(base, &d.set, &icons))
        } else {
            let pages = mods.len().div_ceil(screens::MOD_PAGE).max(1);
            let page = page.min(pages - 1);
            let shown: Vec<PathBuf> = mods.iter().skip(page * screens::MOD_PAGE).take(screens::MOD_PAGE).cloned().collect();
            let pics: Vec<Option<usize>> = shown.iter().map(|z| self.mod_icon(z, &collection)).collect();
            let names: Vec<String> = shown.iter().map(|z| z.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).collect();
            let cards: Vec<(&str, Option<usize>)> = names.iter().map(String::as_str).zip(pics).collect();
            let chosen = chosen.and_then(|c| c.checked_sub(page * screens::MOD_PAGE)).filter(|c| *c < screens::MOD_PAGE);
            self.data.as_ref().and_then(|d| screens::choose_mod(base, &d.set, &cards, chosen, (page as u32 + 1, pages as u32)))
        };
        match s {
            Some(s) => {
                // Repaints keep the page under the dialog, not the previous dialog.
                let keep = self.screen.take();
                self.show(s);
                if self.screen.is_none() {
                    self.screen = keep;
                }
                self.sounds.push(UiSound::DialogShown);
            }
            None => self.new_track = None,
        }
    }

    fn new_track_control(&mut self, base: &str, index: Option<usize>, catalog: &Catalog) -> Vec<Request> {
        let Some(t) = self.new_track.as_mut() else { return Vec::new() };
        match (t.mood.is_some(), base) {
            (_, "ButtonCancel") => {
                self.new_track = None;
                self.build(catalog);
                self.sounds.push(UiSound::DialogHidden);
            }
            (false, "GridContainer") if t.ask_ground => {
                let Some((_, cells)) = index.and_then(|i| SIZES.get(i)) else { return Vec::new() };
                (t.ask_ground, t.open_ground) = (false, *cells);
                self.build(catalog);
                self.paint_new_track();
            }
            (false, "GridContainer") if t.open_ground.is_some() && t.ground.is_none() => {
                let Some((_, ground)) = index.and_then(|i| GROUNDS.get(i)) else { return Vec::new() };
                t.ground = Some(*ground);
                self.build(catalog);
                self.paint_new_track();
            }
            (false, "CardsGrid") => {
                let Some(i) = index.filter(|i| *i < screens::DECORATION_MOODS.len()) else { return Vec::new() };
                t.mood = Some(i);
                let collection = t.collection.clone();
                let mods = self.mod_files(&collection);
                if mods.is_empty() {
                    return self.finish_new_track(catalog);
                }
                if let Some(t) = self.new_track.as_mut() {
                    t.mods = mods;
                }
                self.build(catalog);
                self.paint_new_track();
            }
            (true, "GridContainer") => {
                let Some(i) = index else { return Vec::new() };
                let at = t.page * screens::MOD_PAGE + i;
                if at < t.mods.len() {
                    t.chosen = Some(at);
                    self.build(catalog);
                    self.paint_new_track();
                }
            }
            (true, "ButtonOk") => return self.finish_new_track(catalog),
            (true, b) if b.ends_with("Page") => {
                let last = t.mods.len().div_ceil(screens::MOD_PAGE).max(1) - 1;
                t.page = match b {
                    "ButtonFirstPage" => 0,
                    "ButtonLastPage" => last,
                    "ButtonPrevPage" => t.page.saturating_sub(1),
                    "ButtonFastPrevPage" => t.page.saturating_sub(FAST_PAGES),
                    "ButtonFastNextPage" => (t.page + FAST_PAGES).min(last),
                    _ => (t.page + 1).min(last),
                };
                self.build(catalog);
                self.paint_new_track();
            }
            _ => {}
        }
        Vec::new()
    }

    fn finish_new_track(&mut self, catalog: &Catalog) -> Vec<Request> {
        let Some(t) = self.new_track.take() else { return Vec::new() };
        self.build(catalog);
        let mood = t.mood.and_then(|i| screens::DECORATION_MOODS.get(i)).map(|m| m.to_string());
        self.new_track_mod = t.chosen.and_then(|i| t.mods.get(i)).and_then(|z| z.file_name()).map(|n| format!(r"Skins\{}\Mod\{}", t.collection, n.to_string_lossy()));
        self.new_track_ground = t.open_ground.map(|cells| (cells, t.ground.unwrap_or_default()));
        vec![Request::Editor(EditorStart::New(t.collection, mood))]
    }

    /// Cells per side and ground of the last new track, if it lies on open ground, for the editor's `Args::open_ground`.
    pub fn take_new_track_ground(&mut self) -> Option<(u32, Ground)> {
        self.new_track_ground.take()
    }

    /// Whether the track editor that starts now is the one with our additions.
    pub fn take_own_editor(&mut self) -> bool {
        std::mem::take(&mut self.editor_own)
    }

    /// The mod the last new track was started with (`Skins\<Env>\Mod\<name>.zip`), for the editor's `Args::mod_pack`.
    // Called by the client when it starts the editor (`Args::mod_pack`).
    #[allow(dead_code)]
    pub fn take_new_track_mod(&mut self) -> Option<String> {
        self.new_track_mod.take()
    }

    /// Mod zips of `Skins\<collection>\Mod` in the game folder, the player's folders and our downloads. The original's order is not
    /// read; oldest file first matches the first five cards of reference `162536` (**draft**).
    fn mod_files(&self, collection: &str) -> Vec<PathBuf> {
        let Some(d) = self.data.as_ref() else { return Vec::new() };
        let mut roots = vec![tmf_paths::child_ci(&d.game, "GameData")];
        if !self.anonymous {
            roots.extend(tmf_paths::user_dirs_for(self.packs_dir.as_deref()));
            roots.extend(tmf_paths::downloads_dir());
        }
        let mut out: Vec<(std::time::SystemTime, String, PathBuf)> = Vec::new();
        for root in roots {
            let dir = ["Skins", collection, "Mod"].iter().fold(root, |p, c| tmf_paths::child_ci(&p, c));
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.to_ascii_lowercase().ends_with(".zip") && !out.iter().any(|(_, n, _)| n.eq_ignore_ascii_case(&name)) {
                    let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                    out.push((t, name, e.path()));
                }
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase())));
        out.into_iter().map(|(_, _, p)| p).collect()
    }

    /// A mod card's picture: the zip's `Icon.dds`, else the collection's car picture (reference `162536`).
    fn mod_icon(&mut self, zip: &Path, collection: &str) -> Option<usize> {
        let key = format!("mod:{}", zip.display());
        if let Some(&i) = self.new_track_icons.get(&key) {
            return i;
        }
        let img = ["Icon.dds", "icon.dds"]
            .iter()
            .find_map(|n| tmf_lightmap::locate::read_zip_entry(zip, n).ok())
            .and_then(|b| tmf_menu::texture::decode_rgba(&b));
        let i = match img {
            Some(img) => self.data.as_mut().map(|d| d.set.add_texture(img)),
            None => {
                let c = collection.to_string();
                self.new_track_icon(&format!("car:{c}"), |set, packs| screens::collection_picture(set, packs, &c))
            }
        };
        self.new_track_icons.insert(key, i);
        i
    }

    fn new_track_icon(&mut self, key: &str, load: impl FnOnce(&mut tmf_menu::set::MenuSet, &tmf_pak::PackSet) -> Option<usize>) -> Option<usize> {
        if let Some(&i) = self.new_track_icons.get(key) {
            return i;
        }
        let d = self.data.as_mut()?;
        let i = load(&mut d.set, &d.packs);
        self.new_track_icons.insert(key.to_string(), i);
        i
    }

    /// Environment choice of the new-track editor and the painter. Without United the original goes straight to
    /// Stadium (`docs/befund-konto.md` 2.2; for the painter derived, not read).
    fn new_start(&mut self, painter: bool, collection: String) -> EditorStart {
        if painter {
            EditorStart::Painter(collection, None)
        } else if std::mem::take(&mut self.editor_simple) {
            EditorStart::NewSimple(collection)
        } else {
            // Advanced starts ask for the decoration first ([`MenuFront::start_new_track`]).
            EditorStart::New(collection, None)
        }
    }

    fn environment_choice(&mut self, painter: bool) -> Vec<Request> {
        if !self.entitlement.allows_environment("Snow") {
            let c = "Stadium".to_string();
            return self.start_new_track(painter, c);
        }
        self.environment_dialog();
        self.choosing_painter = painter;
        Vec::new()
    }

    /// The environment choice over the upload slots page.
    fn slot_environment_dialog(&mut self) {
        let Some(d) = self.data.as_mut() else { return };
        let pics = self.env_pictures.get_or_insert_with(|| {
            screens::ENVIRONMENTS.iter().map(|(_, coll)| screens::environment_picture(&mut d.set, &d.packs, coll)).collect()
        });
        let envs: Vec<(&str, Option<usize>)> = screens::ENVIRONMENTS.iter().zip(pics.iter()).map(|((n, _), p)| (*n, *p)).collect();
        if let Some(s) = screens::challenge_slots_environment(&d.set, &UPLOAD_SLOTS_EMPTY, &envs) {
            self.show(s);
            self.sounds.push(UiSound::DialogShown);
        }
    }

    /// "Load Track": the editor's own tracks first, then the player's tracks of the index.
    fn environment_dialog(&mut self) {
        let Some(d) = self.data.as_mut() else { return };
        let pics = self.env_pictures.get_or_insert_with(|| {
            screens::ENVIRONMENTS.iter().map(|(_, coll)| screens::environment_picture(&mut d.set, &d.packs, coll)).collect()
        });
        let envs: Vec<(&str, Option<usize>)> = screens::ENVIRONMENTS.iter().zip(pics.iter()).map(|((n, _), p)| (*n, *p)).collect();
        if let Some(s) = screens::editors_environment(&d.set, &envs) {
            self.show(s);
        }
    }

    /// Whether the system overlay is to be drawn now ([`SystemBar`]). It stays open while the profile choice at the
    /// start or the display settings are up. A phone has no pointer to hover with: there the main page keeps it open
    /// (deviation).
    fn bar_wanted(&mut self) -> bool {
        static ALWAYS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let always = *ALWAYS.get_or_init(|| std::env::var_os("TMF_SYSTEM_BAR").is_some());
        let force = match (&self.race, self.hud_on) {
            (Some(_), _) => always,
            (None, true) => false,
            (None, false) => {
                always || self.startup_choice || self.display_base.is_some() || (cfg!(target_os = "android") && self.nav.current() == "FrameMain")
            }
        };
        self.bar.update(force, std::time::Instant::now())
    }

    /// Adds or removes the overlay of what is on screen: the race menu, the race HUD or the page.
    fn refresh_bar(&mut self) {
        let on = self.bar_wanted();
        if self.race.is_some() {
            self.hud_bar_close();
            self.refresh_race_bar(on);
        } else if self.hud_on {
            match self.hud_bar {
                None if on => self.hud_bar_open(),
                Some(_) if !on => self.hud_bar_close(),
                _ => {}
            }
        } else {
            self.hud_bar_close();
            if on != self.bar_on {
                self.refresh_page_bar(on);
            }
        }
    }

    /// The system overlay over the race menu (`FrameDialogQuitRace`). `FrameSystemOverlay` is the global overlay frame
    /// of the menus (`Interface\Mobil\Control\FrameSystemOverlay.Frame.Gbx`), not a part of one page.
    fn refresh_race_bar(&mut self, on: bool) {
        let Some(r) = self.race.as_ref() else { return };
        let open = r.screen.root.find(tmf_menu::interact::SYSTEM_OVERLAY).is_some();
        let on = on && matches!(r.kind, RaceKind::Menu | RaceKind::NetMenu);
        if on == open {
            return;
        }
        let v = screens::SystemBarValues { sound: self.sound_vol, music: self.music_vol, time: self.clock.clone() };
        let (Some(r), Some(d)) = (self.race.as_mut(), self.data.as_ref()) else { return };
        if on {
            r.screen.add_system_bar(&d.set, &v);
        } else {
            r.screen.remove_system_bar();
        }
        let focus = r.state.focused().map(|t| t.id.clone());
        r.state = MenuState::with_runtime(&r.screen.root, &r.screen.runtime);
        if let Some(f) = focus {
            r.state.focus_id(&f);
        }
        self.dirty = true;
    }

    /// Adds or removes the overlay of the shown page, keeping the focus.
    fn refresh_page_bar(&mut self, on: bool) {
        let (Some(s), Some(d)) = (self.screen.as_mut(), self.data.as_ref()) else { return };
        self.bar_on = on;
        if on {
            let v = screens::SystemBarValues { sound: self.sound_vol, music: self.music_vol, time: self.clock.clone() };
            s.add_system_bar(&d.set, &v);
        } else {
            s.remove_system_bar();
        }
        let focus = self.state.focused().map(|t| t.id.clone());
        self.state = MenuState::with_runtime(&s.root, &s.runtime);
        if let Some(f) = focus {
            self.state.focus_id(&f);
        }
        self.dirty = true;
    }

    fn show(&mut self, mut s: Screen) {
        if !matches!(self.nav.current(), "FrameMain" | "FrameVehicleProfile" | "FrameConfigureInputs") {
            self.bar.leave_start();
        }
        self.solo_slide = None;
        self.bar_on = self.bar_wanted();
        if let Some(d) = self.data.as_ref() {
            if self.bar_on {
                let v = screens::SystemBarValues { sound: self.sound_vol, music: self.music_vol, time: self.clock.clone() };
                s.add_system_bar(&d.set, &v);
            } else {
                s.remove_system_bar();
            }
        }
        self.state = MenuState::with_runtime(&s.root, &s.runtime);
        self.state.focus_default(&s.root, &s.runtime);
        if self.takes_pointer() {
            let vp = self.viewport();
            self.state.handle(vp, Input::PointerMove(self.cursor));
        }
        self.screen = Some(s);
        self.dirty = true;
    }

    /// Builds the screen of the navigator's current frame.
    fn build(&mut self, catalog: &Catalog) {
        self.net_page_built();
        self.asking_quit = false;
        self.asking_update = None;
        self.asking_mode = None;
        self.picker = None;
        self.choice = None;
        self.profile_dialog = None;
        self.ghost_dialog = None;
        self.choosing_editor = false;
        self.choosing_painter = false;
        if self.nav.current() != "FrameSoloCampaign" {
            self.modes_open = false;
        }
        self.display_base = None;
        self.replay_pick = None;
        self.video_dialog = false;
        self.video_typing = None;
        self.split_typing = None;
        self.video_message = false;
        if self.nav.current() != "FramePlayChallenge2" {
            self.browse_edit = false;
        }
        self.key_capture = None;
        self.hotseat_slot = None;
        self.hotseat_typing = None;
        self.split_slot = None;
        self.hotseat_message = false;
        if matches!(self.nav.current(), "FrameHotSeatCreate" | SPLIT_FRAME) {
            self.save_party();
        }
        if self.nav.current() != "FrameConfigureInputs" {
            self.key_page = 0;
        }
        if matches!(self.nav.current(), "FrameMain" | "FrameMultiLocal" | "FrameHotSeatCreate" | SPLIT_FRAME) {
            self.hotseat_pick = false;
            self.split_pick = false;
        }
        if matches!(self.nav.current(), "FrameMain" | "FrameMultiLocal" | "FrameSolo" | "FrameSoloCampaign") {
            self.split_track = None;
        }
        if self.nav.current() != "FrameVehicleProfile" {
            self.paint_editor = false;
        }
        let frame = self.nav.current().to_string();
        self.search.enter(crate::browser_search::List::of_frame(&frame));
        if matches!(frame.as_str(), "FrameSoloCampaign" | "FrameSolo") {
            self.load_user_campaigns();
            self.own_campaigns.get_or_insert_with(|| crate::campaigns::load(&self.addons));
            self.load_official_campaigns();
        }
        // TMF_MENU_DEMO_DATA: menu-demo's placeholder data everywhere, for pixel comparisons with its shots.
        let demo = std::env::var_os("TMF_MENU_DEMO_DATA").is_some();
        let screen = match frame.as_str() {
            "FrameSolo" if !demo => self.solo_screen(catalog),
            "FrameViewReplay2" if !demo => self.replay_screen(catalog),
            "FramePlayChallenge2" if !demo => self.browse_screen(catalog),
            "FramePlaylistChoose" => self.playlist_screen(catalog),
            "FrameConfigureInputs" => self.controls_screen(),
            "FrameVehicleProfile" if !demo => self.vehicles_screen(),
            "FrameStatistics" if !demo => self.statistics_screen(catalog),
            "FrameProfile2" if !demo => self.profile_screen(),
            "FrameHotSeatCreate" => self.hotseat_screen(),
            "FrameNetworkLan" | "FrameNetworkCreate" | screens::ONLINE_FRAME | screens::LOBBY_FRAME | screens::GAME_FRAME => self.net_screen(),
            SPLIT_FRAME => self.split_screen(),
            menu_cup::CUP_FRAME => self.cup_screen(),
            menu_cup::NEXT_FRAME => self.cup_next_screen(),
            "FrameChallengeSlots" => self.data.as_ref().and_then(|d| screens::challenge_slots(&d.set, &UPLOAD_SLOTS_EMPTY)),
            "FrameProfileAdvanced" => {
                let p = &self.profile;
                let v = screens::AdvancedValues {
                    trail_hue: p.trail_hue,
                    solo_opponents: p.solo_opponents,
                    show_avatars: p.show_avatars,
                    chat: p.chat,
                    custom_car_models: p.custom_car_models,
                    unlimited_horns: p.unlimited_horns,
                };
                self.data.as_ref().and_then(|d| screens::profile_advanced(&d.set, &v))
            }
            f => {
                let medals = (f == "FrameSoloCampaign").then(|| self.campaign_medals(catalog));
                let campaign_list = (f == "FrameSoloCampaign").then(|| self.data.as_ref().map(|d| self.campaign_choices(&campaigns_root(&d.game)))).flatten();
                let Some(d) = self.data.as_mut() else { return };
                let preset = match f {
                    "FrameMain" => Some("main"),
                    "FrameSoloCampaign" => Some("campaigns"),
                    "FrameProfile2" => Some("profile"),
                    "FrameVehicleProfile" => Some("vehicles"),
                    "FrameEditors" => Some("editors"),
                    "FrameMultiLocal" => Some("party"),
                    "FrameSolo" => Some("solo"),
                    "FrameViewReplay2" => Some("replays"),
                    "FramePlayChallenge2" => Some("browse"),
                    "FrameCredits1" => Some("credits"),
                    "FrameStatistics" => Some("statistics"),
                    _ => None,
                };
                if let Some(l) = &campaign_list {
                    self.campaign_page = self.campaign_page.min(l.len().div_ceil(screens::CAMPAIGN_PAGE).max(1) - 1);
                }
                match preset {
                    Some(p) => (if let Some(list) = &campaign_list {
                        screens::campaigns_page(&mut d.set, list, self.campaign_page)
                    } else {
                        screens::by_name(&mut d.set, &d.packs, &d.game, p)
                    })
                    .map(|mut s| {
                        if let Some(m) = medals {
                            // The ranking, zone and ladder of the page are online data: hidden offline.
                            for id in ["GridRankings", "GridZones", "PagerGridZones", "LabelLadder", "GridLadder"] {
                                s.runtime.hide(id);
                            }
                            s.runtime.set("/EntryMedals", &m.to_string());
                        }
                        s
                    }),
                    None => Screen::new(&d.set, f),
                }
            }
        };
        let screen = match screen {
            Some(s) if self.modes_open && frame == "FrameSoloCampaign" => {
                let mut s = screens::campaign_modes(s, &|m| self.entitlement.allows_mode(m));
                // The original keeps the campaign page's subtitle ("Choose a campaign", translated by the catalogue) and
                // shows `CardBrowse` only on the campaign list (`abgleich/paare/03`).
                s.runtime.set("CardHeader/EntryStrInt2", "Choose a campaign");
                s.runtime.hide("CardBrowse");
                Some(s)
            }
            other => other,
        };
        match screen {
            Some(mut s) => {
                s.grey_unavailable(&frame);
                if self.split_pick && matches!(frame.as_str(), "FrameSoloCampaign" | "FrameSolo") {
                    screens::mode_header(&mut s, "Split screen", "Inputs");
                }
                if frame == "FrameMain" && self.plugin_card {
                    crate::plugin_card::add(&mut s);
                }
                if frame == "FrameMain" && !demo {
                    self.add_start_page(&mut s);
                }
                if frame == "FrameEditors" {
                    // The original shows the card only with United, offline too.
                    s.runtime.disabled.remove("CardUploadableTrack");
                    if !self.entitlement.united() {
                        s.runtime.hide("CardUploadableTrack");
                    }
                    if crate::experiment::unlocks(&self.addons, "track3d") {
                        crate::workshop_page::add_card(&mut s);
                    }
                }
                self.show(s);
            }
            None if self.nav.stack.len() > 1 => {
                eprintln!("Menu: page {frame} is missing in the menu data");
                self.nav.stack.pop();
                self.build(catalog);
            }
            None => self.error = Some(format!("Menu: {frame} missing")),
        }
    }

    /// Campaign files of the player's `Tracks\Campaigns`, read once. Automated runs leave the player's folder out
    /// unless `TMF_USER_DIR` names a test folder.
    fn load_user_campaigns(&mut self) {
        if self.user_campaigns.is_some() {
            return;
        }
        let dir = (!self.anonymous || std::env::var_os("TMF_USER_DIR").is_some())
            .then(|| tmf_paths::tracks_dirs_for(self.packs_dir.as_deref()).into_iter().find_map(|d| tmf_paths::resolve_ci(&d, "Campaigns")))
            .flatten();
        let scan = tmf_library::campaigns_in(&dir.into_iter().collect::<Vec<_>>(), None);
        for (f, why) in &scan.failed {
            eprintln!("user campaign {f}: {why}");
        }
        // The library splits multi-environment files per environment; the menu lists the file once.
        let mut campaigns: Vec<(PathBuf, Vec<Vec<tmf_library::TrackRef>>)> = Vec::new();
        for c in scan.campaigns {
            let n = c.file.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            if !n.ends_with("campaign.gbx") || n.contains("constructioncampaign") {
                continue;
            }
            let groups: Vec<Vec<tmf_library::TrackRef>> = c.groups.into_iter().map(|g| g.tracks).collect();
            match campaigns.iter_mut().find(|(f, _)| *f == c.file) {
                Some((_, have)) => {
                    for (h, g) in have.iter_mut().zip(groups) {
                        h.extend(g);
                    }
                }
                None => campaigns.push((c.file, groups)),
            }
        }
        campaigns.sort_by(|a, b| a.0.cmp(&b.0));
        self.user_campaigns = Some(campaigns);
    }

    /// The campaign files of the game folder, read once (header cache shared with the library).
    fn load_official_campaigns(&mut self) {
        if self.official_campaigns.is_some() {
            return;
        }
        let Some(d) = self.data.as_ref() else { return };
        let root = tmf_paths::resolve_ci(&d.game, "GameData/Tracks/Campaigns").unwrap_or_else(|| d.game.join("GameData").join("Tracks").join("Campaigns"));
        let scan = tmf_library::campaigns_whole_in(&[root], Some(&tmf_library::default_campaign_cache_path()));
        for (f, why) in &scan.failed {
            eprintln!("Campaign {f}: {why}");
        }
        self.official_campaigns = Some(
            scan.campaigns
                .into_iter()
                .map(|c| (c.file, c.id, c.groups.into_iter().map(|g| g.tracks.into_iter().map(|t| PathBuf::from(t.path)).collect()).collect()))
                .collect(),
        );
    }

    /// Track files of difficulty `group` in the order of the campaign file below `root/folder` (inside United the
    /// file of the game mode, `United<Mode>`). The original fills the solo grid from `CGameCtnCampaign`'s challenge
    /// groups, not from the folders: United Race lists Stadium, Island, Desert, then the other environments.
    fn official_group(&self, root: &Path, folder: &str, group: usize) -> Option<Vec<PathBuf>> {
        let dir = root.join(folder);
        let united_id = (folder == "United").then(|| format!("United{}", self.solo_mode.map_or("Race", |m| MODE_DIRS[m.min(MODE_DIRS.len() - 1)])));
        let same_dir = |f: &Path| f.parent().is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&dir.to_string_lossy()));
        let mut found = self.official_campaigns.iter().flatten().filter(|(f, id, _)| same_dir(f) && united_id.as_ref().is_none_or(|u| id.eq_ignore_ascii_case(u)));
        let (_, _, groups) = found.next()?;
        if found.next().is_some() {
            return None;
        }
        groups.get(group).filter(|g| !g.is_empty()).cloned()
    }

    /// The player's campaign files whose tracks this edition can race (Highlands as in [`playable_campaign`]).
    fn user_campaign_files(&self) -> Vec<PathBuf> {
        self.user_campaigns
            .iter()
            .flatten()
            .filter(|(_, groups)| {
                groups.iter().flatten().all(|m| m.environment.can_be_raced() && self.entitlement.allows_environment(m.environment.name()))
            })
            .map(|(f, _)| f.clone())
            .collect()
    }

    /// The cards of the campaign list in their order.
    fn campaign_choices(&self, root: &Path) -> Vec<screens::CampaignEntry> {
        let mut all = screens::campaign_list_with(root, &self.user_campaign_files(), &|c| playable_campaign(&self.entitlement, c));
        all.extend(self.own_entries());
        all
    }

    fn chosen_campaign(&self, root: &Path) -> screens::CampaignEntry {
        self.campaign_choices(root).get(self.campaign).cloned().unwrap_or_else(|| screens::CampaignEntry {
            folder: "Nations".into(),
            name: "Nations".into(),
            icon: "Nations",
            file: None,
        })
    }

    /// Track files of difficulty `group` of campaign `c`: below its folders, or for a player's campaign the maps
    /// its file lists, found by uid below the file's folder.
    fn group_files(&self, root: &Path, c: &screens::CampaignEntry, group: usize) -> Vec<PathBuf> {
        if let Some(own) = self.own_campaign(c) {
            return own.tracks.iter().filter(|t| t.difficulty as usize == group).map(|t| t.file.clone()).collect();
        }
        match &c.file {
            Some(f) => self
                .user_campaigns
                .iter()
                .flatten()
                .find(|(u, _)| u == f)
                .and_then(|(_, groups)| groups.get(group))
                .map(|g| g.iter().map(|m| PathBuf::from(&m.path)).collect())
                .unwrap_or_default(),
            None => self.official_group(root, &c.folder, group).unwrap_or_else(|| {
                let (dirs, series) = self.group_listing(root, &c.folder, group);
                screens::campaign_files_in(&dirs, series)
            }),
        }
    }

    /// Folders (and the Stunts series letter) of difficulty `group` of the chosen campaign; inside United the game mode's folder.
    fn group_listing(&self, root: &Path, name: &str, group: usize) -> (Vec<PathBuf>, Option<char>) {
        let mode = (name == "United").then(|| self.solo_mode.map_or("Race", |m| MODE_DIRS[m.min(MODE_DIRS.len() - 1)]));
        let base = mode.map_or_else(|| root.join(name), |m| root.join(name).join(m));
        if mode == Some("Stunts") {
            return (vec![base], Some((b'A' + group.min(4) as u8) as char));
        }
        (group_dirs(&base, group), None)
    }

    /// Medal levels of the chosen campaign, summed over its difficulty groups (what the solo page counts per group).
    fn campaign_medals(&mut self, catalog: &Catalog) -> u32 {
        let Some(d) = self.data.as_ref() else { return 0 };
        let root = tmf_paths::resolve_ci(&d.game, "GameData/Tracks/Campaigns").unwrap_or_else(|| d.game.join("GameData").join("Tracks").join("Campaigns"));
        let mut c = self.chosen_campaign(&root);
        // The list of campaigns counts for the player, and only what was won in those of the game.
        if self.nav.current() == "FrameSoloCampaign" && self.own_campaign(&c).is_some() {
            c = self.campaign_choices(&root).swap_remove(0);
        }
        let mut sum = 0;
        for g in 0..GROUP_DIRS.len() {
            let files = self.group_files(&root, &c, g);
            self.group_maps.entry(files.clone()).or_insert_with_key(|f| track_files_of(f));
            let refs: Vec<&tmf_library::MapEntry> = self.group_maps[&files].iter().collect();
            sum += self.medals_of(&c, &refs, catalog).into_iter().map(|m| m as u32).sum::<u32>();
        }
        sum
    }

    fn solo_screen(&mut self, catalog: &Catalog) -> Option<Screen> {
        // The header counts the whole campaign, as on the difficulty page before a group is chosen (`abgleich/paare/04`
        // and `05` both show 39).
        let medals = self.campaign_medals(catalog);
        let game = self.data.as_ref()?.game.clone();
        let root = tmf_paths::resolve_ci(&game, "GameData/Tracks/Campaigns").unwrap_or_else(|| game.join("GameData").join("Tracks").join("Campaigns"));
        let c = self.chosen_campaign(&root);
        let key = self.group_key(&root, &c, self.group);
        let files = self.group_files(&root, &c, self.group);
        let own = self.own_campaign(&c).map(|o| o.id.clone());
        let header = self.solo_header();
        let d = self.data.as_mut()?;
        let (mut tracks, maps) = match self.tracks.get(&key) {
            Some(t) => t.clone(),
            None => {
                let previews = screens::campaign_track_previews(&files);
                let maps: Vec<tmf_library::MapEntry> = previews.iter().map(|(m, _)| m.clone()).collect();
                let t = (screens::campaign_tracks_from(&mut d.set, previews), maps);
                self.tracks.insert(key.clone(), t.clone());
                t
            }
        };
        if tracks.len() != maps.len() {
            eprintln!("Menu: {} cards, but {} files in {}", tracks.len(), maps.len(), key.display());
        }
        tracks.truncate(maps.len());
        let refs: Vec<&tmf_library::MapEntry> = maps.iter().collect();
        for (t, m) in tracks.iter_mut().zip(own.as_ref().map_or_else(|| catalog.medals(&refs), |id| catalog.medals_in(id, &refs))) {
            t.medal = m as u8;
        }
        // United and Star Track list one track set per environment: pages of `PAGE` cards.
        self.solo_pages = tracks.len().div_ceil(PAGE).max(1);
        self.solo_page = self.solo_page.min(self.solo_pages - 1);
        let (from, to) = (self.solo_page * PAGE, ((self.solo_page + 1) * PAGE).min(tracks.len()));
        let (group, shown) = if self.group_open { (self.group, from..to) } else { (usize::MAX, 0..0) };
        if !self.group_open {
            self.solo_pages = 1;
        }
        self.solo_paths = maps[shown.clone()].iter().map(|m| m.file.path().to_path_buf()).collect();
        let times = catalog.best_times(own.as_deref(), &refs[shown.clone()]);
        self.solo_tracks = tracks[shown.clone()].iter().zip(times).map(|(t, ms)| (t.name.clone(), ms.map(screens::race_clock))).collect();
        let locked: Vec<bool> = maps[shown.clone()].iter().map(|m| self.split_pick && !self.split_mode.plays_on(m.laps)).collect();
        let mut s = screens::solo(&d.set, group, &tracks[shown], medals, None, (self.solo_page + 1, self.solo_pages))?;
        if let Some(i) = self.solo_sel.filter(|i| *i < self.solo_paths.len()) {
            s.runtime.selected.insert(format!("GridChallenges#{i}"));
            if let Some((name, best)) = self.solo_tracks.get(i).filter(|_| header) {
                screens::solo_chosen(&mut s, &d.set.assets, name, best.as_deref());
            }
        }
        // Laps "takes place on multilap (cyclical) tracks": the others cannot be chosen for it.
        for i in (0..locked.len()).filter(|i| locked[*i]) {
            s.runtime.disabled.insert(format!("GridChallenges#{i}"));
        }
        // The card model has a second `EntryName` in `FrameNone` (white `TextChallengeNameMedalNone`); runtime texts are keyed
        // per card, so it got the name too and covered the card's dark label. The original shows the dark label on cards
        // without a medal, also on never played ones (`abgleich/paare/05`: IslandA1 has no score entry).
        s.runtime.hide("FrameNone>EntryName");
        Some(s)
    }

    /// Only United tells about the chosen track (analysis of the original executable), and only where it is chosen to be raced alone.
    fn solo_header(&self) -> bool {
        self.entitlement.united() && !self.split_pick
    }

    /// A first click on a solo card only chooses it (blue frame, `abgleich/paare/07`); the next click on it starts.
    fn solo_select(&mut self, index: usize) {
        let old = self.solo_sel.replace(index);
        let header = self.solo_header();
        if let Some(s) = self.screen.as_mut() {
            if let (Some((name, best)), Some(d)) = (self.solo_tracks.get(index).filter(|_| header), self.data.as_ref()) {
                screens::solo_chosen(s, &d.set.assets, name, best.as_deref());
            }
            if let Some(o) = old {
                s.runtime.selected.remove(&format!("GridChallenges#{o}"));
            }
            s.runtime.selected.insert(format!("GridChallenges#{index}"));
            self.dirty = true;
        }
    }

    /// Picture of an environment's challenge banner, loaded once.
    fn banner_texture(&mut self, collection: Option<&'static str>) -> Option<usize> {
        let collection = collection?;
        if let Some(t) = self.banner_tex.get(collection) {
            return *t;
        }
        let d = self.data.as_mut()?;
        let t = d.set.add_pack_texture(&d.packs, &format!(r"{collection}\Media\Texture_Menus\BannerChallenge.Texture.gbx"));
        self.banner_tex.insert(collection, t);
        t
    }

    /// The folders and tracks of the browser's folder from the library index: folders first, then the
    /// tracks (`Library::list_dir`); the page `browse_page` as cards.
    fn browse_view(&self, catalog: &Catalog) -> BrowseView {
        use tmf_library::{ListOptions, display_path};
        let lib = catalog.library();
        // The player's `Tracks` is not listed in automated runs; ours joins it as the folder `OpenTMF`.
        let user = if self.anonymous { None } else { tmf_paths::tracks_dirs_for(self.packs_dir.as_deref()).into_iter().find(|d| d.is_dir()) };
        // Our own folders next to the player's `Tracks` (**draft**: the original has the one root `Tracks`).
        let extras: Vec<(&str, PathBuf)> = [("OpenTMF", crate::catalog::editor_tracks_dir()), ("OpenTMF Downloads", crate::catalog::downloads_tracks_dir().filter(|d| d.is_dir()))]
            .into_iter()
            .filter_map(|(n, p)| p.map(|p| (n, p)))
            .collect();
        let pick = self.cup_pick().is_some();
        let opts = ListOptions { flat: self.browse_flat, include_empty_folders: !pick, ..Default::default() };
        // Of a cup, not in the library.
        let mut more = menu_cup::Listing::default();
        let mut folders: Vec<(String, PathBuf)> = Vec::new();
        let mut maps: Vec<(&tmf_library::MapEntry, Option<u32>)> = Vec::new();
        let game_maps: Vec<tmf_library::MapEntry>;
        let (path, up);
        match &self.browse_dir {
            Some(d) if pick && self.cup_lists(d) => {
                more = self.cup_listing(Some(d));
                (path, up) = (more.path.clone(), more.up.clone());
            }
            Some(d) if self.game_tracks().is_some_and(|g| d.starts_with(g)) => {
                let tracks = self.game_tracks().unwrap_or_default();
                (folders, game_maps) = self.game_dir(d);
                maps.extend(game_maps.iter().map(|m| (m, None)));
                path = display_path(&tracks, d).unwrap_or_default();
                up = d.parent().filter(|p| *p != tracks).map(Path::to_path_buf);
            }
            None => {
                for root in user.iter() {
                    let l = lib.list_dir(root, &opts);
                    folders.extend(l.folders.iter().map(|f| (f.name.clone(), f.path.clone())));
                    maps.extend(l.maps.iter().map(|m| (m.map, m.best_ms)));
                }
                for (name, o) in &extras {
                    if self.browse_flat {
                        maps.extend(lib.list_dir(o, &opts).maps.iter().map(|m| (m.map, m.best_ms)));
                    } else {
                        folders.push((name.to_string(), o.clone()));
                    }
                }
                folders.sort_by_key(|(n, _)| n.to_lowercase());
                path = String::new();
                up = None;
            }
            Some(d) => {
                let l = lib.list_dir(d, &opts);
                folders.extend(l.folders.iter().map(|f| (f.name.clone(), f.path.clone())));
                maps.extend(l.maps.iter().map(|m| (m.map, m.best_ms)));
                let extra = extras.iter().find(|(_, o)| d.starts_with(o));
                let (root, prefix) = match extra {
                    Some((name, o)) => (Some(o.as_path()), format!("{name}\\")),
                    None => (user.as_deref(), String::new()),
                };
                path = format!("{prefix}{}", root.and_then(|r| display_path(r, d)).unwrap_or_default());
                let at_root = Some(d.as_path()) == user.as_deref() || extras.iter().any(|(_, o)| d.as_path() == o);
                up = if at_root { None } else { d.parent().map(Path::to_path_buf) };
            }
        }
        if pick {
            if self.browse_dir.is_none() {
                more = self.cup_listing(None);
            }
            maps.retain(|(m, _)| self.cup_drives(m));
            let below = ListOptions { flat: true, ..Default::default() };
            folders.retain(|(_, d)| lib.list_dir(d, &below).maps.iter().any(|m| self.cup_drives(m.map)));
        }
        maps.extend(more.maps.iter().map(|m| (*m, None)));
        if pick && self.browse_flat {
            maps.sort_by_cached_key(|(m, _)| m.name_clean.to_lowercase());
        }
        let s = self.search.search(crate::browser_search::List::Tracks);
        tmf_library::search::apply_to_maps(lib, &s.query, s.order, &mut folders, &mut maps);
        let kept = more.folders.into_iter().filter(|(_, below)| s.query.is_empty() || below.iter().any(|m| s.query.matches(&tmf_library::search::Entry::of_map(m))));
        folders.splice(0..0, kept.map(|(f, _)| f));
        let total = folders.len() + maps.len();
        let pages = total.div_ceil(screens::BROWSE_PAGE).max(1);
        let first = self.browse_page.min(pages - 1) * screens::BROWSE_PAGE;
        let nf = folders.len();
        let mut cards = Vec::new();
        for i in first..(first + screens::BROWSE_PAGE).min(total) {
            cards.push(if i < nf {
                BrowseCard { dir: Some(folders[i].clone()), file: None }
            } else {
                let (m, best) = maps[i - nf];
                BrowseCard { dir: None, file: Some(browse_file(catalog, m, best)) }
            });
        }
        BrowseView { cards, tracks: maps.len(), pages, path, up }
    }

    fn browse_screen(&mut self, catalog: &Catalog) -> Option<Screen> {
        let view = self.browse_view(catalog);
        self.browse_page = self.browse_page.min(view.pages - 1);
        let rows: Vec<screens::BrowseRow> = view
            .cards
            .iter()
            .map(|c| match &c.file {
                None => screens::BrowseRow { name: format!("{}\\", c.dir.as_ref().map_or("", |d| d.0.as_str())), dir: true, gold: String::new(), banner: None, price: None },
                Some(f) => screens::BrowseRow {
                    name: f.name.clone(),
                    dir: false,
                    gold: f.gold.clone(),
                    banner: self.banner_texture(f.collection),
                    price: track_price(&f.path),
                },
            })
            .collect();
        let mut s = screens::browse_tracks(&self.data.as_ref()?.set, &view.path, view.tracks, &rows, (self.browse_page, view.pages), self.browse_edit);
        if let (Some(s), true) = (s.as_mut(), self.browse_flat) {
            s.runtime.selected.insert("ButtonFlat".into());
        }
        // Reference `nacht-2212/hs-05-challenge-gewaehlt.png`.
        if let (Some(s), true) = (s.as_mut(), self.hotseat_pick) {
            self.pick_header(s);
            s.runtime.set("CardHeader/EntryStrInt2", "Select challenges");
        }
        if let (Some(s), Some(p)) = (s.as_mut(), self.cup_pick()) {
            self.cup_browser(s, p, &view.cards);
        }
        self.browse_cards = view.cards;
        self.browse_up = view.up;
        self.browse_version = catalog.version;
        self.browse_focus = None;
        s
    }

    /// The scan in the background finished: a browser page that is open lists the new files.
    pub fn catalog_changed(&mut self, catalog: &Catalog) {
        // A message on the page stays; closing it builds the page anew.
        if self.video_wait.is_some() || self.video_message {
            return;
        }
        let current = self.nav.current();
        if current == "FramePlayChallenge2" && self.browse_version != catalog.version || current == "FrameViewReplay2" && self.replay_version != catalog.version {
            self.build(catalog);
        }
    }

    /// The page behind the race shows what was won in it.
    pub fn race_left(&mut self, catalog: &Catalog) {
        if matches!(self.nav.current(), "FrameSolo" | "FrameSoloCampaign") {
            self.build(catalog);
        }
    }

    /// Picture of a track file, read once.
    fn thumbnail(&mut self, path: &Path) -> Option<usize> {
        if let Some(t) = self.browse_thumbs.get(path) {
            return *t;
        }
        let t = self.data.as_mut().and_then(|d| screens::track_thumbnail(&mut d.set, path));
        self.browse_thumbs.insert(path.to_path_buf(), t);
        t
    }

    /// A click on a track row chooses it (the original marks the card, the focus handler
    /// does nothing): the row stays in its selected look and the detail card shows the track.
    fn browse_select(&mut self, index: usize) {
        if self.nav.current() != "FramePlayChallenge2" || self.screen.is_none() {
            return;
        }
        let Some(f) = self.browse_cards.get(index).and_then(|c| c.file.clone()) else { return };
        let old = self.browse_focus.replace(index);
        let path = f.path.clone();
        let thumbnail = self.thumbnail(&f.path);
        let preview = screens::BrowsePreview { name: f.name, author: f.author, record: f.record, thumbnail, medal: f.medal, copper: track_price(&f.path) };
        if let Some(s) = self.screen.as_mut() {
            if let Some(o) = old {
                s.runtime.selected.remove(&format!("GridChallenges#{o}"));
            }
            s.runtime.selected.insert(format!("GridChallenges#{index}"));
            screens::browse_preview(s, Some(&preview));
            self.dirty = true;
        }
        if self.cup_pick() == Some(menu_cup::Pick::Chosen) {
            let text = if self.cup.has(&path) { screens::CUP_TAKE_OUT } else { screens::CUP_ADD };
            if let Some(s) = self.screen.as_mut() {
                s.runtime.set("ButtonOk/EntryStrInt1", text);
            }
        }
    }

    /// The folders and replays of the replay browser's folder from the library index (`Library::list_dir`):
    /// folders first, then the replays by file name. The root is the player's `Tracks` folder (reference
    /// `screenshot_233211`: `Campaigns\`, `Challenges\`, `Replays\` ... and the replays lying in it), joined by our
    /// own folders (**draft**, like the track browser).
    fn replay_view(&self, catalog: &Catalog) -> ReplayView {
        use tmf_library::{ListOptions, display_path};
        let lib = catalog.library();
        let user = if self.anonymous { None } else { tmf_paths::tracks_dirs_for(self.packs_dir.as_deref()).into_iter().find(|d| d.is_dir()) };
        let extras: Vec<(&str, PathBuf)> = [("OpenTMF", crate::catalog::own_replays_root().filter(|d| d.is_dir())), ("OpenTMF Downloads", crate::catalog::downloads_tracks_dir().filter(|d| d.is_dir()))]
            .into_iter()
            .filter_map(|(n, p)| p.map(|p| (n, p)))
            .collect();
        let opts = ListOptions { flat: self.replay_flat, include_empty_folders: false, ..Default::default() };
        let mut folders: Vec<(String, PathBuf)> = Vec::new();
        let mut files: Vec<&tmf_library::ReplayEntry> = Vec::new();
        let (path, up);
        match &self.replay_dir {
            None => {
                for root in user.iter() {
                    let l = lib.list_dir(root, &opts);
                    folders.extend(l.folders.iter().filter(|f| f.replays > 0).map(|f| (f.name.clone(), f.path.clone())));
                    files.extend(l.replays);
                }
                for (name, o) in &extras {
                    if self.replay_flat {
                        files.extend(lib.list_dir(o, &opts).replays);
                    } else if lib.list_dir(o, &ListOptions { flat: true, ..Default::default() }).replays.is_empty() {
                        // The original lists only folders that hold replays.
                    } else {
                        folders.push((name.to_string(), o.clone()));
                    }
                }
                folders.sort_by_key(|(n, _)| n.to_lowercase());
                path = String::new();
                up = None;
            }
            Some(d) => {
                let l = lib.list_dir(d, &opts);
                folders.extend(l.folders.iter().filter(|f| f.replays > 0).map(|f| (f.name.clone(), f.path.clone())));
                files.extend(l.replays);
                let extra = extras.iter().find(|(_, o)| d.starts_with(o));
                let (root, prefix) = match extra {
                    Some((name, o)) => (Some(o.as_path()), format!("{name}\\")),
                    None => (user.as_deref(), String::new()),
                };
                path = format!("{prefix}{}", root.and_then(|r| display_path(r, d)).unwrap_or_default());
                let at_root = Some(d.as_path()) == user.as_deref() || extras.iter().any(|(_, o)| d.as_path() == o);
                up = if at_root { None } else { d.parent().map(Path::to_path_buf) };
            }
        }
        if self.replay_flat {
            files.sort_by_cached_key(|r| r.file.file_name().to_lowercase());
        }
        let s = self.search.search(crate::browser_search::List::Replays);
        tmf_library::search::apply_to_replays(lib, &s.query, s.order, &mut folders, &mut files);
        let total = folders.len() + files.len();
        let pages = total.div_ceil(PAGE).max(1);
        let first = self.replay_page.min(pages - 1) * PAGE;
        let nf = folders.len();
        let mut cards = Vec::new();
        for i in first..(first + PAGE).min(total) {
            cards.push(if i < nf {
                ReplayCard { dir: Some(folders[i].clone()), file: None }
            } else {
                let r = files[i - nf];
                // Anonymous runs show the track name instead of the file name (autosaves carry the login).
                let name = if self.anonymous {
                    let map = lib.maps_by_uid(&r.map_uid).first().map(|m| m.name_clean.clone()).unwrap_or_default();
                    if map.is_empty() { "Replay - Player".to_string() } else { format!("{map} - Player") }
                } else {
                    strip_suffix_ci(r.file.file_name(), ".replay.gbx").to_string()
                };
                // A run with game modes says so next to its name; its time counts nowhere, but it is shown.
                #[cfg(feature = "mods")]
                let name = r.mods.as_ref().map_or(name.clone(), |m| format!("{name} [{}]", crate::mod_tape::modes_text(&m.modes)));
                ReplayCard { dir: None, file: Some(ReplayRow { name, path: r.file.path().to_path_buf(), time_ms: shown_time(r) }) }
            });
        }
        let all = files.iter().map(|r| (r.file.path().to_path_buf(), shown_time(r))).collect();
        ReplayView { cards, files: all, replays: files.len(), pages, path, up }
    }

    fn replay_screen(&mut self, catalog: &Catalog) -> Option<Screen> {
        let view = self.replay_view(catalog);
        self.replay_page = self.replay_page.min(view.pages - 1);
        let rows: Vec<FileEntry> = view
            .cards
            .iter()
            .map(|c| match (&c.dir, &c.file) {
                (Some((n, _)), _) => FileEntry { name: format!("{n}\\"), time: None, selected: false },
                (_, Some(r)) => FileEntry {
                    name: r.name.clone(),
                    time: Some(r.time_ms.map(replay_time).unwrap_or_default()),
                    selected: self.replay_sel.contains(&r.path),
                },
                _ => FileEntry { name: String::new(), time: None, selected: false },
            })
            .collect();
        let mut s = screens::replays(&self.data.as_ref()?.set, &view.path, view.replays, &rows, (self.replay_page, view.pages))?;
        if self.replay_flat {
            s.runtime.selected.insert("ButtonFlat".into());
        }
        self.replay_cards = view.cards;
        self.replay_files = view.files;
        self.replay_up = view.up;
        self.replay_version = catalog.version;
        self.replay_focus = None;
        Some(s)
    }

    /// Shows the original race HUD with `v` (`None` hides it); `false` while the menus are not
    /// loaded or the HUD frame is missing.
    /// Shows or hides the original loading screen; `false` while the menus are not loaded.
    pub fn set_loading(&mut self, on: bool, env: &str, progress: f32, ready: bool) -> bool {
        if !on {
            self.loading_counted = false;
        }
        if on && !self.loading_counted {
            self.loading_counted = true;
            // Start of a load: the key tips appear for the first `TIPS_LOADS` loads of the profile.
            let n = self.tips_seen.entry(self.profile_active).or_insert(0);
            self.loading_tips_shown = TIPS_WITH_KEYBOARD && *n < TIPS_LOADS;
            *n += 1;
            self.loading = None;
        }
        if on
            && (self.loading.is_none() || self.loading_env != env)
            && let Some(d) = self.data.as_mut()
        {
            // Pictures stay in the set's textures; a missing frame or picture must not be decoded
            // again every frame.
            if d.set.frame("FrameLoading").is_none() {
                return false;
            }
            let tips = *self.loading_tips.get_or_insert_with(|| d.set.add_pack_texture(&d.packs, screens::LOADING_TIPS));
            let picture = *self.loading_pictures.entry(env.to_string()).or_insert_with(|| screens::loading_picture(&mut d.set, &d.packs, env));
            self.loading_env = env.to_string();
            self.loading = screens::loading(&d.set, tips, picture, self.loading_tips_shown);
            if let Some(s) = self.loading.as_mut().filter(|_| !self.load_keys.is_empty()) {
                let tr = |m: &str| d.set.assets.catalog.tr(m).to_string();
                let keys: Vec<_> = self.load_keys.iter().map(|(what, key)| (tr(what), crate::modes::keys::in_words(key, &tr))).collect();
                screens::loading_keys(s, &keys);
            }
            #[cfg(feature = "mods")]
            if let (Some(s), Some((_, Some(c)))) = (self.loading.as_mut(), crate::track3d::title()) {
                crate::workshop_ui::credit(s, &c);
            }
            self.loading_progress = 0.0;
        }
        if on && let Some(s) = self.loading.as_mut() {
            // Redrawn on visible steps only (a pixel of a 1080p bar is below 1/1000).
            if (progress - self.loading_progress).abs() >= 0.002 || progress >= 1.0 && self.loading_progress < 1.0 {
                s.set_progress(progress);
                self.loading_progress = progress;
                self.dirty = true;
            }
        }
        if on && let Some(s) = self.loading.as_mut() {
            let was = self.loading_ready;
            self.loading_ready = ready.then(|| was.unwrap_or_else(std::time::Instant::now));
            let waited = self.loading_ready.map(|t| t.elapsed());
            let lit = waited.is_some_and(screens::press_key_lit);
            screens::set_loading_ready(s, waited, self.loading_tips_shown);
            self.dirty |= was.is_some() != ready || lit != self.loading_lit;
            self.loading_lit = lit;
        }
        let on = on && self.loading.is_some();
        self.dirty |= on != self.loading_on;
        self.loading_on = on;
        on
    }

    /// Name tags over the opponents for the next HUD list (empty: none).
    pub fn set_name_tags(&mut self, tags: Vec<scene::NameTag>) {
        if tags != self.name_tags {
            self.name_tags = tags;
            self.dirty = true;
        }
    }

    pub fn set_server_panels(&mut self, mut v: Option<crate::server_panels::View>) {
        let cards = self.hud.as_ref().map_or(0, |(_, h)| h.positions.len());
        if let Some(top) = v.as_mut().and_then(|v| v.left.as_mut()) {
            *top = crate::server_panels::left_top(cards);
        }
        if v != self.server_panels {
            self.server_panels = v;
            self.dirty = true;
        }
    }

    /// Only over the race display itself: not under a dialog or the table of a cup.
    fn shown_panels(&self) -> Option<&crate::server_panels::View> {
        self.server_panels.as_ref().filter(|_| self.hud_on && self.race.is_none() && !self.loading_on && self.cup_table.is_none())
    }

    /// The button of a server's panel at this pixel of the window.
    pub fn panel_button_at(&self, p: [f32; 2]) -> Option<(usize, usize)> {
        let v = self.shown_panels()?;
        crate::server_panels::button_at(&v.panels, v.left, [p[0] / self.size.0 as f32, p[1] / self.size.1 as f32])
    }

    pub fn set_cup_table(&mut self, table: Option<crate::cup_table::Sheet>) {
        if table != self.cup_table {
            self.cup_table = table;
            self.dirty = true;
        }
    }

    /// `msgid` in the game language (unchanged without menu data).
    pub fn translate(&self, msgid: &str) -> String {
        self.data.as_ref().map_or_else(|| msgid.to_string(), |d| d.set.assets.catalog.tr(msgid).to_string())
    }

    /// Whether opponents carry name tags ("Show opponents names" of the opponent list, solo slot of `ForceDisplayNames`).
    pub fn shows_opponent_names(&self) -> bool {
        self.profile.show_opponent_names
    }

    pub fn set_hud(&mut self, v: Option<&screens::RaceHudValues>) -> bool {
        let Some(v) = v else {
            self.hud_bar_close();
            self.hud_moved = None;
            self.dirty |= self.hud_on;
            self.hud_on = false;
            return false;
        };
        self.bar.leave_start();
        // The player's own card shows the profile's picture (flag or smiley).
        let own = self.profile.avatar.clone();
        let own_icon = v.positions.iter().any(|p| p.active).then(|| self.avatar_icon(&own)).flatten();
        let with_icon;
        let v = match own_icon {
            Some(i) => {
                let mut c = v.clone();
                c.positions.iter_mut().filter(|p| p.active).for_each(|p| p.icon = Some(i));
                with_icon = c;
                &with_icon
            }
            None => v,
        };
        let Some(d) = self.data.as_ref() else { return false };
        if self.hud.is_none() {
            let Some(s) = screens::race_hud(&d.set) else { return false };
            self.hud = Some((s, screens::RaceHudValues::default()));
        }
        let Some((s, shown)) = self.hud.as_mut() else { return false };
        if !self.hud_on || shown != v {
            s.set_race_hud(v);
            // `set_race_hud` clears the hidden ids and texts: the overlay's own come again.
            if self.hud_bar.is_some() {
                let bar = screens::SystemBarValues { sound: self.sound_vol, music: self.music_vol, time: self.clock.clone() };
                s.add_system_bar(&d.set, &bar);
            }
            *shown = v.clone();
            // Under the race menu or result the HUD is not drawn: no new list for its values.
            self.dirty |= self.race.as_ref().is_none_or(|r| r.kind.over_hud());
        }
        self.hud_on = true;
        true
    }

    /// A new draw list when something visible changed since the last one, with the menu set's
    /// textures (indices of the list point into them).
    /// The race menu when open (over the scene), else the race HUD when shown, else the page.
    pub fn draw(&mut self) -> Option<(DrawList, &[Rgba])> {
        let panels = self.shown_panels().cloned();
        let now = std::time::Instant::now();
        if self.solo_slide.as_ref().is_some_and(|s| s.offsets(now).is_none()) {
            self.solo_slide = None;
            self.dirty = true;
        }
        let d = self.data.as_mut()?;
        let hud = self.hud.as_ref().filter(|_| self.hud_on).map(|(s, _)| s);
        let loading = self.loading.as_ref().filter(|_| self.loading_on);
        let (screen, state) = match (&self.race, hud, loading) {
            (_, _, Some(l)) => (l, &self.state),
            (Some(r), _, _) => (&r.screen, &r.state),
            (None, Some(h), _) => (h, &self.state),
            (None, None, None) => (self.screen.as_ref()?, &self.state),
        };
        let over = loading.is_none() && (self.race.is_some() || hud.is_some() || self.garage_on);
        // Behind the pages the renderer draws the planet; the list composes over it like over the race.
        let over = over || (self.planet && screen.runtime.background.is_none());
        // The HUD has no focus: the page's hover state must not leak into it.
        let on_hud = self.race.is_none() && hud.is_some();
        let visuals = if on_hud { self.hud_bar.as_ref().map(MenuState::visuals).unwrap_or_default() } else { state.visuals() };
        let slide = self.solo_slide.as_ref().filter(|_| self.race.is_none() && hud.is_none() && loading.is_none());
        let slide = slide.and_then(|s| Some((s, s.offsets(now)?)));
        let due = self.glow_due.is_some_and(|t| now >= t);
        let lift = self.bar.lift(now);
        if !self.dirty && !due && slide.is_none() && lift == self.bar_lift && self.drawn.as_ref().is_some_and(|(s, o, v)| *s == self.size && *o == over && *v == visuals) {
            return None;
        }
        let (w, h) = self.size;
        let viewer = loading.is_none() && self.race.as_ref().is_some_and(|r| r.kind == RaceKind::Viewer);
        let wanted: &[&str] = if viewer { &screens::REPLAY_VIEWER_CONTROLS } else { &[] };
        let still = FocusClock::default();
        if !on_hud {
            self.glow.tick(screen.root.id.as_deref(), &visuals, (now - self.glow_from).as_secs_f32());
        }
        self.bar_lift = lift;
        let grid = |y| scene::Shift { id: SOLO_GRID, by: [0.0, y], window: true };
        let bar = scene::Shift { id: tmf_menu::interact::SYSTEM_OVERLAY, by: [0.0, lift], window: false };
        let shifts: Vec<_> = std::iter::once(bar).chain(slide.map(|(_, (y, _))| grid(y))).collect();
        let view = scene::View { visuals: &visuals, clock: if on_hud { &still } else { &self.glow }, over, wanted, shifts: &shifts };
        let scene::Drawn { mut list, extents, running } = scene::draw_view(&screen.root, &d.set.assets, &screen.runtime, w, h, &view);
        self.glow_due = (running && !on_hud).then(|| now + GLOW_STEP);
        if over {
            self.viewer_extents = extents;
        }
        if let Some((s, (_, y))) = slide {
            let view = scene::View { visuals: &Default::default(), clock: &still, over: true, wanted: &[], shifts: &[grid(y)] };
            list.quads.append(&mut scene::draw_view(&s.grid, &d.set.assets, &s.runtime, w, h, &view).list.quads);
        }
        // The race HUD stays visible behind the hot seat dialogs (references `nacht-2212/hs-10`, `hs-19`, `hs-21`).
        if let (Some(r), Some(s), None) = (&self.race, hud, loading)
            && r.kind.over_hud()
        {
            let mut q = scene::draw_over_scene(&s.root, &d.set.assets, &s.runtime, w, h, &Default::default()).quads;
            q.append(&mut list.quads);
            list.quads = q;
        }
        // A server's panels lie under everything of the race display.
        if let Some(v) = &panels {
            let art = *self.panel_art.get_or_insert_with(|| crate::server_panels::textures(&mut d.set.textures));
            let mut q = crate::server_panels::quads(v, art, &d.set.assets, w, h);
            q.append(&mut list.quads);
            list.quads = q;
        }
        // The tags live in their own overlay under the interface (`PlayerInfosUpdate`: overlay index 0).
        if loading.is_none() && hud.is_some() && !self.name_tags.is_empty() {
            let mut q = scene::draw_name_tags(&d.set.assets, &self.name_tags, w, h);
            q.append(&mut list.quads);
            list.quads = q;
        }
        if let Some(c) = self.hud.as_ref().and_then(|(_, v)| v.crosshair).filter(|_| self.race.is_none() && hud.is_some() && loading.is_none()) {
            let tex = *self.crosshair.get_or_insert_with(|| crate::crosshair::textures(&mut d.set.textures));
            list.quads.append(&mut crate::crosshair::quads(&c, tex, [0.0, 0.0, w as f32, h as f32]));
        }
        if let Some(v) = self.hud.as_ref().and_then(|(_, v)| v.item.as_ref()).filter(|_| self.race.is_none() && hud.is_some() && loading.is_none()) {
            let art = *self.item_art.get_or_insert_with(|| crate::modes::items::hud::textures(&mut d.set.textures));
            list.quads.append(&mut crate::modes::items::hud::quads(v, art, &d.set.assets, w, h));
        }
        if let Some(v) = self.hud.as_ref().and_then(|(_, v)| v.football.as_ref()).filter(|_| self.race.is_none() && hud.is_some() && loading.is_none()) {
            list.quads.append(&mut crate::modes::football::hud::quads(v, &d.set.assets, w, h));
        }
        if let Some(v) = self.hud.as_ref().and_then(|(_, v)| v.life).filter(|_| self.race.is_none() && hud.is_some() && loading.is_none()) {
            list.quads.append(&mut crate::modes::life::quads(v, w, h));
        }
        let free = self.race.as_ref().map_or(hud.is_some(), |r| r.kind == RaceKind::SplitResult);
        if let Some(t) = self.cup_table.as_ref().filter(|_| free && loading.is_none()) {
            list.quads.append(&mut t.quads(&d.set.assets, w, h));
        }
        // The search bar over the list's title, only on the page itself (Horizon: no dialog in front).
        let bar_page = loading.is_none() && self.race.is_none() && hud.is_none() && screen.runtime.modal.is_none();
        let inp = self.search.list().filter(|_| bar_page).and_then(|l| crate::browser_search::bar_input(&screen.root, &screen.runtime, &d.set.assets, l));
        let mut bar = self.search.quads(inp, &d.set.assets, &mut d.set.textures, w, h);
        list.quads.append(&mut bar);
        self.dirty = false;
        self.drawn = Some((self.size, over, visuals));
        self.blur_wanted = over && list.quads.iter().any(|q| q.blend == tmf_menu::draw::Blend::Blur);
        Some((list, &d.set.textures))
    }

    /// Where the replay viewer's controls are on screen (x0, y0, x1, y1), empty while it is not shown.
    pub fn viewer_rects(&self) -> &[[f32; 4]] {
        let shown = !self.loading_on && self.race.as_ref().is_some_and(|r| r.kind == RaceKind::Viewer);
        if shown { &self.viewer_extents } else { &[] }
    }

    /// Split screen: the race HUD once per player, merged into one list for the `frame`. Each view gets the full-screen HUD
    /// scaled to fit it (the frame's aspect, so glyphs keep their proportions), its groups pinned to the view's edges
    /// ([`crate::split::arrange_view`]) and clipped to the view `[x, y, w, h]`; the track `title` (name, author) is drawn
    /// once, centred at the top of the frame. `None` without menu data.
    pub fn draw_split_hud(
        &mut self,
        views: &[(screens::RaceHudValues, Vec<scene::NameTag>, [u32; 4])],
        title: (&str, &str),
        frame: (u32, u32),
    ) -> Option<(DrawList, &[Rgba])> {
        // Once over all views, not in each of them.
        let table = self.cup_table.take();
        let mut all: Option<DrawList> = None;
        let mut clear = None;
        if let Some((_, _, r)) = views.first() {
            let virt = crate::split::hud_layout_size(frame, (r[2], r[3]));
            self.resize(virt.0, virt.1);
            let t = screens::RaceHudValues { challenge_name: title.0.to_string(), author: title.1.to_string(), ..Default::default() };
            self.set_hud(Some(&t));
            self.set_name_tags(Vec::new());
            self.dirty = true;
            if let Some((mut list, _)) = self.draw() {
                clear = crate::split::centre_title(&mut list, virt, frame.0);
                all = Some(list);
            }
        }
        let own_avatar = self.profile.avatar.clone();
        for (v, tags, r) in views {
            let virt = crate::split::hud_layout_size(frame, (r[2], r[3]));
            self.resize(virt.0, virt.1);
            // The card shows the picture of the view's player (`set_hud` takes it from the profile in use).
            let player = v.positions.iter().find(|p| p.active).map(|p| p.name.as_str());
            self.profile.avatar = self.profiles.iter().find(|p| Some(p.name.as_str()) == player).map(|p| p.avatar.clone()).unwrap_or_default();
            // Not with the groups that move to the view's edges.
            self.set_hud(Some(&screens::RaceHudValues { crosshair: None, item: None, football: None, life: None, ..v.clone() }));
            self.set_name_tags(Vec::new());
            self.dirty = true;
            let Some((mut list, _)) = self.draw() else { continue };
            let place = crate::split::Place { right: r[0] > 0, full_width: r[2] >= frame.0, bottom: r[1] > 0 };
            let clear = clear.map(|c| [c[0] - r[0] as f32, c[1] - r[1] as f32, c[2] - r[0] as f32, c[3] - r[1] as f32]);
            crate::split::arrange_view(&mut list, virt, (r[2], r[3]), place, clear);
            if let Some(d) = self.data.as_ref().filter(|_| !tags.is_empty()) {
                // Anchors are view pixels; sizes follow the scaled HUD.
                let mut q = scene::draw_name_tags(&d.set.assets, tags, virt.0, virt.1);
                q.append(&mut list.quads);
                list.quads = q;
            }
            if let (Some(c), Some(d)) = (&v.crosshair, self.data.as_mut()) {
                let tex = *self.crosshair.get_or_insert_with(|| crate::crosshair::textures(&mut d.set.textures));
                list.quads.append(&mut crate::crosshair::quads(c, tex, [0.0, 0.0, r[2] as f32, r[3] as f32]));
            }
            if let (Some(v), Some(d)) = (&v.item, self.data.as_mut()) {
                let art = *self.item_art.get_or_insert_with(|| crate::modes::items::hud::textures(&mut d.set.textures));
                let mut q = crate::modes::items::hud::quads(v, art, &d.set.assets, r[2], r[3]);
                crate::split::above_the_speed(&list.quads, &mut q, r[3] as f32);
                list.quads.append(&mut q);
            }
            if let (Some(v), Some(d)) = (&v.football, self.data.as_ref()) {
                let mut q = crate::modes::football::hud::quads(v, &d.set.assets, r[2], r[3]);
                crate::split::above_the_speed(&list.quads, &mut q, r[3] as f32);
                list.quads.append(&mut q);
            }
            if let Some(v) = v.life {
                list.quads.append(&mut crate::modes::life::quads(v, r[2], r[3]));
            }
            crate::split::offset_list(&mut list, *r);
            match all.as_mut() {
                Some(a) => a.quads.append(&mut list.quads),
                None => all = Some(list),
            }
        }
        self.profile.avatar = own_avatar;
        self.resize(frame.0, frame.1);
        self.dirty = true;
        // No view with a HUD (free camera over the whole frame): an empty list, else the last one stays on screen.
        let mut all = all.unwrap_or_default();
        all.width = frame.0;
        all.height = frame.1;
        self.cup_table = table;
        let set = &self.data.as_ref()?.set;
        if let Some(t) = &self.cup_table {
            all.quads.append(&mut t.quads(&set.assets, frame.0, frame.1));
        }
        Some((all, &set.textures))
    }

    /// The planet data once its loader has finished (taken once; `None` while loading or missing).
    pub fn take_planet_data(&mut self) -> Option<PlanetData> {
        let r = self.planet_load.as_ref()?.try_recv();
        match r {
            Ok(p) => {
                self.planet_load = None;
                p
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.planet_load = None;
                None
            }
        }
    }

    /// The renderer can draw the planet: pages compose over it instead of the still background.
    pub fn set_planet(&mut self, on: bool) {
        if self.planet != on {
            self.planet = on;
            self.dirty = true;
        }
    }

    /// The shown list is a page over the planet (not the race, its HUD, the garage or a loading
    /// screen): the original draws `BackgroundNationsForever` behind every menu page
    /// (references `profilwahl-start-globus`, `screenshot_232817`, `233115`).
    pub fn planet_page(&self) -> bool {
        let loading = self.loading.as_ref().filter(|_| self.loading_on);
        self.planet
            && self.data.is_some()
            && self.race.is_none()
            && !(self.hud.is_some() && self.hud_on)
            && !self.garage_on
            && loading.is_none()
            && self.screen.as_ref().is_some_and(|s| s.runtime.background.is_none())
    }
}

#[cfg(feature = "fv")]
fn load_planet(dir: Option<&Path>) -> Option<PlanetData> {
    let packs = tmf_pak::PackSet::open(dir?).ok()?;
    let t = std::time::Instant::now();
    let data = tmf_render::menu_bg::load(&packs);
    eprintln!("Menu globe: {} in {} ms", if data.is_some() { "loaded" } else { "missing" }, t.elapsed().as_millis());
    data
}

#[cfg(not(feature = "fv"))]
fn load_planet(_dir: Option<&Path>) -> Option<PlanetData> {
    None
}

fn parse_script(s: &str) -> VecDeque<String> {
    s.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
}

fn campaigns_root(game: &Path) -> PathBuf {
    tmf_paths::resolve_ci(game, "GameData/Tracks/Campaigns").unwrap_or_else(|| game.join("GameData").join("Tracks").join("Campaigns"))
}

/// Medal levels owned on the tracks of one campaign folder, summed over its difficulty groups.
fn campaign_total(campaign: &Path, catalog: &Catalog) -> u32 {
    (0..GROUP_DIRS.len())
        .map(|g| {
            let maps = track_files(&group_dirs(campaign, g));
            let refs: Vec<&tmf_library::MapEntry> = maps.iter().collect();
            catalog.medals(&refs).into_iter().map(|m| m as u32).sum::<u32>()
        })
        .sum()
}

/// Folders of the solo campaigns in list order (see `screens::campaign_list_in`).
fn campaigns(root: &Path, entitlement: &tmf_account::Entitlement) -> Vec<String> {
    screens::campaign_list_in(root, &|c| playable_campaign(entitlement, c)).into_iter().map(|c| c.folder).collect()
}

/// The message for a file that cannot be opened: analysis of the original executable for a analysis of the original executable (editor) analysis of the original executable (race) for a track.
pub fn not_loaded(replay: bool) -> &'static str {
    if replay { "Could not load replay" } else { "Could not load challenge!" }
}

/// The original lists Highlands (reference 232817), but it cannot be raced here ([`tmf_library::Environment::can_be_raced`]).
fn playable_campaign(entitlement: &tmf_account::Entitlement, folder: &str) -> bool {
    entitlement.allows_campaign(folder) && !folder.eq_ignore_ascii_case("Highlands")
}

/// Folders of difficulty `group` below a campaign: Nations keeps the colours directly; United
/// (race mode) and Star Track have one folder per environment, all of which are listed.
fn group_dirs(campaign: &Path, group: usize) -> Vec<PathBuf> {
    let colour = GROUP_DIRS[group.min(GROUP_DIRS.len() - 1)];
    let mut level = vec![campaign.to_path_buf()];
    for _ in 0..3 {
        if level.iter().any(|d| d.join(colour).is_dir()) {
            return level.iter().map(|d| d.join(colour)).filter(|p| p.is_dir()).collect();
        }
        level = level
            .iter()
            .flat_map(|d| {
                let race = d.join("Race");
                if race.is_dir() {
                    return vec![race];
                }
                let mut subs: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
                subs.sort();
                subs
            })
            .collect();
    }
    Vec::new()
}

/// The tracks `screens::campaign_tracks` lists, in its order.
fn track_files(dirs: &[PathBuf]) -> Vec<tmf_library::MapEntry> {
    track_files_in(dirs, None)
}

fn track_files_in(dirs: &[PathBuf], stunt_series: Option<char>) -> Vec<tmf_library::MapEntry> {
    track_files_of(&screens::campaign_files_in(dirs, stunt_series))
}

fn track_files_of(files: &[PathBuf]) -> Vec<tmf_library::MapEntry> {
    files
        .iter()
        .filter_map(|p| {
            let md = std::fs::metadata(p).ok()?;
            let meta = tmf_library::FileMeta { path: p.to_string_lossy().into_owned(), size: md.len(), mtime_ns: 0 };
            match tmf_library::read_record(meta) {
                tmf_library::Record::Map(m) => Some(m),
                _ => None,
            }
        })
        .collect()
}

/// `48690` -> `0:48.69`, as the replay list shows times.
fn replay_time(ms: u32) -> String {
    format!("{}:{:02}.{:02}", ms / 60_000, (ms / 1000) % 60, (ms % 1000) / 10)
}

/// Root of the save dialog: our own replay folder (data folder `replays`, also on Android). The original's root is the
/// `Tracks` folder and the dialog opens in `Replays\`; ours starts at the
/// same place but cannot go above it.
fn save_root() -> Option<PathBuf> {
    crate::catalog::own_replays_root()
}

/// Folder of our own last-run file (`write_run_replay`), not a folder of the player's.
const SAVE_HIDDEN: &str = "Temp";

/// Rows of `ListFiles` for `dir`: sub-folders, then replays (file name without `.Replay.Gbx`), each by name without
/// case, as the original orders them.
fn save_listing(dir: &Path) -> Vec<(String, bool)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut rows: Vec<(String, bool)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().ok()?.is_dir() {
                return (!name.eq_ignore_ascii_case(SAVE_HIDDEN)).then_some((name, true));
            }
            let stem = strip_suffix_ci(&name, ".replay.gbx");
            (stem.len() < name.len()).then(|| (stem.to_string(), false))
        })
        .collect();
    rows.sort_by_cached_key(|(n, dir)| (!*dir, n.to_lowercase()));
    rows
}

/// `EntryPath`: the folder relative to the original's `Tracks`, so our root reads `Replays\`.
fn save_path_text(root: Option<&Path>, dir: &Path) -> String {
    let mut s = String::from("Replays\\");
    if let Some(rel) = root.and_then(|r| dir.strip_prefix(r).ok()) {
        for c in rel.components() {
            s.push_str(&c.as_os_str().to_string_lossy());
            s.push('\\');
        }
    }
    s
}

fn strip_suffix_ci<'a>(s: &'a str, suffix: &str) -> &'a str {
    if s.len() >= suffix.len() && s.is_char_boundary(s.len() - suffix.len()) && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix) {
        &s[..s.len() - suffix.len()]
    } else {
        s
    }
}

/// What a track card and the detail card show. The headers come from the index (`MapEntry`); medals and
/// the player's best from the catalog entry of the same file (or of a copy of it: the catalog keeps one
/// entry per UID).
fn browse_file(catalog: &Catalog, m: &tmf_library::MapEntry, best_ms: Option<u32>) -> BrowseFile {
    let path = m.file.path().to_path_buf();
    let t = catalog.tracks.iter().find(|t| t.path == path).or_else(|| catalog.tracks.iter().find(|t| t.name == m.name_raw && t.author == m.author));
    let race = t.is_some_and(|t| matches!(t.mode, tmf_rules::GameMode::Race | tmf_rules::GameMode::Puzzle));
    let record = match t.and_then(|t| t.best()) {
        Some(tmf_rules::Score::Time { time_ms } | tmf_rules::Score::Platform { time_ms, .. } | tmf_rules::Score::Stunts { time_ms, .. }) => {
            screens::race_clock(time_ms)
        }
        None => best_ms.map(screens::race_clock).unwrap_or_default(),
    };
    BrowseFile {
        name: tmf_ui::colorcode::strip(&m.name_raw),
        path,
        author: tmf_ui::colorcode::strip(&m.author),
        gold: if race { t.and_then(|t| t.medals.target(tmf_rules::Medal::Gold)).map(screens::race_clock).unwrap_or_default() } else { String::new() },
        record,
        medal: t.map_or(0, |t| t.medal() as u8),
        collection: crate::catalog::ui_env(m.environment).map(collection_of),
    }
}

fn collection_of(e: tmf_ui::Environment) -> &'static str {
    use tmf_ui::Environment::*;
    match e {
        Stadium => "Stadium",
        Desert => "Speed",
        Snow => "Alpine",
        Rally => "Rally",
        Island => "Island",
        Coast => "Coast",
        Bay => "Bay",
    }
}

/// Copper price of a track (`<desc ... price="889"/>` in the Gbx header), read from the file start.
fn track_price(path: &Path) -> Option<u32> {
    use std::io::Read;
    let mut buf = vec![0u8; 64 * 1024];
    let n = std::fs::File::open(path).ok()?.read(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf[..n]);
    let rest = &text[text.find("price=\"")? + 7..];
    rest[..rest.find('"')?].parse().ok()
}

/// Game mode of a track (`<desc ... type="Race"/>` in the Gbx header); `Race` when the header says nothing.
fn track_mode(path: &Path) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; 64 * 1024];
    let Some(n) = std::fs::File::open(path).ok().and_then(|mut f| f.read(&mut buf).ok()) else { return "Race".into() };
    let text = String::from_utf8_lossy(&buf[..n]);
    let desc = text.find("<desc").map(|i| &text[i..]).and_then(|t| t.find('>').map(|e| &t[..e]));
    desc.and_then(|d| d.find(" type=\"").map(|i| &d[i + 7..]))
        .and_then(|r| r.find('"').map(|e| r[..e].to_string()))
        .unwrap_or_else(|| "Race".into())
}

/// The statistics page from the original's score table:
/// times as hours:minutes:seconds with two-digit hours at least ("00:00:00", "123:45:06"), the "most" rows as
/// "name / author / collection" and empty when no challenge has such time.
fn original_statistics(scores: &tmf_account::scores::PlayerScores) -> screens::StatisticsValues {
    use tmf_account::scores::{EDIT, FINISHES, NET, RACE, RESETS, TOTAL};
    let st = scores.stats();
    let clock = |s: u64| format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    let row = |k: usize, f: &dyn Fn(u64) -> String| [Some(f(st.total[k])), Some(f(st.max[k])), Some(f(st.avg[k]))];
    let count = |v: u64| v.to_string();
    let most = |i: Option<usize>| {
        Some(i.and_then(|i| scores.scores.get(i)).map_or_else(String::new, |c| {
            format!("{} / {} / {}", tmf_ui::colorcode::strip(&c.name), c.author, c.collection)
        }))
    };
    screens::StatisticsValues {
        rows: [row(EDIT, &clock), row(RACE, &clock), row(NET, &clock), row(TOTAL, &clock), row(RESETS, &count), row(FINISHES, &count)],
        most_edited: most(st.most_edited),
        most_raced: most(st.most_raced),
        most_netted: most(st.most_net),
        most_played: most(st.most_played),
        challenges: Some(st.challenges.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The menu as it starts, with the game's data.
    pub(super) fn started(catalog: &Catalog) -> MenuFront {
        use std::time::{Duration, Instant};
        let packs = tmf_paths::find_packs(None).expect("Packs folder");
        let mut m = MenuFront::start(Some(packs), "de".into(), Some("wait"), true);
        let end = Instant::now() + Duration::from_secs(120);
        while m.screen.is_none() {
            assert!(Instant::now() < end && m.error.is_none(), "{:?}", m.error);
            m.poll(catalog);
            std::thread::sleep(Duration::from_millis(20));
        }
        m
    }

    pub(super) fn run(m: &mut MenuFront, steps: &str, catalog: &Catalog) -> Vec<Request> {
        m.script = parse_script(steps);
        let mut out = Vec::new();
        while !m.script.is_empty() {
            out.extend(m.step_script(catalog, false));
        }
        assert!(!m.script_failed, "{steps} on {}", m.nav.current());
        out
    }

    #[test]
    fn antialias_row_is_the_level_in_effect() {
        assert_eq!(msaa_row(&[1, 2, 4, 8], 8), 3);
        assert_eq!(msaa_row(&[1, 2, 4], 8), 2);
        assert_eq!(msaa_row(&[1, 2, 4], 2), 1);
        assert_eq!(msaa_row(&[1, 4], 2), 0);
    }

    #[test]
    fn save_dialog_lists_folders_then_replays() {
        let d = std::env::temp_dir().join(format!("tmf-save-list-{}", std::process::id()));
        for sub in ["b", "Autosaves", "Temp"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        for f in ["Z.Replay.Gbx", "a.replay.gbx", "notes.txt"] {
            std::fs::write(d.join(f), b"").unwrap();
        }
        let rows = save_listing(&d);
        let want = [("Autosaves", true), ("b", true), ("a", false), ("Z", false)].map(|(n, f)| (n.to_string(), f));
        assert_eq!(rows, want);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn save_dialog_path_is_relative_to_replays() {
        let root = Path::new("data").join("replays");
        assert_eq!(save_path_text(Some(&root), &root), "Replays\\");
        assert_eq!(save_path_text(Some(&root), &root.join("Season").join("A")), "Replays\\Season\\A\\");
    }

    #[test]
    fn track_keys_ignore_case_and_separators() {
        assert_eq!(track_key(Path::new(r"C:\Games\Tracks\A01-Race.Challenge.Gbx")), "c:/games/tracks/a01-race.challenge.gbx");
    }

    #[test]
    fn dialogs_over_the_race_hud() {
        use RaceKind::*;
        assert!([Menu, Input, Stereo, HotSeatMenu, HotSeatMessage, HotSeatResult, NetMenu, NetVote].iter().all(|k| k.over_hud()));
        assert!(![Finish, Viewer, SaveAs, Reward, SplitResult, SendScore, Opponents].iter().any(|k| k.over_hud()));
    }

    #[test]
    fn quick_choice_after_loading_is_over_the_race() {
        assert!(kind_over_race(RaceKind::Opponents, true));
        assert!(!kind_over_race(RaceKind::Opponents, false));
        assert!(!kind_over_race(RaceKind::Menu, true));
        assert!(kind_over_race(RaceKind::Finish, false));
        assert!(!kind_over_race(RaceKind::NetMenu, false), "the menu of a network race has the inputs");
    }

    #[test]
    fn script_and_formats() {
        assert_eq!(parse_script(" down, go:CardSolo ,,back"), ["down", "go:CardSolo", "back"]);
        assert_eq!(replay_time(48_690), "0:48.69");
        assert_eq!(replay_time(83_456), "1:23.45");
        assert_eq!(strip_suffix_ci("C15.Replay.Gbx", ".replay.gbx"), "C15");
        assert_eq!(strip_suffix_ci("C15.gbx", ".replay.gbx"), "C15.gbx");
    }

    /// The page of the easy United races.
    fn united_solo(catalog: &Catalog) -> MenuFront {
        let mut m = started(catalog);
        run(&mut m, "go:CardSolo", catalog);
        let game = m.data.as_ref().unwrap().game.clone();
        let root = tmf_paths::resolve_ci(&game, "GameData/Tracks/Campaigns").unwrap();
        m.campaign = m.campaign_choices(&root).iter().position(|c| c.folder == "United").expect("a United install");
        (m.group, m.group_open, m.modes_open) = (1, true, false);
        m.nav.stack.push("FrameSolo".into());
        m.build(catalog);
        assert_eq!((m.nav.current(), m.solo_page), ("FrameSolo", 0));
        assert!(m.solo_pages > 1);
        m
    }

    /// Set `TMF_SHOTS=<folder>` to look at them.
    #[cfg(feature = "mods")]
    #[test]
    #[ignore = "needs the game's packs"]
    fn the_life_of_a_car_covers_nothing_of_the_race_display() {
        use crate::split::{Layout, cells, view_values};
        use screens::{ItemHud, NetHud, RANK_ROWS, RaceHudValues, RankRow};
        let mut m = started(&Catalog::empty());
        let frame = (1920, 1080);
        let row = |rank| RankRow { rank, name: "Somebody with 24 letters".into(), score: "+10:00.38".into() };
        let net = NetHud { rank: Some((Some(3), 12)), rows: (1..=RANK_ROWS).map(row).collect(), chat: None, vote: None };
        let item = ItemHud { picture: Some(0), size: 1.0, name: "Item".into(), key: "Q".into(), ..Default::default() };
        // Full, after one hit, after two.
        let drive = |life: f32| RaceHudValues {
            time: "0:10.50".into(),
            speed: "254".into(),
            distance: Some("1234".into()),
            challenge_name: "Portals 13 - Cover".into(),
            author: "OpenTMF".into(),
            best: Some("0:48.69".into()),
            laps: Some((1, 3)),
            item: Some(item.clone()),
            life: Some(life),
            ..Default::default()
        };
        let lives = [1.0, 0.6, 0.2, 0.0];
        let mut lists = Vec::new();
        for (name, life, net) in [("voll", 1.0, None), ("ein-treffer", 0.6, None), ("zwei-treffer", 0.2, None), ("im-netz", 0.6, Some(net))] {
            m.resize(frame.0, frame.1);
            assert!(m.set_hud(Some(&RaceHudValues { net, ..drive(life) })));
            m.dirty = true;
            lists.push((format!("leiste-{name}"), m.draw().map(|(l, t)| (l, t.to_vec())).unwrap(), vec![(life, [0, 0, frame.0, frame.1])]));
        }
        for (name, players, layout) in [("nebeneinander", 2, Layout::SideBySide), ("uebereinander", 2, Layout::Stacked), ("vier", 4, Layout::SideBySide)] {
            let rects = cells(players, layout, frame);
            let views: Vec<_> = rects.iter().zip(lives).enumerate().map(|(k, (r, life))| (view_values(drive(life), &format!("Player {}", k + 1)), Vec::new(), *r)).collect();
            let list = m.draw_split_hud(&views, ("Portals 13 - Cover", "OpenTMF"), frame).map(|(l, t)| (l, t.to_vec())).unwrap();
            lists.push((format!("leiste-{name}"), list, lives.into_iter().zip(rects).collect()));
        }
        let mut hidden = Vec::new();
        for (name, (mut list, textures), views) in lists {
            for (life, r) in views {
                let (x, y) = (r[0] as f32, r[1] as f32);
                let bar: Vec<_> = crate::modes::life::quads(life, r[2], r[3]).iter().map(|q| [q.rect[0] + x, q.rect[1] + y, q.rect[2] + x, q.rect[3] + y]).collect();
                let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.1);
                assert!(bar.iter().all(|b| list.quads.iter().any(|q| near(q.rect, *b))), "{name}: the bar of {r:?} is missing");
                let [x0, y0, x1, y1] = bar[0];
                let others = list.quads.iter().filter(|q| q.color[3] > 0.0 && !bar.iter().any(|b| near(q.rect, *b)));
                // A bar across the whole view is a ground, and the life is drawn on it.
                let ground = |q: &tmf_menu::draw::Quad| q.rect[0] <= x && q.rect[2] >= x + r[2] as f32;
                hidden.extend(others.filter(|q| !ground(q)).filter(|q| q.rect[0] < x1 && q.rect[2] > x0 && q.rect[1] < y1 && q.rect[3] > y0).map(|q| format!("{name} {r:?}: {:?}", q.rect)));
            }
            if let Some(to) = std::env::var_os("TMF_SHOTS") {
                (list.clear, list.textures) = ([0.42, 0.5, 0.56, 1.0], textures);
                let img = tmf_menu::render::render(&tmf_menu::render::offscreen_gpu().unwrap(), &list).unwrap();
                tmf_menu::render::save_png(&img, &std::path::Path::new(&to).join(format!("{name}.png"))).unwrap();
            }
        }
        assert!(hidden.is_empty(), "{}", hidden.join("\n"));
    }

    #[test]
    #[ignore = "needs the game's packs"]
    fn the_first_click_on_a_solo_card_shows_the_track_above() {
        let catalog = Catalog::empty();
        let mut m = united_solo(&catalog);
        let state = |m: &MenuFront| {
            let r = &m.screen.as_ref().unwrap().runtime;
            (r.hidden.contains("FrameRankings"), r.hidden.contains("FrameScores"), r.texts.get("/LabelTitle").cloned().unwrap_or_default())
        };
        assert_eq!(state(&m), (true, false, String::new()));
        for i in [2, 0] {
            assert!(m.on_action(MenuAction::StartTrack(i), &catalog).is_empty());
            let (rankings, scores, title) = state(&m);
            assert!(!rankings && scores && title.ends_with(&m.solo_tracks[i].0) && title.len() > m.solo_tracks[i].0.len(), "{title}");
        }
        // A race and the way back keep the choice, another page drops it.
        m.race_left(&catalog);
        assert!(!state(&m).0);
        run(&mut m, "go:ButtonNext", &catalog);
        assert_eq!(state(&m), (true, false, String::new()));

        m.split_pick = true;
        m.on_action(MenuAction::StartTrack(1), &catalog);
        assert!(state(&m).0, "a track for the split screen has no own times");
        m.split_pick = false;
        m.set_entitlement(nations_edition());
        m.solo_select(2);
        assert!(state(&m).0, "Nations keeps the medals");
    }

    #[test]
    #[ignore = "needs the game's packs"]
    fn the_solo_tracks_slide_to_the_next_page() {
        let catalog = Catalog::empty();
        let mut m = united_solo(&catalog);
        let count = |m: &mut MenuFront| m.draw().map(|(l, _)| l.quads.len());
        m.dirty = true;
        let still = count(&mut m).unwrap();
        run(&mut m, "go:ButtonNext", &catalog);
        let from = m.solo_slide.as_ref().unwrap().from;
        let at = |m: &MenuFront, ms| m.solo_slide.as_ref().unwrap().offsets(from + std::time::Duration::from_millis(ms));
        assert_eq!([at(&m, 0), at(&m, 250), at(&m, 500)], [Some((-0.890625, 0.0)), Some((-0.4453125, 0.4453125)), None]);
        // Both pages are drawn, in every frame, and only within the box of the grid.
        m.solo_slide.as_mut().unwrap().from = std::time::Instant::now() + std::time::Duration::from_secs(60);
        assert!(count(&mut m).unwrap() > still + 100);
        assert!(count(&mut m).unwrap() > still + 100);
        let (first, page) = (m.solo_paths[0].clone(), m.solo_page);
        m.control("FrameSolo", "ButtonNext", &catalog);
        assert_eq!((m.solo_page, &m.solo_paths[0]), (page, &first), "no page while one moves");
        m.solo_slide.as_mut().unwrap().from = std::time::Instant::now() - std::time::Duration::from_secs(1);
        assert!(count(&mut m).is_some_and(|n| n < still + 100) && m.solo_slide.is_none());
        m.control("FrameSolo", "ButtonPrev", &catalog);
        assert_eq!(m.solo_slide.as_ref().map(|s| s.next), Some(false));
        m.build(&catalog);
        assert!(m.solo_slide.is_none(), "another page stands still");
    }

    #[test]
    fn group_folders_of_the_campaigns() {
        let base = std::env::temp_dir().join(format!("tmf-menu-groups-{}", std::process::id()));
        let nations = base.join("Nations");
        let united = base.join("United");
        for d in [nations.join("Blue"), united.join("Race").join("Bay").join("Blue"), united.join("Race").join("Stadium").join("Blue")] {
            std::fs::create_dir_all(d).unwrap();
        }
        assert_eq!(group_dirs(&nations, 2), [nations.join("Blue")]);
        // Every environment of the campaign, not only Stadium.
        assert_eq!(group_dirs(&united, 2), [united.join("Race").join("Bay").join("Blue"), united.join("Race").join("Stadium").join("Blue")]);
        assert_eq!(campaigns(&base, &united_edition()), ["United", "Nations"]);
        assert_eq!(campaigns(&base, &nations_edition()), ["Nations"]);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn track_mode_reads_the_desc_tag_not_the_header_type() {
        let dir = std::env::temp_dir().join(format!("tmf-mode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, xml: &str| {
            let p = dir.join(name);
            std::fs::write(&p, xml).unwrap();
            p
        };
        let head = |t: &str| format!("xx<header type=\"challenge\"><ident uid=\"u\"/><desc envir=\"Stadium\" type=\"{t}\" price=\"5\"/></header>");
        assert_eq!(track_mode(&write("a", &head("Platform"))), "Platform");
        assert_eq!(track_mode(&write("b", &head("Race"))), "Race");
        assert_eq!(track_mode(&write("c", "<header type=\"challenge\"><desc envir=\"Stadium\"/></header>")), "Race");
        assert_eq!(track_mode(&dir.join("missing")), "Race");
        assert!(united_edition().allows_mode("Platform") && !nations_edition().allows_mode("Platform"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
