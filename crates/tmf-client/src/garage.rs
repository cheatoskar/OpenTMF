//! The 3D garage behind the vehicle page (`FrameVehicleProfile`).
//!
//! Original: `CGameCtnMenuProfileScene` builds
//! `Interface\Scene3d\PainterScene.Scene3d.Gbx` -> `Garage\Media\Solid\Garage.Solid.Gbx`, puts the chosen car
//! with its skin in it, and turns it once per 20 s around the up axis. The camera numbers are chunk 0x0301C012 of
//! the vehicle info file: pivot (0, 0, 0), height factor 1.0, distance 7.0 (Bay 7.1), pitch 0.15 rad; the field of
//! view is 30 degrees vertical and the frustum is cut to the area right of the navigation column
//! (`CHmsCamera`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use glam::{Mat4, Quat, Vec3};
use tmf_gbx::archive::{Archive, NodeDump, NodeRef, Options, Value, read_archive_with};
use tmf_pak::PackSet;
use tmf_render::{Camera, DynamicObject, TextureSource};
use tmf_scene::{CarModel, CarState, Instance, Material, Mesh, RenderLayer, RenderScene, Vertex};

use crate::gfx::{Gfx, TrackGpu};

/// Vertical field of view of the garage camera.
const FOV_DEG: f32 = 30.0;
/// Seconds for one turn of the car.
const TURN_SECONDS: f64 = 20.0;
/// Right edge of the navigation column as a fraction of the screen width (reference `screenshot_233141`).
const COLUMN: f32 = 0.2305;
const GARAGE_SOLID: &str = r"Garage\Media\Solid\Garage.Solid.Gbx";

/// Camera numbers of one vehicle (chunk 0x0301C012 of `*.TMVehicle.Gbx`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleCamera {
    pub height: f32,
    pub distance: f32,
    pub pitch: f32,
}

impl VehicleCamera {
    pub const DEFAULT: VehicleCamera = VehicleCamera { height: 1.0, distance: 7.0, pitch: 0.15 };

    /// BayCar has 7.1, the six others 7.0 (read from the files).
    pub fn of(vehicle: usize) -> VehicleCamera {
        VehicleCamera { distance: if vehicle == 5 { 7.1 } else { 7.0 }, ..Self::DEFAULT }
    }
}

/// `VEHICLES` order of the menu -> folder name of the car skins.
const FOLDERS: [&str; 7] = ["American", "Rally", "SnowCar", "SportCar", "CoastCar", "BayCar", "StadiumCar"];
/// Texture name part that tells the car model of each vehicle apart.
const MARKERS: [&str; 7] = ["speed", "rally", "snow", "sport", "coast", "bay", "stadium"];

pub struct Garage {
    packs_dir: PathBuf,
    textures: Arc<dyn TextureSource>,
    scene: Option<RenderScene>,
    models: HashMap<usize, Option<CarModel>>,
    shown: Option<usize>,
    gpu: Option<TrackGpu>,
    skin: Option<PathBuf>,
    started: Instant,
    /// `TMF_GARAGE_TURN=<0..1>`: fixed turn for reproducible shots.
    fixed_turn: Option<f64>,
}

impl Garage {
    pub fn new(packs_dir: PathBuf, textures: Arc<dyn TextureSource>) -> Garage {
        Garage {
            packs_dir,
            textures,
            scene: None,
            models: HashMap::new(),
            shown: None,
            gpu: None,
            skin: None,
            started: Instant::now(),
            fixed_turn: std::env::var("TMF_GARAGE_TURN").ok().and_then(|v| v.parse().ok()),
        }
    }

    pub fn active(&self) -> bool {
        self.shown.is_some()
    }

