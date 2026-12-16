//! Synthetic scene at the scale of C15-Speed (~1500 meshes, ~9000 instances, ~1.3M triangles,
//! ~550 materials, a few hundred textures) with procedural textures and a test lightmap.

use std::f32::consts::{PI, TAU};

use glam::{Mat4, Quat, Vec3};
use tmf_scene::{Instance, Material, Mesh, RenderLayer, RenderScene, Vertex};

use crate::renderer::{LightmapData, LightmapEncoding, SceneExtras};
use crate::texture::{TexFormat, TextureError, TextureImage, TextureSource, bc1_block, to_rgb565};

#[derive(Clone, Copy, Debug)]
pub struct SynthParams {
    pub meshes: usize,
    pub instances: usize,
    pub materials: usize,
    pub seed: u64,
}

impl Default for SynthParams {
    fn default() -> Self {
        SynthParams {
            meshes: 1500,
            instances: 9000,
            materials: 550,
            seed: 15,
        }
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }
    fn f(&mut self) -> f32 {
        (self.next() % 1_000_000) as f32 / 1_000_000.0
    }
}

fn v(p: Vec3, n: Vec3, uv: [f32; 2], shade: f32) -> Vertex {
    Vertex {
        position: p.to_array(),
        normal: n.to_array(),
        color: [shade, shade, shade, 1.0],
        uv0: uv,
    }
}

