//! Texture data, texture source and CPU preparation (mips, BC decoding fallback).

use std::sync::Arc;

use crate::material::MaterialDesc;

/// Mirrors `tmf_gbx::Format` so tmf-render builds without the pak crates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TexFormat {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc5,
    Rgba8,
}

impl TexFormat {
    pub fn block_bytes(self) -> Option<usize> {
        match self {
            TexFormat::Bc1 | TexFormat::Bc4 => Some(8),
            TexFormat::Bc2 | TexFormat::Bc3 | TexFormat::Bc5 => Some(16),
            TexFormat::Rgba8 => None,
        }
    }

    pub fn level_size(self, w: u32, h: u32) -> usize {
        let (w, h) = (w.max(1) as usize, h.max(1) as usize);
        match self.block_bytes() {
            Some(b) => w.div_ceil(4) * h.div_ceil(4) * b,
            None => w * h * 4,
        }
    }

    /// Unorm, not sRGB: TMUF lights in gamma space; the shader decides (`Settings::linear_lighting`).
    pub fn wgpu(self) -> wgpu::TextureFormat {
        match self {
            TexFormat::Bc1 => wgpu::TextureFormat::Bc1RgbaUnorm,
            TexFormat::Bc2 => wgpu::TextureFormat::Bc2RgbaUnorm,
            TexFormat::Bc3 => wgpu::TextureFormat::Bc3RgbaUnorm,
            TexFormat::Bc4 => wgpu::TextureFormat::Bc4RUnorm,
            TexFormat::Bc5 => wgpu::TextureFormat::Bc5RgUnorm,
            TexFormat::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
        }
    }
}

/// Cube maps: `mips[face * levels + level]`.
#[derive(Clone, Debug)]
pub struct TextureImage {
    pub format: TexFormat,
    pub width: u32,
    pub height: u32,
    pub mips: Vec<Vec<u8>>,
    pub cube: bool,
}

/// `NoImage` is expected (procedural bitmaps, render targets, videos) and keeps the placeholder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextureError {
    NoImage(String),
    Failed(String),
}

impl std::fmt::Display for TextureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TextureError::NoImage(s) => write!(f, "no image: {s}"),
            TextureError::Failed(s) => write!(f, "Error: {s}"),
        }
    }
}

/// Resolves `Material::bitmap_paths`; called from loader threads.
pub trait TextureSource: Send + Sync {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError>;

    /// Bitmaps and render state of a material (`Material::source_path`); called once per material
    /// when a scene is loaded. `None` falls back to `bitmap_paths` and name rules.
    fn describe_material(&self, _source_path: &str) -> Option<MaterialDesc> {
        None
    }

    /// The same source seeing the files of the mood's remap folder in place of the skin's default
    /// files (TM redirects the default file itself: ambient/reflection cubes, grass, sky). `None`:
    /// no mood support, use `self`.
    fn for_mood(&self, _mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
        None
    }

    /// The projector light of the player car of an environment (`Stadium`, `Rally`, ...), if the car has
    /// one (the Stadium car has none). Called once per scene load with the mood's environment.
    fn headlight(&self, _environment: &str) -> Option<crate::Headlight> {
        None
    }

    /// The flare lights of the player car of an environment (rear lights, front lights), car-local.
    fn car_lamps(&self, _environment: &str) -> Vec<crate::CarLamp> {
        Vec::new()
    }

    /// The cloud clusters of the original sky (`CSceneMobilClouds`) of an environment; `None` where
    /// the original has none or the data is missing.
    fn clouds(&self, _environment: &str) -> Option<crate::clouds::CloudData> {
        None
    }

    /// `GbxPrelight_ScaleTrans.xy` of an environment (`tmf_gbx::collection`): scale and offset of the mesh vertex
    /// colour in the vertex-lit shaders. `None`: keep the mood's value.
    fn prelight(&self, _environment: &str) -> Option<[f32; 2]> {
        None
    }

