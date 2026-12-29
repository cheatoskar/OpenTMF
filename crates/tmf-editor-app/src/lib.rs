//! `tmf-editor-app`: interactive track editor (simple mode) on top of `tmf-editor`.
//!
//! The library holds the whole editor ([`App`]); the binary only adds a window and the command
//! line (`tmf-editor-app [--new <environment> | --open <map>] [--name <new map name>]
//! [--replay <file> | --painter <environment> [--painter-skin <zip>]] [--script <file>] [--packs <dir>] [--size WxH] [--msaa N] [--no-vsync]`). A host such as
//! `tmf-client` embeds the editor without a window of its own: [`App::new`], [`App::attach_gpu`],
//! feed it winit events with [`App::on_window_event`], call [`App::frame`] once per frame and
//! [`App::draw`] into its colour target. Script commands: see `script.rs`; launch contract and
//! embedding: `NOTIZEN.md`.
//!
//! Controls (the game's help dialog lists the first ones): mouse moves the block cursor (onto the block face under
//! the mouse, else on the plane of the chosen height), left click places (held: draws roads and terrain), right click
//! rotates, the wheel raises and lowers the cursor, Enter starts the test drive. Alt held is free look: right button
//! looks around, left button moves around, wheel zooms (see `view.rs` for the model and its sources). The pointer at
//! the window border scrolls. Keys as in the game's manual: arrows move the cursor, right Ctrl rotates, PageUp/PageDown
//! change the height, Space places, Delete removes the block under the cursor, X eraser, W underground, U/R undo/redo,
//! S save, `,` help, 1-9 open the tile of the folder strip, `²` (left of 1) back to the parent folder, Backspace erases
//! all blocks, numpad 4/6 turn by a quarter, 8/2 tilt. Own additions: +/- zoom, I pipette, Tab / Shift+Tab next /
//! previous block, C/V copy and paste, Ctrl+Z / Ctrl+Y undo/redo, G ground grid,
//! F1 developer line, F5 test drive (arrows/WASD drive, Enter respawn, Backspace restart, Esc back to the editor).
//! Esc or the arrow button asks what to do with the track (`FrameDialogQuitEditor`); the hammer opens the editor menu.
//! Maps are saved to `<data dir>/editor/Tracks` only.

pub mod barlayout;
pub mod orig;
mod mt;
mod mt_timeline;
mod mt_triangles;
mod dialogs;
mod objectives;
mod painter;
mod painter_3d;
mod skinrules;
mod trackfiles;
mod blockmesh;
mod carried;
mod clipkit;
mod compose;
pub mod cubes;
pub mod cutting;
mod cutting_run;
mod cutting_ui;
pub mod tunneling;
mod tunneling_run;
mod tunneling_ui;
mod device_panel;
mod drive;
mod gfx;
mod ground_look;
mod icons;
pub use icons::{Icon, block_icon};
mod look;
mod preview;
mod racehud;
mod costcount;
mod chooser;
mod filedlg;
mod savedlg;
mod pylon;
mod replay;
mod film;
mod script;
mod script_pieces;
#[cfg(feature = "fv")]
mod mediafiles;
mod shadows;
pub mod shot;
mod simple;
mod openmap;
pub mod panel;
pub mod placing;
mod object_icons;
mod placing_run;
mod placing_ui;
pub mod pieces;
mod pieces_look;
mod pieces_run;
mod pieces_ui;
pub use pieces_look::PieceTextures;
pub use ground_look::lay as lay_ground;
pub use placing_run::DriveAsk;
pub use openmap::OpenMap;
pub mod keys;
#[cfg(test)]
mod key_overview;
mod mirror;
pub mod models;
mod region;
mod region_run;
mod region_ui;
mod state;
mod symbols;
pub mod tags;
mod toolbox;
pub mod touch;
mod ui;
mod undo;
pub mod video;
mod view;

/// The feature `mods`; the tests need no switch.
const MODS: bool = cfg!(any(test, feature = "mods"));

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use glam::Vec3;
use tmf_editor::catalog::BlockCatalog;
use tmf_render::{DynamicObject, TextureSource};
use tmf_scene::Ground;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::Window;

use crate::blockmesh::BlockMeshes;
use crate::compose::EditorScene;
use crate::drive::Drive;
use crate::gfx::Gfx;
use crate::preview::{Previewer, Reply};
use crate::state::EditorState;
use crate::ui::{HudInfo, UiAction};
use crate::view::OrbitCamera;

/// Start options (the command line of the binary).
#[derive(Clone, Debug)]
pub struct Args {
    pub open: Option<PathBuf>,
    /// Collection id, see [`environment_id`].
    pub new_env: Option<String>,
    /// Author of a new track: the name of the player's profile (the original writes the profile's login).
    pub author: Option<String>,
    /// Mood of a new track (`Sunrise`, `Day`, `Sunset`, `Night`), chosen in the menu's "Select a decoration".
    pub decoration: Option<String>,
    /// A new Stadium track on open ground of this many cells per side ([`open_ground`]), without the stadium. Own addition, only offered
    /// for the editor "OpenTMF"; the original cannot load such a track.
    pub open_ground: Option<(u32, Ground)>,
    /// Mod of a new track (`Skins\<Environment>\Mod\<name>.zip`), chosen in the menu's "Select a skin" after the mood.
    pub mod_pack: Option<String>,
    pub name: String,
    pub script: Option<PathBuf>,
    pub packs: Option<PathBuf>,
    /// Replay editor mode: view the replay and edit its MediaTracker clip.
    pub replay: Option<PathBuf>,
    /// Car painter mode (`FramePaintVehicle`) for this environment, without the track editor.
    pub painter: Option<String>,
    /// Skin zip the painter opens (`--painter-skin`): the original paints the skin chosen on the vehicle page.
    pub painter_skin: Option<PathBuf>,
    /// The simple editor (`FrameEditorSimple`): nine blocks, no folders, a reduced bar.
    pub simple: bool,
    /// Opened from Solo > Puzzle (`MenuSolo_OnChallengeCardSelected` sets challenge type 1, whose editor type is
    /// 3, the puzzle editor): finishes are handed to the caller ([`App::take_finishes`]) and leaving the editor
    /// asks nothing (analysis of the original executable opens `DialogQuitEditor` only for challenge type 5).
    pub solo_puzzle: bool,
    /// Replay with the solution of an earlier session, restored when the puzzle opens (analysis of the original executable).
    pub solution: Option<PathBuf>,
    /// Records the runs of the built track.
    #[cfg(feature = "fv")]
    pub recorder: Option<Recorder>,
    pub size: (u32, u32),
    pub msaa: u32,
    /// Anisotropic filtering, as the client's graphics options set it.
    pub anisotropy: u16,
    /// Shadows, shader quality, detail ... as the client's graphics options set them.
    pub quality: tmf_render::RenderQuality,
    /// The post effects and the improved look, as the client's graphics options set them.
    pub post_fx: bool,
    pub improved: bool,
    pub vsync: bool,
    /// Tools for the objects of the added game modes, only in the editor with our additions; none by default.
    pub objects: placing::Tools,
    /// The host drives tracks with added rules ([`App::take_drive_ask`]).
    pub host_drives: bool,
    /// Language of the game's texts (`GameData\Translations\<lang>`); `TMF_LANG` or `de`.
    pub lang: String,
    /// Volumes and the player's horn (WAV or OGG) for the sound of a video.
    pub volumes: tmf_audio::Volumes,
    pub horn: Option<PathBuf>,
}

/// Wraps the simulation of a built track (opened from the given file), so that a finish writes the replay with the
/// track in it (analysis of the original executable).
#[cfg(feature = "fv")]
#[derive(Clone)]
pub struct Recorder(pub Arc<RecordFn>);

#[cfg(feature = "fv")]
pub type RecordFn = dyn Fn(tmf_physics::ForeverSimulation, &std::path::Path) -> Box<dyn tmf_scene::Simulation> + Send + Sync;

#[cfg(feature = "fv")]
impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Recorder")
    }
}

impl Default for Args {
    fn default() -> Args {
        Args {
            open: None,
            new_env: None,
            name: "Unnamed".into(),
            author: None,
            decoration: None,
            open_ground: None,
            mod_pack: None,
            script: None,
            packs: None,
            replay: None,
            painter: None,
            painter_skin: None,
            simple: false,
            solo_puzzle: false,
            solution: None,
            #[cfg(feature = "fv")]
            recorder: None,
            size: (1600, 900),
            msaa: 8,
            anisotropy: 16,
            quality: tmf_render::RenderQuality::default(),
            post_fx: false,
            improved: false,
            vsync: true,
            objects: placing::Tools::default(),
            host_drives: false,
            lang: tmf_ui::lang::selected(tmf_paths::find_packs(None).map(|p| tmf_paths::game_dir_of(&p)).as_deref()),
            volumes: tmf_audio::Volumes { master: 0.8, engine: 0.9, effects: 1.0, music: 0.5 },
            horn: None,
        }
    }
}

/// Whether the editor keeps running after an event or a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    /// The user left the editor (back button, close) or the script ended; see [`App::exit_code`].
    Exit,
}

/// The mod of a new track, written as tracks with a locally chosen mod carry it (chunk `0x03043019`: path
/// `Skins\<Environment>\Mod\<name>.zip`, file reference without checksum; the user tracks, `tmf-tmx` example
/// `scan_refs`).
fn set_mod_pack(s: &mut EditorState, path: Option<&str>, roots: &[PathBuf]) {
    s.map.challenge.mod_pack = path.map(str::trim).filter(|p| !p.is_empty()).map(|p| trackfiles::file_ref(p, roots));
}

/// Collection id of an environment; also accepts the display names Snow and Desert.
pub fn environment_id(name: &str) -> Option<String> {
    const IDS: [&str; 7] = ["Stadium", "Alpine", "Bay", "Coast", "Island", "Rally", "Speed"];
    let n = match name.to_ascii_lowercase().as_str() {
        "snow" => "alpine".to_string(),
        "desert" => "speed".to_string(),
        other => other.to_string(),
    };
    IDS.iter().find(|id| id.eq_ignore_ascii_case(&n)).map(|id| id.to_string())
}

/// Environment of a map file (`Stadium` if unreadable; opening reports the real error).
fn environment_of(p: &std::path::Path) -> String {
    std::fs::read(p).map_or_else(|_| "Stadium".into(), |b| environment_of_bytes(&b))
}

fn environment_of_bytes(b: &[u8]) -> String {
    tmf_mood::ident::ident_of_file(b)
        .ok()
        .and_then(|id| environment_id(&id.environment))
        // TMU-era files: the editor's own reader knows their legacy ids.
        .or_else(|| {
            let bytes = tmf_editor::challenge::challenge_bytes(b).ok()?;
            environment_id(&tmf_editor::challenge::Challenge::parse(&bytes).ok()?.environment())
        })
        .unwrap_or_else(|| "Stadium".into())
}

type SharedTextures = Arc<OnceLock<Arc<dyn TextureSource>>>;

fn start_textures(packs: Option<PathBuf>) -> SharedTextures {
    let cell: SharedTextures = Arc::new(OnceLock::new());
    let out = cell.clone();
    let _ = std::thread::Builder::new().name("textures".into()).spawn(move || {
        let t0 = Instant::now();
        let src: Arc<dyn TextureSource> = match packs {
            #[cfg(feature = "fv")]
            Some(p) => match tmf_render::pak::PakTextureSource::open(&p) {
                Ok(s) => {
                    let roots = tmf_media::files::roots(&tmf_paths::user_dirs_for(Some(&p)), Some(&tmf_paths::game_dir_of(&p)));
                    Arc::new(mediafiles::WithMediaFiles::new(Arc::new(s), roots))
                }
                Err(e) => {
                    eprintln!("textures from the packs not available: {e}");
                    Arc::new(tmf_render::NoTextures)
                }
            },
            _ => {
                let _ = packs;
                Arc::new(tmf_render::NoTextures)
            }
        };
        println!("textures: pack catalog in {:.0} ms", t0.elapsed().as_secs_f64() * 1e3);
        let src: Arc<dyn TextureSource> = Arc::new(PieceTextures(src));
        let _ = out.set(src);
    });
    cell
}

/// Cells per side and ground of a new track on open ground: `64` or `64:moon`.
pub fn open_ground(text: &str) -> Result<(u32, Ground), String> {
    let (cells, name) = text.split_once(':').unwrap_or((text, ""));
    let cells = cells.parse().ok().filter(|n| (16..=255).contains(n)).ok_or("open ground: 16 to 255 cells per side")?;
    Ok((cells, Ground::from_name(name).ok_or_else(|| format!("open ground: `{name}` is unknown"))?))
}

/// What [`open_ground`] reads.
pub fn open_ground_arg((cells, ground): (u32, Ground)) -> String {
    format!("{cells}:{}", ground.name())
}

/// The texture source of the view: the game's, below the mod of the track shown.
struct Textures {
    game: SharedTextures,
    shown: SharedTextures,
    /// Stored path of the mod in `shown`.
    mod_pack: Option<String>,
    ground: Ground,
    note: Arc<std::sync::Mutex<Option<String>>>,
}

impl Textures {
    fn start(packs: Option<PathBuf>) -> Textures {
        let game = start_textures(packs);
        Textures { shown: game.clone(), game, mod_pack: None, ground: Ground::Grass, note: Default::default() }
    }

    fn get(&self) -> Option<Arc<dyn TextureSource>> {
        self.shown.get().cloned().map(|t| ground_look::lay(t, self.ground))
    }

    /// Puts the mod stored as `path` over the game's textures, without waiting; `true` if it is another one than before.
    fn choose(&mut self, path: Option<&str>, packs: Option<&std::path::Path>) -> bool {
        if self.mod_pack.as_deref() == path {
            return false;
        }
        self.mod_pack = path.map(str::to_string);
        self.note = Default::default();
        self.shown = self.game.clone();
        #[cfg(feature = "fv")]
        if let Some(rel) = self.mod_pack.clone().filter(|_| std::env::var("TMF_MODPACK").map_or(true, |v| v != "0")) {
            let cell: SharedTextures = Arc::new(OnceLock::new());
            let (game, out, note, roots) = (self.game.clone(), cell.clone(), self.note.clone(), tmf_paths::user_dirs_for(packs));
            let load = move || {
                let game = game.wait().clone();
                let loaded = tmf_tmx::Dirs::system()
                    .ok_or_else(|| "no data folder".to_string())
                    .and_then(|d| tmf_tmx::textures::with_local_mod(game.clone(), &d, &roots, &rel).map_err(|e| e.to_string()));
                let _ = out.set(loaded.unwrap_or_else(|e| {
                    let name = rel.rsplit(['\\', '/']).next().unwrap_or(&rel);
                    let text = format!("texture pack {name} not shown: {e}");
                    println!("{text}");
                    *note.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
                    game
                }));
            };
            if std::thread::Builder::new().name("mod-textures".into()).spawn(load).is_ok() {
                self.shown = cell;
            }
        }
        let _ = packs;
        true
    }