/// a, b, c, d counter-clockwise seen from outside.
fn quad(m: &mut Mesh, ps: [Vec3; 4], n: Vec3, uvs: [[f32; 2]; 4], shade: f32) {
    let base = m.vertices.len() as u32;
    for (p, uv) in ps.iter().zip(uvs) {
        m.vertices.push(v(*p, n, uv, shade));
    }
    let flip = (ps[1] - ps[0]).cross(ps[2] - ps[0]).dot(n) < 0.0;
    if flip {
        m.indices
            .extend([base, base + 2, base + 1, base, base + 3, base + 2]);
    } else {
        m.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

fn block_mesh(rng: &mut Rng, nx: u32, nz: u32, h: f32) -> Mesh {
    let mut m = Mesh::default();
    let amp = rng.f() * 1.5;
    let fx = 0.5 + rng.f() * 2.0;
    let height =
        |x: f32, z: f32| h + amp * ((x / 32.0 * fx * TAU).sin() * (z / 32.0 * fx * PI).cos());
    for iz in 0..nz {
        for ix in 0..nx {
            let x0 = ix as f32 / nx as f32 * 32.0 - 16.0;
            let x1 = (ix + 1) as f32 / nx as f32 * 32.0 - 16.0;
            let z0 = iz as f32 / nz as f32 * 32.0 - 16.0;
            let z1 = (iz + 1) as f32 / nz as f32 * 32.0 - 16.0;
            let p = |x: f32, z: f32| Vec3::new(x, height(x, z), z);
            let uv = |x: f32, z: f32| [x / 8.0, z / 8.0];
            let (a, b, c, d) = (p(x0, z0), p(x0, z1), p(x1, z1), p(x1, z0));
            let n = (b - a).cross(d - a).normalize_or(Vec3::Y);
            let n = if n.y < 0.0 { -n } else { n };
            quad(
                &mut m,
                [a, b, c, d],
                n,
                [uv(x0, z0), uv(x0, z1), uv(x1, z1), uv(x1, z0)],
                1.0,
            );
        }
    }
    let s = 16.0;
    let sides = [
        (
            Vec3::X,
            [
                Vec3::new(s, 0.0, -s),
                Vec3::new(s, 0.0, s),
                Vec3::new(s, h, s),
                Vec3::new(s, h, -s),
            ],
        ),
        (
            -Vec3::X,
            [
                Vec3::new(-s, 0.0, s),
                Vec3::new(-s, 0.0, -s),
                Vec3::new(-s, h, -s),
                Vec3::new(-s, h, s),
            ],
        ),
        (
            Vec3::Z,
            [
                Vec3::new(s, 0.0, s),
                Vec3::new(-s, 0.0, s),
                Vec3::new(-s, h, s),
                Vec3::new(s, h, s),
            ],
        ),
        (
            -Vec3::Z,
            [
                Vec3::new(-s, 0.0, -s),
                Vec3::new(s, 0.0, -s),
                Vec3::new(s, h, -s),
                Vec3::new(-s, h, -s),
            ],
        ),
    ];
    for (n, ps) in sides {
        quad(
            &mut m,
            ps,
            n,
            [[0.0, h / 8.0], [4.0, h / 8.0], [4.0, 0.0], [0.0, 0.0]],
            0.8,
        );
    }
    m
}

fn tower_mesh(seg: u32, rings: u32, r: f32, h: f32) -> Mesh {
    let mut m = Mesh::default();
    for k in 0..rings {
        let y0 = k as f32 / rings as f32 * h;
        let y1 = (k + 1) as f32 / rings as f32 * h;
        for i in 0..seg {
            let a0 = i as f32 / seg as f32 * std::f32::consts::TAU;
            let a1 = (i + 1) as f32 / seg as f32 * std::f32::consts::TAU;
            let p = |a: f32, y: f32| Vec3::new(a.cos() * r, y, a.sin() * r);
            let n = Vec3::new(((a0 + a1) * 0.5).cos(), 0.0, ((a0 + a1) * 0.5).sin());
            let u0 = i as f32 / seg as f32 * 4.0;
            let u1 = (i + 1) as f32 / seg as f32 * 4.0;
            quad(
                &mut m,
                [p(a0, y0), p(a0, y1), p(a1, y1), p(a1, y0)],
                n,
                [
                    [u0, y0 / 8.0],
                    [u0, y1 / 8.0],
                    [u1, y1 / 8.0],
                    [u1, y0 / 8.0],
                ],
                0.9,
            );
        }
    }
    m
}

fn plane_mesh(vertical: bool) -> Mesh {
    let mut m = Mesh::default();
    if vertical {
        quad(
            &mut m,
            [
                Vec3::new(-16.0, 0.0, 0.0),
                Vec3::new(16.0, 0.0, 0.0),
                Vec3::new(16.0, 8.0, 0.0),
                Vec3::new(-16.0, 8.0, 0.0),
            ],
            Vec3::Z,
            [[0.0, 1.0], [4.0, 1.0], [4.0, 0.0], [0.0, 0.0]],
            1.0,
        );
    } else {
        quad(
            &mut m,
            [
                Vec3::new(-16.0, 0.0, -16.0),
                Vec3::new(-16.0, 0.0, 16.0),
                Vec3::new(16.0, 0.0, 16.0),
                Vec3::new(16.0, 0.0, -16.0),
            ],
            Vec3::Y,
            [[0.0, 0.0], [0.0, 4.0], [4.0, 4.0], [4.0, 0.0]],
            1.0,
        );
    }
    m
}

/// Unit UV sphere; also the car placeholder.
pub fn sphere_mesh(rings: u32, segs: u32) -> Mesh {
    let mut m = Mesh::default();
    for r in 0..=rings {
        let th = r as f32 / rings as f32 * std::f32::consts::PI;
        for s in 0..=segs {
            let ph = s as f32 / segs as f32 * std::f32::consts::TAU;
            let n = Vec3::new(th.sin() * ph.cos(), th.cos(), th.sin() * ph.sin());
            m.vertices.push(v(
                n,
                n,
                [s as f32 / segs as f32, r as f32 / rings as f32],
                1.0,
            ));
        }
    }
    let w = segs + 1;
    for r in 0..rings {
        for s in 0..segs {
            let (a, b, c, d) = (
                r * w + s,
                (r + 1) * w + s,
                (r + 1) * w + s + 1,
                r * w + s + 1,
            );
            m.indices.extend([a, d, b, b, d, c]);
        }
    }
    m
}

fn material_kind(i: usize) -> &'static str {
    match i % 50 {
        0 | 25 => "Fence",
        1 => "PalmTree",
        2 => "WindowGlass",
        3 => "LightGlow",
        4 => "Water",
        _ => "Road",
    }
}

/// The last material is the sky (background layer, two instances).
pub fn scene(p: SynthParams) -> RenderScene {
    let mut rng = Rng(p.seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut meshes = Vec::with_capacity(p.meshes + 1);
    for i in 0..p.meshes {
        let m = match i % 10 {
            7 => {
                let (seg, rings, r, h) = (
                    rng.range(8, 24),
                    rng.range(2, 6),
                    1.0 + rng.f() * 3.0,
                    8.0 + rng.f() * 24.0,
                );
                tower_mesh(seg, rings, r, h)
            }
            8 => plane_mesh(i % 20 == 8),
            _ => {
                let (nx, nz, h) = (rng.range(4, 12), rng.range(4, 12), 2.0 + rng.f() * 6.0);
                block_mesh(&mut rng, nx, nz, h)
            }
        };
        meshes.push(m);
    }
    let mut sky = sphere_mesh(16, 32);
    // dome is seen from inside
    for t in sky.indices.as_chunks_mut::<3>().0 {
        t.swap(1, 2);
    }
    for v in &mut sky.vertices {
        for c in &mut v.position {
            *c *= 500.0;
        }
    }
    let sky_mesh = meshes.len() as u32;
    meshes.push(sky);

    let materials: Vec<Material> = (0..p.materials)
        .map(|i| {
            let last = i + 1 == p.materials;
            let kind = if last { "Sky" } else { material_kind(i) };
            let tex = match kind {
                "Road" => i % 270,
                _ => i % 12,
            };
            Material {
                source_path: format!("Synth\\Media\\Material\\{kind}{i}.Material.Gbx"),
                bitmap_paths: vec![format!("Synth\\Media\\Texture\\{kind}{tex}.Texture.Gbx")],
                surface_id: (i % 17) as u8,
                water: kind == "Water",
            }
        })
        .collect();

    let (nx, nz) = (48i32, 32i32);
    let mut instances = Vec::with_capacity(p.instances + 2);
    for k in 0..p.instances {
        let mesh = (rng.next() % p.meshes as u64) as u32;
        // material mostly follows the mesh, as in the game
        let material = match mesh % 10 {
            8 if mesh % 20 == 8 => (2 + 50 * (mesh as usize % 10)) % (p.materials - 1),
            8 => (4 + 50 * (mesh as usize % 10)) % (p.materials - 1),
            _ => (mesh as usize * 7 + k % 3) % (p.materials - 1),
        } as u32;
        let cx = (rng.next() % nx as u64) as i32;
        let cz = (rng.next() % nz as u64) as i32;
        let layer = (rng.next() % 4) as f32;
        let t = Vec3::new(
            cx as f32 * 32.0 - 245.0,
            layer * 8.0 - 8.0 + (cx as f32 * 0.3).sin() * 10.0,
            cz as f32 * 32.0 - 8.0,
        );
        let rot = Quat::from_rotation_y((rng.next() % 4) as f32 * std::f32::consts::FRAC_PI_2);
        instances.push(Instance {
            mesh,
            material,
            transform: Mat4::from_rotation_translation(rot, t).to_cols_array_2d(),
            layer: RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        });
    }
    for _ in 0..2 {
        instances.push(Instance {
            mesh: sky_mesh,
            material: (p.materials - 1) as u32,
            transform: Mat4::IDENTITY.to_cols_array_2d(),
            layer: RenderLayer::Background,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        });
    }
    RenderScene {
        map_name: "Synth".into(),
        meshes,
        materials,
        instances,
    }
}

/// Centre and half extent.
pub fn scene_center() -> (Vec3, Vec3) {
    (Vec3::new(520.0, 10.0, 500.0), Vec3::new(770.0, 30.0, 510.0))
}

/// `…\{Kind}{n}.Texture.Gbx`: Fence/PalmTree BC3 with holes, WindowGlass BC3 translucent,
/// Sky RGBA8, otherwise BC1 (every tenth RGBA8 without mips to exercise mip generation).
pub struct SynthTextures {
    /// Simulated pack access time per texture.
    pub delay: std::time::Duration,
}

impl TextureSource for SynthTextures {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        let name = path.rsplit('\\').next().unwrap_or(path);
        let name = name.split('.').next().unwrap_or(name);
        let digits = name.trim_start_matches(|c: char| !c.is_ascii_digit());
        let kind = &name[..name.len() - digits.len()];
        let n: u32 = digits
            .parse()
            .map_err(|_| TextureError::Failed(format!("not a synth name: {path}")))?;
        let hue = (n as f32 * 0.137).fract();
        let base = hsv(hue, 0.45, 0.85);
        let dark = hsv(hue, 0.6, 0.45);
        Ok(match kind {
            "Fence" | "PalmTree" => bc3_texture(256, base, dark, true),
            "WindowGlass" => bc3_texture(256, [180, 220, 255], [120, 160, 200], false),
            "Sky" => sky_texture(),
            _ if n % 10 == 9 => rgba_texture(128 << (n % 3), base, dark),
            _ => bc1_texture(128 << (n % 4), base, dark, n),
        })
    }
}

fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - f * s), v * (1.0 - (1.0 - f) * s));
    let (r, g, b) = match i as i32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]
}

