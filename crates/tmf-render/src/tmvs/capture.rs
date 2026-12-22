//! A TMVS capture as the chain's input instead of the main pass (render-bench `--tmvs-capture`): the game's float
//! image, its added light, depth and material mask, loaded as TMVS's previewer loads them (tools/preview.cpp:880-1007),
//! so the chain can be compared pixel by pixel with `tmvs_preview` on the same frame.

use std::path::Path;

/// One capture (`capture_NNN.tmcap` and its `.hdr16`, `.add16`, `.mat` next to it).
pub struct TmvsCapture {
    pub size: (u32, u32),
    /// RGBA half floats, rows top-down: the game's float image (GameHdr), display values.
    pub hdr: Vec<u16>,
    /// RGBA half floats: the light the game's additive draws added (`in.added`).
    pub added: Option<Vec<u16>>,
    /// Raw hardware depth [0, 1] of the game's projection.
    pub depth: Vec<f32>,
    /// The game's projection: P22, P32 (row-vector convention).
    pub proj_z: [f32; 2],
    /// The material mask as the previewer builds it (r light, g class, b water, a booster pad), RGBA8.
    pub materials: Option<Vec<u8>>,
    /// The mask knows the neon strips by their material (`in.neonMaterials`).
    pub neon_materials: bool,
    /// Towards the sun, world space (`None`: unknown).
    pub sun_dir: Option<[f32; 3]>,
    pub sun_color: Option<[f32; 3]>,
    pub time: f32,
}

fn read_half(path: &Path, size: (u32, u32)) -> Result<Option<Vec<u16>>, String> {
    let Ok(b) = std::fs::read(path) else { return Ok(None) };
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    if b.len() < 12 || &b[..4] != b"TMH1" || (u(4), u(8)) != size {
        return Err(format!("{}: no TMH1 image of {}x{}", path.display(), size.0, size.1));
    }
    let n = size.0 as usize * size.1 as usize * 4;
    if b.len() < 12 + n * 2 {
        return Err(format!("{}: short", path.display()));
    }
    Ok(Some(b[12..12 + n * 2].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()))
}

/// preview.cpp:957-1001 (`kDirtClass`, `kSelfLitIdFlag`, `classG`, `kNotNeonG`, `kSelfLitAlpha`: pipeline.h).
fn read_materials(path: &Path, size: (u32, u32)) -> Result<Option<(Vec<u8>, bool)>, String> {
    let Ok(b) = std::fs::read(path) else { return Ok(None) };
    let bad = || format!("{}: no material capture of {}x{}", path.display(), size.0, size.1);
    let u = |o: usize| b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap()));
    if u(0) != Some(0x314D_4D54) || u(4) != Some(size.0) || u(8) != Some(size.1) {
        return Err(bad());
    }
    let count = u(12).ok_or_else(bad)? as usize;
    if count > 255 {
        return Err(bad());
    }
    let mut classes = [0u8; 256];
    let mut textures_read = false;
    let mut o = 16;
    for i in 0..count {
        let head = b.get(o..o + 8).ok_or_else(bad)?;
        let (kind, flags) = (head[0], head[1]);
        let len = u16::from_le_bytes([head[6], head[7]]) as usize;
        let name = String::from_utf8_lossy(b.get(o + 8..o + 8 + len).ok_or_else(bad)?).into_owned();
        o += 8 + len;
        let file = name.split(" | ").next().unwrap_or("");
        let base = file.rsplit(['\\', '/']).next().unwrap_or(file);
        let kind = if kind == 0 && file.contains(['\\', '/']) && base.starts_with("Soil") { 7 } else { kind };
        classes[i + 1] = (kind & 7) | if flags & 8 != 0 { 0x80 } else { 0 };
        textures_read |= flags & 4 != 0;
    }
    let n = size.0 as usize * size.1 as usize;
    let ids = b.get(o..o + n).ok_or_else(bad)?;
    let neon = textures_read || classes[1..=count].iter().any(|c| c & 7 == 6);
    let mut out = Vec::with_capacity(n * 4);
    for &id in ids {
        let c = classes[id as usize];
        let k = c & 7;
        let not_neon = if neon && k != 6 { 28 } else { 0 };
        let g = match k {
            2 => 255,
            3 => 128,
            4 => 64,
            7 => 77,
            _ => not_neon,
        };
        out.extend_from_slice(&[if k == 1 { 255 } else { 0 }, g, if k == 5 { 255 } else { 0 }, if c & 0x80 != 0 { 128 } else { 0 }]);
    }
    Ok(Some((out, neon)))
}