    /// Why the mod is not shown, once.
    fn take_note(&self) -> Option<String> {
        self.note.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

#[derive(Default)]
struct Held {
    keys: std::collections::HashSet<KeyCode>,
    drag: view::CameraDrag,
}

pub struct App {
    args: Args,
    packs: Option<PathBuf>,
    pub state: EditorState,
    pub cam: OrbitCamera,
    gfx: Option<Gfx>,
    /// ForeverValidator loads of the map, only for the test drive.
    previewer: Previewer,
    textures: Textures,
    pub meshes: BlockMeshes,
    /// Toolbar icons, handed to the overlay once the window exists.
    icons: Vec<(String, icons::Icon)>,
    /// Layout of the control bar from the game's `UIConstruction2.Solid.Gbx`.
    layout: Option<barlayout::BarLayout>,
    /// Underground mode (`W`): the terrain of the play area is hidden.
    pub underground: bool,
    /// Free look toggle of the bar (acts like holding Alt).
    pub freelook: bool,
    /// The selected block drawn at the cursor (rebuilt every frame by [`EditorScene::cursor_block`]).
    cursor_block: Vec<DynamicObject>,
    edge_scroll: view::EdgeScroll,
    /// The pointer is inside the window (edge scrolling stops when it leaves).
    pointer_inside: bool,
    /// Left Ctrl held: the game's select mode (cyan cursor on the block under the mouse, a click picks it).
    select_mode: bool,
    /// Our button for the same: until the next click.
    taking: bool,
    /// The game's test mode (`EnterTestMode`, car button of the advanced editor): no block at the cursor, a cyan cell
    /// box and the direction arrow. Starting there needs FV support; the toggle belongs to the toolbar.
    pub test_mode: bool,
    /// Blocks with a pillar block info: their cursor box reaches down to the ground ([`look::has_pillars`]).
    pillared: std::collections::HashSet<String>,
    /// Cost count of the placed blocks and the revision it was last written for.
    cost: Option<costcount::CostTable>,
    cost_revision: Option<u64>,
    /// The running or requested test drive sets the author time (validate) or not (test).
    pub(crate) drive_record: bool,
    /// Environment of the catalog and block meshes (fixed for the process).
    pub env: String,
    pub view: EditorScene,
    decoration_loaded: bool,
    car_model: Option<tmf_scene::CarModel>,
    /// Edit-to-frame latencies in ms (from the change of the blocks to the presented frame).
    pub latencies: Vec<f64>,
    /// Revision last sent to the FV loader.
    requested_revision: Option<u64>,
    pub sim_note: String,
    pub sim_error: Option<String>,
    pub last_load_ms: Vec<f64>,
    /// Live simulation of `shown_revision`, for the test drive.
    pub sim: Option<(u64, Box<dyn tmf_scene::Simulation>)>,
    pub drive: Option<Drive>,
    drive_requested: bool,
    /// Finish times of ended test drives not yet taken by [`App::take_finishes`] (Solo > Puzzle only).
    finishes: Vec<u32>,
    /// Running "Compute shadows" bake, and the wish to start it once the simulation of the revision is there.
    shadows: Option<shadows::Job>,
    shadows_wanted: bool,
    /// Scene of the current revision for the shadow computation, once the simulation has loaded it.
    shadow_scene: Option<(u64, preview::SceneData)>,
    /// Revision whose baked, lit scene replaces the dynamic block view (any edit drops it).
    lit: Option<u64>,
    mods: ModifiersState,
    held: Held,
    mouse_px: Option<[f32; 2]>,
    /// First click on the back button; a second one within 3 s leaves the editor.
    /// Started as the car painter: no track scene, leaving the painter leaves the editor.
    painter_only: bool,
    quit_now: bool,
    /// Revision of the track as opened or last saved. The original asks "Do you want to:" on leaving only in
    /// the app state the editor enters on a change (the quit dialog is only reached in that state, and a
    /// playfield modification notifies the app); an unchanged track leaves at once.
    clean_revision: u64,
    clean_details: state::Details,
    /// Cell grid on the ground (G); off like in the original.
    pub show_grid: bool,
    /// Height of the cursor plane when the mouse is not over a block (PageUp/PageDown).
    plane_y: i32,
    /// Occupied cells of a revision, for picking.
    occupied: (u64, std::collections::HashSet<[i32; 3]>),
    last_frame: Instant,
    fps_frames: u32,
    fps_since: Instant,
    pub fps: f32,
    /// Frame times since the last `fps` script command.
    pub frame_times: Vec<f32>,
    script: Option<script::Runner>,
    pub exit_code: i32,
    /// Replay editor mode (`--replay`).
    pub replay: Option<replay::ReplayMode>,
    /// A video of the clip that is being made, and how the last one ended.
    film: Option<film::Film>,
    film_result: Option<Result<tmf_video::ExportReport, String>>,
    /// Car painter screen (the editor's paint mode).
    pub painter: Option<painter::PainterMode>,
    /// Objects of the added game modes; `None` without an add-on and without objects in the track.
    placing: Option<placing::Placing>,
    /// Own blocks; `None` without our additions and without any in the track.
    pub(crate) pieces: Option<pieces::OwnBlocks>,
    pieces_shown: pieces_run::Shown,
    models: models::Known,
    region: region_run::Region,
    order: undo::Order,
    /// The player knows that this track is only for OpenTMF.
    open_ground_told: bool,
    drive_ask: Option<DriveAsk>,
    /// The host drives the state with this number; a validation run brings its time back.
    host_drive: Option<(u64, bool)>,
    /// The next test drive starts at this place instead of the start.
    drive_from: Option<tmf_modes::objects::Spot>,
}

impl App {
    pub fn new(mut args: Args) -> Result<App, String> {
        if !MODS {
            args.open_ground = None;
            args.objects = Default::default();
        }
        // Test drives and the shadow computation open the track with its own blocks.
        #[cfg(all(feature = "fv", any(test, feature = "mods")))]
        tmf_track3d::pieces::physics::install();
        let packs = tmf_paths::find_packs(args.packs.as_deref());
        let mut replay = match &args.replay {
            Some(p) => {
                args.open = Some(replay::extract_map(p, &preview::work_dir())?);
                Some(replay::ReplayMode::open(p, packs.as_deref())?)
            }
            None => None,
        };
        let env = match (&args.open, &args.new_env) {
            (Some(p), _) => environment_of(p),
            (None, Some(e)) => e.clone(),
            (None, None) => args.painter.clone().unwrap_or_else(|| "Stadium".into()),
        };
        let (cat, mut icons, layout, pillared) = match &packs {
            Some(p) => {
                let t0 = Instant::now();
                let set = tmf_pak::PackSet::open(p).map_err(|e| format!("packs {}: {e}", state::log_path(p)))?;
                let cat = BlockCatalog::load(&set, Some(&env)).map_err(|e| e.to_string())?;
                let mut icons: Vec<(String, icons::Icon)> =
                    cat.blocks.values().filter_map(|i| Some((i.name.clone(), icons::block_icon(&set, &i.pack_path)?))).collect();
                icons.extend(look::editor_buttons(&set).into_iter().map(|(n, i)| (format!("ui:{n}"), i)));
                icons.extend(look::editor_bar(&set));
                let layout = barlayout::BarLayout::load(&set);
                let pillared = cat.blocks.values().filter(|i| look::has_pillars(&set, &i.pack_path)).map(|i| i.name.clone()).collect();
                println!(
                    "catalog: {} {env} blocks, {} icons in {:.0} ms",
                    cat.blocks.len(),
                    icons.len(),
                    t0.elapsed().as_secs_f64() * 1e3
                );
                (cat, icons, layout, pillared)
            }
            None => {
                eprintln!("game packs not found (--packs or TMF_PACKS); empty catalog");
                (BlockCatalog::default(), Vec::new(), None, Default::default())
            }
        };
        if args.objects.any() {
            icons.extend(object_icons::all());
            icons.extend(script_pieces::folder_icon().map(|i| (ui::OWN_FOLDER.to_string(), i)));
            icons.extend(cubes::folder_icon().map(|i| (cubes::FOLDER_ICON.to_string(), i)));
        }
        let cat = Arc::new(cat);
        let mut state = match &args.open {
            Some(p) => {
                let s = EditorState::open(cat, p);
                if replay.is_some() {
                    let _ = std::fs::remove_file(p);
                }
                s?
            }
            None => {
                let base = packs.as_deref().and_then(|p| state::base_map_path(&tmf_paths::game_dir_of(p), &env));
                let mut s = EditorState::new_track(cat, &env, &args.name, args.author.as_deref().unwrap_or("tmnf-rust"), base.as_deref(), args.decoration.as_deref());
                if let Some((cells, ground)) = args.open_ground.filter(|_| env == "Stadium" && !args.simple) {
                    s.start_on_open_ground(cells, ground);
                }
                set_mod_pack(&mut s, args.mod_pack.as_deref(), &trackfiles::roots(packs.as_deref()));
                s
            }
        };
        if args.simple {
            let stock = packs.as_deref().map(|p| state::base_stock(&tmf_paths::game_dir_of(p), &env)).unwrap_or_default();
            state.enable_simple(&stock);
        }
        if let Some(p) = args.solution.as_deref().filter(|_| args.solo_puzzle) {
            match state.load_puzzle_solution(p) {
                Ok(n) => println!("puzzle solution: {n} blocks restored"),
                Err(e) => println!("puzzle solution not restored: {e}"),
            }
        }
        if let Some(r) = replay.as_mut() {
            r.neutral_names = args.script.is_some();
        }
        let script = match &args.script {
            Some(p) => Some(script::Runner::load(p)?),
            None => None,
        };
        let cam = start_camera(&state);
        let ground_y = state.ground_y;
        let mut meshes = BlockMeshes::start_on(state.cat.clone(), &env, packs.clone(), state.map.challenge.open_ground());
        for l in meshes.log.drain(..) {
            println!("{l}");
        }
        if args.painter.is_none() {
            meshes.request(state.map.blocks().iter().map(blockmesh::Key::of));
            meshes.request(blockmesh::terrain_keys(&state.cat));
            meshes.request(blockmesh::all_keys(&state.cat));
        }
        let (clean_revision, clean_details) = (state.revision, state.details());
        #[cfg(feature = "fv")]
        let previewer = Previewer::start(packs.clone(), args.recorder.clone());
        #[cfg(not(feature = "fv"))]
        let previewer = Previewer::start(packs.clone());
        let mut app = App {
            textures: Textures::start(packs.clone()),
            previewer,
            meshes,
            icons,
            layout,
            pillared,
            cost: packs.as_deref().and_then(|p| cost_table(p, &env, &state.cat)),
            cost_revision: None,
            underground: false,
            freelook: false,
            cursor_block: Vec::new(),
            edge_scroll: view::EdgeScroll::default(),
            pointer_inside: false,
            select_mode: false,
            taking: false,
            test_mode: false,
            drive_record: false,
            env,
            view: EditorScene::default(),
            decoration_loaded: false,
            car_model: None,
            latencies: Vec::new(),
            packs,
            args,
            state,
            cam,
            gfx: None,
            requested_revision: None,
            sim_note: String::new(),
            sim_error: None,
            last_load_ms: Vec::new(),
            sim: None,
            drive: None,
            drive_requested: false,
            finishes: Vec::new(),
            shadows: None,
            // A replay is shown in the light of its track, without asking (MediaTracker reference 01).
            shadows_wanted: replay.is_some(),
            shadow_scene: None,
            lit: None,
            mods: ModifiersState::empty(),
            held: Held::default(),
            mouse_px: None,
            painter_only: false,
            quit_now: false,
            clean_revision,
            clean_details,
            show_grid: false,
            plane_y: ground_y,
            occupied: (u64::MAX, Default::default()),
            last_frame: Instant::now(),
            fps_frames: 0,
            fps_since: Instant::now(),
            fps: 0.0,
            frame_times: Vec::new(),
            script,
            exit_code: 0,
            replay,
            film: None,
            film_result: None,
            painter: None,
            placing: None,
            pieces: None,
            pieces_shown: Default::default(),
            models: Default::default(),
            region: Default::default(),
            order: Default::default(),
            open_ground_told: false,
            drive_ask: None,
            host_drive: None,
            drive_from: None,
        };
        if app.args.painter.is_some() {
            let game = app.packs.as_deref().map(tmf_paths::game_dir_of).unwrap_or_default();
            let mut pm = painter::PainterMode::new(&app.env, &game)?;
            if let Some(z) = &app.args.painter_skin {
                pm.open_skin(z)?;
            }
            app.painter = Some(pm);
            app.painter_only = true;
        }
        app.begin_placing();
        app.begin_pieces();
        Ok(app)
    }

    /// Opens a map of the editor's environment (the catalog is loaded for one environment).
    pub fn open_map(&mut self, p: &std::path::Path) -> Result<(), String> {
        let env = environment_of(p);
        if env != self.env {
            return Err(format!("this track is a {env} map, this editor runs {}", self.env));
        }
        let s = EditorState::open(self.state.cat.clone(), p)?;
        self.replace_state(s);
        Ok(())
    }

    pub fn packs(&self) -> Option<&std::path::Path> {
        self.packs.as_deref()
    }

    /// Replaces the edited map (new / open); the view jumps to the cursor.
    pub fn new_track(&self, name: &str) -> EditorState {
        let base = self.packs.as_deref().and_then(|p| state::base_map_path(&tmf_paths::game_dir_of(p), &self.env));
        let mut s = EditorState::new_track(self.state.cat.clone(), &self.env, name, self.args.author.as_deref().unwrap_or("tmnf-rust"), base.as_deref(), self.args.decoration.as_deref());
        if let Some((cells, ground)) = self.args.open_ground.filter(|_| self.env == "Stadium") {
            s.start_on_open_ground(cells, ground);
        }
        set_mod_pack(&mut s, self.args.mod_pack.as_deref(), &trackfiles::roots(self.packs.as_deref()));
        s
    }

    pub fn replace_state(&mut self, s: EditorState) {
        let rev = self.state.revision + 1;
        let before = (self.state.map.challenge.open_ground(), self.state.map.grid.size);
        let now = (s.map.challenge.open_ground(), s.map.grid.size);
        self.state = s;
        if before.0 != now.0 && self.packs.is_some() {
            self.meshes = BlockMeshes::start_on(self.state.cat.clone(), &self.env, self.packs.clone(), now.0);
            self.meshes.request(self.state.map.blocks().iter().map(blockmesh::Key::of));
            self.meshes.request(blockmesh::terrain_keys(&self.state.cat));
        }
        if before != now {
            self.decoration_loaded = false;
        }
        // Revisions keep increasing across maps so stale simulations are never taken for current.
        self.state.renumber(rev);
        self.clean_revision = rev;
        self.clean_details = self.state.details();
        self.state.changed_at = Some(Instant::now());
        self.cost_revision = None;
        self.sim = None;
        self.cam = start_camera(&self.state);
        self.region = Default::default();
        self.order = Default::default();
        self.taking = false;
        self.open_ground_told = false;
        self.begin_placing();
        self.begin_pieces();
    }

    /// Loads the current map in ForeverValidator (test drive) unless already requested.
    pub fn request_sim(&mut self) {
        if self.requested_revision == Some(self.state.revision) || self.sim.as_ref().is_some_and(|s| s.0 == self.state.revision) {
            return;
        }
        self.requested_revision = Some(self.state.revision);
        self.sim_error = None;
        match self.state.preview_bytes() {
            Ok((bytes, hidden)) => self.previewer.request(preview::Request {
                revision: self.state.revision,
                bytes,
                hidden,
                want_scene: self.shadows_wanted,
            }),
            Err(e) => self.sim_error = Some(e),
        }
    }

    /// Takes finished FV loads; returns `true` if one belongs to the current map.
    pub fn pump_sim(&mut self, block: Option<Duration>) -> bool {
        let reply = match block {
            Some(t) => self.previewer.wait(t),
            None => self.previewer.poll(),
        };
        let Some(reply) = reply else { return false };
        match reply {
            Reply::Failed { revision, error } => {
                if revision == self.state.revision {
                    self.sim_note = format!("FV load failed: {error}");
                    // A remembered F5 must not wait for a load that failed.
                    if self.drive_requested {
                        self.drive_requested = false;
                        self.state.status = error.clone();
                    }
                    self.sim_error = Some(error);
                }
                false
            }
            Reply::Loaded(l) => {
                if let Some(car) = l.car
                    && self.car_model.is_none()
                {
                    if let Some(g) = self.gfx.as_mut() {
                        g.set_car(&car);
                    }
                    self.car_model = Some(car);
                }
                if l.revision != self.state.revision {
                    return false;
                }
                if let Some(sc) = l.scene {
                    let g = self.state.map.grid;
                    let sc = sc.map(|(mut scene, extras)| {
                        hide_cells(&mut scene, &l.hidden, &g);
                        (scene, extras)
                    });
                    self.shadow_scene = Some((l.revision, sc));
                }
                self.last_load_ms.push(l.load_ms);
                self.sim_note = format!("FV {:.0} ms", l.load_ms);
                println!("simulation rev {}: FV load {:.0} ms", l.revision, l.load_ms);
                self.sim = l.sim.map(|s| (l.revision, s));
                true
            }
        }
    }

    /// Takes new block meshes, loads the stadium once and recomposes the blocks after edits.
    pub fn sync_scene(&mut self) {
        if self.cost_revision != Some(self.state.revision) {
            self.cost_revision = Some(self.state.revision);
            if let Some(t) = &mut self.cost {
                self.state.map.challenge.info.cost = t.cost(&self.state.map);
            }
        }
        self.meshes.pump();
        for l in self.meshes.log.drain(..) {
            println!("{l}");
        }
        let mod_path = self.state.map.challenge.mod_pack.as_ref().map(|f| f.path.as_str()).filter(|p| !p.is_empty());
        let ground = self.state.map.challenge.ground();
        if self.textures.choose(mod_path, self.packs.as_deref()) | (std::mem::replace(&mut self.textures.ground, ground) != ground) {
            self.lit = None;
            self.decoration_loaded = false;
        }
        if let Some(note) = self.textures.take_note() {
            self.state.status = note;
        }
        let Some(src) = self.textures.get() else { return };
        if self.lit.is_some_and(|r| r != self.state.revision) {
            self.lit = None;
            self.decoration_loaded = false;
        }
        // New probes brought materials the static scene lacks: reload it once probing is done.
        if self.view.missing_materials && self.decoration_loaded && self.meshes.pending() == 0 {
            self.decoration_loaded = false;
        }
        if !self.decoration_loaded
            && let Some(d) = self.meshes.decoration.clone()
            && self.gfx.is_some()
        {
            let grid = self.state.map.grid;
            let t0 = Instant::now();
            // The empty map of open ground has the size of the environment, whatever the track's.
            let base = if self.state.map.challenge.open_ground() { tmf_editor::catalog::Grid::for_environment(&self.env) } else { grid };
            let (mut stat, terrain) = compose::split_decoration(&d.0, &base, blockmesh::start_cell(&base, self.state.ground_y).map(i32::from));
            let terrain = compose::spread_ground(terrain, &base, &grid);
            let env = self.state.map.environment();
            if self.view.pylons.as_ref().is_none_or(|k| k.env != env)
                && let Some(set) = self.packs.as_deref().and_then(|p| tmf_pak::PackSet::open(p).ok())
            {
                self.view.pylons = Some(pylon::load_kit(&set, &env));
                let t = std::time::Instant::now();
                let clips = clipkit::Kit::load(&set, &self.state.cat);
                println!("clips: {} models in {:.0} ms", clips.len(), t.elapsed().as_secs_f64() * 1e3);
                self.view.clips = Some(clips);
            }
            self.view.add_block_materials(&mut stat, &self.meshes, &terrain);
            let mood = self.packs.as_deref().and_then(|p| {
                let bytes = self.state.file_bytes().ok()?;
                preview::mood_for(p, &bytes, &mut None)
            });
            let g = self.gfx.as_mut().expect("checked");
            g.load_scene(&stat, &d.0, d.1.as_ref(), mood.as_ref(), src.clone(), self.car_model.as_ref(), &grid, self.state.ground_y);
            println!(
                "decoration: {} static instances, {} terrain parts, loaded in {:.0} ms",
                stat.instances.len(),
                terrain.len(),
                t0.elapsed().as_secs_f64() * 1e3
            );
            self.view.set_terrain(terrain);
            self.decoration_loaded = true;
        }
        if let Some(g) = self.gfx.as_mut()
            && self.decoration_loaded
            && self.lit.is_none()
            && self.view.compose(&self.state, &mut self.meshes, &mut g.scene, src.as_ref(), g.loads)
            && self.script.is_some()
        {
            let s = &self.view.stats;
            println!(
                "  compose rev {}: {} objects, {} pylons, {} meshes registered, {} pending, {:.2} ms",
                self.state.revision, s.objects, self.view.pylon_count, s.registered, s.pending_blocks, s.compose_ms
            );
        }
        if let Some(g) = self.gfx.as_mut()
            && self.decoration_loaded
            && self.lit.is_none()
        {
            self.view.cursor_block(&self.state, &mut self.meshes, &mut g.scene, src.as_ref(), &mut self.cursor_block);
        } else {
            // A scene load drops the dynamic meshes: the old ids would name other models.
            self.cursor_block.clear();
        }
        self.update_paste(self.gfx.is_some() && self.decoration_loaded && self.lit.is_none());
        self.show_pieces();
    }

    /// Whether the view shows every block of the current revision.
    pub fn scene_ready(&self) -> bool {
        self.lit.is_some()
            || self.decoration_loaded
                && self.gfx.as_ref().is_some_and(|g| self.view.is_current(&self.state, &self.meshes, g.loads))
                && !self.view.loading
    }

    /// "Compute shadows": starts the bake once the simulation of the current revision exists, and shows its result.
    fn pump_shadows(&mut self) {
        let fail = |app: &mut App, why: &str| {
            println!("shadows: {why}");
            app.shadows_wanted = false;
            app.shadows = None;
            if app.replay.is_some() {
                return;
            }
            if let Some(f) = app.ui_flags() {
                f.dialog = Some(dialogs::Kind::ShadowsOff);
            }
        };
        if self.shadows_wanted && self.shadows.is_none() {
            if let Some(e) = self.sim_error.clone() {
                return fail(self, &e);
            }
            let rev = self.state.revision;
            if self.shadow_scene.as_ref().is_none_or(|s| s.0 != rev) {
                return;
            }
            // The lamps are read from the packs.
            let Some(textures) = self.textures.get() else { return };
            let Some((_, data)) = self.shadow_scene.take() else { return };
            let (scene, extras) = match data {
                Ok(d) => d,
                Err(e) => return fail(self, &e),
            };
            let Ok(bytes) = self.state.file_bytes() else { return fail(self, "map not readable") };
            let mood = self.packs.as_deref().and_then(|p| preview::mood_for(p, &bytes, &mut None));
            self.shadows_wanted = false;
            let stored = self.replay.as_ref().and(self.packs.as_deref()).map(tmf_paths::game_dir_of);
            match shadows::Job::start(rev, scene, extras, bytes, mood, textures, stored) {
                Ok(j) => self.shadows = Some(j),
                Err(e) => return fail(self, &e),
            }
        }
        let Some(p) = self.shadows.as_ref().map(shadows::Job::progress) else { return };
        if let Some(f) = self.ui_flags() {
            f.shadows_progress = p;
        }
        let Some(job) = self.shadows.as_mut() else { return };
        let Some(result) = job.poll() else { return };
        let rev = job.revision;
        self.shadows = None;
        let done = match result {
            Ok(d) => d,
            Err(e) => return fail(self, &e),
        };
        if rev != self.state.revision {
            return;
        }
        let Some(src) = self.textures.get() else { return };
        let grid = self.state.map.grid;
        let ground_y = self.state.ground_y;
        let Some(g) = self.gfx.as_mut() else { return };
        let err = g.load_scene_lit(
            &done.scene,
            &done.scene,
            Some(&done.extras),
            done.mood.as_ref(),
            src,
            self.car_model.as_ref(),
            &grid,
            ground_y,
            Some((&done.lm_extras, &done.data)),
        );
        println!("shadows: {}", done.line);
        if let Some(e) = err {
            return fail(self, &e);
        }
        self.lit = Some(rev);
        if let Some(f) = self.ui_flags() {
            f.dialog = None;
        }
    }

    /// Starts the test drive once the simulation of the current revision exists.
    pub fn try_start_drive(&mut self) -> Result<bool, String> {
        if !self.state.map.is_complete(&self.state.cat) {
            self.drive_requested = false;
            return Err("track needs a start and a finish".into());
        }
        match self.sim.take() {
            Some((rev, sim)) if rev == self.state.revision => {
                self.requested_revision = None;
                self.drive = Some(match self.drive_from.take() {
                    Some(spot) => Drive::from_spot(sim, &spot)?,
                    None => Drive::new(sim)?,
                });
                self.drive_requested = false;
                self.state.status.clear();
                Ok(true)
            }
            other => {
                self.sim = other;
                self.request_sim();
                self.drive_requested = true;
                // The original starts at once; our simulation loads first (no message in the original).
                self.state.status.clear();
                Ok(false)
            }
        }
    }

    pub fn end_drive(&mut self) {
        if let Some(g) = self.gfx.as_mut() {
            g.overlay.race = Default::default();
        }
        if let Some(mut d) = self.drive.take() {
            self.state.status.clear();
            if self.args.solo_puzzle {
                self.finishes.extend(d.take_finishes());
            }
            let (best, sim) = d.finish();
            if let Some(ms) = best.filter(|_| self.drive_record) {
                self.state.set_author_time(ms);
                // The original shows the new author time in the info field only; no message of its own.
                self.state.status.clear();
            }
            if let Some(sim) = sim {
                self.sim = Some((self.state.revision, sim));
            }
        }
    }

    /// Finish times driven since the last call (Solo > Puzzle; empty otherwise). The caller scores them like a
    /// race of the opened track: `SaveAndDisplayReward` keeps the score per challenge (`GetOrAddScore`), and a
    /// built puzzle keeps the track's UID.
    pub fn take_finishes(&mut self) -> Vec<u32> {
        if self.args.solo_puzzle
            && let Some(d) = self.drive.as_mut()
        {
            self.finishes.extend(d.take_finishes());
        }
        std::mem::take(&mut self.finishes)
    }

    /// The track the editor opened (the puzzle of Solo > Puzzle).
    pub fn opened_track(&self) -> Option<&std::path::Path> {
        self.args.open.as_deref()
    }

    /// Medal times of the test drive's result: the validated track's, and in Solo > Puzzle always the puzzle's own
    /// (the race from the puzzle editor sets the target times of the challenge, analysis of the original executable).
    fn drive_medals(&self) -> Option<[i32; 4]> {
        let p = &self.state.map.challenge.parameters;
        let own = self.args.solo_puzzle && self.state.puzzle.is_some();
        ((own || self.state.is_validated()) && p.author_time > 0).then_some([p.author_time, p.gold, p.silver, p.bronze])
    }

    /// The scene camera; inside the MediaTracker frame with the 3D view's aspect (the renderer's viewport, see
    /// [`App::sync_media_fx`]).
    pub fn camera(&self) -> tmf_render::Camera {
        self.camera_in(self.view_aspect())
    }

    /// Replay editor: the scene, and the clip's image and triangle overlays, go into the MediaTracker's 3D view
    /// (the renderer's viewport); colour correction and bloom of the playhead's frame apply (texts and the fade the
    /// panel paints itself, inside the 3D view).
    fn sync_media_fx(&mut self) {
        let fx = self.media_fx();
        let view = self.gfx.as_ref().and_then(|g| g.overlay.scene_view());
        let Some(g) = self.gfx.as_mut() else { return };
        let viewport = view.map(|(_, c)| replay::view_pixels(c, g.size()));
        g.scene.set_viewport(viewport);
        g.scene.set_media_fx(fx);
    }

    /// Aspect ratio of the area the scene is drawn into.
    fn view_aspect(&self) -> f32 {
        let g = self.gfx.as_ref();
        g.and_then(|g| g.overlay.scene_view()).map(|v| v.0).unwrap_or_else(|| g.map_or(16.0 / 9.0, Gfx::aspect))
    }

    pub(crate) fn sync_painter_stage(&mut self) {
        let Some(pm) = self.painter.as_mut() else { return };
        if pm.stage_loaded {
            return;
        }
        let Some(src) = self.textures.get() else { return };
        let Some(packs) = self.packs.as_deref() else {
            pm.stage_loaded = true;
            return;
        };
        let Some(g) = self.gfx.as_mut() else { return };
        let garage = painter_3d::load_garage_scene(packs).unwrap_or_default();
        let car = painter_3d::load_car_model(packs, pm.car);
        if let Some(c) = &car {
            pm.set_car_target(c, Some(packs));
        }
        g.load_scene(&garage, &garage, None, None, src, car.as_ref(), &self.state.map.grid, 0);
        g.set_car_skin(&pm.flattened());
        pm.stage_loaded = true;
    }

    fn camera_in(&self, aspect: f32) -> tmf_render::Camera {
        if let Some(pm) = &self.painter {
            return pm.orbit_cam.camera(aspect);
        }
        if let Some(rm) = &self.replay {
            if let Some((cam, _)) = rm.clip_camera(aspect) {
                return cam;
            }
            return self.cam.camera(aspect);
        }
        match &self.drive {
            Some(d) => d.camera(aspect),
            None => self.cam.camera(aspect),
        }
    }

    /// What the renderer draws this frame, in the order car, map, helpers, and which of it casts how: the map's
    /// blocks and terrain are dynamic objects here, so the renderer is told they are map parts (static cascade)
    /// and not the car (a map part taken for the car darkened a square of grass). Cursor, grid
    /// and other helpers cast nothing.
    pub fn dynamic_objects(&self) -> (Vec<DynamicObject>, tmf_render::ShadowRoles) {
        self.objects_for(&self.camera(), false)
    }

    /// [`App::dynamic_objects`] seen by `cam`; `finest`: no car is drawn coarser.
    fn objects_for(&self, cam: &tmf_render::Camera, finest: bool) -> (Vec<DynamicObject>, tmf_render::ShadowRoles) {
        let map: &[DynamicObject] = if self.lit.is_some() || self.painter.is_some() { &[] } else { &self.view.objects };
        let Some(g) = self.gfx.as_ref() else { return (map.to_vec(), tmf_render::ShadowRoles { cars: 0..0, map: 0..map.len() }) };
        let mut out = Vec::with_capacity(map.len() + 64);
        if self.painter.is_some() {
            if let Some(car) = &g.helpers.car {
                let st = tmf_scene::CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
                car.objects(&st, None, [1.0; 4], &mut out);
            }
        } else if let Some(rm) = &self.replay {
            if let Some(car) = &g.helpers.car {
                let cars: Vec<tmf_scene::CarState> = rm.car_state().into_iter().chain(rm.other_cars()).collect();
                let at: Vec<Vec3> = cars.iter().map(|c| Vec3::from_array(c.position)).collect();
                // The sphere around the box of a car, which is about half as wide as long.
                let radius = car.half_extent() * 1.3;
                let coarse = g.helpers.coarse_cars.as_deref().unwrap_or(&[]);
                for c in g.scene.pick_crowd(&at, radius, cam, finest) {
                    let level = c.level.min(coarse.len()).checked_sub(1).map_or(car, |l| &coarse[l]);
                    level.objects(&cars[c.index], None, [1.0; 4], &mut out);
                }
            }
        } else if let Some(d) = &self.drive
            && let Some(car) = &g.helpers.car
        {
            d.car_objects(car, &mut out);
        }
        let cars = out.len();
        out.extend_from_slice(map);
        out.extend_from_slice(self.piece_objects());
        let roles = tmf_render::ShadowRoles { cars: 0..cars, map: cars..out.len() };
        if !map.is_empty() {
            self.view.near_ground(cam.position, &self.state.map.grid, &mut out);
        }
        if self.painter.is_some() || self.replay.is_some() || self.drive.is_some() {
            return (out, roles);
        }
        let h = &g.helpers;
        if self.show_grid {
            out.push(DynamicObject { mesh: h.grid, transform: glam::Mat4::IDENTITY, tint: [1.0, 1.0, 1.0, 0.35] });
        }
        for c in &self.view.pending_cells {
            out.push(DynamicObject { mesh: h.cube, transform: view::cell_transform(&self.state.map.grid, *c), tint: [0.75, 0.75, 0.8, 0.55] });
        }
        self.draw_placed(&mut out);
        out.extend_from_slice(&self.pieces_shown.ghost);
        self.draw_piece_boxes(&mut out);
        if self.hides_cursor() || self.draw_region(&mut out) {
            return (out, roles);
        }
        let mut check = self.state.cursor_check();
        if let Some(a) = self.state.area {
            // `UpdateRectBox`: the box spans the drag.
            check.cells = a.cells();
            check.valid = true;
        } else if self.test_mode {
            check.cells = vec![self.state.cursor.cell];
        } else if self.picks() {
            let c = self.state.cursor.cell;
            check.cells = self.state.block_at(c).map_or(vec![c], |i| self.state.footprint(&self.state.map.blocks()[i]));
        } else if !self.state.erase && self.state.candidate().is_some_and(|b| self.pillared.contains(&b.name)) {
            // As the game does: a block with pillars gets a column under every unit, as many layers
            // as `UpdateCursor` counts between the cursor and the ground.
            let c = self.state.cursor.cell;
            let k = (c[1] - self.state.terrain_at(c[0], c[2])).max(0);
            let units = check.cells.clone();
            check.cells.extend(units.iter().flat_map(|u| (1..=k).map(move |d| [u[0], c[1] - d, u[2]])));
            check.cells.sort();
            check.cells.dedup();
        }
        let color = self.cursor_color(check.valid);
        if let Some(a) = self.state.copy_anchor {
            let c = self.state.cursor.cell;
            let mut cells = Vec::new();
            for x in a[0].min(c[0])..=a[0].max(c[0]) {
                for y in a[1].min(c[1])..=a[1].max(c[1]) {
                    for z in a[2].min(c[2])..=a[2].max(c[2]) {
                        cells.push([x, y, z]);
                    }
                }
            }
            self.push_outline(&cells, color, &mut out);
        } else {
            if self.test_mode {
                self.push_test_arrow(&mut out);
            } else if !self.state.erase && !self.picks() {
                out.extend(self.cursor_block.iter().copied());
            }
            self.push_outline(&check.cells, color, &mut out);
            self.push_cursor_shadow(&check.cells, color, &mut out);
        }
        (out, roles)
    }

    /// Cursor colour (with the constructor's values): free look (like the height, skin
    /// and text modes) magenta, eraser grey, select and test mode cyan, a block that fits green, a road over a road
    /// blue, otherwise red.
    fn cursor_color(&self, valid: bool) -> [f32; 3] {
        if self.alt() {
            [0.17, 0.0, 0.15]
        } else if self.state.erase {
            [0.17, 0.17, 0.17]
        } else if self.picks() || self.test_mode || self.state.copy_anchor.is_some() {
            [0.0, 0.17, 0.15]
        } else if valid {
            [0.05, 0.17, 0.05]
        } else if self.road_over_road() {
            [0.05, 0.05, 0.17]
        } else {
            [0.17, 0.05, 0.05]
        }
    }

    /// Blue cursor of `UpdateColor`: `UpdateCursor` sets it when the chosen block is a road
    /// (`IsCurrentBlockInfoRoad`, type 3) over a road or slope block (types 3 and 5), outside the puzzle and simple
    /// editors (`IsPuzzlePlaceType`, modes 3 and 6).
    fn road_over_road(&self) -> bool {
        use tmf_editor::catalog::BlockKind;
        let st = &self.state;
        let kind = |n: &str| st.cat.get(n).map(|i| i.kind);
        st.simple.is_none()
            && st.puzzle.is_none()
            && st.toolbar.selected().and_then(kind) == Some(BlockKind::Road)
            && st.block_at(st.cursor.cell).and_then(|i| kind(&st.map.blocks()[i].name)).is_some_and(|k| matches!(k, BlockKind::Road | BlockKind::Slope))
    }

    /// Test mode arrow (`ShowDirectionalArrowToCursor`): along the cursor direction through the middle of the cell,
    /// 2 m above it, in the colour (0.7, 0.4, 0.2).
    fn push_test_arrow(&self, out: &mut Vec<DynamicObject>) {
        let Some(g) = self.gfx.as_ref() else { return };
        let grid = self.state.map.grid;
        let c = self.state.cursor.cell;
        let origin = Vec3::new(c[0] as f32 * grid.square_size, c[1] as f32 * grid.square_height, c[2] as f32 * grid.square_size);
        let local = glam::Mat4::from_translation(Vec3::new(grid.square_size * 0.5, grid.square_height + 2.0, 0.0));
        let transform = glam::Mat4::from_translation(origin) * blockmesh::dir_transform([1, 1, 1], self.state.cursor.dir, &grid) * local;
        out.push(DynamicObject { mesh: g.helpers.arrow, transform, tint: [0.7, 0.4, 0.2, 1.0] });
    }

    /// The game's cursor box (`CGameOutlineBox`): faces of the cells' surface added to the image with the cursor colour,
    /// lines along its bends with five times that colour (`UpdateCursorColor`), both additive. Lines hidden behind the
    /// box (both faces turned away) are left out, as the game's depth test does; lines are about 1.5 pixels wide.
    fn push_outline(&self, cells: &[[i32; 3]], color: [f32; 3], out: &mut Vec<DynamicObject>) {
        self.push_lines(&view::outline(&self.state.map.grid, cells), color, out);
    }

    fn push_lines(&self, ol: &view::Outline, color: [f32; 3], out: &mut Vec<DynamicObject>) {
        let Some(g) = self.gfx.as_ref() else { return };
        let eye = self.cam.eye();
        let px = 2.0 * (self.cam.fov_y_deg.to_radians() * 0.5).tan() / g.size().1.max(1) as f32;
        let (face, line) = cursor_tints(color);
        let front = |p: Vec3, n: Vec3| n.dot(eye - p) > 0.0;
        for (o, ea, eb, n) in &ol.faces {
            if front(*o + (*ea + *eb) * 0.5, *n) {
                out.push(DynamicObject { mesh: g.helpers.quad, transform: view::face_transform(*o, *ea, *eb, *n), tint: face });
            }
        }
        for (p, q, n0, n1) in &ol.edges {
            let mid = (*p + *q) * 0.5;
            if front(mid, *n0) || front(mid, *n1) {
                let width = 1.5 * px * eye.distance(mid);
                out.push(DynamicObject { mesh: g.helpers.quad, transform: view::line_transform(*p, *q, eye, width), tint: line });
            }
        }
    }

    /// Above the ground the game draws the outline of the cursor's lowest cells on the ground below it
    /// (lines in the cursor colour).
    fn push_cursor_shadow(&self, cells: &[[i32; 3]], color: [f32; 3], out: &mut Vec<DynamicObject>) {
        let Some(g) = self.gfx.as_ref() else { return };
        let Some(low) = cells.iter().map(|c| c[1]).min() else { return };
        let grid = self.state.map.grid;
        let base: Vec<[i32; 3]> = cells.iter().filter(|c| c[1] == low).copied().collect();
        let ground = base.iter().map(|c| self.state.terrain_at(c[0], c[2])).max().unwrap_or(low);
        if low <= ground {
            return;
        }
        let y = ground as f32 * grid.square_height + view::GROUND_LIFT + 0.05;
        let eye = self.cam.eye();
        let px = 2.0 * (self.cam.fov_y_deg.to_radians() * 0.5).tan() / g.size().1.max(1) as f32;
        let (_, line) = cursor_tints(color);
        let ol = view::outline(&grid, &base);
        for (p, q, n0, n1) in &ol.edges {
            // Edges of the bottom face only: one of the two faces points down.
            if n0.y >= 0.0 && n1.y >= 0.0 || p.y != q.y || (p.y - low as f32 * grid.square_height).abs() > 1e-3 {
                continue;
            }
            let (a, b) = (Vec3::new(p.x, y, p.z), Vec3::new(q.x, y, q.z));
            let width = 1.5 * px * eye.distance((a + b) * 0.5);
            out.push(DynamicObject { mesh: g.helpers.quad, transform: view::line_transform(a, b, eye, width), tint: line });
        }
    }

    pub fn mouse_to(&mut self, px: [f32; 2]) {
        self.mouse_px = Some(px);
        self.update_cursor_from_mouse();
    }

    fn update_cursor_from_mouse(&mut self) {
        let (Some(px), Some(g)) = (self.mouse_px, self.gfx.as_ref()) else { return };
        if self.drive.is_some() || self.replay.is_some() || self.hides_cursor() || g.overlay.over_ui() {
            return;
        }
        let (w, h) = g.size();
        let cam = self.cam.camera(g.aspect());
        let (o, d) = view::pixel_ray(&cam, px, [w as f32, h as f32]);
        let grid = self.state.map.grid;
        let s = self.state.size();
        if self.occupied.0 != self.state.revision {
            self.occupied = (self.state.revision, self.state.map.occupancy(&self.state.cat).into_keys().collect());
        }
        let occ = &self.occupied.1;
        // Placing, the cursor stays at its height (`GetMouseCoordsAtLevel` with the level only the wheel and
        // PageUp/PageDown change); eraser and select mode take the block under the mouse (`GetCurrentPickableBlock`).
        if (self.state.erase || self.picks())
            && let Some((hit, _)) = view::pick_block(&grid, s, o, d, |c| occ.contains(&c))
            && (0..3).all(|k| (0..s[k]).contains(&hit[k]))
        {
            self.state.set_cursor(hit);
            return;
        }
        let y = self.plane_y;
        if let Some([x, z]) = view::pick_cell(&grid, o, d, y)
            && (0..s[0]).contains(&x)
            && (0..s[2]).contains(&z)
        {
            self.state.set_cursor([x, y, z]);
        }
    }

    /// The track's preview picture (`GrabAndSaveThumbnail`): the 3D view without the interface, as
    /// a 256x256 JPEG (the size of the game's own tracks), stored for the next save.
    pub fn grab_thumbnail(&mut self) {
        if self.painter_only || self.replay.is_some() || !self.scene_ready() {
            return;
        }
        // The picture goes into the track and with it to others.
        if self.pieces.as_ref().is_some_and(pieces::OwnBlocks::shows_foreign_pictures) {
            return;
        }
        let cam = self.camera();
        let Some(g) = self.gfx.as_mut() else { return };
        // No cursor and no helpers: the picture shows the track only.
        let _ = g.capture_scene(&cam, &[], None);
        let Ok(shot) = g.capture_scene(&cam, &[], None) else { return };
        let Some(rgba) = image::RgbaImage::from_raw(shot.width, shot.height, shot.rgba) else { return };
        let side = rgba.width().min(rgba.height());
        let (x, y) = ((rgba.width() - side) / 2, (rgba.height() - side) / 2);
        let square = image::imageops::crop_imm(&rgba, x, y, side, side).to_image();
        let rgb = image::DynamicImage::ImageRgba8(image::imageops::resize(&square, 256, 256, image::imageops::FilterType::Lanczos3)).to_rgb8();
        let mut jpeg = Vec::new();
        if image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90).encode_image(&rgb).is_ok() {
            let comments = self.state.map.challenge.thumbnail.as_ref().map(|t| t.comments.clone()).unwrap_or_default();
            self.state.map.challenge.thumbnail = Some(tmf_editor::challenge::Thumbnail { version: 1, jpeg, comments });
        }
    }

    pub fn handle_action(&mut self, a: UiAction) {
        if self.pieces_action(&a) || self.placing_action(&a) {
            return;
        }
        match a {
            UiAction::Tab(t) => return self.choose_tab(t),
            UiAction::Take => {
                let on = !self.taking;
                self.close_block_tools();
                self.taking = on;
                return;
            }
            UiAction::Undo | UiAction::Redo if self.args.objects.any() => return self.undo_step(matches!(a, UiAction::Undo)),
            // The brush of one tool is not in the hand of another.
            UiAction::ToggleErase | UiAction::ToggleSkin | UiAction::ToggleTestMode | UiAction::Entry(state::Entry::Block(..)) => {
                self.taking = false;
                if self.args.objects.any() {
                    self.freelook = false;
                    self.sync_free_look();
                }
            }
            _ => {}
        }
        if matches!(a, UiAction::Save | UiAction::QuitKeep) {
            self.grab_thumbnail();
        }
        let saves = matches!(a, UiAction::Save);
        let st = &mut self.state;
        let r: Result<(), String> = match a {
            UiAction::Rename(name) => {
                st.map.challenge.name = name;
                Ok(())
            }
            UiAction::SaveNamed(name) => {
                st.map.challenge.name = name;
                self.handle_action(UiAction::Save);
                return;
            }
            UiAction::Save => match state::tracks_dir() {
                Some(d) => st.save(&d).map(|_| {
                    println!("saved \"{}\"", state::display_name(&st.map.challenge.name));
                    self.clean_revision = st.revision;
                    self.clean_details = st.details();
                    if let Some(p) = self.placing.as_mut() {
                        p.mark_saved();
                    }
                    if let Some(o) = self.pieces.as_mut() {
                        o.mark_saved();
                    }
                }),
                None => Err("no data folder".into()),
            },
            UiAction::Undo => {
                st.undo();
                Ok(())
            }
            UiAction::Redo => {
                st.redo();
                Ok(())
            }
            UiAction::ToggleErase => {
                st.erase = !st.erase;
                st.skin_tool &= !st.erase;
                Ok(())
            }
            UiAction::ToggleSkin => {
                st.skin_tool = !st.skin_tool;
                st.erase &= !st.skin_tool;
                st.skin_target = None;
                if st.skin_tool && st.skin_rules.is_none() {
                    let t0 = Instant::now();
                    let game = self.packs.as_deref().map(tmf_paths::game_dir_of).unwrap_or_default();
                    let rules = skinrules::SkinRules::scan(&game, trackfiles::roots(self.packs.as_deref()));
                    println!("skin rules: {} skinnable blocks from the game's tracks in {:.0} ms", rules.len(), t0.elapsed().as_secs_f64() * 1e3);
                    st.skin_rules = Some(Arc::new(rules));
                }
                Ok(())
            }
            UiAction::SkinPick(p) => st.set_block_skin(p.as_deref()),
            UiAction::Pipette => st.pipette().map(|_| ()),
            UiAction::Rotate => {
                st.rotate(1);
                Ok(())
            }
            // Puzzle editor: the Auto button starts the race at once (analysis of the original executable, `IsPuzzlePlaceType`).
            UiAction::ToggleTestMode if st.puzzle.is_some() => {
                self.drive_record = false;
                self.try_start_drive().map(|_| ())
            }
            UiAction::ToggleTestMode => {
                self.test_mode = !self.test_mode;
                Ok(())
            }
            UiAction::TestDrive => self.test_drive(None),
            UiAction::Validate => {
                if let Some(msg) = state::validate_refusal(&st.map.completeness(&st.cat))
                    && let Some(f) = self.ui_flags()
                {
                    f.dialog = Some(dialogs::Kind::Message(msg));
                    return;
                }
                self.validation_run()
            }
            UiAction::Underground => {
                self.underground = !self.underground;
                self.view.set_hide_terrain(self.underground);
                st.status = if self.underground { "underground mode".into() } else { String::new() };
                Ok(())
            }
            UiAction::Freelook => {
                self.freelook = !self.freelook;
                self.sync_free_look();
                Ok(())
            }
            UiAction::Zoom(f) => {
                self.cam.zoom_step(f < 1.0);
                Ok(())
            }
            UiAction::SetMedals(g, s, b) => st.set_medals(g, s, b),
            UiAction::SetComments(c) => {
                st.map.challenge.comments = c;
                Ok(())
            }
            UiAction::SetMusic(path) => {
                let m = path.map(|p| trackfiles::file_ref(&p, &trackfiles::roots(self.packs.as_deref())));
                st.map.challenge.set_music(m).map_err(|e| e.to_string())
            }
            UiAction::SetTimeLimit(ms) => {
                st.map.challenge.parameters.time_limit = ms.clamp(1000, 3_599_000);
                Ok(())
            }
            UiAction::SetLaps(n) => {
                st.map.challenge.laps = n;
                st.map.challenge.lap_race = n > 1;
                Ok(())
            }
            UiAction::SetPassword(p) => {
                st.map.challenge.common.password = p;
                Ok(())
            }
            UiAction::BackToEditor => {
                self.end_drive();
                Ok(())
            }
            UiAction::ResumeDrive => {
                if let Some(d) = self.drive.as_mut() {
                    d.resume();
                }
                Ok(())
            }
            UiAction::RetryDrive => {
                if let Some(d) = self.drive.as_mut() {
                    d.restart();
                }
                if let Some(g) = self.gfx.as_mut() {
                    g.overlay.race.restart();
                }
                Ok(())
            }
            UiAction::Orbit(yaw, pitch) => {
                self.cam.orbit(yaw, pitch);
                Ok(())
            }
            UiAction::Category(i) => {
                st.toolbar.select_category(i);
                Ok(())
            }
            UiAction::Folder(i) => {
                st.toolbar.select_folder(i);
                Ok(())
            }
            UiAction::Block(i) => {
                st.toolbar.select_block(i);
                st.erase = false;
                Ok(())
            }
            UiAction::SimpleSlot(i) => {
                st.select_simple_slot(i);
                Ok(())
            }
            UiAction::PuzzleSlot(i) => {
                st.select_puzzle_slot(i);
                Ok(())
            }
            UiAction::Entry(e) => {
                st.toolbar.activate(e);
                if matches!(e, state::Entry::Block(..)) {
                    st.erase = false;
                }
                Ok(())
            }
            UiAction::FolderUp => {
                st.toolbar.up();
                Ok(())
            }
            UiAction::Height(d) => {
                st.move_cursor(0, d, 0);
                self.plane_y = st.cursor.cell[1];
                Ok(())
            }
            UiAction::TogglePainter => {
                self.quit_now = true;
                Ok(())
            }
            UiAction::Quit => {
                if !self.unsaved() {
                    self.quit_now = true;
                    return;
                }
                match self.ui_flags() {
                    Some(f) => f.dialog = Some(dialogs::Kind::Quit),
                    None => self.quit_now = true,
                }
                Ok(())
            }
            UiAction::EraseAll => {
                st.erase_all();
                Ok(())
            }
            UiAction::ToggleHelpers => {
                self.show_grid = !self.show_grid;
                Ok(())
            }
            UiAction::QuitKeep => {
                let saved = match state::tracks_dir() {
                    Some(d) => st.save(&d).map(|_| ()),
                    None => Err("no data folder".into()),
                };
                if saved.is_ok() {
                    self.quit_now = true;
                }
                saved
            }
            UiAction::QuitDiscard => {
                self.quit_now = true;
                Ok(())
            }
            UiAction::ComputeShadows => {
                println!("shadows: requested");
                if let Some(f) = self.ui_flags() {
                    f.shadows_progress = 0.0;
                }
                self.shadows_wanted = true;
                self.shadows = None;
                self.shadow_scene = None;
                self.requested_revision = None;
                // Loaded already, it came without its scene, and `request_sim` would leave it at that.
                self.sim = None;
                self.request_sim();
                Ok(())
            }
            UiAction::AbortShadows => {
                println!("shadows: aborted");
                self.shadows_wanted = false;
                self.shadows = None;
                Ok(())
            }
            // Done above.
            UiAction::Objects(_) | UiAction::Region(_) | UiAction::Own(_) | UiAction::Tab(_) | UiAction::Take => Ok(()),
        };
        let saved = saves && r.is_ok();
        if let Err(e) = r {
            self.state.status = e;
        }
        // Once per track, not at every Ctrl+S.
        if saved
            && (self.state.map.challenge.open_ground() || self.pieces.as_ref().is_some_and(|o| !o.pieces.is_empty()))
            && !std::mem::replace(&mut self.open_ground_told, true)
            && let Some(f) = self.ui_flags()
        {
            f.dialog = Some(dialogs::Kind::Message(panel::OPEN_GROUND_NOTE));
        }
    }

    /// A refused click opens the game's message box with the reason `CanPlaceBlock` gives, if it gives one
    /// (analysis of the original executable: sound 0x17, then `DoMessage`).
    pub fn refused_click(&mut self) {
        if let Some(msg) = self.state.refusal_message()
            && let Some(f) = self.ui_flags()
        {
            f.dialog = Some(dialogs::Kind::Message(msg));
        }
    }

    /// A key press and release, for scripts.
    pub fn press_key(&mut self, code: KeyCode) {
        self.on_key(code, true, false);
        self.on_key(code, false, false);
    }

    fn key_input(&mut self, place: KeyCode, label: &winit::keyboard::Key, pressed: bool, repeat: bool) {
        let ctrl = self.mods.control_key() && self.drive.is_none();
        let code = if pressed { keys::shortcut(place, label, ctrl) } else { place };
        self.on_key(code, pressed, repeat);
        if code != place {
            // Its release comes with the other code.
            self.held.keys.remove(&code);
        }
    }

    fn on_key(&mut self, code: KeyCode, pressed: bool, repeat: bool) {
        if pressed {
            self.held.keys.insert(code);
        } else {
            self.held.keys.remove(&code);
        }
        if let Some(rm) = self.replay.as_mut() {
            if pressed {
                rm.on_key(code, self.mods.control_key(), self.mods.shift_key());
            }
            return;
        }
        if let Some(d) = self.drive.as_mut() {
            match code {
                // Escape returns to the editor at once (game manual, "The advanced editor": "Hit 'Esc' to return to
                // the construction menu"; "If you wish to modify your track at any time, press 'Esc'"). The race of
                // Solo > Puzzle has the race menu (`FrameDialogQuitRace`) and stands still while it is open.
                KeyCode::Escape if pressed && !repeat && self.args.solo_puzzle => {
                    let Some(g) = self.gfx.as_mut() else { return };
                    if g.overlay.race.result_open() {
                        return;
                    }
                    match g.overlay.toggle_race_menu() {
                        Some(true) => d.pause(),
                        Some(false) => d.resume(),
                        None => self.end_drive(),
                    }
                }
                KeyCode::Escape if pressed && !repeat => {
                    self.end_drive();
                }
                _ if d.paused() || self.gfx.as_ref().is_some_and(|g| g.overlay.race.result_open()) => {}
                _ => d.key(code, pressed, repeat),
            }
            return;
        }
        if code == KeyCode::ControlLeft {
            // Editor input 0x30: Enter/LeaveSelectMode while the key is down.
            self.select_mode = pressed && self.state.simple.is_none();
            return;
        }
        if !pressed {
            return;
        }
        let ctrl = self.mods.control_key();
        let shift = self.mods.shift_key();
        if pressed && let Some(f) = self.ui_flags().filter(|f| f.dialog.is_some() || f.save_as) {
            if code == KeyCode::Escape || code == KeyCode::Comma && f.dialog == Some(dialogs::Kind::Help) {
                f.dialog = None;
                f.save_as = false;
            }
            return;
        }
        if code == KeyCode::F2 {
            if let Some(f) = self.ui_flags() {
                f.camera_pad = !f.camera_pad;
            }
            return;
        }
        if self.pieces_key(code) || self.placing_key(code) || self.region_key(code) {
            return;
        }
        if code == KeyCode::Escape && self.step_back() {
            return;
        }
        let st = &mut self.state;
        match code {
            KeyCode::KeyZ if ctrl && shift => self.undo_step(false),
            KeyCode::KeyZ if ctrl => self.undo_step(true),
            KeyCode::KeyY if ctrl => self.undo_step(false),
            // The game answers the save key with its save dialog (`savedlg.rs`).
            KeyCode::KeyS => match self.ui_flags() {
                Some(f) => f.save_as = true,
                None => self.handle_action(UiAction::Save),
            },
            KeyCode::KeyU if !ctrl => self.undo_step(true),
            KeyCode::KeyR if !ctrl => self.undo_step(false),
            // The game's manual (keyboard controls of the editor): arrows move the cursor, right Ctrl turns the block.
            KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                let (fwd, right) = match code {
                    KeyCode::ArrowUp => (1, 0),
                    KeyCode::ArrowDown => (-1, 0),
                    KeyCode::ArrowRight => (0, 1),
                    _ => (0, -1),
                };
                let [dx, dz] = view::cursor_step(self.cam.yaw, fwd, right);
                st.move_cursor(dx, 0, dz);
            }
            KeyCode::ControlRight => st.rotate(1),
            KeyCode::PageUp | KeyCode::PageDown => {
                st.move_cursor(0, if code == KeyCode::PageUp { 1 } else { -1 }, 0);
                self.plane_y = st.cursor.cell[1];
            }
            KeyCode::Numpad6 => self.cam.turn_quarter(1),
            KeyCode::Numpad4 => self.cam.turn_quarter(-1),
            KeyCode::Numpad8 => self.cam.orbit(0.0, view::PITCH_STEP),
            KeyCode::Numpad2 => self.cam.orbit(0.0, -view::PITCH_STEP),
            KeyCode::NumpadAdd | KeyCode::Equal => self.cam.zoom_step(true),
            KeyCode::NumpadSubtract | KeyCode::Minus => self.cam.zoom_step(false),
            KeyCode::Tab if st.puzzle.is_some() => {
                let n = st.puzzle_slots().len().max(1) as i32;
                let i = st.puzzle_slot().map_or(0, |i| i as i32);
                st.select_puzzle_slot((i + if shift { -1 } else { 1 }).rem_euclid(n) as usize);
            }
            KeyCode::Tab => st.toolbar.step_block(if shift { -1 } else { 1 }),
            _ if !ctrl && let Some(n) = placing_run::digit(code).filter(|n| *n < 9 || self.args.objects.any()) => {
                if st.simple.is_some() {
                    st.select_simple_slot(n);
                } else if st.puzzle.is_some() {
                    st.select_puzzle_slot(n);
                } else if let Some(e) = st.toolbar.entries().get(n).copied() {
                    st.toolbar.activate(e);
                } else {
                    self.extra_folder(n);
                }
            }
            // "²" (the key left of 1) goes up in the block hierarchy; Backspace erases all blocks (one undo step).
            KeyCode::Backquote => st.toolbar.up(),
            KeyCode::Backspace if !repeat && st.simple.is_none() => self.handle_action(UiAction::EraseAll),
            KeyCode::Comma => {
                if let Some(f) = self.ui_flags() {
                    f.dialog = if f.dialog.is_some() { None } else { Some(dialogs::Kind::Help) };
                }
            }
            KeyCode::KeyG if !ctrl => self.show_grid = !self.show_grid,
            KeyCode::KeyW if !ctrl && st.simple.is_none() => self.handle_action(UiAction::Underground),
            KeyCode::KeyX => st.erase = !st.erase,
            KeyCode::Delete => {
                if let Err(e) = st.remove_at_cursor() {
                    st.status = e;
                }
            }
            KeyCode::KeyI if !ctrl && st.simple.is_none() => self.handle_action(UiAction::Pipette),
            KeyCode::KeyC if !ctrl && !repeat && st.simple.is_none() => {
                st.copy_step();
            }
            KeyCode::KeyV if !ctrl && !repeat && st.simple.is_none() => {
                if let Err(e) = st.paste() {
                    st.status = e;
                }
            }
            KeyCode::Space if !repeat => {
                if let Err(e) = st.apply() {
                    st.status = e;
                    self.refused_click();
                }
            }
            KeyCode::Enter | KeyCode::NumpadEnter if !repeat => self.handle_action(UiAction::ToggleTestMode),
            KeyCode::F5 if !repeat => self.handle_action(UiAction::TestDrive),
            KeyCode::Escape if st.erase || st.copy_anchor.is_some() => {
                st.erase = false;
                st.copy_anchor = None;
            }
            KeyCode::Escape => self.handle_action(UiAction::Quit),
            _ => {}
        }
    }

