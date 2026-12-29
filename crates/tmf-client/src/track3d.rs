//! Races on 3D models (`tmf-track3d`). The workshop chooses one with [`choose`] and then loads the carrier track.
//!
//! `TMF_EXPERIMENT=track3d`: started without a track, the client drives on `TMF_TRACK3D=<file.glb>`, without it on the
//! built-in circuit. `--split 2..4` starts it in split screen; from the menu the carrier track (A01-Race) leads to the
//! model, also from the split-screen page.
//!
//! The physics only opens the game's files, so a stock track carries the run: it gives sky, light and car, its blocks
//! are replaced by the model. Such a run has no track file for the rest of the client, hence no records, medals,
//! replays or statistics; best time and own ghost are kept by `kart_time`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::SystemTime;

use tmf_render::{MaterialDesc, TextureError, TextureImage, TextureSource};
use tmf_rules::match_rules::TrackInfo;
use tmf_track3d::model::Alpha;
use tmf_track3d::{Settings, Track, Visual};

use crate::args::Args;
use crate::session::Loaded;

const CARRIER: &str = "GameData/Tracks/Campaigns/Nations/White/A01-Race.Challenge.Gbx";

static CARRIER_FILE: OnceLock<PathBuf> = OnceLock::new();
/// The track loaded last, for its textures and for the simulations of the other players.
static LOADED: Mutex<Option<(Source, Arc<Track>)>> = Mutex::new(None);
/// Laps the match wants instead of the model's own.
static LAPS: Mutex<Option<u32>> = Mutex::new(None);
/// What the carrier track stands for in the current load or race; `None`: for itself.
static CHOSEN: Mutex<Option<Choice>> = Mutex::new(None);
/// The same for the next load.
static NEXT: Mutex<Option<Choice>> = Mutex::new(None);
/// The experiment is on by its environment variable: the carrier always leads to a model.
static ALWAYS: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
pub enum Choice {
    /// The built-in circuit.
    Circuit,
    File(PathBuf),
    /// Out of the workshop, not saved; its start is where the test drive begins.
    Draft(Arc<Track>),
}

/// What a loaded track was made of: file, laps, and when model and settings were written.
type Source = (Option<PathBuf>, Option<u32>, [Option<SystemTime>; 2]);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn by_environment() -> Choice {
    std::env::var_os("TMF_TRACK3D").filter(|v| !v.is_empty()).map_or(Choice::Circuit, |v| Choice::File(v.into()))
}

/// The next load of the returned track leads to `choice`; `None`: the game's files are missing.
pub fn choose(choice: Choice) -> Option<PathBuf> {
    let carrier = CARRIER_FILE.get()?.clone();
    *lock(&NEXT) = Some(choice);
    Some(carrier)
}

/// The next load leads to the same model as the current race, if it is one.
pub fn again() {
    let chosen = lock(&CHOSEN).clone();
    *lock(&NEXT) = chosen;
}

/// The file to load for a track of a list, which may be a 3D model.
pub fn file_for(track: &Path) -> Option<PathBuf> {
    let own = track.extension().is_some_and(|x| x.eq_ignore_ascii_case("gbx"));
    if own { Some(track.to_path_buf()) } else { choose(Choice::File(track.to_path_buf())) }
}

/// At the start of every load.
pub fn begin_load(track: Option<&Path>) {
    let next = lock(&NEXT).take().or_else(|| ALWAYS.load(Ordering::Relaxed).then(by_environment));
    *lock(&CHOSEN) = next.filter(|_| is_carrier(track));
}

/// Finds the carrier track, and puts it into `args` when the experiment is on and nothing else was asked for.
pub fn prepare(args: &mut Args) {
    if cfg!(not(feature = "fv")) || args.mock {
        return;
    }
    let asked = crate::experiment::on("track3d");
    let carrier = tmf_paths::find_packs(args.packs.as_deref())
        .and_then(|p| tmf_paths::resolve_ci(&tmf_paths::game_dir_of(&p), CARRIER));
    let Some(carrier) = carrier else {
        if asked {
            eprintln!("Track3d: {CARRIER} not found in the game folder");
        }
        return;
    };
    let carrier = CARRIER_FILE.get_or_init(|| carrier);
    ALWAYS.store(asked, Ordering::Relaxed);
    if asked && args.replay.is_none() && args.menu.is_none() {
        args.replay = Some(carrier.clone());
        args.live = true;
    }
}

