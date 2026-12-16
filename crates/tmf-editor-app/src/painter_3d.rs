//! 3D garage stage, orbital camera, car raycasting and projective UV painting (`CGameCtnPainter`).

use std::path::Path;

use glam::{Mat4, Vec3};
use tmf_gbx::archive::{Archive, NodeDump, NodeRef, Options, Value, read_archive_with};
use tmf_pak::PackSet;
use tmf_render::Camera;
use tmf_scene::{CarModel, Instance, Material, Mesh, RenderLayer, RenderScene, Vertex};
use tmf_skin::Rgba8;
use tmf_skin::paint::{Mask, blend_texel};

const GARAGE_SOLID: &str = r"Garage\Media\Solid\Garage.Solid.Gbx";
const FADE_BRUSH: &str = r"Vehicles\Media\Texture\PainterBrushFade.Texture.gbx";
const FADE_STICKER: &str = r"Vehicles\Media\Texture\PainterStickerFade.Texture.gbx";

/// Skin folder name (`painter::car_of`) -> vehicle texture marker (`VehicleModelHandle`).
fn marker_of(car_folder: &str) -> Option<&'static str> {
    Some(match car_folder {
        "American" => "speed",
        "Rally" => "rally",
        "SnowCar" => "snow",
        "SportCar" => "sport",
        "CoastCar" => "coast",
        "BayCar" => "bay",
        "StadiumCar" => "stadium",
        _ => return None,
    })
}

/// Orbital camera around the garage floor. Start view as the reference `original-lackierer-221047`: side
/// view (car front to the left), field of view of the garage camera (chunk 0x0301C012, `garage.rs` of the client);
/// pitch, target height and distance fitted to the reference (wheel bottom at 0.486 of the height, about 0.2 screen
/// heights per metre), not read from game data.
#[derive(Clone, Copy, Debug)]
pub struct OrbitCam {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub fov_deg: f32,
}

impl Default for OrbitCam {
    fn default() -> Self {
        OrbitCam { target: Vec3::new(0.0, -0.15, 0.0), yaw: std::f32::consts::FRAC_PI_2, pitch: 0.06, distance: 12.4, fov_deg: 30.0 }
    }
}