    /// The next click takes the block under the pointer into the hand.
    fn picks(&self) -> bool {
        self.select_mode || self.taking
    }

    /// Undoes or brings back the last change, whether of blocks, objects or own blocks.
    pub(crate) fn undo_step(&mut self, back: bool) {
        self.note_steps();
        self.cut_leave();
        let mut action = None;
        while let Some((kind, number)) = self.order.next(back, |k| self.can(k)[usize::from(!back)]).filter(|n| action.is_none_or(|a| a == n.1)) {
            action = Some(number);
            match (kind, self.placing.as_mut(), self.pieces.as_mut()) {
                (undo::Kind::Objects, Some(p), _) => p.undo(back),
                (undo::Kind::Own, _, Some(o)) => o.undo(back),
                _ if back => _ = self.state.undo(),
                _ => _ = self.state.redo(),
            }
            self.order.moved(kind, back);
        }
    }

    fn note_steps(&mut self) {
        let (objects, own) = (self.placing.as_ref().map_or(0, placing::Placing::steps), self.pieces.as_ref().map_or(0, pieces::OwnBlocks::steps));
        self.order.note([self.state.steps, objects, own]);
    }

    /// Undo and redo of one kind.
    fn can(&self, kind: undo::Kind) -> [bool; 2] {
        match kind {
            undo::Kind::Blocks => [self.state.can_undo(), self.state.can_redo()],
            undo::Kind::Objects => self.placing.as_ref().map_or([false; 2], placing::Placing::can),
            undo::Kind::Own => self.pieces.as_ref().map_or([false; 2], pieces::OwnBlocks::can),
        }
    }