fn mip_count(size: u32) -> u32 {
    32 - size.leading_zeros()
}

fn bc1_texture(size: u32, a: [u8; 3], b: [u8; 3], n: u32) -> TextureImage {
    let c0 = to_rgb565(a[0], a[1], a[2]).max(to_rgb565(b[0], b[1], b[2]));
    let c1 = to_rgb565(a[0], a[1], a[2]).min(to_rgb565(b[0], b[1], b[2]));
    let (c0, c1) = if c0 == c1 {
        (c0 | 0x20, c1 & !0x20)
    } else {
        (c0, c1)
    };
    let mut mips = Vec::new();
    for level in 0..mip_count(size) {
        let s = (size >> level).max(1);
        let blocks = s.div_ceil(4);
        let mut data = Vec::with_capacity((blocks * blocks * 8) as usize);
        for by in 0..blocks {
            for bx in 0..blocks {
                // pattern in level-0 texels so mips match
                let scale = 1 << level;
                let (x, y) = (bx * 4 * scale, by * 4 * scale);
                let idx = match n % 3 {
                    0 => ((x / 32 + y / 32) % 2) * 0x5555_5555,
                    1 => ((y / 16) % 2) * 0xffff_ffff,
                    _ => (((x / 64) ^ (y / 8)) % 4) * 0x5555_5555 / 3 * 2,
                };
                let idx = if level >= 5 { 0xaaaa_aaaa } else { idx };
                data.extend_from_slice(&bc1_block(c0, c1, idx));
            }
        }
        mips.push(data);
    }
    TextureImage {
        format: TexFormat::Bc1,
        width: size,
        height: size,
        mips,
        cube: false,
    }
}