fn applies(track: Option<&Path>) -> bool {
    lock(&CHOSEN).is_some() && is_carrier(track)
}

/// The load or race under way is one on a 3D model.
pub fn chosen() -> bool {
    lock(&CHOSEN).is_some()
}

fn is_carrier(track: Option<&Path>) -> bool {
    let same = |a: &Path, b: &Path| {
        let plain = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
        a == b || plain(a) == plain(b)
    };
    track.zip(CARRIER_FILE.get()).is_some_and(|(t, c)| same(t, c))
}

/// Laps of the 3D track as its settings say, for the match rules; `None`: an ordinary track.
pub fn track_info(track: &Path) -> Option<TrackInfo> {
    if !applies(Some(track)) {
        return None;
    }
    Some(info(settings().map_or(1, |s| s.laps)))
}

/// Settings of the 3D track that is chosen now; `None`: unreadable, which the loader reports.
fn settings() -> Option<Settings> {
    match lock(&CHOSEN).clone()? {
        Choice::Circuit => Some(tmf_track3d::circuit::build().1),
        Choice::File(f) => std::fs::read_to_string(f.with_extension("track3d")).ok().and_then(|t| Settings::parse(&t).ok()),
        Choice::Draft(t) => Some(t.settings.clone()),
    }
}

/// Name and credit of the 3D track that is chosen now.
pub fn title() -> Option<(String, Option<String>)> {
    settings().map(|s| (s.name, s.credit))
}

/// What the 3D track says about the game modes; `None`: an ordinary track.
pub fn modes(track: &Path) -> Option<tmf_modes::objects::Course> {
    applies(Some(track)).then(|| settings().map(|s| s.modes).unwrap_or_default())
}

fn info(laps: u32) -> TrackInfo {
    TrackInfo { is_lap_race: laps > 1, nb_laps: if laps > 1 { laps } else { 0 }, author_time_ms: 0 }
}

/// [`track_info`] of the current race.
pub fn race_info() -> Option<TrackInfo> {
    CARRIER_FILE.get().filter(|_| running()).and_then(|c| track_info(c))
}

/// Laps for the next load, `None`: the model's own. `false`: an ordinary track, whose laps are not set here.
pub fn set_laps(track: Option<&Path>, laps: Option<u32>) -> bool {
    let on = applies(track);
    *lock(&LAPS) = laps.filter(|_| on);
    on
}

/// The 3D track of the current race: start places, objects of the game modes, credit.
pub fn current() -> Option<Arc<Track>> {
    lock(&LOADED).as_ref().filter(|_| running()).map(|(_, t)| t.clone())
}

/// The same, if it is a finished track and not one from the workshop, whose start is wherever the test began.
pub fn saved() -> Option<Arc<Track>> {
    current().filter(|_| !matches!(*lock(&CHOSEN), Some(Choice::Draft(_))))
}

/// Is the current race on a 3D model?
pub fn running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

/// `None`: an ordinary track.
#[cfg(feature = "fv")]
pub fn create(req: &crate::sim_factory::TrackRequest) -> Option<tmf_scene::SimResult<crate::sim_factory::Created>> {
    applies(req.path.as_deref()).then(|| open(req))
}

#[cfg(feature = "fv")]
fn open(req: &crate::sim_factory::TrackRequest) -> tmf_scene::SimResult<crate::sim_factory::Created> {
    use tmf_physics::static_mesh::{StaticMesh, with_static_mesh};
    use tmf_scene::SimError;

    let (Some(packs), Some(carrier)) = (req.packs.as_deref(), req.path.as_deref()) else {
        return Err(SimError("game data (Packs) not found; pass --packs <path>".into()));
    };
    let track = load().map_err(|e| SimError(format!("3D track: {e}")))?;
    let c = &track.collision;
    let start = &track.course.start;
    let mesh = StaticMesh {
        positions: c.positions.clone(),
        triangles: c.triangles.clone(),
        surfaces: c.surfaces.clone(),
        chunk_ends: c.chunk_ends.clone(),
        start_position: start.above(tmf_track3d::sim::DROP_M),
        start_axes: start.axes(),
    };
    let sim = with_static_mesh(&mesh, || tmf_physics::ForeverSimulation::open(packs, carrier, tmf_scene::Mode::Live))?;
    let sim = tmf_track3d::sim::Track3dSim::new(Box::new(sim), track.clone())?;
    let warnings = track.warnings.iter().map(|w| format!("3D track: {w}")).collect();
    Ok(crate::sim_factory::Created { sim: Box::new(sim), outcome: None, warnings })
}