impl OrbitCam {
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw = (self.yaw - dx * 0.008).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + dy * 0.006).clamp(0.03, 1.45);
    }

    pub fn zoom(&mut self, lines: f32) {
        let factor: f32 = if lines > 0.0 { 0.88 } else { 1.0 / 0.88 };
        self.distance = (self.distance * factor.powf(lines.abs())).clamp(2.6, 20.0);
    }

    pub fn camera(&self, aspect: f32) -> Camera {
        let cp = self.pitch.cos();
        let dir = Vec3::new(self.yaw.sin() * cp, self.pitch.sin(), self.yaw.cos() * cp);
        let eye = self.target + dir * self.distance;
        let view = glam::camera::rh::view::look_to_mat4(eye, (self.target - eye).normalize(), Vec3::Y);
        let proj = glam::camera::rh::proj::directx::perspective(self.fov_deg.to_radians(), aspect.max(0.1), 0.1, 200.0);
        Camera { view, proj, position: eye }
    }

    pub fn cam_up(&self) -> Vec3 {
        let cp = self.pitch.cos();
        let forward = Vec3::new(-self.yaw.sin() * cp, -self.pitch.sin(), -self.yaw.cos() * cp);
        let right = forward.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
        right.cross(forward).try_normalize().unwrap_or(Vec3::Y)
    }

    pub fn ray(&self, cam: &Camera, px: [f32; 2], size_px: [f32; 2]) -> Option<(Vec3, Vec3)> {
        if size_px[0] <= 1.0 || size_px[1] <= 1.0 {
            return None;
        }
        let nx = (px[0] / size_px[0]) * 2.0 - 1.0;
        let ny = 1.0 - (px[1] / size_px[1]) * 2.0;
        let inv = (cam.proj * cam.view).inverse();
        let p0 = inv.project_point3(Vec3::new(nx, ny, 0.0));
        let p1 = inv.project_point3(Vec3::new(nx, ny, 1.0));
        let dir = (p1 - p0).try_normalize()?;
        Some((p0, dir))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CarHit {
    pub pos: Vec3,
    pub normal: Vec3,
    pub cam_up: Vec3,
    pub uv: [f32; 2],
    pub paintable: bool,
}

#[derive(Clone)]
struct Tri {
    p: [Vec3; 3],
    uv: [[f32; 2]; 3],
    normal: Vec3,
    center: Vec3,
    radius: f32,
    paintable: bool,
}

/// CPU triangle soup of the car's LOD-0 visual parts for exact raycast and 3D projection.
pub struct CarTarget {
    tris: Vec<Tri>,
    pub extent: f32,
}

impl CarTarget {
    pub fn from_model(model: &CarModel) -> Self {
        let is_skin = |mat_idx: u32, body: bool| -> bool {
            let Some(m) = model.materials.get(mat_idx as usize) else { return body };
            let src = m.source_path.to_ascii_lowercase();
            if src.contains("carskin") {
                return true;
            }
            m.bitmap_paths.iter().any(|b| {
                let bl = b.to_ascii_lowercase();
                bl.contains("carskin") || bl.contains("diffuse")
            })
        };
        let has_skin_mat = model.parts.iter().any(|p| p.visible && p.lod_level == 0 && is_skin(p.material, false));
        let mut tris = Vec::new();
        let mut bmin = Vec3::splat(f32::INFINITY);
        let mut bmax = Vec3::splat(f32::NEG_INFINITY);
        for part in &model.parts {
            if !part.visible || part.lod_level != 0 {
                continue;
            }
            let Some(mesh) = model.meshes.get(part.mesh as usize) else { continue };
            // Rest pose as `CarHandle::objects` draws it without wheel states: wheel-mounted parts (guards,
            // hubs) sit on their wheel pivot.
            let local = Mat4::from_cols_array_2d(&part.transform);
            let xform = match part.wheel {
                Some(i) => Mat4::from_translation(Vec3::from_array(model.wheels[usize::from(i).min(3)].pivot)) * local,
                None => local,
            };
            let paintable = if has_skin_mat { is_skin(part.material, part.body) } else { part.body };
            for tri in mesh.indices.as_chunks::<3>().0 {
                let (Some(v0), Some(v1), Some(v2)) = (
                    mesh.vertices.get(tri[0] as usize),
                    mesh.vertices.get(tri[1] as usize),
                    mesh.vertices.get(tri[2] as usize),
                ) else {
                    continue;
                };
                let p0 = xform.transform_point3(Vec3::from_array(v0.position));
                let p1 = xform.transform_point3(Vec3::from_array(v1.position));
                let p2 = xform.transform_point3(Vec3::from_array(v2.position));
                let Some(normal) = (p1 - p0).cross(p2 - p0).try_normalize() else { continue };
                let center = (p0 + p1 + p2) / 3.0;
                let radius = p0.distance(center).max(p1.distance(center)).max(p2.distance(center));
                if paintable {
                    for p in [p0, p1, p2] {
                        bmin = bmin.min(p);
                        bmax = bmax.max(p);
                    }
                }
                tris.push(Tri {
                    p: [p0, p1, p2],
                    uv: [skin_uv(v0.uv0), skin_uv(v1.uv0), skin_uv(v2.uv0)],
                    normal,
                    center,
                    radius,
                    paintable,
                });
            }
        }
        let extent = if bmin.is_finite() { (bmax - bmin).max_element().max(1.0) } else { 4.5 };
        CarTarget { tris, extent }
    }

    pub fn raycast(&self, origin: Vec3, dir: Vec3, cam_up: Vec3) -> Option<CarHit> {
        let mut best_t = f32::INFINITY;
        let mut best = None;
        for tri in &self.tris {
            if tri.normal.dot(dir) >= 0.0 {
                continue;
            }
            if let Some((t, u, v)) = moller_trumbore(origin, dir, tri.p[0], tri.p[1], tri.p[2])
                && t > 0.01
                && t < best_t
            {
                best_t = t;
                let w = 1.0 - u - v;
                let uv = [
                    w * tri.uv[0][0] + u * tri.uv[1][0] + v * tri.uv[2][0],
                    w * tri.uv[0][1] + u * tri.uv[1][1] + v * tri.uv[2][1],
                ];
                best = Some(CarHit {
                    pos: origin + dir * t,
                    normal: tri.normal,
                    cam_up,
                    uv,
                    paintable: tri.paintable,
                });
            }
        }
        best
    }

    /// Binary UV island mask (`w * h`) covering all paintable car triangles (`GutterCreateBitmap`).
    pub fn uv_island_mask(&self, w: u32, h: u32) -> Vec<bool> {
        let mut valid = vec![false; (w * h) as usize];
        let (wf, hf) = (w as f32, h as f32);
        for tri in &self.tris {
            if !tri.paintable {
                continue;
            }
            let uv0 = [tri.uv[0][0] * wf, tri.uv[0][1] * hf];
            let uv1 = [tri.uv[1][0] * wf, tri.uv[1][1] * hf];
            let uv2 = [tri.uv[2][0] * wf, tri.uv[2][1] * hf];
            let x0 = uv0[0].min(uv1[0]).min(uv2[0]).floor() as i32 - 1;
            let x1 = uv0[0].max(uv1[0]).max(uv2[0]).ceil() as i32 + 1;
            let y0 = uv0[1].min(uv1[1]).min(uv2[1]).floor() as i32 - 1;
            let y1 = uv0[1].max(uv1[1]).max(uv2[1]).ceil() as i32 + 1;
            if (x1 - x0) > w as i32 * 2 || (y1 - y0) > h as i32 * 2 {
                continue;
            }
            let area = edge_fn(uv0, uv1, uv2);
            if area.abs() < 1e-4 {
                continue;
            }
            for y in y0..y1 {
                let wy = y.rem_euclid(h as i32) as u32;
                for x in x0..x1 {
                    let p = [x as f32 + 0.5, y as f32 + 0.5];
                    let w0 = edge_fn(uv1, uv2, p) / area;
                    let w1 = edge_fn(uv2, uv0, p) / area;
                    let w2 = edge_fn(uv0, uv1, p) / area;
                    if w0 >= -0.05 && w1 >= -0.05 && w2 >= -0.05 {
                        let wx = x.rem_euclid(w as i32) as u32;
                        valid[(wy * w + wx) as usize] = true;
                    }
                }
            }
        }
        valid
    }

    /// Projects a brush or sticker bitmap onto the car triangles around `hit` (`PaintWithAlpha_PC2`).
    #[allow(clippy::too_many_arguments)]
    pub fn project_stamp(
        &self,
        hit: &CarHit,
        world_radius: f32,
        angle: f32,
        stamp: &Rgba8,
        tint_alpha_mask: Option<[u8; 3]>,
        opacity: f32,
        gloss: f32,
        sub_mask: Option<&Rgba8>,
        fade: Option<&Mask>,
        dst: &mut Rgba8,
        touched: &mut [u32],
        stamp_id: u32,
        mirror_x: bool,
    ) {
        if !hit.paintable || stamp.width == 0 || stamp.height == 0 || world_radius <= 1e-4 {
            return;
        }
        let n = hit.normal;
        let ref_up = if n.y.abs() < 0.92 {
            Vec3::Y
        } else {
            (hit.cam_up - n * hit.cam_up.dot(n)).try_normalize().unwrap_or(Vec3::Z)
        };
        let raw_right = ref_up.cross(n).try_normalize().unwrap_or(Vec3::X);
        let raw_up = n.cross(raw_right).try_normalize().unwrap_or(Vec3::Y);
        let (s, c) = angle.sin_cos();
        let mut r_vec = raw_right * c + raw_up * s;
        let u_vec = -raw_right * s + raw_up * c;
        if mirror_x {
            r_vec = -r_vec;
        }
        let (sw, sh) = (stamp.width as f32, stamp.height as f32);
        let (half_w, half_h) = if sw >= sh {
            (world_radius, world_radius * sh / sw)
        } else {
            (world_radius * sw / sh, world_radius)
        };
        let bound_r = half_w.hypot(half_h);
        let depth_lim = bound_r * 0.9;
        let (tw, th) = (dst.width, dst.height);
        let (twf, thf) = (tw as f32, th as f32);

        for tri in &self.tris {
            if !tri.paintable {
                continue;
            }
            let facing = tri.normal.dot(n);
            if facing <= 0.05 {
                continue;
            }
            if tri.center.distance_squared(hit.pos) > (bound_r + tri.radius + depth_lim).powi(2) {
                continue;
            }
            let facing_fade = ((facing - 0.05) / 0.35).clamp(0.0, 1.0);
            let uv0 = [tri.uv[0][0] * twf, tri.uv[0][1] * thf];
            let uv1 = [tri.uv[1][0] * twf, tri.uv[1][1] * thf];
            let uv2 = [tri.uv[2][0] * twf, tri.uv[2][1] * thf];
            let x0 = uv0[0].min(uv1[0]).min(uv2[0]).floor() as i32 - 1;
            let x1 = uv0[0].max(uv1[0]).max(uv2[0]).ceil() as i32 + 1;
            let y0 = uv0[1].min(uv1[1]).min(uv2[1]).floor() as i32 - 1;
            let y1 = uv0[1].max(uv1[1]).max(uv2[1]).ceil() as i32 + 1;
            if (x1 - x0) > tw as i32 * 2 || (y1 - y0) > th as i32 * 2 {
                continue;
            }
            let area = edge_fn(uv0, uv1, uv2);
            if area.abs() < 1e-4 {
                continue;
            }
            for raw_y in y0..y1 {
                let y = raw_y.rem_euclid(th as i32) as u32;
                for raw_x in x0..x1 {
                    let x = raw_x.rem_euclid(tw as i32) as u32;
                    let idx = (y * tw + x) as usize;
                    if touched[idx] == stamp_id {
                        continue;
                    }
                    let p = [raw_x as f32 + 0.5, raw_y as f32 + 0.5];
                    let w0 = edge_fn(uv1, uv2, p) / area;
                    let w1 = edge_fn(uv2, uv0, p) / area;
                    let w2 = edge_fn(uv0, uv1, p) / area;
                    if w0 < -0.02 || w1 < -0.02 || w2 < -0.02 {
                        continue;
                    }
                    let q = tri.p[0] * w0 + tri.p[1] * w1 + tri.p[2] * w2;
                    let d = q - hit.pos;
                    let lx = d.dot(r_vec) / half_w;
                    let ly = -d.dot(u_vec) / half_h;
                    let lz = d.dot(n).abs() / depth_lim;
                    if lx.abs() >= 1.0 || ly.abs() >= 1.0 || lz >= 1.0 {
                        continue;
                    }
                    let su = (lx * 0.5 + 0.5).clamp(0.0, 1.0);
                    let sv = (ly * 0.5 + 0.5).clamp(0.0, 1.0);
                    let px = sample_rgba(stamp, su, sv);
                    let mut a = (px[3] as f32 / 255.0) * opacity * facing_fade * (1.0 - lz * lz);
                    if let Some(f) = fade {
                        a *= sample_mask(f, su, sv);
                    }
                    if let Some(sub) = sub_mask {
                        let mx = (x * sub.width / tw).min(sub.width - 1);
                        let my = (y * sub.height / th).min(sub.height - 1);
                        // PaintWithAlpha_PC2: mul_sat r0.a, r0, t3.b (blue channel)
                        a *= sub.pixel(mx, my)[2] as f32 / 255.0;
                    }
                    if a <= 0.002 {
                        continue;
                    }
                    touched[idx] = stamp_id;
                    let rgb = tint_alpha_mask.unwrap_or([px[0], px[1], px[2]]);
                    let o = idx * 4;
                    let mut out = [dst.data[o], dst.data[o + 1], dst.data[o + 2], dst.data[o + 3]];
                    blend_texel(&mut out, rgb, a, gloss);
                    dst.data[o..o + 4].copy_from_slice(&out);
                }
            }
        }
    }
}

pub fn mirror_hit(hit: CarHit) -> CarHit {
    CarHit {
        pos: Vec3::new(-hit.pos.x, hit.pos.y, hit.pos.z),
        normal: Vec3::new(-hit.normal.x, hit.normal.y, hit.normal.z),
        cam_up: Vec3::new(-hit.cam_up.x, hit.cam_up.y, hit.cam_up.z),
        uv: [1.0 - hit.uv[0], hit.uv[1]],
        paintable: hit.paintable,
    }
}

/// Mesh `uv0` -> skin texture coordinate (v down the DDS rows). The pack meshes store v bottom-up; the
/// renderer flips it the same way (`tmf_render::scene::convert_vertex`), so painting must too.
fn skin_uv(uv: [f32; 2]) -> [f32; 2] {
    [uv[0], 1.0 - uv[1]]
}

fn edge_fn(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (c[0] - a[0]) * (b[1] - a[1]) - (c[1] - a[1]) * (b[0] - a[0])
}

fn moller_trumbore(orig: Vec3, dir: Vec3, v0: Vec3, v1: Vec3, v2: Vec3) -> Option<(f32, f32, f32)> {
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-7 {
        return None;
    }
    let inv_det = 1.0 / det;
    let s = orig - v0;
    let u = s.dot(p) * inv_det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = dir.dot(q) * inv_det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv_det;
    Some((t, u, v))
}

fn sample_rgba(img: &Rgba8, u: f32, v: f32) -> [u8; 4] {
    let x = (u * (img.width - 1) as f32).clamp(0.0, (img.width - 1) as f32);
    let y = (v * (img.height - 1) as f32).clamp(0.0, (img.height - 1) as f32);
    let (x0, y0) = (x as u32, y as u32);
    let (x1, y1) = ((x0 + 1).min(img.width - 1), (y0 + 1).min(img.height - 1));
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let p00 = img.pixel(x0, y0);
    let p10 = img.pixel(x1, y0);
    let p01 = img.pixel(x0, y1);
    let p11 = img.pixel(x1, y1);
    std::array::from_fn(|c| {
        let top = p00[c] as f32 * (1.0 - tx) + p10[c] as f32 * tx;
        let bot = p01[c] as f32 * (1.0 - tx) + p11[c] as f32 * tx;
        (top * (1.0 - ty) + bot * ty + 0.5) as u8
    })
}

fn sample_mask(m: &Mask, u: f32, v: f32) -> f32 {
    if m.width == 0 || m.height == 0 {
        return 1.0;
    }
    let x = ((u * m.width as f32) as u32).min(m.width - 1);
    let y = ((v * m.height as f32) as u32).min(m.height - 1);
    m.data[(y * m.width + x) as usize] as f32 / 255.0
}

pub fn load_fade_masks(packs: &Path) -> (Option<Mask>, Option<Mask>) {
    let Ok(set) = PackSet::open(packs) else { return (None, None) };
    let mut textures = tmf_menu::texture::Textures::new(&set);
    let mut load_one = |p: &str| -> Option<Mask> {
        let idx = textures.get(p)?;
        let tex = textures.images.get(idx)?;
        let all_opaque = tex.pixels.as_chunks::<4>().0.iter().all(|c| c[3] == 255);
        Some(Mask {
            width: tex.width,
            height: tex.height,
            data: tex.pixels.as_chunks::<4>().0.iter().map(|c| if all_opaque { c[0] } else { c[3] }).collect(),
        })
    };
    (load_one(FADE_BRUSH), load_one(FADE_STICKER))
}

#[cfg(feature = "fv")]
pub fn load_car_model(packs: &Path, car_folder: &str) -> Option<CarModel> {
    let marker = marker_of(car_folder)?;
    for id in 0..=9u8 {
        let Ok(h) = tmf_physics::sandbox::VehicleModelHandle::load(packs, id) else { continue };
        let counts = h.counts();
        let hit = (0..counts.materials).filter_map(|m| h.material(m).ok()).any(|m| {
            m.source_path.to_ascii_lowercase().contains(marker)
                || m.bitmap_paths.iter().any(|b| b.to_ascii_lowercase().contains(marker))
        });
        if hit {
            return tmf_physics::visuals::read_car_model(&h).ok();
        }
    }
    None
}

#[cfg(not(feature = "fv"))]
pub fn load_car_model(_packs: &Path, _car_folder: &str) -> Option<CarModel> {
    None
}

pub fn load_garage_scene(packs: &Path) -> Option<RenderScene> {
    let set = PackSet::open(packs).ok()?;
    let r = set.resolve(GARAGE_SOLID)?;
    let a = read_archive_with(set.open_stream_ref(r).ok()?, &Options { keep_skipped: true, ..Options::default() });
    let root = a.root()?;
    let tree = root.chunk(0x0900_5011)?.field("tree")?.as_node()?;
    let mut parts = Vec::new();
    walk(&a, GARAGE_SOLID, tree, Mat4::IDENTITY, &mut parts, 0);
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

fn node(a: &Archive, r: NodeRef) -> Option<&NodeDump> {
    a.nodes.get(&r.index()?)
}

fn walk(a: &Archive, path: &str, r: NodeRef, parent: Mat4, out: &mut Vec<(Mesh, Material, Mat4)>, depth: u32) {
    let Some(n) = node(a, r).filter(|_| depth < 16) else { return };
    let loc = n.chunk(0x0904_f01a).and_then(|c| c.field("location")).and_then(Value::as_floats);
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
    let uv = geo.field("tex_coords").and_then(Value::as_list).and_then(|l| l.first()).and_then(Value::as_struct).and_then(|s| {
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

/// Renders UTF-8 text into a white RGBA mask using the game's bitmap font from `MenuSet`.
pub fn render_text_bitmap(font: &tmf_menu::scene::Font, pages: &[tmf_menu::draw::Rgba], text: &str) -> Option<Rgba8> {
    let scale_y = 128.0 / tmf_menu::scene::FONT_LINE;
    let scale_x = scale_y * font.aspect;
    let mut width_px = 0.0f32;
    let mut glyph_runs = Vec::new();
    for ch in text.chars() {
        let Some(g) = font.glyphs.get(&(ch as u32)).or_else(|| font.glyphs.get(&(' ' as u32))) else {
            continue;
        };
        glyph_runs.push((width_px, *g));
        width_px += g.advance * scale_x;
    }
    if glyph_runs.is_empty() {
        return None;
    }
    let w = (width_px.ceil() as u32).clamp(16, 1024);
    let h = 160u32;
    let base_y = h as f32 * font.metrics.ascent_ratio;
    let mut out = Rgba8::new(w, h, [255, 255, 255, 0]);
    for (pen_x, g) in glyph_runs {
        let Some(Some(tex_idx)) = font.pages.get(g.page).copied() else { continue };
        let Some(page) = pages.get(tex_idx) else { continue };
        let gx0 = (pen_x + g.xoff * scale_x).floor() as i32;
        let gw = (g.width * scale_x).ceil().max(1.0) as i32;
        let y_bot = base_y - (g.yoff + font.metrics.cell_shift * tmf_menu::scene::FONT_LINE) * scale_y;
        let gh = (g.height * scale_y).ceil().max(1.0) as i32;
        let gy0 = (y_bot - gh as f32).floor() as i32;
        let (v0, v1) = (1.0 - g.uv[1], 1.0 - g.uv[3]);
        for py in 0..gh {
            let dy = gy0 + py;
            if dy < 0 || dy >= h as i32 {
                continue;
            }
            let v = v0 + (py as f32 / gh as f32) * (v1 - v0);
            let sy = ((v.clamp(0.0, 1.0) * (page.height - 1) as f32) as u32).min(page.height - 1);
            for px in 0..gw {
                let dx = gx0 + px;
                if dx < 0 || dx >= w as i32 {
                    continue;
                }
                let u = g.uv[0] + (px as f32 / gw as f32) * (g.uv[2] - g.uv[0]);
                let sx = ((u.clamp(0.0, 1.0) * (page.width - 1) as f32) as u32).min(page.width - 1);
                let src = &page.pixels[((sy * page.width + sx) * 4) as usize..];
                let o = ((dy as u32 * w + dx as u32) * 4) as usize;
                out.data[o + 3] = out.data[o + 3].max(src[3]);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::{CarPart, CarWheel};

    fn quad_car() -> CarModel {
        let mesh = Mesh {
            vertices: vec![
                Vertex { position: [-1.0, 0.5, -1.0], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.1, 0.1] },
                Vertex { position: [1.0, 0.5, -1.0], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.9, 0.1] },
                Vertex { position: [1.0, 0.5, 1.0], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.9, 0.9] },
                Vertex { position: [-1.0, 0.5, 1.0], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.1, 0.9] },
            ],
            indices: vec![0, 2, 1, 0, 3, 2],
        };
        CarModel {
            meshes: vec![mesh],
            materials: vec![Material { source_path: "StadiumCarSkin.Material.Gbx".into(), ..Default::default() }],
            parts: vec![CarPart {
                mesh: 0,
                material: 0,
                wheel: None,
                spins: false,
                transform: Mat4::IDENTITY.to_cols_array_2d(),
                visible: true,
                lod_level: 0,
                lod_far_distance: 0.0,
                name: "Body".into(),
                body: true,
            }],
            wheels: [CarWheel::default(); 4],
            mesh_uv1: vec![None],
            body_pivot: [0.0; 3],
        }
    }

    #[test]
    fn ray_through_screen_pixel_hits_the_triangle_under_it() {
        let target = CarTarget::from_model(&quad_car());
        let cam_ctl = OrbitCam { target: Vec3::new(0.0, 0.5, 0.0), yaw: 0.3, pitch: 0.9, distance: 4.0, fov_deg: 38.0 };
        let size = [1600.0, 900.0];
        let cam = cam_ctl.camera(size[0] / size[1]);
        // The quad maps x -1..1 -> u 0.1..0.9 and z -1..1 -> v 0.1..0.9.
        for p in [Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.5, 0.5, -0.25), Vec3::new(-0.7, 0.5, 0.6)] {
            let ndc = (cam.proj * cam.view).project_point3(p);
            let px = [(ndc.x + 1.0) * 0.5 * size[0], (1.0 - ndc.y) * 0.5 * size[1]];
            let (o, d) = cam_ctl.ray(&cam, px, size).expect("ray");
            let hit = target.raycast(o, d, cam_ctl.cam_up()).expect("hit");
            assert!(hit.pos.distance(p) < 1e-3, "{p} -> {}", hit.pos);
            // What the renderer samples there: its own conversion of the interpolated mesh uv0.
            let mesh_uv = [0.5 + 0.4 * p.x, 0.5 + 0.4 * p.z];
            let v = Vertex { position: p.to_array(), normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: mesh_uv };
            let want = tmf_render::scene::convert_vertex(&v, [0.0; 2], [0.0; 2]).uv0;
            assert!((hit.uv[0] - want[0]).abs() < 1e-3 && (hit.uv[1] - want[1]).abs() < 1e-3, "{:?} vs {want:?}", hit.uv);
        }
        // Image centre: the camera aims at `target`.
        let (o, d) = cam_ctl.ray(&cam, [800.0, 450.0], size).expect("ray");
        let hit = target.raycast(o, d, cam_ctl.cam_up()).expect("centre hit");
        let ndc = (cam.proj * cam.view).project_point3(hit.pos);
        assert!(ndc.x.abs() < 1e-3 && ndc.y.abs() < 1e-3);
    }

    #[test]
    fn wheel_mounted_skin_parts_sit_on_their_pivot() {
        let mut car = quad_car();
        car.parts[0].wheel = Some(1);
        car.parts[0].body = false;
        car.wheels[1].pivot = [3.0, 0.0, 2.0];
        let target = CarTarget::from_model(&car);
        assert!(target.raycast(Vec3::new(0.0, 3.0, 0.0), Vec3::NEG_Y, Vec3::Z).is_none());
        let hit = target.raycast(Vec3::new(3.0, 3.0, 2.0), Vec3::NEG_Y, Vec3::Z).expect("guard on its pivot");
        assert!(hit.paintable);
    }

    #[test]
    fn raycast_and_project_stamp_on_car_surface() {
        let target = CarTarget::from_model(&quad_car());
        let hit = target.raycast(Vec3::new(0.4, 3.0, 0.0), Vec3::NEG_Y, Vec3::Z).expect("hit");
        assert!(hit.paintable);
        assert!((hit.pos.y - 0.5).abs() < 1e-4);
        let stamp = Rgba8::new(8, 8, [255, 255, 255, 255]);
        let mut dst = Rgba8::new(64, 64, [20, 20, 20, 128]);
        let mut touched = vec![0u32; 64 * 64];
        target.project_stamp(&hit, 0.4, 0.0, &stamp, Some([240, 200, 10]), 1.0, 1.0, None, None, &mut dst, &mut touched, 1, false);
        target.project_stamp(&mirror_hit(hit), 0.4, 0.0, &stamp, Some([240, 200, 10]), 1.0, 1.0, None, None, &mut dst, &mut touched, 2, true);
        let right_px = dst.pixel((0.7 * 64.0) as u32, 32);
        let left_px = dst.pixel((0.3 * 64.0) as u32, 32);
        assert_eq!(right_px, [240, 200, 10, 255]);
        assert_eq!(left_px, [240, 200, 10, 255]);
    }
}