    /// Sub-visual sequences (flag waves) of the solid that animates the material, in the solid's
    /// child order; empty when the material is not animated.
    fn tween_tracks(&self, _material_path: &str) -> Vec<TweenTrack> {
        Vec::new()
    }

    /// Parts of the mobil that block `block_name` links in and whose solid is `solid_path`
    /// (`tmf_scene::LinkedSolid`), with the link location; `None` when it cannot be read.
    fn linked_model(&self, _solid_path: &str, _block_name: &str) -> Option<Arc<crate::linked::LinkedModel>> {
        None
    }

    /// Spot lights and visuals of a block solid (`blocklight::place`); `None` when it cannot be read.
    fn solid_lights(&self, _solid_path: &str) -> Option<Arc<crate::blocklight::SolidLights>> {
        None
    }

    /// The Bink file of a texture path whose image is a video (`SignRight.Texture.gbx` -> `SignRight.bik`), for
    /// which [`Self::load`] fails; `None` for everything else. Called off the render thread.
    fn video(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }
}

/// `CFuncTreeSubVisualSequence`: which pair of stored vertex frames a `Tween` mesh shows at a time.
#[derive(Clone, Debug, PartialEq)]
pub struct TweenTrack {
    pub period_s: f32,
    /// 0..1 share of the period the sequence is shifted by.
    pub phase: f32,
    /// Ascending key times; the last one is the end of the cycle.
    pub key_times: Vec<f32>,
    /// Frame index per key.
    pub frames: Vec<u32>,
}

impl TweenTrack {
    /// Original evaluation (motion command run, sub-visual sequence): the
    /// phase shifts the time in whole milliseconds, the cycle position scales the last key.
    /// Returns (frame a, frame b, weight of b).
    pub fn sample(&self, time_s: f64) -> Option<(u32, u32, f32)> {
        let n = self.key_times.len();
        let period_ms = (f64::from(self.period_s) * 1000.0).round();
        if n < 2 || self.frames.len() != n || period_ms < 1.0 {
            return None;
        }
        let t_ms = (time_s * 1000.0).round() + (period_ms * f64::from(self.phase)).round();
        let u = t_ms.rem_euclid(period_ms) / period_ms;
        let key = self.key_times[n - 1] * u as f32;
        let i = self.key_times[..n - 1]
            .partition_point(|&k| k <= key)
            .saturating_sub(1)
            .min(n - 2);
        let (x0, x1) = (self.key_times[i], self.key_times[i + 1]);
        let w = if x1 > x0 { ((key - x0) / (x1 - x0)).clamp(0.0, 1.0) } else { 0.0 };
        Some((self.frames[i], self.frames[i + 1], w))
    }
}

pub struct NoTextures;

impl TextureSource for NoTextures {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        Err(TextureError::NoImage(path.to_string()))
    }
}

impl<T: TextureSource + ?Sized> TextureSource for Arc<T> {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        (**self).load(path)
    }

    fn describe_material(&self, source_path: &str) -> Option<MaterialDesc> {
        (**self).describe_material(source_path)
    }

    fn for_mood(&self, mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
        (**self).for_mood(mood)
    }

    fn headlight(&self, environment: &str) -> Option<crate::Headlight> {
        (**self).headlight(environment)
    }

    fn car_lamps(&self, environment: &str) -> Vec<crate::CarLamp> {
        (**self).car_lamps(environment)
    }

    fn clouds(&self, environment: &str) -> Option<crate::clouds::CloudData> {
        (**self).clouds(environment)
    }

    fn prelight(&self, environment: &str) -> Option<[f32; 2]> {
        (**self).prelight(environment)
    }

    fn tween_tracks(&self, material_path: &str) -> Vec<TweenTrack> {
        (**self).tween_tracks(material_path)
    }

    fn linked_model(&self, solid_path: &str, block_name: &str) -> Option<Arc<crate::linked::LinkedModel>> {
        (**self).linked_model(solid_path, block_name)
    }

    fn solid_lights(&self, solid_path: &str) -> Option<Arc<crate::blocklight::SolidLights>> {
        (**self).solid_lights(solid_path)
    }

    fn video(&self, path: &str) -> Option<Vec<u8>> {
        (**self).video(path)
    }
}

