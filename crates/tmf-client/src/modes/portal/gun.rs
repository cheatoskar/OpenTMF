//! The portal gun on the cars, while the portal add-on runs. `portal_gun.glb` in the folder `models` of the data folder
//! replaces the one that comes with OpenTMF ("Futuristic gun Low poly game-ready model" by Zwycienzca1, CC BY 4.0).

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use glam::{Mat4, Quat, Vec3};
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer, TexFormat, TextureImage};
use tmf_scene::{CarState, Mesh, Vertex};
use tmf_track3d::glb;
use tmf_track3d::model::{Alpha, Model};

const OWN: &[u8] = include_bytes!("../../../assets/portal_launcher.glb");
/// Of body and light.
const TEXTURES: [&str; 2] = ["portal_gun/body", "portal_gun/light"];
const MOST_BYTES: u64 = 64 << 20;
const MOST_TRIANGLES: usize = 100_000;
/// Side the pictures are brought down to: the gun is small on the screen.
const TEXTURE_SIDE: u32 = 2048;

/// In the driver's view: right, up, forward from the eye (m), and the length of the gun.
const HELD: ([f32; 3], f32) = ([0.34, -0.27, 0.5], 0.62);
/// On the car, next to the driver.
const MOUNTED: ([f32; 3], f32) = ([0.72, 0.98, -0.25], 1.15);
const KICK_M: f32 = 0.09;
const KICK_S: f32 = 0.12;

/// Body, clear tube and light; centred, one long, muzzle to +Z.
pub struct Gun {
    parts: [Mesh; 3],
    textures: [Option<TextureImage>; 2],
}

static GUN: OnceLock<Option<Arc<Gun>>> = OnceLock::new();

/// Read once, on the loading thread.
pub fn get() -> Option<Arc<Gun>> {
    let chosen = || {
        let path = tmf_paths::tracks3d_dir()?.parent()?.join("models").join("portal_gun.glb");
        path.is_file().then(|| load(&path).map_err(|e| eprintln!("{}: {e}", path.display())).ok())?
    };
    GUN.get_or_init(|| chosen().or_else(|| Gun::new(&glb::parse(OWN).ok()?).ok()).map(Arc::new)).clone()
}

fn load(path: &Path) -> Result<Gun, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MOST_BYTES {
        return Err("larger than 64 MiB".into());
    }
    Gun::new(&glb::parse(&std::fs::read(path).map_err(|e| e.to_string())?)?)
}

impl Gun {
    fn new(m: &Model) -> Result<Gun, String> {
        if m.parts.iter().map(|p| p.triangles.len()).sum::<usize>() > MOST_TRIANGLES {
            return Err("more than 100000 triangles".into());
        }
        let all = || m.parts.iter().flat_map(|p| &p.positions).map(|p| Vec3::from_array(*p));
        let (lo, hi) = all().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(p), hi.max(p)));
        let long = hi.z - lo.z;
        if !(long.is_finite() && long > 1e-3) {
            return Err("empty model".into());
        }
        let mut parts = [Mesh::default(), Mesh::default(), Mesh::default()];
        let mut images = [None; 2];
        for p in &m.parts {
            let Some(material) = m.materials.get(p.material) else { continue };
            let kind = match () {
                () if material.name.to_lowercase().contains("emissive") => 2,
                () if material.alpha == Alpha::Blend => 1,
                () => 0,
            };
            if let Some(i) = [Some(0), None, Some(1)][kind] {
                images[i] = images[i].or(material.image);
            }
            // glTF looks along +Z, the muzzle of both models points to -Z.
            let turn = |v: Vec3| Vec3::new(-v.x, v.y, -v.z);
            let out = &mut parts[kind];
            let base = out.vertices.len() as u32;
            out.vertices.extend(p.positions.iter().enumerate().map(|(i, v)| {
                let uv = p.uvs.get(i).copied().unwrap_or_default();
                Vertex {
                    position: turn((Vec3::from_array(*v) - (lo + hi) * 0.5) / long).to_array(),
                    normal: turn(p.normals.get(i).map_or(Vec3::Y, |n| Vec3::from_array(*n))).to_array(),
                    color: [1.0; 4],
                    uv0: [uv[0], 1.0 - uv[1]],
                }
            }));
            out.indices.extend(p.triangles.iter().flatten().map(|i| base + i));
        }
        let decode = |i: Option<usize>| -> Result<_, String> {
            Ok(i.and_then(|i| m.images.get(i)).map(|i| i.decode()).transpose()?.map(|(w, h, p)| shrink(w, h, p)))
        };
        Ok(Gun { parts, textures: [decode(images[0])?, decode(images[1])?] })
    }

    pub fn texture(&self, path: &str) -> Option<TextureImage> {
        self.textures[TEXTURES.iter().position(|t| *t == path)?].clone()
    }
}

