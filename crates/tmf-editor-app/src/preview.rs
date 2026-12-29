//! Test-drive simulation: the edited map is written to our data folder and loaded in
//! ForeverValidator on a worker thread. FV needs about two seconds per load, so only the newest
//! request is served. The editor view itself does not wait for it (see `compose`).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use tmf_mood::MoodParams;
use tmf_scene::{CarModel, RenderScene, Simulation};

#[cfg_attr(not(feature = "fv"), allow(dead_code))]
pub struct Request {
    pub revision: u64,
    pub bytes: Vec<u8>,
    /// Cells of helper blocks added for FV only (their instances are dropped from the scene).
    pub hidden: Vec<[i32; 3]>,
    /// Also return the scene of the loaded map (the shadow computation bakes it).
    pub want_scene: bool,
}

pub type SceneData = Result<(RenderScene, tmf_scene::RenderSceneExtras), String>;

pub struct Loaded {
    pub revision: u64,
    pub car: Option<CarModel>,
    /// Live simulation of exactly this revision, reused by the test drive.
    pub sim: Option<Box<dyn Simulation>>,
    pub hidden: Vec<[i32; 3]>,
    pub scene: Option<SceneData>,
    pub load_ms: f64,
}

pub enum Reply {
    Loaded(Box<Loaded>),
    Failed { revision: u64, error: String },
}

pub struct Previewer {
    tx: Sender<Request>,
    rx: Receiver<Reply>,
    /// Newest revision sent and not answered yet.
    pub pending: Option<u64>,
}

/// Where preview and test-drive files go: `<data dir>/editor`.
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
pub fn work_dir() -> PathBuf {
    tmf_paths::shared_dir().unwrap_or_else(std::env::temp_dir).join("editor")
}

/// A track file in `dir` nobody else writes: other threads and other running editors ask at the same time.
pub(crate) fn own_file(dir: &Path, name: &str) -> PathBuf {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    dir.join(format!("{name}-{}-{n}.Challenge.Gbx", std::process::id()))
}

impl Previewer {
    pub fn start(packs: Option<PathBuf>, #[cfg(feature = "fv")] recorder: Option<crate::Recorder>) -> Previewer {
        let (tx, req_rx) = mpsc::channel::<Request>();
        let (res_tx, rx) = mpsc::channel::<Reply>();
        let _ = std::thread::Builder::new().name("editor-preview".into()).spawn(move || {
            while let Ok(mut req) = req_rx.recv() {
                while let Ok(newer) = req_rx.try_recv() {
                    req = newer;
                }
                let revision = req.revision;
                #[cfg(feature = "fv")]
                let loaded = load(packs.as_deref(), req, recorder.as_ref());
                #[cfg(not(feature = "fv"))]
                let loaded = load(packs.as_deref(), req);
                let reply = match loaded {
                    Ok(l) => Reply::Loaded(Box::new(l)),
                    Err(error) => Reply::Failed { revision, error },
                };
                if res_tx.send(reply).is_err() {
                    return;
                }
            }
        });
        Previewer { tx, rx, pending: None }
    }

    pub fn request(&mut self, req: Request) {
        let revision = req.revision;
        if self.tx.send(req).is_ok() {
            self.pending = Some(revision);
        }
    }

    pub fn poll(&mut self) -> Option<Reply> {
        let r = self.rx.try_recv().ok()?;
        let rev = match &r {
            Reply::Loaded(l) => l.revision,
            Reply::Failed { revision, .. } => *revision,
        };
        if self.pending == Some(rev) {
            self.pending = None;
        }
        Some(r)
    }

    pub fn wait(&mut self, timeout: std::time::Duration) -> Option<Reply> {
        let r = self.rx.recv_timeout(timeout).ok()?;
        let rev = match &r {
            Reply::Loaded(l) => l.revision,
            Reply::Failed { revision, .. } => *revision,
        };
        if self.pending == Some(rev) {
            self.pending = None;
        }
        Some(r)
    }
}

#[cfg_attr(not(feature = "fv"), allow(dead_code))]
pub(crate) fn mood_for(packs: &Path, bytes: &[u8], cache: &mut Option<(String, MoodParams)>) -> Option<MoodParams> {
    let id = tmf_mood::ident::ident_of_file(bytes).ok()?;
    let key = format!("{}/{}", id.environment, id.decoration);
    if let Some((k, m)) = cache.as_ref()
        && *k == key
    {
        return Some(m.clone());
    }
    let set = tmf_pak::PackSet::open(packs).ok()?;
    let (_, m, _) = tmf_mood::read::read_mood_for_file(&set, bytes).ok()?;
    *cache = Some((key, m.clone()));
    Some(m)
}

#[cfg(feature = "fv")]
fn load(packs: Option<&Path>, req: Request, recorder: Option<&crate::Recorder>) -> Result<Loaded, String> {
    let packs = packs.ok_or("game packs not found")?;
    let dir = work_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", crate::state::log_path(&dir)))?;
    let path = own_file(&dir, "Preview");
    let loaded = load_from(packs, &path, req, recorder);
    let _ = std::fs::remove_file(&path);
    loaded
}