/// Every player of a split screen has an own simulation: the model is read once for all.
#[cfg(feature = "fv")]
fn load() -> Result<Arc<Track>, String> {
    let laps = *lock(&LAPS);
    let file = match lock(&CHOSEN).clone().unwrap_or(Choice::Circuit) {
        Choice::Circuit => None,
        Choice::File(f) => Some(f),
        Choice::Draft(track) => {
            // No file it could be read from again: never found by the comparison below.
            *lock(&LOADED) = Some(((None, Some(u32::MAX), [None; 2]), track.clone()));
            return Ok(track);
        }
    };
    let written = ["glb", "track3d"].map(|ext| std::fs::metadata(file.as_ref()?.with_extension(ext)).ok()?.modified().ok());
    let source: Source = (file, laps, written);
    if let Some((_, track)) = lock(&LOADED).as_ref().filter(|(s, _)| *s == source) {
        return Ok(track.clone());
    }
    let track = match &source.0 {
        Some(file) => Track::load(file, laps),
        None => Track::circuit(laps),
    }?;
    if let Some(c) = &track.settings.credit {
        println!("Track3d: {c}");
    }
    *lock(&LOADED) = Some((source, track.clone()));
    Ok(track)
}

/// Lets the race forget the carrier track; also says how many laps the 3D track has.
pub fn detach(mut loaded: Loaded, track_path: Option<PathBuf>) -> (Loaded, Option<PathBuf>, Option<u32>) {
    let on = applies(track_path.as_deref());
    RUNNING.store(on, Ordering::Relaxed);
    if !on {
        return (loaded, track_path, None);
    }
    loaded.ghost = None;
    let laps = lock(&LOADED).as_ref().map_or(1, |(_, t)| t.course.laps);
    (loaded, None, Some(laps))
}

pub fn wrap(inner: Arc<dyn TextureSource>, track: Option<&Path>) -> Arc<dyn TextureSource> {
    let loaded = lock(&LOADED).as_ref().map(|(_, t)| t.clone());
    let gun = crate::modes::portal::on().then(crate::modes::portal::gun::get).flatten();
    let panels = crate::modes::portal::on();
    match loaded.filter(|_| applies(track)) {
        None if !panels => inner,
        track => Arc::new(Textures { inner, visual: track.map(|t| t.visual.clone()).unwrap_or_default(), gun, panels }),
    }
}

/// `inner` with the look of the surfaces that take portals.
#[cfg(test)]
pub fn with_panels(inner: Arc<dyn TextureSource>) -> Arc<dyn TextureSource> {
    Arc::new(Textures { inner, visual: Arc::default(), gun: None, panels: true })
}

/// `inner` with the materials and images of a model.
pub fn textures(inner: Arc<dyn TextureSource>, visual: Arc<Visual>) -> Arc<dyn TextureSource> {
    Arc::new(Textures { inner, visual, gun: None, panels: false })
}

/// The model's materials and images, the portal gun's and those of the portal panels; everything else (sky, car, effects)
/// comes from the game.
struct Textures {
    inner: Arc<dyn TextureSource>,
    visual: Arc<Visual>,
    gun: Option<Arc<crate::modes::portal::gun::Gun>>,
    panels: bool,
}

/// Shader flags the renderer reads the class from: alpha used, alpha blended.
const FLAG_ALPHA: u32 = 0x80;
const FLAG_BLENDED: u32 = 0x100;