/// `holes`: alpha 0/255 grid (alpha test), otherwise alpha ~0.35 (glass).
fn bc3_texture(size: u32, a: [u8; 3], b: [u8; 3], holes: bool) -> TextureImage {
    let c0 = to_rgb565(a[0], a[1], a[2]).max(to_rgb565(b[0], b[1], b[2]).saturating_add(1));
    let c1 = to_rgb565(b[0], b[1], b[2]).min(c0 - 1);
    let mut mips = Vec::new();
    for level in 0..mip_count(size) {
        let s = (size >> level).max(1);
        let blocks = s.div_ceil(4);
        let mut data = Vec::with_capacity((blocks * blocks * 16) as usize);
        for by in 0..blocks {
            for bx in 0..blocks {
                let scale = 1 << level;
                let (x, y) = (bx * 4 * scale, by * 4 * scale);
                let alpha: u8 = if holes {
                    let bar = (x % 32) < 8 || (y % 32) < 8;
                    if bar || level >= 4 { 255 } else { 0 }
                } else {
                    90
                };
                let mut blk = [0u8; 16];
                blk[0] = alpha;
                blk[1] = alpha;
                blk[8..].copy_from_slice(&bc1_block(
                    c0,
                    c1,
                    if (x / 16 + y / 16) % 2 == 0 {
                        0
                    } else {
                        0x5555_5555
                    },
                ));
                data.extend_from_slice(&blk);
            }
        }
        mips.push(data);
    }
    TextureImage {
        format: TexFormat::Bc3,
        width: size,
        height: size,
        mips,
        cube: false,
    }
}

/// No mips, like TGA files in the packs.
fn rgba_texture(size: u32, a: [u8; 3], b: [u8; 3]) -> TextureImage {
    let mut px = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let t =
                (((x as f32 * 0.11).sin() + (y as f32 * 0.07).cos()) * 0.25 + 0.5).clamp(0.0, 1.0);
            for c in 0..3 {
                px.push((f32::from(a[c]) * t + f32::from(b[c]) * (1.0 - t)) as u8);
            }
            px.push(255);
        }
    }
    TextureImage {
        format: TexFormat::Rgba8,
        width: size,
        height: size,
        mips: vec![px],
        cube: false,
    }
}