impl TmvsCapture {
    /// Reads `capture_NNN.tmcap` (TMC2, src/framecap.cpp) and the images next to it.
    pub fn load(tmcap: &Path) -> Result<TmvsCapture, String> {
        let b = std::fs::read(tmcap).map_err(|e| format!("{}: {e}", tmcap.display()))?;
        if b.len() < 176 || &b[..4] != b"TMC2" {
            return Err(format!("{}: no TMC2 header", tmcap.display()));
        }
        let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let size = (u(4), u(8));
        let n = size.0 as usize * size.1 as usize;
        let at = 176 + n * 4;
        if b.len() < at + n * 4 {
            return Err(format!("{}: short", tmcap.display()));
        }
        let depth = b[at..at + n * 4].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let proj = 12 + 64;
        let with = |ext: &str| tmcap.with_extension(ext);
        let hdr = read_half(&with("hdr16"), size)?.ok_or_else(|| format!("{}: missing", with("hdr16").display()))?;
        let (materials, neon_materials) = match read_materials(&with("mat"), size)? {
            Some((m, neon)) => (Some(m), neon),
            None => (None, false),
        };
        Ok(TmvsCapture {
            size,
            hdr,
            added: read_half(&with("add16"), size)?,
            depth,
            proj_z: [f(proj + 40), f(proj + 56)],
            materials,
            neon_materials,
            sun_dir: (f(152) > 0.5).then(|| [f(140), f(144), f(148)]),
            sun_color: (f(172) > 0.5).then(|| [f(160), f(164), f(168)]),
            time: f(156),
        })
    }
}

/// The capture on the GPU for one depth convention of ours.
pub(crate) struct CaptureGpu {
    key: [u32; 2],
    pub game: wgpu::TextureView,
    pub added: Option<wgpu::TextureView>,
    pub raw_z_tex: wgpu::Texture,
    pub raw_z: wgpu::TextureView,
    pub materials: Option<wgpu::TextureView>,
}

fn upload(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, size: (u32, u32), format: wgpu::TextureFormat, bytes: &[u8], px: u32) -> wgpu::Texture {
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.0 * px), rows_per_image: Some(size.1) },
        t.size(),
    );
    t
}

impl CaptureGpu {
    /// `ours`: our projection's z row (`linearDepth`: x = z_axis.z, y = w_axis.z). The capture's depth becomes ours
    /// for the same view distance (tmvs.hlsl:120 on the capture's side), its sky our far value 0.
    pub(crate) fn ensure(slot: &mut Option<CaptureGpu>, device: &wgpu::Device, queue: &wgpu::Queue, cap: &TmvsCapture, ours: [f32; 2]) {
        let key = ours.map(f32::to_bits);
        if slot.as_ref().is_some_and(|c| c.key == key) {
            return;
        }
        let [p22, p32] = cap.proj_z.map(f64::from);
        let [x, w] = ours.map(f64::from);
        let sky = 0.999_999 * p22.min(1.0);
        let z: Vec<f32> = cap
            .depth
            .iter()
            .map(|&d| {
                let d = f64::from(d);
                if d >= sky {
                    0.0
                } else {
                    (w * (d - p22) / p32 - x).max(f64::from(f32::MIN_POSITIVE)) as f32
                }
            })
            .collect();
        let raw_z_tex = upload(device, queue, "tmvs-capture-depth", cap.size, wgpu::TextureFormat::R32Float, bytemuck::cast_slice(&z), 4);
        let half = |l, d: &[u16]| upload(device, queue, l, cap.size, wgpu::TextureFormat::Rgba16Float, bytemuck::cast_slice(d), 8).create_view(&Default::default());
        *slot = Some(CaptureGpu {
            key,
            game: half("tmvs-capture-hdr", &cap.hdr),
            added: cap.added.as_deref().map(|a| half("tmvs-capture-added", a)),
            raw_z: raw_z_tex.create_view(&Default::default()),
            raw_z_tex,
            materials: cap
                .materials
                .as_deref()
                .map(|m| upload(device, queue, "tmvs-capture-materials", cap.size, wgpu::TextureFormat::Rgba8Unorm, m, 4).create_view(&Default::default())),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materials_as_the_previewer_builds_them() {
        let dir = std::env::temp_dir().join(format!("tmvs-capture-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = Vec::new();
        for v in [0x314D_4D54u32, 4, 1, 3] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        // id 1: a car; id 2: Soil (dirt by its file name); id 3: a lamp on a booster pad.
        for (kind, flags, name) in [(2u8, 1u8, "Car.Shader"), (0, 1, "Media\\Soil.Shader"), (1, 8, "Lamp.Shader")] {
            b.extend_from_slice(&[kind, flags]);
            b.extend_from_slice(&1u32.to_le_bytes());
            b.extend_from_slice(&(name.len() as u16).to_le_bytes());
            b.extend_from_slice(name.as_bytes());
        }
        b.extend_from_slice(&[0, 1, 2, 3]);
        let p = dir.join("c.mat");
        std::fs::write(&p, &b).unwrap();
        let (m, neon) = read_materials(&p, (4, 1)).unwrap().unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert!(!neon);
        assert_eq!(m, vec![0, 0, 0, 0, 0, 255, 0, 0, 0, 77, 0, 0, 255, 0, 0, 128]);
    }
}