    /// Makes the garage show `vehicle` with the skin `zip` (cheap when nothing changed); with `custom_models` a skin's
    /// own body replaces the car.
    pub fn show(&mut self, gfx: &mut Gfx, vehicle: usize, zip: Option<&Path>, custom_models: bool) {
        if self.shown != Some(vehicle) {
            if self.scene.is_none() {
                match load_scene(&self.packs_dir) {
                    Some(s) => self.scene = Some(s),
                    None => {
                        eprintln!("Garage: scene unreadable");
                        self.scene = Some(RenderScene::default());
                    }
                }
            }
            let packs = self.packs_dir.clone();
            let model = self.models.entry(vehicle).or_insert_with(|| load_car(&packs, vehicle)).clone();
            let scene = self.scene.as_ref().expect("scene");
            let (gpu, _) = gfx.load_track(scene, None, None, None, self.textures.clone(), model.as_ref());
            self.gpu = Some(gpu);
            self.shown = Some(vehicle);
            self.skin = None;
        }
        if self.skin.as_deref() != zip {
            self.skin = zip.map(Path::to_path_buf);
            let body = zip.filter(|z| custom_models && tmf_skin::body::has_geometry(z)).and_then(|z| {
                tmf_skin::body::read(z).map_err(|e| eprintln!("Garage: Skin-Karosserie {}: {e}", z.display())).ok().flatten()
            });
            let base = self.models.get(&vehicle).cloned().flatten();
            let model = match (base, &body) {
                (Some(b), Some(body)) => Some(tmf_skin::body::apply(&b, body)),
                (b, _) => b,
            };
            // Same path as a race: Diffuse and Details replace the car materials' textures (`skin::load`).
            let textures = match (zip, model.as_ref()) {
                (Some(z), Some(car)) => match crate::skin::load(z) {
                    Ok(images) => crate::skin::SkinnedTextures::wrap(self.textures.clone(), car, images)
                        .map_or_else(|| self.textures.clone(), |s| Arc::new(s) as Arc<dyn TextureSource>),
                    Err(e) => {
                        eprintln!("Garage: Skin {}: {e}", z.display());
                        self.textures.clone()
                    }
                },
                _ => self.textures.clone(),
            };
            let scene = self.scene.as_ref().expect("scene");
            gfx.scene.clear_car_skin();
            let (gpu, _) = gfx.load_track(scene, None, None, None, textures, model.as_ref());
            self.gpu = Some(gpu);
        }
    }

    pub fn hide(&mut self, gfx: &mut Gfx) {
        if self.shown.take().is_some() {
            gfx.unload_track();
            self.gpu = None;
            self.skin = None;
        }
    }

    /// The car turned to the current time, ready to draw.
    pub fn objects(&self) -> Vec<DynamicObject> {
        let mut out = Vec::new();
        let (Some(gpu), Some(v)) = (self.gpu.as_ref(), self.shown) else { return out };
        let _ = v;
        let turn = self.fixed_turn.unwrap_or_else(|| (self.started.elapsed().as_secs_f64() % TURN_SECONDS) / TURN_SECONDS);
        let q = Quat::from_rotation_y((turn * std::f64::consts::TAU) as f32);
        let state = CarState { position: [0.0; 3], rotation: q.to_array(), ..Default::default() };
        if let Some(car) = &gpu.car {
            car.objects(&state, None, [1.0; 4], &mut out);
        }
        out
    }

    /// Camera for the shown vehicle; `aspect` is the window's (the frustum is cut to the area right of the column).
    pub fn camera(&self, aspect: f32) -> Camera {
        let vc = VehicleCamera::of(self.shown.unwrap_or(0));
        camera(vc, aspect)
    }
}

/// Look-at camera of the garage with the frustum of the content area.
pub fn camera(vc: VehicleCamera, aspect: f32) -> Camera {
    let target = Vec3::new(0.0, vc.height, 0.0);
    let eye = target + Vec3::new(0.0, vc.pitch.tan() * vc.distance, vc.distance);
    let view = glam::camera::rh::view::look_to_mat4(eye, (target - eye).normalize(), Vec3::Y);
    let rect_aspect = aspect * (1.0 - COLUMN);
    let mut proj = glam::camera::rh::proj::directx::perspective(FOV_DEG.to_radians(), rect_aspect, 0.1, 400.0);
    // Screen x of the sub-rectangle [COLUMN, 1]: x' = a * x + b in NDC.
    let (a, b) = (1.0 - COLUMN, COLUMN);
    proj.x_axis.x *= a;
    proj.y_axis.x *= a;
    proj.z_axis.x = a * proj.z_axis.x - b;
    proj.w_axis.x *= a;
    Camera { view, proj, position: eye }
}