    /// The group of the added tools that is in use.
    pub(crate) fn tab(&self) -> toolbox::Tab {
        use toolbox::Tab;
        if self.pieces_open() {
            Tab::Free
        } else if self.hides_cursor() {
            Tab::Objects
        } else if self.region_active() {
            Tab::Area
        } else {
            Tab::Blocks
        }
    }

    /// Opens a group and puts away what the others had in the hand; a click on the open one only does the latter.
    pub(crate) fn choose_tab(&mut self, t: toolbox::Tab) {
        use toolbox::Tab;
        if !self.args.objects.any() {
            return;
        }
        self.handle_action(UiAction::Own(pieces::Act::Open(false)));
        self.handle_action(UiAction::Objects(placing::Act::Open(false)));
        self.unmark(region_run::Mark::Off);
        (self.taking, self.test_mode, self.state.erase, self.state.skin_tool) = (false, false, false, false);
        // It would hold the cursor and whatever is in the hand where they are.
        self.freelook = false;
        self.sync_free_look();
        (self.state.area, self.state.copy_anchor, self.state.skin_target) = (None, None, None);
        match t {
            Tab::Blocks => {}
            Tab::Area => self.region_act(region_run::Act::Select),
            Tab::Objects => self.handle_action(UiAction::Objects(placing::Act::Open(true))),
            Tab::Free => {
                self.handle_action(UiAction::Own(pieces::Act::Open(true)));
                if self.packs.is_some() && self.state.toolbar.selected().is_some() {
                    self.take_chosen();
                }
            }
        }
    }