/// Drops top mip levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureQuality {
    Full,
    Half,
    Quarter,
}

impl TextureQuality {
    fn skip(self) -> usize {
        match self {
            TextureQuality::Full => 0,
            TextureQuality::Half => 1,
            TextureQuality::Quarter => 2,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PreparedTexture {
    pub format: TexFormat,
    pub width: u32,
    pub height: u32,
    pub mips: Vec<Vec<u8>>,
}

impl PreparedTexture {
    pub fn bytes(&self) -> usize {
        self.mips.iter().map(Vec::len).sum()
    }
}

/// * cube maps: face 0 only (reflections are not implemented),
/// * truncates mip chains with wrong sizes,
/// * BCn without device support or with sizes not a multiple of 4 is decoded to RGBA8,
/// * RGBA8 without mips (TGA) gets box-filtered mips.
pub fn prepare(
    img: TextureImage,
    bc_supported: bool,
    quality: TextureQuality,
) -> Result<PreparedTexture, String> {
    prepare_with(img, bc_supported, quality, false)
}

/// [`prepare`] for a texture the GPU samples in place of BCn: without device support the decode rounds the
/// palette like the D3D spec (closer to what BC hardware shows; [`prepare`] keeps the truncating decode the
/// CPU users and the PC images were tuned with).
pub fn prepare_for_gpu(
    img: TextureImage,
    bc_supported: bool,
    quality: TextureQuality,
) -> Result<PreparedTexture, String> {
    prepare_with(img, bc_supported, quality, !bc_supported)
}

pub(crate) fn prepare_with(
    img: TextureImage,
    bc_supported: bool,
    quality: TextureQuality,
    round: bool,
) -> Result<PreparedTexture, String> {
    if img.width == 0 || img.height == 0 {
        return Err("image without area".into());
    }
    let levels_per_face = if img.cube {
        img.mips.len() / 6
    } else {
        img.mips.len()
    };
    let mut mips: Vec<Vec<u8>> = img.mips.into_iter().take(levels_per_face.max(1)).collect();
    let mut valid = 0;
    for (i, m) in mips.iter().enumerate() {
        let (w, h) = ((img.width >> i).max(1), (img.height >> i).max(1));
        if m.len() < img.format.level_size(w, h) {
            break;
        }
        valid = i + 1;
        if w == 1 && h == 1 {
            break;
        }
    }
    if valid == 0 {
        return Err(format!(
            "Mip 0 too short ({}x{} {:?})",
            img.width, img.height, img.format
        ));
    }
    mips.truncate(valid);
    for (i, m) in mips.iter_mut().enumerate() {
        let (w, h) = ((img.width >> i).max(1), (img.height >> i).max(1));
        m.truncate(img.format.level_size(w, h));
    }
    let (mut format, mut width, mut height) = (img.format, img.width, img.height);

    let is_bc = format.block_bytes().is_some();
    let decode = is_bc && (!bc_supported || width % 4 != 0 || height % 4 != 0);
    if decode {
        let decoded: Option<Vec<Vec<u8>>> = mips
            .iter()
            .enumerate()
            .map(|(i, m)| decode_bc_with(format, m, (width >> i).max(1), (height >> i).max(1), round))
            .collect();
        mips =
            decoded.ok_or_else(|| format!("{format:?} cannot be decoded on the CPU"))?;
        format = TexFormat::Rgba8;
    }
    if format == TexFormat::Rgba8 && mips.len() == 1 {
        mips = build_mips_rgba8(mips.remove(0), width, height);
    }
    // BC levels must stay multiples of 4.
    let mut skip = quality.skip().min(mips.len().saturating_sub(1));
    while skip > 0 {
        let (w, h) = ((width >> skip).max(1), (height >> skip).max(1));
        if format.block_bytes().is_none() || (w % 4 == 0 && h % 4 == 0) {
            break;
        }
        skip -= 1;
    }
    if skip > 0 {
        mips.drain(..skip);
        width = (width >> skip).max(1);
        height = (height >> skip).max(1);
    }
    Ok(PreparedTexture {
        format,
        width,
        height,
        mips,
    })
}

/// Normal map of the sea from its height map, as the game computes it at load (`ComputeBumpNormalFromHeightInt`
/// analysis of the original executable): on every level central differences with an amplitude of 4.0 (chunk 0x09011022) times 0.35 (chunk
/// 0x09011019) per level, so far water is calm; the levels of the height map itself with a 4 x 4 filter
/// (analysis of the original executable). RG = slope part of the normal (x, z), B = 0 (the white stand-in texture has 1),
/// A = the height with box-filtered levels for the looks that keep their own ripples.
pub fn sea_normal_map(img: TextureImage) -> TextureImage {
    const AMPLITUDE: f32 = 4.0;
    const PER_LEVEL: f32 = 0.35;
    /// `exp(-1.501 * d * d)` at 0.5 and 1.5 texels, normalised.
    const FILTER: [f32; 4] = [0.023_668, 0.476_332, 0.476_332, 0.023_668];
    let (w, h) = (img.width as usize, img.height as usize);
    if img.format != TexFormat::Rgba8 || img.cube || img.mips.first().is_none_or(|m| m.len() < w * h * 4) {
        return img;
    }
    let boxed = build_mips_rgba8(img.mips[0].clone(), img.width, img.height);
    let mut height: Vec<f32> = img.mips[0].chunks_exact(4).take(w * h).map(|p| f32::from(p[0])).collect();
    let (mut w, mut h, mut amplitude) = (w, h, AMPLITUDE);
    let mut mips = Vec::with_capacity(boxed.len());
    for level in &boxed {
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let dx = (height[y * w + (x + 1) % w] - height[y * w + (x + w - 1) % w]) / 255.0;
                let dz = (height[(y + 1) % h * w + x] - height[(y + h - 1) % h * w + x]) / 255.0;
                let (nx, nz) = (-2.0 * dx * amplitude, -2.0 * dz * amplitude);
                let l = (nx * nx + 16.0 + nz * nz).sqrt();
                let byte = |v: f32| ((v / l + 1.0) * 127.5).round_ties_even() as u8;
                out.extend([byte(nx), byte(nz), 0, level[(y * w + x) * 4]]);
            }
        }
        mips.push(out);
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = Vec::with_capacity(nw * nh);
        for y in 0..nh {
            for x in 0..nw {
                let mut sum = 0.0;
                for (j, fy) in FILTER.iter().enumerate() {
                    let row = (y * 2 + h + j - 1) % h * w;
                    for (i, fx) in FILTER.iter().enumerate() {
                        sum += fx * fy * height[row + (x * 2 + w + i - 1) % w];
                    }
                }
                next.push(sum.round_ties_even());
            }
        }
        (height, w, h, amplitude) = (next, nw, nh, amplitude * PER_LEVEL);
    }
    TextureImage { mips, ..img }
}

pub fn build_mips_rgba8(base: Vec<u8>, width: u32, height: u32) -> Vec<Vec<u8>> {
    let mut out = vec![base];
    let (mut w, mut h) = (width as usize, height as usize);
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let src = out.last().expect("at least one level");
        let mut dst = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(w - 1);
                        let sy = (y * 2 + dy).min(h - 1);
                        sum += u32::from(src[(sy * w + sx) * 4 + c]);
                    }
                    dst[(y * nw + x) * 4 + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        out.push(dst);
        w = nw;
        h = nh;
    }
    out
}