fn load_car(packs: &Path, vehicle: usize) -> Option<CarModel> {
    let marker = MARKERS.get(vehicle)?;
    for id in 0..=9u8 {
        let Ok(h) = tmf_physics::sandbox::VehicleModelHandle::load(packs, id) else { continue };
        let counts = h.counts();
        let hit = (0..counts.materials).filter_map(|m| h.material(m).ok()).any(|m| m.source_path.to_ascii_lowercase().contains(marker));
        if hit {
            return tmf_physics::visuals::read_car_model(&h).ok();
        }
    }
    eprintln!("Garage: car model {} not found", FOLDERS.get(vehicle).copied().unwrap_or("?"));
    None
}

fn load_scene(packs_dir: &Path) -> Option<RenderScene> {
    let set = PackSet::open(packs_dir).ok()?;
    let parts = load_solid(&set, GARAGE_SOLID)?;
    let mut scene = RenderScene { map_name: "Garage".into(), ..Default::default() };
    for (mesh, material, local) in parts {
        let (m, t) = (scene.meshes.len() as u32, scene.materials.len() as u32);
        scene.meshes.push(mesh);
        scene.materials.push(material);
        scene.instances.push(Instance {
            mesh: m,
            material: t,
            transform: local.to_cols_array_2d(),
            layer: RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        });
    }
    Some(scene)
}

pub(crate) fn load_solid(set: &PackSet, path: &str) -> Option<Vec<(Mesh, Material, Mat4)>> {
    let r = set.resolve(path)?;
    let a = read_archive_with(set.open_stream_ref(r).ok()?, &Options { keep_skipped: true, ..Options::default() });
    let root = a.root()?;
    let tree = root.chunk(0x0900_5011)?.field("tree")?.as_node()?;
    let mut out = Vec::new();
    walk(&a, path, tree, Mat4::IDENTITY, &mut out, 0);
    Some(out)
}

fn node(a: &Archive, r: NodeRef) -> Option<&NodeDump> {
    a.nodes.get(&r.index()?)
}

fn walk(a: &Archive, path: &str, r: NodeRef, parent: Mat4, out: &mut Vec<(Mesh, Material, Mat4)>, depth: u32) {
    let Some(n) = node(a, r).filter(|_| depth < 16) else { return };
    let loc = n.chunk(0x0904_f01a).and_then(|c| c.field("location")).and_then(Value::as_floats);
    // Assumed layout: the images of the x, y and z axes, then the translation.
    let local = match loc {
        Some(l) if l.len() == 12 => Mat4::from_cols_array(&[l[0], l[1], l[2], 0.0, l[3], l[4], l[5], 0.0, l[6], l[7], l[8], 0.0, l[9], l[10], l[11], 1.0]),
        _ => Mat4::IDENTITY,
    };
    let m = parent * local;
    if let Some(c) = n.chunk(0x0904_f016) {
        let visual = c.field("visual").and_then(Value::as_node).and_then(|v| node(a, v));
        let shader = c.field("shader").and_then(Value::as_node);
        if let (Some(v), Some(NodeRef::External(s))) = (visual, shader)
            && let Some(mesh) = visual_mesh(v)
            && let Some(mat) = a.ref_path(path, s)
        {
            out.push((mesh, Material { source_path: mat, ..Material::default() }, m));
        }
    }
    let children = n.chunk(0x0904_f006).and_then(|c| c.field("children")).and_then(Value::as_list).unwrap_or(&[]);
    for ch in children {
        if let Some(cr) = ch.as_node() {
            walk(a, path, cr, m, out, depth + 1);
        }
    }
}

fn bytes(v: &Value) -> Option<&[u8]> {
    match v {
        Value::Bytes { len, preview } if preview.len() == *len => Some(preview),
        Value::Array { count, stride, preview } if preview.len() == *count as usize * stride => Some(preview),
        _ => None,
    }
}

fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Indexed triangles of a `CPlugVisualIndexedTriangles` read with `keep_skipped` (as the editor's pylons, `tmf-editor-app`
/// `pylon.rs`). Normals are recomputed from the faces.
fn visual_mesh(v: &NodeDump) -> Option<Mesh> {
    let geo = v.chunk(0x0900_600e)?;
    let flags = match geo.field("flags")? {
        Value::Hex(f) | Value::U32(f) => *f,
        _ => return None,
    };
    let count = match geo.field("vertex_count")? {
        Value::U32(c) => *c as usize,
        _ => return None,
    };
    let stride = tmf_gbx::archive::vertex_stride(flags) as usize;
    let raw = bytes(v.chunk(0x0902_c004)?.field("vertices")?)?;
    if raw.len() != count * stride {
        return None;
    }
    let uv = geo
        .field("tex_coords")
        .and_then(Value::as_list)
        .and_then(|l| l.first())
        .and_then(Value::as_struct)
        .and_then(|s| {
            let kind = s.iter().find(|f| f.name == "kind").map(|f| &f.value)?;
            let k = match kind {
                Value::Hex(k) | Value::U32(k) => *k & 0xff,
                _ => return None,
            };
            let data = bytes(&s.iter().find(|f| f.name == "data")?.value)?;
            let st = *[8, 12, 16].get(k as usize)?;
            (data.len() == count * st).then_some((data, st))
        });
    let has_color = flags & 0x40 != 0;
    let color_at = 12 + if flags & 0x20 != 0 { 4 } else { 0 };
    if stride < 12 || (has_color && color_at + 4 > stride) {
        return None;
    }
    let mut vertices: Vec<Vertex> = (0..count)
        .map(|i| {
            let o = i * stride;
            let color = if has_color {
                let c = &raw[o + color_at..o + color_at + 4];
                [c[2] as f32 / 255.0, c[1] as f32 / 255.0, c[0] as f32 / 255.0, c[3] as f32 / 255.0]
            } else {
                [1.0; 4]
            };
            Vertex {
                position: [f32_at(raw, o), f32_at(raw, o + 4), f32_at(raw, o + 8)],
                normal: [0.0; 3],
                color,
                uv0: uv.map_or([0.0; 2], |(d, st)| [f32_at(d, i * st), f32_at(d, i * st + 4)]),
            }
        })
        .collect();
    let ib = v.chunk(0x0906_a001)?.field("indices").and_then(bytes)?;
    let indices: Vec<u32> = ib.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c) as u32).collect();
    if !indices.len().is_multiple_of(3) || indices.iter().any(|&i| i as usize >= count) {
        return None;
    }
    for t in indices.as_chunks::<3>().0 {
        let p = |i: u32| Vec3::from_array(vertices[i as usize].position);
        let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
        for &i in t {
            let v = &mut vertices[i as usize].normal;
            *v = (Vec3::from_array(*v) + n).to_array();
        }
    }
    for v in &mut vertices {
        v.normal = Vec3::from_array(v.normal).try_normalize().unwrap_or(Vec3::Y).to_array();
    }
    Some(Mesh { vertices, indices })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_looks_at_the_pivot_height() {
        let c = camera(VehicleCamera::DEFAULT, 16.0 / 9.0);
        let p = c.view.transform_point3(Vec3::new(0.0, 1.0, 0.0));
        assert!(p.x.abs() < 1e-4 && p.y.abs() < 1e-4 && p.z < 0.0);
    }

    #[test]
    fn frustum_starts_at_the_column() {
        let c = camera(VehicleCamera::DEFAULT, 16.0 / 9.0);
        // Point on the view axis lands at the middle of [COLUMN, 1].
        let clip = c.proj * c.view * Vec3::new(0.0, 1.0, 0.0).extend(1.0);
        let ndc_x = clip.x / clip.w;
        let screen = (ndc_x + 1.0) / 2.0;
        assert!((screen - (COLUMN + 1.0) / 2.0).abs() < 1e-3, "{screen}");
    }

    #[test]
    #[ignore]
    fn reads_the_garage_solid() {
        let packs = tmf_paths::find_packs(None).expect("Packs");
        let s = load_scene(&packs).expect("Garage.Solid");
        assert!(!s.instances.is_empty());
        println!("{} Instanzen, {} Materialien", s.instances.len(), s.materials.len());
    }
}