impl TextureSource for Textures {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        let panel = self.panels.then(|| crate::modes::portal::panel::texture(path)).flatten();
        if let Some(t) = panel.or_else(|| self.gun.as_ref().and_then(|g| g.texture(path))) {
            return Ok(t);
        }
        match self.visual.texture(path) {
            None => self.inner.load(path),
            Some(Ok((width, height, pixels))) => {
                Ok(TextureImage { format: tmf_render::TexFormat::Rgba8, width, height, mips: vec![pixels], cube: false })
            }
            Some(Err(e)) => Err(TextureError::Failed(e)),
        }
    }

    fn describe_material(&self, source_path: &str) -> Option<MaterialDesc> {
        if let Some(d) = self.panels.then(|| crate::modes::portal::panel::describe(source_path)).flatten() {
            return Some(d);
        }
        let Some(m) = self.visual.material(source_path) else { return self.inner.describe_material(source_path) };
        let shader_flags = match m.alpha {
            Alpha::Opaque => 0,
            Alpha::Mask => FLAG_ALPHA,
            Alpha::Blend => FLAG_ALPHA | FLAG_BLENDED,
        };
        Some(MaterialDesc { shader: "track3d".into(), shader_flags, blend: 0x01, ..Default::default() })
    }

    fn for_mood(&self, mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
        let inner = self.inner.for_mood(mood)?;
        Some(Arc::new(Textures { inner, visual: self.visual.clone(), gun: self.gun.clone(), panels: self.panels }))
    }

    fn headlight(&self, environment: &str) -> Option<tmf_render::Headlight> {
        self.inner.headlight(environment)
    }

    fn car_lamps(&self, environment: &str) -> Vec<tmf_render::CarLamp> {
        self.inner.car_lamps(environment)
    }

    fn prelight(&self, environment: &str) -> Option<[f32; 2]> {
        self.inner.prelight(environment)
    }

    fn linked_model(&self, solid_path: &str, block_name: &str) -> Option<Arc<tmf_render::linked::LinkedModel>> {
        self.inner.linked_model(solid_path, block_name)
    }

    fn solid_lights(&self, solid_path: &str) -> Option<Arc<tmf_render::blocklight::SolidLights>> {
        self.inner.solid_lights(solid_path)
    }

    fn video(&self, path: &str) -> Option<Vec<u8>> {
        self.inner.video(path)
    }

    fn clouds(&self, environment: &str) -> Option<tmf_render::clouds::CloudData> {
        self.inner.clouds(environment)
    }

    fn tween_tracks(&self, material_path: &str) -> Vec<tmf_render::TweenTrack> {
        self.inner.tween_tracks(material_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Inner;
    impl TextureSource for Inner {
        fn load(&self, p: &str) -> Result<TextureImage, TextureError> {
            Err(TextureError::NoImage(p.into()))
        }
    }

    #[test]
    fn ordinary_tracks_stay_ordinary() {
        let track = Path::new("a.Challenge.Gbx");
        assert!(!applies(None) && !applies(Some(track)) && !running());
        assert!(track_info(track).is_none() && race_info().is_none() && current().is_none());
        assert!(!set_laps(Some(track), Some(5)));
        assert_eq!(*lock(&LAPS), None);
    }

    #[test]
    fn one_lap_is_no_lap_race() {
        assert_eq!((info(1).is_lap_race, info(1).nb_laps), (false, 0));
        assert_eq!((info(3).is_lap_race, info(3).nb_laps), (true, 3));
    }

    #[test]
    fn model_materials_reach_the_renderer() {
        let track = Track::circuit(None).unwrap();
        let t = Textures { inner: Arc::new(Inner), visual: track.visual.clone(), gun: None, panels: false };
        for m in &track.visual.materials {
            let (class, diffuse) = tmf_render::material_setup(&t, m);
            assert_eq!(class, Some(tmf_render::MaterialClass::Opaque), "{}", m.source_path);
            let img = t.load(&diffuse.unwrap()).unwrap();
            assert_eq!(img.mips[0].len(), (img.width * img.height * 4) as usize);
        }
        assert!(t.describe_material("Stadium/Media/Material/X.Material.Gbx").is_none());
        assert!(matches!(t.load("Stadium/x.dds"), Err(TextureError::NoImage(_))));
    }
}