fn rgb565(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 31) as u32;
    let g = ((c >> 5) & 63) as u32;
    let b = (c & 31) as u32;
    [
        ((r * 527 + 23) >> 6) as u8,
        ((g * 259 + 33) >> 6) as u8,
        ((b * 527 + 23) >> 6) as u8,
    ]
}

/// Colour part of a BC1/2/3 block. `bc1_alpha`: BC1 3-colour mode with transparent index 3.
fn decode_color_block(b: &[u8], bc1_alpha: bool, round: bool, out: &mut [[u8; 4]; 16]) {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let (p0, p1) = (rgb565(c0), rgb565(c1));
    let mix = |a: u8, b: u8, wa: u32, wb: u32| {
        ((u32::from(a) * wa + u32::from(b) * wb + if round { (wa + wb) / 2 } else { 0 }) / (wa + wb)) as u8
    };
    let mut pal = [
        [p0[0], p0[1], p0[2], 255],
        [p1[0], p1[1], p1[2], 255],
        [0; 4],
        [0; 4],
    ];
    if c0 > c1 || !bc1_alpha {
        for i in 0..3 {
            pal[2][i] = mix(p0[i], p1[i], 2, 1);
            pal[3][i] = mix(p0[i], p1[i], 1, 2);
        }
        pal[2][3] = 255;
        pal[3][3] = 255;
    } else {
        for i in 0..3 {
            pal[2][i] = mix(p0[i], p1[i], 1, 1);
        }
        pal[2][3] = 255;
        pal[3] = [0, 0, 0, 0];
    }
    let idx = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    for (i, px) in out.iter_mut().enumerate() {
        *px = pal[((idx >> (2 * i)) & 3) as usize];
    }
}