fn sky_texture() -> TextureImage {
    let (w, h) = (64u32, 64u32);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let t = y as f32 / h as f32;
        for _ in 0..w {
            px.extend_from_slice(&[
                (110.0 + 120.0 * t) as u8,
                (160.0 + 70.0 * t) as u8,
                235,
                255,
            ]);
        }
    }
    TextureImage {
        format: TexFormat::Rgba8,
        width: w,
        height: h,
        mips: vec![px],
        cube: false,
    }
}

/// Test lightmap: uv1 from the xz bounds, one atlas cell per instance on a 96x96 grid.
pub fn lightmap(scene: &RenderScene) -> (SceneExtras, LightmapData) {
    let mesh_uv1 = scene
        .meshes
        .iter()
        .map(|m| {
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for v in &m.vertices {
                lo = [lo[0].min(v.position[0]), lo[1].min(v.position[2])];
                hi = [hi[0].max(v.position[0]), hi[1].max(v.position[2])];
            }
            m.vertices
                .iter()
                .map(|v| {
                    [
                        (v.position[0] - lo[0]) / (hi[0] - lo[0]).max(1e-3),
                        (v.position[2] - lo[1]) / (hi[1] - lo[1]).max(1e-3),
                    ]
                })
                .collect()
        })
        .collect();
    let size = 1024u32;
    let mut px = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (u, v) = ((x % 11) as f32 / 10.0, (y % 11) as f32 / 10.0);
            let shadow = if u + v > 1.2 { 0.45 } else { 0.85 };
            let l = (shadow * 255.0) as u8;
            px.extend_from_slice(&[l, l, (f32::from(l) * 0.95) as u8, 255]);
        }
    }
    let grid = 96.0f32;
    let instance_rects = (0..scene.instances.len())
        .map(|i| {
            let cell = (i % (grid * grid) as usize) as f32;
            let s = 1.0 / grid;
            [
                s * 0.9,
                s * 0.9,
                (cell % grid) * s,
                (cell / grid).floor() * s,
            ]
        })
        .collect();
    (
        SceneExtras { mesh_uv1 },
        LightmapData {
            atlas: TextureImage {
                format: TexFormat::Rgba8,
                width: size,
                height: size,
                mips: vec![px],
                cube: false,
            },
            instance_rects,
            encoding: LightmapEncoding::Rgb { scale: 1.3 },
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::{MaterialClass, classify};

    #[test]
    fn synthetic_scene_has_real_scale() {
        let s = scene(SynthParams::default());
        assert_eq!(s.meshes.len(), 1501);
        assert_eq!(s.materials.len(), 550);
        assert_eq!(s.instances.len(), 9002);
        let tris: u64 = s
            .instances
            .iter()
            .map(|i| (s.meshes[i.mesh as usize].indices.len() / 3) as u64)
            .sum();
        // includes the sky; target ~1.3M
        assert!((1_000_000..2_000_000).contains(&tris), "{tris}");
        let mut classes = std::collections::HashSet::new();
        for m in &s.materials {
            classes.insert(classify(m, RenderLayer::World));
        }
        for c in [
            MaterialClass::Opaque,
            MaterialClass::AlphaTest,
            MaterialClass::AlphaBlend,
            MaterialClass::Additive,
            MaterialClass::Water,
        ] {
            assert!(classes.contains(&c), "{c:?} missing");
        }
        let unique: std::collections::HashSet<_> =
            s.materials.iter().map(|m| &m.bitmap_paths[0]).collect();
        assert!((250..400).contains(&unique.len()), "{}", unique.len());
    }

    #[test]
    fn synthetic_textures_are_valid() {
        let src = SynthTextures {
            delay: std::time::Duration::ZERO,
        };
        for name in [
            "Road3",
            "Road9",
            "Fence2",
            "WindowGlass1",
            "Sky549",
            "Road0",
        ] {
            let img = src
                .load(&format!("Synth\\Media\\Texture\\{name}.Texture.Gbx"))
                .unwrap();
            let p =
                crate::texture::prepare(img, true, crate::texture::TextureQuality::Full).unwrap();
            assert!(p.mips.len() > 1, "{name}");
        }
        assert!(src.load("x\\NoDigits.dds").is_err());
    }
}