fn shrink(width: u32, height: u32, pixels: Vec<u8>) -> TextureImage {
    let k = (width.max(height) / TEXTURE_SIDE).max(1);
    let (w, h) = ((width / k).max(1), (height / k).max(1));
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
        let mut sum = [0u32; 4];
        let mut n = 0;
        for (i, j) in (0..k).flat_map(|j| (0..k).map(move |i| (i, j))) {
            let at = (((y * k + j).min(height - 1) * width + (x * k + i).min(width - 1)) * 4) as usize;
            sum.iter_mut().zip(&pixels[at..at + 4]).for_each(|(s, p)| *s += u32::from(*p));
            n += 1;
        }
        out.extend(sum.map(|s| (s / n) as u8));
    }
    TextureImage { format: TexFormat::Rgba8, width: w, height: h, mips: vec![out], cube: false }
}

#[derive(Clone, Copy)]
pub struct Shapes {
    body: DynamicMeshId,
    tube: Option<DynamicMeshId>,
    /// Without a picture that says where the light is, the whole mesh is light.
    light: Option<DynamicMeshId>,
    glow: DynamicMeshId,
}

impl Shapes {
    pub fn load(scene: &mut SceneRenderer) -> Option<Shapes> {
        let gun = get()?;
        let texture = |i: usize| gun.textures[i].is_some().then(|| TEXTURES[i].to_string());
        let mut add = |i: usize, class, color, texture| scene.add_dynamic_mesh(&gun.parts[i], DynamicMaterial { class, color, texture });
        Some(Shapes {
            body: add(0, MaterialClass::Opaque, [1.0; 4], texture(0)),
            tube: (!gun.parts[1].indices.is_empty()).then(|| add(1, MaterialClass::AlphaBlend, [0.8, 0.85, 0.9, 0.25], None)),
            light: texture(1).is_none().then(|| add(2, MaterialClass::Opaque, [1.0; 4], None)),
            glow: add(2, MaterialClass::Additive, [1.0; 4], texture(1)),
        })
    }

    pub fn push(&self, at: Mat4, color: [f32; 3], out: &mut Vec<DynamicObject>) {
        let light = [color[0], color[1], color[2], 1.0];
        let parts = [(Some(self.body), [1.0; 4]), (self.light, light), (Some(self.glow), light), (self.tube, [1.0; 4])];
        for (mesh, tint) in parts.into_iter().filter_map(|(m, t)| Some((m?, t))) {
            out.push(DynamicObject { mesh, transform: at, tint });
        }
    }
}

/// How far the gun is back after its last shot (m).
pub fn kick(shot: Option<Instant>, now: Instant) -> f32 {
    shot.map_or(0.0, |t| KICK_M * (-now.saturating_duration_since(t).as_secs_f32() / KICK_S).exp())
}

/// In the hand of who looks from `eye` along `rot`.
pub fn held(eye: Vec3, rot: Quat, kick: f32) -> Mat4 {
    let ([right, up, forward], size) = HELD;
    // Its muzzle turns a little towards the middle of the picture.
    let turn = rot * Quat::from_rotation_y(0.07) * Quat::from_rotation_x(-0.05);
    Mat4::from_scale_rotation_translation(Vec3::splat(size), turn, eye + rot * Vec3::new(-right, up, forward - kick))
}

/// `gun` held at `eye` looks the same size through a view that magnifies by `zoom`.
pub fn unzoomed(gun: Mat4, eye: Vec3, rot: Quat, zoom: f32) -> Mat4 {
    let to = Mat4::from_rotation_translation(rot, eye);
    to * Mat4::from_scale(Vec3::new(1.0 / zoom, 1.0 / zoom, 1.0)) * to.inverse() * gun
}