/// 8-byte channel block shared by BC3 alpha, BC4 and both halves of BC5 (unorm variants).
fn decode_channel_block(b: &[u8], channel: usize, round: bool, out: &mut [[u8; 4]; 16]) {
    let (a0, a1) = (u32::from(b[0]), u32::from(b[1]));
    let mut pal = [0u32; 8];
    pal[0] = a0;
    pal[1] = a1;
    if a0 > a1 {
        for i in 1..7 {
            pal[i + 1] = ((7 - i as u32) * a0 + i as u32 * a1 + if round { 3 } else { 0 }) / 7;
        }
    } else {
        for i in 1..5 {
            pal[i + 1] = ((5 - i as u32) * a0 + i as u32 * a1 + if round { 2 } else { 0 }) / 5;
        }
        pal[6] = 0;
        pal[7] = 255;
    }
    let mut bits = 0u64;
    for (i, v) in b[2..8].iter().enumerate() {
        bits |= u64::from(*v) << (8 * i);
    }
    for (i, px) in out.iter_mut().enumerate() {
        px[channel] = pal[((bits >> (3 * i)) & 7) as usize] as u8;
    }
}

/// Fallback without `TEXTURE_COMPRESSION_BC`. BC4/BC5 give (r, 0, 0, 1) / (r, g, 0, 1) as the GPU samples them.
pub fn decode_bc(format: TexFormat, data: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    decode_bc_with(format, data, width, height, false)
}

fn decode_bc_with(format: TexFormat, data: &[u8], width: u32, height: u32, round: bool) -> Option<Vec<u8>> {
    let bb = format.block_bytes()?;
    let (w, h) = (width as usize, height as usize);
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    if data.len() < bw * bh * bb {
        return None;
    }
    let mut out = vec![0u8; w * h * 4];
    let mut px = [[0u8; 4]; 16];
    for by in 0..bh {
        for bx in 0..bw {
            let blk = &data[(by * bw + bx) * bb..][..bb];
            match format {
                TexFormat::Bc1 => decode_color_block(blk, true, round, &mut px),
                TexFormat::Bc2 => {
                    decode_color_block(&blk[8..], false, round, &mut px);
                    for (i, p) in px.iter_mut().enumerate() {
                        let nib = (blk[i / 2] >> (4 * (i % 2))) & 15;
                        p[3] = nib * 17;
                    }
                }
                TexFormat::Bc3 => {
                    decode_color_block(&blk[8..], false, round, &mut px);
                    decode_channel_block(&blk[..8], 3, round, &mut px);
                }
                TexFormat::Bc4 | TexFormat::Bc5 => {
                    px = [[0, 0, 0, 255]; 16];
                    decode_channel_block(&blk[..8], 0, round, &mut px);
                    if format == TexFormat::Bc5 {
                        decode_channel_block(&blk[8..], 1, round, &mut px);
                    }
                }
                TexFormat::Rgba8 => return None,
            }
            for (i, p) in px.iter().enumerate() {
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x < w && y < h {
                    out[(y * w + x) * 4..][..4].copy_from_slice(p);
                }
            }
        }
    }
    Some(out)
}