    /// Escape in the editor with our additions: one step from the tool in the hand over the open folder to the question
    /// whether to leave. `false`: there is nothing left to put away.
    fn step_back(&mut self) -> bool {
        if !self.args.objects.any() {
            return false;
        }
        if let Some(f) = self.ui_flags().filter(|f| f.objectives) {
            f.objectives = false;
            return true;
        }
        let st = &mut self.state;
        if st.skin_target.take().is_some() || st.area.take().is_some() || st.copy_anchor.take().is_some() {
            return true;
        }
        let tool = [&mut self.taking, &mut self.test_mode, &mut st.erase, &mut st.skin_tool, &mut self.freelook].into_iter().find(|on| **on);
        if tool.map(|on| *on = false).is_some() {
            self.sync_free_look();
            return true;
        }
        if self.underground {
            self.handle_action(UiAction::Underground);
            return true;
        }
        let folder = self.state.toolbar.depth > 0;
        if folder {
            self.state.toolbar.up();
        }
        folder
    }

    /// Alt held or the free-look toggle on.
    fn alt(&self) -> bool {
        self.mods.alt_key() || self.freelook
    }

    /// Looking and moving around end with Alt (or the bar's toggle).
    fn sync_free_look(&mut self) {
        if !self.alt() {
            self.held.drag.end();
        }
    }