#[cfg(feature = "fv")]
fn load_from(packs: &Path, path: &Path, req: Request, recorder: Option<&crate::Recorder>) -> Result<Loaded, String> {
    let t0 = std::time::Instant::now();
    std::fs::write(path, &req.bytes).map_err(|e| format!("{}: {e}", crate::state::log_path(path)))?;
    let sim = tmf_physics::ForeverSimulation::open(packs, path, tmf_scene::Mode::Live).map_err(|e| e.to_string())?;
    let car = sim.car_model().ok().flatten();
    let scene = req.want_scene.then(|| -> SceneData {
        let scene = sim.render_scene().map_err(|e| e.to_string())?;
        let extras = sim.render_scene_extras().map_err(|e| e.to_string())?.ok_or("the simulation gave no scene extras")?;
        Ok((scene, extras))
    });
    Ok(Loaded {
        revision: req.revision,
        car,
        scene,
        sim: req.hidden.is_empty().then(|| match recorder {
            Some(r) => (r.0)(sim, path),
            None => Box::new(sim) as Box<dyn Simulation>,
        }),
        hidden: req.hidden,
        load_ms: t0.elapsed().as_secs_f64() * 1e3,
    })
}

#[cfg(not(feature = "fv"))]
fn load(_packs: Option<&Path>, req: Request) -> Result<Loaded, String> {
    Err(format!("revision {}: built without the `fv` feature, no map preview", req.revision))
}

/// Drops instances whose origin lies in one of `cells` (block meshes are placed at a corner of
/// their cell, so the test allows a margin).
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
/// Returns which instances stayed.
pub(crate) fn hide_cells(scene: &mut RenderScene, cells: &[[i32; 3]], grid: &tmf_editor::catalog::Grid) -> Vec<bool> {
    let m = 1.0;
    let inside = |p: [f32; 4]| {
        cells.iter().any(|c| {
            let lo = [c[0] as f32 * grid.square_size, c[1] as f32 * grid.square_height, c[2] as f32 * grid.square_size];
            let hi = [lo[0] + grid.square_size, lo[1] + grid.square_height, lo[2] + grid.square_size];
            (0..3).all(|k| p[k] >= lo[k] - m && p[k] <= hi[k] + m)
        })
    };
    let stays: Vec<bool> = scene.instances.iter().map(|i| !inside(i.transform[3])).collect();
    let mut k = stays.iter();
    scene.instances.retain(|_| k.next() == Some(&true));
    stays
}

#[cfg(all(test, feature = "fv"))]
mod tests {
    use super::*;
    use tmf_editor::challenge::{Block, Dir, flags};
    use tmf_editor::map::Map;

    fn scene_of(packs: &Path, map: &Map, tag: &str) -> RenderScene {
        let dir = std::env::temp_dir().join("tmf-editor-app-fv");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{tag}.Challenge.Gbx"));
        let mut m = map.clone();
        m.challenge.name = tag.into();
        std::fs::write(&p, m.to_bytes().unwrap()).unwrap();
        let sim = tmf_physics::ForeverSimulation::open(packs, &p, tmf_scene::Mode::Live).unwrap();
        sim.render_scene().unwrap()
    }

    fn key(i: &tmf_scene::Instance) -> String {
        format!("{} {:?}", i.mesh, i.transform)
    }

    /// FV puts the meshes of a block exactly on the cells of our footprint, for every direction.
    /// (Road dead ends and isolated roads look shorter: their visible part ends mid-cell.)
    #[test]
    #[ignore]
    fn fv_block_bounds_per_direction() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let cat = tmf_editor::BlockCatalog::load(&set, Some("Stadium")).unwrap();
        let mut base = Map::new("Stadium", "Day", "Base", "tmnf-rust");
        base.place(&cat, Block::new("StadiumRoadMainStartLine", [2, 1, 2], Dir::North, flags::GROUND)).unwrap();
        let s0 = scene_of(&packs, &base, "base");
        let known: std::collections::HashSet<String> = s0.instances.iter().map(key).collect();
        for (name, variant) in [("StadiumRoadMain", 0), ("StadiumRoadMain", 3), ("StadiumRoadMain", 2), ("StadiumRoadMainGTCurve2", 0)] {
            for dir in [Dir::North, Dir::East, Dir::South, Dir::West] {
                let mut m = base.clone();
                m.place(&cat, Block::new(name, [16, 1, 8], dir, flags::GROUND | variant)).unwrap();
                let s = scene_of(&packs, &m, "probe");
                let mut lo = [f32::MAX; 3];
                let mut hi = [f32::MIN; 3];
                for i in s.instances.iter().filter(|i| !known.contains(&key(i))) {
                    let t = glam::Mat4::from_cols_array_2d(&i.transform);
                    for v in &s.meshes[i.mesh as usize].vertices {
                        let p = t.transform_point3(glam::Vec3::from_array(v.position));
                        for k in 0..3 {
                            lo[k] = lo[k].min(p[k]);
                            hi[k] = hi[k].max(p[k]);
                        }
                    }
                }
                let b = Block::new(name, [16, 1, 8], dir, flags::GROUND | variant);
                let cells: Vec<[i32; 3]> =
                    tmf_editor::map::placed_units(cat.get(name).unwrap(), &b, tmf_editor::map::Convention::GAME)
                        .iter()
                        .map(|u| u.cell)
                        .collect();
                let cmin = |k: usize| cells.iter().map(|c| c[k]).min().unwrap() as f32 * 32.0;
                let cmax = |k: usize| (cells.iter().map(|c| c[k]).max().unwrap() + 1) as f32 * 32.0;
                println!("{name} v{variant} {dir:?}: x {:.1}..{:.1} y {:.1}..{:.1} z {:.1}..{:.1}", lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]);
                for k in [0, 2] {
                    assert!((lo[k] - cmin(k)).abs() < 0.5 && (hi[k] - cmax(k)).abs() < 0.5, "{name} {dir:?} axis {k}");
                }
            }
        }
    }
}