/// BC1 block for test textures; pixel i uses bits 2i. `c0 > c1` selects the opaque 4-colour mode.
pub fn bc1_block(c0: u16, c1: u16, indices: u32) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..].copy_from_slice(&indices.to_le_bytes());
    out
}

pub fn to_rgb565(r: u8, g: u8, b: u8) -> u16 {
    (u16::from(r >> 3) << 11) | (u16::from(g >> 2) << 5) | u16::from(b >> 3)
}

#[cfg(test)]
mod tests {
    #[test]
    fn tween_track_wraps_and_blends() {
        let t = TweenTrack { period_s: 2.0, phase: 0.0, key_times: vec![0.0, 1.0, 2.0], frames: vec![0, 4, 0] };
        assert_eq!(t.sample(0.0), Some((0, 4, 0.0)));
        let (a, b, w) = t.sample(0.5).unwrap();
        assert_eq!((a, b), (0, 4));
        assert!((w - 0.5).abs() < 1e-5);
        assert_eq!(t.sample(2.0), t.sample(0.0));
        let shifted = TweenTrack { phase: 0.5, ..t.clone() };
        assert_eq!(shifted.sample(0.0), t.sample(1.0));
        assert_eq!(TweenTrack { key_times: vec![0.0], frames: vec![0], ..t }.sample(0.0), None);
    }

    use super::*;

    #[test]
    fn sea_normals_calm_down_per_level() {
        // Height ramp of 8 per texel along x, wrapping; the inner texels see a constant slope.
        let base: Vec<u8> = (0..32 * 32).flat_map(|k| [(k % 32 * 8) as u8, 0, 0, 255]).collect();
        let img = TextureImage { format: TexFormat::Rgba8, width: 32, height: 32, mips: vec![base], cube: false };
        let m = sea_normal_map(img);
        assert_eq!(m.mips.len(), 6);
        let slope = |level: usize, w: usize| {
            let p = &m.mips[level][(w / 2 * w + w / 2) * 4..][..4];
            assert_eq!((p[1], p[2]), (128, 0));
            let n = (f32::from(p[0]) - 127.5) / 127.5;
            -n / (1.0 - n * n).sqrt()
        };
        // 4.0 * 8 / 255 per texel; one level on the texel is twice as wide and the amplitude 0.35 times as large.
        assert!((slope(0, 32) - 0.1255).abs() < 0.006, "{}", slope(0, 32));
        assert!((slope(1, 16) - 0.0878).abs() < 0.006, "{}", slope(1, 16));
        assert_eq!(m.mips[0][16 * 4 + 3], 128);
    }

    #[test]
    fn mips_down_to_one() {
        let m = build_mips_rgba8(vec![255; 8 * 4 * 4], 8, 4);
        assert_eq!(m.len(), 4);
        assert_eq!(m[1].len(), 4 * 2 * 4);
        assert_eq!(m[3].len(), 4);
        assert!(m[3].iter().all(|&v| v == 255));
    }

    #[test]
    fn bc1_roundtrip_solid_colors() {
        let red = to_rgb565(255, 0, 0);
        let blue = to_rgb565(0, 0, 255);
        let blk = bc1_block(red, blue, 0); // all index 0
        let px = decode_bc(TexFormat::Bc1, &blk, 4, 4).unwrap();
        assert_eq!(&px[..4], &[255, 0, 0, 255]);
        let blk = bc1_block(red, blue, 0x5555_5555); // all index 1
        let px = decode_bc(TexFormat::Bc1, &blk, 4, 4).unwrap();
        assert_eq!(&px[..4], &[0, 0, 255, 255]);
    }