    fn pointer(&self) -> (f64, f64) {
        self.mouse_px.map_or((0.0, 0.0), |p| (f64::from(p[0]), f64::from(p[1])))
    }

    fn clamp_target(&mut self) {
        let g = self.state.map.grid;
        self.cam.target.x = self.cam.target.x.clamp(0.0, g.size[0] as f32 * g.square_size);
        self.cam.target.z = self.cam.target.z.clamp(0.0, g.size[2] as f32 * g.square_size);
    }

    pub(crate) fn window_size(&self) -> (u32, u32) {
        self.gfx.as_ref().map_or(self.args.size, Gfx::size)
    }

    /// The pointer at the window border moves the view (the game's `CheckScrollAuto`); called once per frame.
    fn scroll_at_edges(&mut self, dt: f32) {
        let busy = self.drive.is_some() || self.replay.is_some() || self.painter.is_some() || self.held.drag.active();
        let pos = self.pointer_inside.then(|| self.pointer()).filter(|_| !busy);
        let size = self.window_size();
        let cell = self.state.map.grid.square_size;
        if self.edge_scroll.step(&mut self.cam, pos, size, cell, dt, self.state.simple.is_some()) {
            self.clamp_target();
            if !self.alt() {
                self.update_cursor_from_mouse();
            }
        }
    }

    /// One editor frame: script, scene sync, simulation, UI. With an own window it also presents;
    /// embedded, the host follows with [`App::draw`].
    pub fn frame(&mut self) -> Status {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        self.frame_times.push(dt);
        self.fps_frames += 1;
        if self.fps_since.elapsed() >= Duration::from_millis(500) {
            self.fps = self.fps_frames as f32 / self.fps_since.elapsed().as_secs_f32();
            self.fps_frames = 0;
            self.fps_since = Instant::now();
        }

        if self.quit_now {
            return Status::Exit;
        }
        if let Some(mut r) = self.script.take() {
            match r.step(self) {
                script::Step::Continue => self.script = Some(r),
                script::Step::Done(code) => {
                    self.exit_code = code;
                    self.film = None;
                    return Status::Exit;
                }
            }
        }

        if self.painter.is_some() {
            self.sync_painter_stage();
        } else if !self.painter_only {
            self.sync_scene();
        }
        // A complete map is loaded in FV once editing pauses, so F5 starts at once.
        let idle = self.state.changed_at.is_none_or(|t| t.elapsed() > Duration::from_millis(800));
        if !self.painter_only && self.drive.is_none() && idle && self.state.map.is_complete(&self.state.cat) {
            self.request_sim();
        }
        self.pump_sim(None);
        self.pump_shadows();
        if self.drive_requested
            && self.drive.is_none()
            && let Err(e) = self.try_start_drive()
        {
            self.state.status = e;
        }
        if let Some(d) = self.drive.as_mut() {
            d.advance_realtime();
        }
        self.scroll_at_edges(dt);
        self.cam.tick(dt);
        self.replay_frame(dt);
        self.placing_frame();
        self.pieces_frame();

        let actions = self.run_overlay();
        for a in actions {
            self.handle_action(a);
        }
        self.sync_pieces();
        self.sync_objects();
        self.sync_models();
        self.sync_portals();
        self.film_frame();
        if !self.gfx.as_ref().is_some_and(Gfx::has_window) {
            return Status::Running;
        }
        self.sync_media_fx();
        let cam = self.camera();
        let (dynamic, roles) = self.dynamic_objects();
        let shown = self.gfx.as_mut().is_some_and(|g| {
            g.scene.set_shadow_roles(Some(roles));
            g.render(&cam, &dynamic)
        });
        if shown {
            self.note_presented();
        }
        Status::Running
    }

    /// Replay mode: advances the playhead, keeps the free camera on the car and tells the panel which camera is shown.
    fn replay_frame(&mut self, dt: f32) {
        let aspect = self.view_aspect();
        let Some(rm) = self.replay.as_mut() else { return };
        rm.tick(dt);
        self.follow_car();
        let Some(rm) = self.replay.as_mut() else { return };
        let (eye, shown) = rm.clip_camera(aspect).unwrap_or_else(|| {
            let cam = self.cam.camera(aspect);
            let state = replay::ReplayMode::state_of(&cam, self.cam.fov_y_deg);
            (cam, state)
        });
        rm.shown_camera = Some(shown);
        rm.eye = Some(eye);
        if std::mem::take(&mut rm.want_quit) {
            rm.leave_or_ask(self.gfx.as_ref().is_some_and(|g| g.overlay.mt_asks()));
        }
        self.quit_now |= rm.leave == replay::Leave::Now;
        if rm.others.len() >= tmf_render::crowd::PLAIN_CARS
            && let (Some(g), Some(car)) = (self.gfx.as_mut(), self.car_model.as_ref())
        {
            g.load_coarse_cars(car);
        }
    }