/// On the car, turned to where the player looks (`None`: ahead), but never into the car.
pub fn mounted(car: &CarState, look: Option<Vec3>, kick: f32) -> Mat4 {
    let ([right, up, forward], size) = MOUNTED;
    let rot = Quat::from_array(car.rotation).normalize();
    let d = look.map_or(Vec3::Z, |d| rot.inverse() * d);
    let turn = Quat::from_rotation_y(d.x.atan2(d.z)) * Quat::from_rotation_x(-d.y.clamp(-1.0, 1.0).asin().clamp(-0.1, 1.2));
    let at = Vec3::from_array(car.position) + rot * (Vec3::new(-right, up, forward) - turn * Vec3::Z * kick);
    Mat4::from_scale_rotation_translation(Vec3::splat(size), rot * turn, at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_track3d::model::{ImageData, ModelMaterial, Part};

    fn model() -> Model {
        let part = |material, z: f32| Part {
            material,
            positions: vec![[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z + 2.0]],
            triangles: vec![[0, 1, 2]],
            ..Default::default()
        };
        let mut materials = ["PTG", "Tube", "Emissive"].map(ModelMaterial::named).to_vec();
        materials[0].image = Some(0);
        materials[1].alpha = Alpha::Blend;
        Model {
            materials,
            images: vec![ImageData::Rgba { width: 4096, height: 2048, pixels: vec![7; 4096 * 2048 * 4] }],
            parts: vec![part(0, -2.0), part(1, 0.0), part(2, 1.0)],
            ..Model::default()
        }
    }

    #[test]
    fn the_parts_are_told_apart_and_the_gun_is_one_long() {
        let g = Gun::new(&model()).unwrap();
        assert!(g.parts.iter().all(|p| p.vertices.len() == 3 && p.indices.len() == 3));
        let z = || g.parts.iter().flat_map(|p| &p.vertices).map(|v| v.position[2]);
        assert!((z().fold(f32::MIN, f32::max) - 0.5).abs() < 1e-6 && (z().fold(f32::MAX, f32::min) + 0.5).abs() < 1e-6);
        assert!(g.parts[0].vertices[0].position[2] > 0.4, "the muzzle is in front");
        let t = g.texture(TEXTURES[0]).unwrap();
        assert_eq!((t.width, t.height, t.mips[0].len(), t.mips[0][0]), (2048, 1024, 2048 * 1024 * 4, 7));
        assert!(g.texture(TEXTURES[1]).is_none() && g.texture("other").is_none());
        assert!(Gun::new(&Model { parts: Vec::new(), ..model() }).is_err());
    }

    #[test]
    fn the_gun_that_comes_along_has_its_light_apart() {
        let g = Gun::new(&glb::parse(OWN).unwrap()).unwrap();
        assert_eq!(g.parts.each_ref().map(|p| p.indices.len() / 3), [3420, 0, 262]);
        assert!(g.textures.iter().flatten().all(|t| (t.width, t.height) == (2048, 1024)) && g.textures[1].is_some());
        let light = g.textures[1].as_ref().map_or(&[][..], |t| &t.mips[0]);
        let lit = light.chunks(4).filter(|p| p[0] > 200).count();
        assert!(lit > 1000 && lit < light.len() / 8, "only the lights: {lit}");
    }

    #[test]
    fn it_points_where_the_player_looks_and_not_into_the_car() {
        let car = CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let muzzle = |m: Mat4| m.transform_vector3(Vec3::Z).normalize();
        assert!(muzzle(mounted(&car, None, 0.0)).abs_diff_eq(Vec3::Z, 1e-5));
        assert!(muzzle(mounted(&car, Some(Vec3::X), 0.0)).abs_diff_eq(Vec3::X, 1e-5));
        let up = Vec3::new(0.0, 0.6, 0.8);
        assert!(muzzle(mounted(&car, Some(up), 0.0)).abs_diff_eq(up, 1e-5));
        assert!(muzzle(mounted(&car, Some(-up), 0.0)).y > -0.11);
        let h = held(Vec3::ZERO, Quat::IDENTITY, 0.0);
        assert!(muzzle(h).x > 0.0 && muzzle(h).y > 0.0 && h.w_axis.x < 0.0, "lower right, towards the middle");
    }

    #[test]
    fn zooming_leaves_the_gun_in_the_hand() {
        let (eye, rot) = (Vec3::new(3.0, 2.0, 1.0), Quat::from_rotation_y(0.7));
        let on_screen = |m: Mat4, zoom: f32| {
            let p = rot.inverse() * (m.transform_point3(Vec3::ZERO) - eye);
            p.truncate() / p.z * zoom
        };
        let gun = held(eye, rot, 0.0);
        assert!(on_screen(unzoomed(gun, eye, rot, 3.0), 3.0).abs_diff_eq(on_screen(gun, 1.0), 1e-4));
    }

    #[test]
    fn a_shot_kicks_and_dies_away() {
        let t = Instant::now();
        assert_eq!(kick(None, t), 0.0);
        assert!((kick(Some(t), t) - KICK_M).abs() < 1e-6 && kick(Some(t), t + std::time::Duration::from_secs(1)) < 1e-4);
    }
}