    #[test]
    fn bc3_alpha_decodes() {
        let mut blk = [0u8; 16];
        blk[0] = 255;
        blk[1] = 0; // index 0 -> 255, index 1 -> 0
        blk[2] = 0b0000_0001;
        blk[8..].copy_from_slice(&bc1_block(to_rgb565(255, 255, 255), 0, 0));
        let px = decode_bc(TexFormat::Bc3, &blk, 4, 4).unwrap();
        assert_eq!(px[3], 0);
        assert_eq!(px[7], 255);
    }

    #[test]
    fn device_fallback_rounds_cpu_decode_truncates() {
        // BC3 colour c0 = black, c1 = red 1/31 (8): index 2 = 8 / 3 = 2.67
        let mut blk = [0u8; 16];
        blk[8..].copy_from_slice(&bc1_block(0, 1 << 11, 0xAAAA_AAAA));
        let img = TextureImage { format: TexFormat::Bc3, width: 4, height: 4, mips: vec![blk.to_vec()], cube: false };
        let red = |p: PreparedTexture| p.mips[0][0];
        assert_eq!(red(prepare(img.clone(), false, TextureQuality::Full).unwrap()), 2);
        assert_eq!(red(prepare_for_gpu(img.clone(), false, TextureQuality::Full).unwrap()), 3);
        let kept = prepare_for_gpu(img, true, TextureQuality::Full).unwrap();
        assert_eq!(kept.format, TexFormat::Bc3);
    }

    #[test]
    fn bc4_bc5_decode_like_gpu_sampling() {
        // 6-step mode: index 2 = (6 * 210 + 1 * 0) / 7 = 180
        let mut blk = [0u8; 16];
        blk[0] = 210;
        blk[2] = 0b0000_0010;
        blk[8] = 60;
        blk[9] = 60;
        let px = decode_bc(TexFormat::Bc4, &blk[..8], 4, 4).unwrap();
        assert_eq!(&px[..8], &[180, 0, 0, 255, 210, 0, 0, 255]);
        let px = decode_bc(TexFormat::Bc5, &blk, 4, 4).unwrap();
        assert_eq!(&px[..8], &[180, 60, 0, 255, 210, 60, 0, 255]);
    }

    #[test]
    fn prepare_decodes_without_bc_and_skips_mips() {
        let lvl = |w: u32, h: u32| vec![0u8; TexFormat::Bc1.level_size(w, h)];
        let img = TextureImage {
            format: TexFormat::Bc1,
            width: 16,
            height: 16,
            mips: vec![lvl(16, 16), lvl(8, 8), lvl(4, 4), lvl(2, 2), lvl(1, 1)],
            cube: false,
        };
        let p = prepare(img.clone(), true, TextureQuality::Half).unwrap();
        assert_eq!(
            (p.format, p.width, p.height, p.mips.len()),
            (TexFormat::Bc1, 8, 8, 4)
        );
        let p = prepare(img.clone(), false, TextureQuality::Full).unwrap();
        assert_eq!((p.format, p.width, p.mips.len()), (TexFormat::Rgba8, 16, 5));
        // truncated mip chain
        let mut bad = img;
        bad.mips[2].clear();
        let p = prepare(bad, true, TextureQuality::Full).unwrap();
        assert_eq!(p.mips.len(), 2);
    }

    #[test]
    fn prepare_rgba_generates_mips_and_cube_takes_face0() {
        let img = TextureImage {
            format: TexFormat::Rgba8,
            width: 4,
            height: 2,
            mips: vec![vec![9; 32]],
            cube: false,
        };
        let p = prepare(img, true, TextureQuality::Full).unwrap();
        assert_eq!(p.mips.len(), 3);
        let cube = TextureImage {
            format: TexFormat::Rgba8,
            width: 1,
            height: 1,
            mips: (0..6).map(|f| vec![f as u8; 4]).collect(),
            cube: true,
        };
        let p = prepare(cube, true, TextureQuality::Full).unwrap();
        assert_eq!(p.mips, vec![vec![0u8; 4]]);
    }
}