    fn note_presented(&mut self) {
        if self.scene_ready()
            && let Some(t) = self.state.changed_at.take()
        {
            self.latencies.push(t.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// Embedded editor: draws the scene and the UI of the last [`App::frame`] into the host's target.
    pub fn draw(&mut self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        self.sync_media_fx();
        let cam = self.camera();
        let (dynamic, roles) = self.dynamic_objects();
        if let Some(g) = self.gfx.as_mut() {
            g.scene.set_shadow_roles(Some(roles));
            g.draw(enc, view, &cam, &dynamic);
            if let Some(f) = touch::post_draw() {
                g.draw_over(f, enc, view);
            }
            self.note_presented();
        }
    }

    /// Scripts and tests: a left click at window pixel (`x`, `y`) through the window-event path.
    pub fn click_px(&mut self, x: f64, y: f64) {
        use winit::dpi::PhysicalPosition;
        use winit::event::DeviceId;
        let device_id = DeviceId::dummy();
        self.on_window_event(&WindowEvent::CursorMoved { device_id, position: PhysicalPosition::new(x, y) });
        for state in [ElementState::Pressed, ElementState::Released] {
            self.on_window_event(&WindowEvent::MouseInput { device_id, state, button: MouseButton::Left });
        }
    }

    /// Scripts: pointer move to a window pixel (NaN = stay) and/or the left button pressed or released.
    pub fn pointer_px(&mut self, x: f64, y: f64, button: Option<bool>) {
        use winit::dpi::PhysicalPosition;
        use winit::event::DeviceId;
        let device_id = DeviceId::dummy();
        if x.is_finite() && y.is_finite() {
            self.on_window_event(&WindowEvent::CursorMoved { device_id, position: PhysicalPosition::new(x, y) });
        }
        if let Some(down) = button {
            let state = if down { ElementState::Pressed } else { ElementState::Released };
            self.on_window_event(&WindowEvent::MouseInput { device_id, state, button: MouseButton::Left });
        }
    }

    /// Scripts: the pointer moved onto the centre of cell `c` at its height (the cell's floor plane).
    pub fn pointer_to_cell(&mut self, c: [i32; 3]) -> Result<(), String> {
        let g = self.gfx.as_ref().ok_or("no window")?;
        let (w, h) = g.size();
        let cam = self.cam.camera(g.aspect());
        let v = cam.proj * cam.view * cell_center(&self.state, c).extend(1.0);
        let ndc = v.truncate() / v.w;
        self.simulate_pointer(f64::from((ndc.x + 1.0) * 0.5 * w as f32), f64::from((1.0 - ndc.y) * 0.5 * h as f32));
        Ok(())
    }

    /// Scripts and tests: Alt pressed or released through the window-event path.
    pub fn simulate_alt(&mut self, down: bool) {
        use winit::event::Modifiers;
        let m = if down { Modifiers::from(ModifiersState::ALT) } else { Modifiers::default() };
        self.on_window_event(&WindowEvent::ModifiersChanged(m));
    }

    /// Scripts and tests: the pointer moved to window pixel (`x`, `y`) through the window-event path.
    pub fn simulate_pointer(&mut self, x: f64, y: f64) {
        use winit::dpi::PhysicalPosition;
        use winit::event::DeviceId;
        self.on_window_event(&WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position: PhysicalPosition::new(x, y) });
    }

    /// Scripts and tests: wheel turned by `lines` notches.
    pub fn simulate_wheel(&mut self, lines: f32) {
        use winit::event::{DeviceId, TouchPhase};
        self.on_window_event(&WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::LineDelta(0.0, lines),
            phase: TouchPhase::Moved,
        });
    }

    /// Scripts and tests: a mouse button pressed or released at the pointer.
    pub fn simulate_button(&mut self, button: MouseButton, down: bool) {
        use winit::event::DeviceId;
        let state = if down { ElementState::Pressed } else { ElementState::Released };
        self.on_window_event(&WindowEvent::MouseInput { device_id: DeviceId::dummy(), state, button });
    }

    /// Scripts and tests: Alt and the right (`look`) or left button held while the pointer moves by (`dx`, `dy`)
    /// window pixels from where it is.
    pub fn simulate_alt_drag(&mut self, dx: f64, dy: f64, look: bool) {
        let (x, y) = self.mouse_px.map_or((400.0, 200.0), |p| (f64::from(p[0]), f64::from(p[1])));
        let button = if look { MouseButton::Right } else { MouseButton::Left };
        self.simulate_pointer(x, y);
        self.simulate_alt(true);
        self.simulate_button(button, true);
        self.simulate_pointer(x + dx, y + dy);
        self.simulate_button(button, false);
        self.simulate_alt(false);
    }

    fn render_options(&self) -> gfx::RenderOptions {
        gfx::RenderOptions { msaa: self.args.msaa, anisotropy: self.args.anisotropy, quality: self.args.quality, post_fx: self.args.post_fx, improved: self.args.improved }
    }

    /// Own window (standalone editor).
    pub fn attach_window(&mut self, window: Arc<Window>) -> Result<(), String> {
        let g = Gfx::new(window, self.args.vsync, self.render_options(), &self.state.map.grid)?;
        println!("GPU: {}", g.adapter_info);
        self.attach(g);
        Ok(())
    }

    /// Embedded: renders on the host's device into targets of `format` and `size` (window pixels).
    pub fn attach_gpu(
        &mut self,
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        adapter: Option<&wgpu::Adapter>,
    ) {
        let g = Gfx::external(device, queue, format, size, self.render_options(), adapter, &self.state.map.grid);
        self.attach(g);
    }

    /// The renderer, once a window or a GPU is attached.
    pub fn renderer(&mut self) -> Option<&mut tmf_render::SceneRenderer> {
        self.gfx.as_mut().map(|g| &mut g.scene)
    }

    fn attach(&mut self, mut g: Gfx) {
        g.overlay.set_icons(std::mem::take(&mut self.icons));
        g.overlay.set_layout(self.layout.take());
        if let Some(p) = &self.packs {
            g.overlay.set_interface_source(p.clone(), self.args.lang.clone());
        }
        let mo = self.packs.as_deref().and_then(|p| {
            tmf_paths::resolve_ci(&tmf_paths::game_dir_of(p), &format!("GameData/Translations/{0}/{0}.mo", self.args.lang))
        });
        if let Some(mut c) = mo.and_then(|p| tmf_menu::scene::Catalog::load(&p)) {
            // A new track is named with the game's text (`|Challenge|Unnamed`, de: "Unbenannt").
            if self.args.new_env.is_some() && self.state.map.challenge.name == "Unnamed" {
                self.state.map.challenge.name = c.tr("|Challenge|Unnamed").to_string();
            }
            panel::add_texts(&mut c, &self.args.lang);
            g.overlay.set_catalog(c);
        }
        // The puzzle editor opens with its help window over it (reference 51); whether the game shows it on every
        // opening or only the first is not known.
        if self.state.puzzle.is_some() && self.painter.is_none() {
            g.overlay.view.dialog = Some(dialogs::Kind::Help);
        }
        self.gfx = Some(g);
    }

    /// UI-only switches of the overlay (panels, camera pad), for scripts.
    pub(crate) fn ui_flags(&mut self) -> Option<&mut ui::ViewFlags> {
        self.gfx.as_mut().map(|g| &mut g.overlay.view)
    }

    /// Leaving now would lose something of the track.
    pub fn unsaved(&self) -> bool {
        let objects = self.placing.as_ref().is_some_and(placing::Placing::unsaved);
        let changed = self.state.revision != self.clean_revision || self.state.details() != self.clean_details;
        !self.args.solo_puzzle && !self.painter_only && self.replay.is_none() && (changed || objects)
    }

    /// The window is about to close; `true`: not yet, the player is asked first. Asked already, it closes.
    pub fn holds_close(&mut self) -> bool {
        if self.replay.is_some() {
            // Nothing half written stays, whatever the answer.
            self.abort_video();
            let asks = self.gfx.as_ref().is_some_and(|g| g.overlay.mt_asks());
            return self.replay.as_mut().is_some_and(|rm| {
                let asked = rm.leave == replay::Leave::Asked;
                rm.leave_or_ask(asks && !asked);
                rm.leave == replay::Leave::Asked
            });
        }
        // Without the game's interface there is no question.
        let asks = self.gfx.as_ref().is_some_and(|g| g.overlay.orig.is_some() && g.overlay.view.dialog != Some(dialogs::Kind::Quit));
        if !asks || !self.unsaved() {
            return false;
        }
        self.end_drive();
        if let Some(f) = self.ui_flags() {
            (f.dialog, f.save_as) = (Some(dialogs::Kind::Quit), false);
        }
        true
    }

    pub fn has_gpu(&self) -> bool {
        self.gfx.is_some()
    }

    pub fn window(&self) -> Option<&Window> {
        self.gfx.as_ref().and_then(Gfx::window)
    }

    /// Feeds a window event of the editor's window (pointer in its pixels).
    pub fn on_window_event(&mut self, event: &WindowEvent) -> Status {
        // Posted mouse messages make Windows send WM_MOUSELEAVE after each one (the real cursor is elsewhere);
        // the input checks (`TMF_EVENT_LOG`) set this to keep the posted pointer in the window.
        if matches!(event, WindowEvent::CursorLeft { .. }) && ignore_leave() {
            return Status::Running;
        }
        let ui_took = self.gfx.as_mut().is_some_and(|g| g.overlay.on_event(event));
        if event_log() && !matches!(event, WindowEvent::RedrawRequested) {
            println!("event {event:?} -> ui_took {ui_took}");
        }
        if self.film.is_some() && !matches!(event, WindowEvent::CloseRequested | WindowEvent::Resized(_) | WindowEvent::ModifiersChanged(_)) {
            // Nothing may move the camera; Escape ends it (the original looks for a pressed key at each analysis of the original executable).
            if let WindowEvent::KeyboardInput { event, .. } = event
                && event.state == ElementState::Pressed
                && event.physical_key == PhysicalKey::Code(KeyCode::Escape)
            {
                self.abort_video();
            }
            return Status::Running;
        }
        if self.pieces_event(event, ui_took) || self.placing_event(event, ui_took) || self.region_event(event, ui_took) {
            return Status::Running;
        }
        match event {
            WindowEvent::CloseRequested => {
                if self.replay.is_some() && self.holds_close() {
                    return Status::Running;
                }
                self.film = None;
                return Status::Exit;
            }
            WindowEvent::Resized(s) => {
                if let Some(g) = self.gfx.as_mut() {
                    g.resize(s.width, s.height);
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                self.select_mode &= self.mods.control_key();
                self.sync_free_look();
            }
            WindowEvent::KeyboardInput { .. } if ui_took || self.painter.is_some() => {}
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.key_input(code, &event.logical_key, event.state == ElementState::Pressed, event.repeat);
                }
            }
            WindowEvent::CursorLeft { .. } => self.pointer_inside = false,
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer_inside = true;
                if self.drive.is_none() && self.painter.is_none() {
                    self.sync_free_look();
                    let size = self.window_size();
                    if self.held.drag.moved(&mut self.cam, (position.x, position.y), size) {
                        self.clamp_target();
                    }
                }
                self.mouse_px = Some([position.x as f32, position.y as f32]);
                if !self.alt() && self.painter.is_none() {
                    self.update_cursor_from_mouse();
                    if self.state.area.is_some() {
                        let c = self.state.cursor.cell;
                        self.state.drag_area_to(c);
                    }
                }
            }
            // Releases come first: a release swallowed by the press handling below left the old paint mode on, which
            // kept placing blocks on every mouse move.
            WindowEvent::MouseInput { state: ElementState::Released, button, .. } => match button {
                MouseButton::Left => {
                    self.held.drag.end_grab();
                    if self.state.area.is_some()
                        && let Err(e) = self.state.finish_area()
                    {
                        self.state.status = e;
                    }
                }
                MouseButton::Right => self.held.drag.end_look(),
                _ => {}
            },
            WindowEvent::Focused(false) => self.state.area = None,
            WindowEvent::MouseInput { state, button, .. } if !ui_took && self.drive.is_none() && self.painter.is_none() => {
                let pressed = *state == ElementState::Pressed;
                let alt = self.alt();
                match button {
                    MouseButton::Left if alt && self.replay.is_none() => {
                        if pressed {
                            let p = self.pointer();
                            self.held.drag.begin_grab(p);
                        } else {
                            self.held.drag.end_grab();
                        }
                    }
                    MouseButton::Right if alt && self.replay.is_none() => {
                        if pressed {
                            let p = self.pointer();
                            self.held.drag.begin_look(&self.cam, p);
                        } else {
                            self.held.drag.end_look();
                        }
                    }
                    MouseButton::Left if pressed && !alt && self.replay.is_none() => {
                        self.update_cursor_from_mouse();
                        if self.test_mode {
                            // The race starts here (analysis of the original executable takes the cursor as the start).
                            self.test_mode = false;
                            self.sync_pieces();
                            self.sync_objects();
                            if let Err(e) = self.test_drive(Some(self.cursor_spot())) {
                                self.state.status = e;
                            }
                            return Status::Running;
                        }
                        if self.picks() {
                            self.taking = false;
                            // Select mode: the click takes the block under the cursor and its direction
                            // (`GetCurrentPickableBlock`, the editor interface's selection from a block info).
                            if let Err(e) = self.state.pipette() {
                                self.state.status = e;
                            }
                            return Status::Running;
                        }
                        // Free-mode input handling: roads, rectangle blocks and terrain are dragged, everything else
                        // is placed once per click.
                        let r = if self.state.drag_kind().is_some() {
                            self.state.begin_area()
                        } else {
                            self.state.apply()
                        };
                        if let Err(e) = r {
                            self.refused_click();
                            self.state.status = e;
                        }
                    }
                    MouseButton::Right if pressed && !alt && self.replay.is_none() => self.state.rotate(1),
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } if !ui_took && self.drive.is_none() && self.painter.is_none() => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 60.0,
                };
                // As in the game's help: the wheel raises and lowers the cursor, with Alt held it zooms.
                for _ in 0..(lines.abs().round() as u32).max(u32::from(lines != 0.0)) {
                    if self.alt() {
                        self.cam.zoom_step(lines > 0.0);
                    } else if self.replay.is_none() {
                        self.state.move_cursor(0, if lines > 0.0 { 1 } else { -1 }, 0);
                        self.plane_y = self.state.cursor.cell[1];
                    }
                }
            }
            WindowEvent::RedrawRequested => return self.frame(),
            _ => {}
        }
        Status::Running
    }

    fn own_shown(&self) -> Option<toolbox::Shown> {
        let shown = self.args.objects.any() && self.drive.is_none() && self.replay.is_none() && self.painter.is_none();
        let p = self.placing.as_ref().filter(|_| shown)?;
        let offered = [true, true, p.offered(), self.pieces.as_ref().is_some_and(pieces::OwnBlocks::can_edit)];
        Some(toolbox::Shown { tab: self.tab(), offered, taking: self.taking })
    }

    pub fn run_overlay(&mut self) -> Vec<UiAction> {
        self.note_steps();
        script::clear_spots();
        let s = &self.view.stats;
        let mut preview = format!("{} objects, compose {:.1} ms (upload {:.0} ms)", s.objects, s.compose_ms, s.upload_ms);
        if let Some(l) = self.latencies.last() {
            preview += &format!(", edit->frame {l:.0} ms");
        }
        if self.meshes.pending() > 0 {
            preview += &format!(" | block meshes: {} cached, {} loading", self.meshes.len(), self.meshes.pending());
        }
        if self.previewer.pending.is_some() {
            preview += " | test drive: FV loading";
        } else if self.sim.as_ref().is_some_and(|s| s.0 == self.state.revision) {
            preview += " | test drive ready";
        }
        if let Some(e) = &self.sim_error {
            preview += &format!(" | {e}");
        }
        let medals = self.drive_medals();
        let drive = self.drive.as_ref().map(|d| {
            d.hud(&state::display_name(&self.state.map.challenge.name), medals)
        });
        let hud = HudInfo {
            underground: self.underground,
            test_mode: self.test_mode,
            freelook: self.freelook,
            fps: self.fps,
            preview: &preview,
            drive,
            helpers: self.show_grid,
            undo: self.args.objects.any().then(|| [true, false].map(|back| self.order.next(back, |k| self.can(k)[usize::from(!back)]).is_some())),
            labels: self.object_labels(),
            region: self.region_shown(),
            own: self.own_shown(),
        };
        let actions = match self.gfx.as_mut() {
            Some(g) => g.overlay.frame(&self.state, &hud, self.replay.as_mut(), self.painter.as_mut(), self.placing.as_mut(), self.pieces.as_mut()),
            None => Vec::new(),
        };
        if gfx::CAR_SKIN_PREVIEW
            && let (Some(pm), Some(g)) = (self.painter.as_mut(), self.gfx.as_mut())
            && let Some(skin) = pm.preview()
        {
            g.set_car_skin(&skin);
        }
        actions
    }

    /// Renders one frame offscreen (UI included) and saves it as PNG.
    pub fn screenshot(&mut self, path: &std::path::Path) -> Result<(), String> {
        // egui sizes new panels in a first pass.
        let _ = self.run_overlay();
        let _ = self.run_overlay();
        self.sync_media_fx();
        let cam = self.camera();
        let (dynamic, roles) = self.dynamic_objects();
        let g = self.gfx.as_mut().ok_or("no window")?;
        g.scene.set_shadow_roles(Some(roles));
        g.scene.wait_for_textures(Duration::from_secs(60));
        // Twice: the first frame uploads what the wait finished.
        let _ = g.capture(&cam, &dynamic)?;
        let shot = g.capture(&cam, &dynamic)?;
        if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let jpeg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"));
        let rgba = image::RgbaImage::from_raw(shot.width, shot.height, shot.rgba).ok_or("bad screenshot size")?;
        let saved = if jpeg {
            // Story pictures: JPEG, at most 1280 px wide.
            let mut rgb = image::DynamicImage::ImageRgba8(rgba).to_rgb8();
            if rgb.width() > 1280 {
                rgb = image::imageops::resize(&rgb, 1280, rgb.height() * 1280 / rgb.width(), image::imageops::FilterType::Lanczos3);
            }
            rgb.save_with_format(path, image::ImageFormat::Jpeg)
        } else {
            rgba.save(path)
        };
        saved.map_err(|e| format!("{}: {e}", state::log_path(path)))
    }
}

/// Hides the instances inside the cells of helper blocks that only exist for the simulation (the preview start line).
/// Additive tints of the cursor box for a cursor colour: faces with the colour itself, lines with five times it
/// (the cursor colour update). The game adds in gamma space, our target blends linearly; the tint is chosen
/// so that the sum over the Stadium grass of the reference picture (46, 66, 30) comes out as in the game.
fn cursor_tints(c: [f32; 3]) -> ([f32; 4], [f32; 4]) {
    const GRASS: [f32; 3] = [46.0 / 255.0, 66.0 / 255.0, 30.0 / 255.0];
    let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let srgb = |v: f32| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let add = |k: f32| {
        let mut t = [1.0; 4];
        for i in 0..3 {
            t[i] = srgb(lin((GRASS[i] + c[i] * k).min(1.0)) - lin(GRASS[i])).clamp(0.0, 1.0);
        }
        t
    };
    (add(1.0), add(5.0))
}

fn hide_cells(scene: &mut tmf_scene::RenderScene, cells: &[[i32; 3]], g: &tmf_editor::catalog::Grid) {
    for inst in &mut scene.instances {
        let [x, y, z] = [inst.transform[3][0], inst.transform[3][1], inst.transform[3][2]];
        if cells.iter().any(|c| {
            let (x0, z0) = (c[0] as f32 * g.square_size, c[2] as f32 * g.square_size);
            let y0 = c[1] as f32 * g.square_height;
            (x0 - 0.5..=x0 + g.square_size + 0.5).contains(&x)
                && (z0 - 0.5..=z0 + g.square_size + 0.5).contains(&z)
                && (y0 - 1.0..=y0 + g.square_height * 2.0).contains(&y)
        }) {
            inst.visible = false;
        }
    }
}

/// The camera of the start parameters ([`EditorState::start_view`]); it turns around the middle of the start cell,
/// half a cell above its floor.
pub fn start_camera(s: &EditorState) -> OrbitCamera {
    let v = s.start_view();
    let g = s.map.grid;
    let pivot = Vec3::new((v.cell[0] as f32 + 0.5) * g.square_size, (v.cell[1] as f32 + 0.5) * g.square_height, (v.cell[2] as f32 + 0.5) * g.square_size);
    let mut c = OrbitCamera::start(pivot, v.h_angle, v.v_angle, v.distance);
    if s.map.challenge.open_ground() {
        c.dist_max *= (g.size[0].max(g.size[2]) as f32 / 32.0).max(1.0);
    }
    c
}

pub fn cell_center(s: &EditorState, c: [i32; 3]) -> Vec3 {
    let g = s.map.grid;
    Vec3::new((c[0] as f32 + 0.5) * g.square_size, c[1] as f32 * g.square_height + view::GROUND_LIFT, (c[2] as f32 + 0.5) * g.square_size)
}

#[cfg(test)]
mod input_tests {
    use super::*;

    #[test]
    #[ignore = "needs the game packs"]
    fn a_release_always_ends_the_drag_and_moves_never_place() {
        let mut app = App::new(Args::default()).unwrap();
        app.state.toolbar.select_name("StadiumDirt");
        app.state.cursor.cell = [10, 9, 10];
        app.simulate_button(MouseButton::Left, true);
        let before = app.state.map.blocks().len();
        app.simulate_button(MouseButton::Left, false);
        // Terrain is painted when the button is let go.
        let n = app.state.map.blocks().len();
        assert_eq!(n, before + 1);
        for x in 0..5 {
            app.state.cursor.cell = [12 + x, 9, 10];
            app.simulate_pointer(100.0 + 40.0 * f64::from(x), 300.0);
        }
        assert_eq!(app.state.map.blocks().len(), n, "no placing without a click");
        app.state.area = Some(state::AreaDrag { rect: false, start: [5, 9, 5], end: [5, 9, 5] });
        app.simulate_button(MouseButton::Left, false);
        assert!(app.state.area.is_none(), "the release reaches the drag");
    }

    #[test]
    #[ignore = "needs the game packs"]
    fn leaving_asks_about_everything_that_would_be_lost() {
        let mut app = App::new(Args::default()).unwrap();
        assert!(!app.unsaved());
        app.handle_action(UiAction::SetComments("fast".into()));
        assert!(app.unsaved());
        app.handle_action(UiAction::SetComments(String::new()));
        assert!(!app.unsaved());
        app.state.set_author_time(7390);
        assert!(app.unsaved(), "the author time of a validation");
        assert!(!app.holds_close(), "without a window nobody can answer");
    }

    /// A German keyboard: Z is where the game's Y is.
    #[test]
    #[ignore = "needs the game packs"]
    fn undo_goes_by_the_letter_on_the_key() {
        let mut app = App::new(Args::default()).unwrap();
        app.state.toolbar.select_name("StadiumPlatformRoad");
        app.state.set_cursor([10, 2, 10]);
        let n = app.state.map.blocks().len();
        app.state.place().unwrap();
        app.on_window_event(&WindowEvent::ModifiersChanged(ModifiersState::CONTROL.into()));
        app.key_input(KeyCode::KeyY, &winit::keyboard::Key::Character("z".into()), true, false);
        assert_eq!(app.state.map.blocks().len(), n, "undo");
        app.key_input(KeyCode::KeyZ, &winit::keyboard::Key::Character("y".into()), true, false);
        assert_eq!(app.state.map.blocks().len(), n + 1, "redo");
    }

    /// Own blocks from the first click to the file and back, with the keys of the window; the original's editors keep them.
    #[test]
    #[ignore = "needs the game packs"]
    fn own_blocks_go_into_the_track_and_come_back() {
        use pieces::{Act, Entry};
        let tap = |app: &mut App, code: KeyCode, ctrl: bool| {
            app.on_window_event(&WindowEvent::ModifiersChanged(if ctrl { ModifiersState::CONTROL.into() } else { Default::default() }));
            app.on_key(code, true, false);
            app.on_key(code, false, false);
        };
        let mut plain = App::new(Args::default()).unwrap();
        assert!(plain.pieces.is_none());
        plain.pieces_act(Act::Open(true));
        assert!(!plain.pieces_open());

        let mut app = App::new(Args { objects: placing::Tools::ALL, ..Args::default() }).unwrap();
        let before = app.state.file_bytes().unwrap();
        app.pieces_act(Act::Open(true));
        assert!(app.pieces_open() && app.hides_cursor());
        let [(name, ramp), ..] = script_pieces::examples();
        let file = tmf_track3d::pieces::ModelFile::new(name, tmf_track3d::glb_write::write(&ramp).unwrap()).unwrap();
        let ready = tmf_track3d::pieces::folder::Ready::of(Arc::new(file)).unwrap();
        let id = ready.shape.file.id;
        let o = app.pieces.as_mut().unwrap();
        o.entries.insert(0, Entry { name: name.into(), path: None, ready });
        o.pick(id);
        o.place(tmf_track3d::pieces::Pose { position: glam::Vec3::new(500.5, 9.0, 480.25), ..Default::default() });
        app.frame();
        let with = app.state.file_bytes().unwrap();
        assert!(with != before && tmf_editor::pieces_chunk::read(&with).unwrap().is_some());
        let text = tmf_editor::mode_chunk::read(&with).unwrap().unwrap();
        assert!(text.contains("blocks own"), "{text}");
        assert!(String::from_utf8_lossy(&with).contains(r#"blocks="own""#));
        tap(&mut app, KeyCode::KeyZ, true);
        app.frame();
        // The cost in the header may be known only now, so not every byte is compared.
        let back = app.state.file_bytes().unwrap();
        assert_eq!(tmf_editor::pieces_chunk::read(&back).unwrap(), None);
        assert_eq!(tmf_editor::mode_chunk::read(&back).unwrap(), tmf_editor::mode_chunk::read(&before).unwrap());
        assert!(!String::from_utf8_lossy(&back).contains("<opentmf"));
        tap(&mut app, KeyCode::KeyY, true);
        app.frame();
        assert_eq!(tmf_editor::pieces_chunk::read(&app.state.file_bytes().unwrap()).unwrap(), tmf_editor::pieces_chunk::read(&with).unwrap());

        let path = std::env::temp_dir().join(format!("own-{}.Challenge.Gbx", std::process::id()));
        std::fs::write(&path, &with).unwrap();
        for objects in [placing::Tools::default(), placing::Tools::ALL] {
            let offered = objects.any();
            let mut again = App::new(Args { objects, open: Some(path.clone()), ..Args::default() }).unwrap();
            again.frame();
            let o = again.pieces.as_ref().unwrap();
            assert_eq!((o.pieces.list.len(), o.can_edit()), (1, offered));
            assert_eq!(tmf_editor::pieces_chunk::read(&again.state.file_bytes().unwrap()).unwrap(), tmf_editor::pieces_chunk::read(&with).unwrap());
        }
        let _ = std::fs::remove_file(path);
    }

    /// The free tools keep the bar of the game's blocks, and nothing of them stays behind when they are left.
    #[test]
    #[ignore = "needs the game packs"]
    fn free_is_a_switch_beside_the_bar() {
        use pieces::Act;
        use toolbox::Tab;
        let tap = |app: &mut App, code: KeyCode| {
            app.on_key(code, true, false);
            app.on_key(code, false, false);
        };
        let mut app = App::new(Args { objects: placing::Tools::ALL, ..Args::default() }).unwrap();
        app.choose_tab(Tab::Free);
        assert!(app.pieces_open() && !app.pieces.as_ref().unwrap().listed);
        app.handle_action(UiAction::Entry(app.state.toolbar.entries()[1]));
        assert!(app.pieces_open() && app.state.toolbar.depth == 1, "a folder of the game opens");
        app.handle_action(UiAction::FolderUp);
        assert!(app.pieces_open() && app.state.toolbar.depth == 0);
        // The ground has no shape: told, not placed.
        let ground = app.state.cat.blocks.values().find(|b| b.is_terrain()).unwrap().name.clone();
        app.state.toolbar.select_name(&ground);
        app.take_chosen();
        assert!(app.pieces.as_ref().unwrap().notice.is_some() && app.pieces.as_ref().unwrap().held.is_none());
        while app.state.toolbar.depth > 0 {
            app.state.toolbar.up();
        }
        let n = app.state.toolbar.categories.len();
        app.extra_folder(n + 1);
        assert!(app.pieces.as_ref().unwrap().listed);
        tap(&mut app, KeyCode::Escape);
        assert!(app.pieces_open() && !app.pieces.as_ref().unwrap().listed, "first out of the folder");
        // Looking around holds the cursor where it is.
        app.handle_action(UiAction::Freelook);
        assert!(app.alt());
        app.choose_tab(Tab::Blocks);
        assert!(!app.alt() && !app.hides_cursor() && app.tab() == Tab::Blocks);
        app.handle_action(UiAction::Own(Act::List(true)));
        assert!(app.pieces_open() && app.pieces.as_ref().unwrap().listed);
        app.extra_folder(n);
        assert!(app.tab() == Tab::Objects && !app.pieces_open());
    }

    /// The area tool by mouse and keys, as the window sends them; another track starts with the bans on.
    #[test]
    #[ignore = "needs the game packs"]
    fn an_area_by_mouse_and_keys() {
        use region_run::Mark;
        let ctrl = |app: &mut App, on: bool| app.on_window_event(&WindowEvent::ModifiersChanged(if on { ModifiersState::CONTROL.into() } else { Default::default() }));
        let tap = |app: &mut App, code: KeyCode| {
            app.on_key(code, true, false);
            app.on_key(code, false, false);
        };
        let mut plain = App::new(Args::default()).unwrap();
        plain.state.cursor.cell = [10, 9, 10];
        tap(&mut plain, KeyCode::KeyF);
        tap(&mut plain, KeyCode::KeyB);
        assert!(!plain.state.free_build && plain.region.mark == Mark::Off, "nothing of it without our additions");

        let mut app = App::new(Args { objects: placing::Tools::ALL, ..Args::default() }).unwrap();
        app.state.toolbar.select_name("StadiumPlatformRoad");
        let n = app.state.map.blocks().len();
        tap(&mut app, KeyCode::KeyB);
        assert_eq!(app.region.mark, Mark::First);
        // A drag.
        app.state.cursor.cell = [10, 2, 10];
        app.simulate_button(MouseButton::Left, true);
        app.state.cursor.cell = [12, 2, 11];
        app.simulate_button(MouseButton::Left, false);
        let r = region::Cells { lo: [10, 2, 10], hi: [12, 2, 11] };
        assert_eq!(app.region.mark, Mark::Done(r));
        assert_eq!(app.state.map.blocks().len(), n, "marking places nothing");
        tap(&mut app, KeyCode::KeyL);
        assert_eq!(app.state.map.blocks().len(), n + 6);
        // Another block out of the bar, by number and by click; the area stays.
        let chosen = app.state.toolbar.selected().map(str::to_string);
        let blocks: Vec<usize> = (0..app.state.toolbar.entries().len().min(9)).collect();
        let digits = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7, KeyCode::Digit8, KeyCode::Digit9];
        let mut other = false;
        for i in blocks {
            tap(&mut app, digits[i]);
            other |= app.state.toolbar.selected().map(str::to_string) != chosen;
            assert_eq!(app.region.mark, Mark::Done(r), "digit {}", i + 1);
        }
        assert!(other, "the digits choose");
        let entry = app.state.toolbar.entries()[0];
        app.handle_action(UiAction::Entry(entry));
        assert_eq!(app.region.mark, Mark::Done(r));
        app.state.toolbar.select_name("StadiumPlatformRoad");
        ctrl(&mut app, true);
        tap(&mut app, KeyCode::KeyX);
        assert_eq!(app.state.map.blocks().len(), n);
        assert!(!app.state.erase, "cutting is not the eraser");
        tap(&mut app, KeyCode::KeyV);
        ctrl(&mut app, false);
        // Half over the border: the part inside is set, the copy stays at the cursor.
        app.state.cursor.cell = [30, 2, 20];
        app.simulate_button(MouseButton::Left, true);
        app.simulate_button(MouseButton::Left, false);
        assert_eq!(app.state.map.blocks().len(), n + 4);
        assert!(app.region.pasting && app.region.note.is_some());
        app.state.undo();
        app.state.cursor.cell = [20, 2, 20];
        app.simulate_button(MouseButton::Left, true);
        app.simulate_button(MouseButton::Left, false);
        assert_eq!(app.state.map.blocks().len(), n + 6);
        tap(&mut app, KeyCode::Escape);
        // Two clicks with the space key.
        tap(&mut app, KeyCode::Space);
        app.state.cursor.cell = [22, 2, 21];
        tap(&mut app, KeyCode::Space);
        tap(&mut app, KeyCode::Delete);
        assert_eq!(app.state.map.blocks().len(), n);
        tap(&mut app, KeyCode::KeyU);
        assert_eq!(app.state.map.blocks().len(), n + 6, "undo as ever");
        // Too many at once wait for a second press.
        app.region.mark = Mark::Done(region::Cells { lo: [0, 3, 0], hi: [31, 7, 31] });
        tap(&mut app, KeyCode::KeyL);
        assert_eq!(app.state.map.blocks().len(), n + 6);
        tap(&mut app, KeyCode::KeyL);
        assert!(app.state.map.blocks().len() > n + 500);
        // One step at a time: another area, no area, the open folder, the question.
        tap(&mut app, KeyCode::Escape);
        assert_eq!(app.region.mark, Mark::First);
        tap(&mut app, KeyCode::Escape);
        assert_eq!(app.region.mark, Mark::Off);
        tap(&mut app, KeyCode::KeyX);
        assert!(app.state.erase);
        tap(&mut app, KeyCode::Escape);
        assert!(!app.state.erase);
        // Undo takes back the last change, whoever made it.
        let n = app.state.map.blocks().len();
        app.choose_tab(toolbox::Tab::Objects);
        assert!(app.region.mark == Mark::Off && app.tab() == toolbox::Tab::Objects);
        app.handle_action(UiAction::Objects(placing::Act::Collide(true)));
        app.choose_tab(toolbox::Tab::Blocks);
        app.note_steps();
        let collides = |app: &App| app.placing.as_ref().unwrap().collides();
        assert!(collides(&app));
        app.undo_step(true);
        assert!(!collides(&app) && app.state.map.blocks().len() == n);
        app.undo_step(true);
        assert!(app.state.map.blocks().len() < n);
        app.undo_step(false);
        app.undo_step(false);
        assert!(collides(&app) && app.state.map.blocks().len() == n);
        tap(&mut app, KeyCode::KeyX);
        assert!(app.state.erase, "the eraser's key without an area");
        tap(&mut app, KeyCode::KeyF);
        assert!(app.state.free_build);
        let other = app.new_track("Other");
        app.replace_state(other);
        assert!(!app.state.free_build && app.region.mark == Mark::Off);
    }
}

#[cfg(test)]
mod shadow_tests {
    use super::*;
    use tmf_scene::{Instance, Material, Mesh, RenderLayer, RenderScene};

    fn instance_at(x: f32, y: f32, z: f32) -> Instance {
        let mut m = glam::Mat4::from_translation(Vec3::new(x, y, z)).to_cols_array_2d();
        m[3][3] = 1.0;
        Instance { mesh: 0, material: 0, transform: m, layer: RenderLayer::World, visible: true, lod_level: 0, lod_far_distance: 0.0 }
    }

    #[test]
    fn helper_cells_are_hidden_for_the_shadow_scene() {
        let grid = tmf_editor::catalog::Grid::for_environment("Stadium");
        let mut scene = RenderScene {
            map_name: String::new(),
            meshes: vec![Mesh::default()],
            materials: vec![Material::default()],
            instances: vec![instance_at(48.0, 8.0, 16.0), instance_at(200.0, 8.0, 16.0)],
        };
        hide_cells(&mut scene, &[[1, 1, 0]], &grid);
        assert!(!scene.instances[0].visible);
        assert!(scene.instances[1].visible);
    }
}

/// The game saves the base map with the cost of its terrain; the blocks are added on top (`costcount`).
fn cost_table(packs: &std::path::Path, env: &str, cat: &Arc<BlockCatalog>) -> Option<costcount::CostTable> {
    let base = state::base_map_path(&tmf_paths::game_dir_of(packs), env)?;
    let ch = tmf_editor::Challenge::parse(&tmf_editor::challenge::challenge_bytes(&std::fs::read(base).ok()?).ok()?).ok()?;
    let base_cost = ch.info.cost;
    let set = tmf_pak::PackSet::open(packs).ok()?;
    let mut t = costcount::CostTable::new(set, cat.clone(), 0);
    let blocks = t.cost(&tmf_editor::Map::from_challenge(ch));
    Some(costcount::CostTable::new(tmf_pak::PackSet::open(packs).ok()?, cat.clone(), base_cost.saturating_sub(blocks)))
}

/// `TMF_EVENT_LOG=1` prints every window event the editor receives (checks of the real input path).
fn event_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TMF_EVENT_LOG").is_some())
}

fn ignore_leave() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TMF_IGNORE_CURSOR_LEAVE").is_some())
}
