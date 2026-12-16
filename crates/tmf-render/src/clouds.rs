//! Stadium clouds of the original (`CSceneMobilClouds`):
//! a camera-centred, wrapped grid of sprite clusters (`Cloudy*.Solid.Gbx`), drawn as billboards.
//! Draft: the pixel shader of `Clouds2.Material` and the opacity plane are not decoded.

use glam::Vec3;

use crate::particles::Particle;

/// Cell size of the clouds grid, as in the original.
pub const CELL: f32 = 16000.0;
/// Atlas of `Cumulus02`: 4 x 4 frames.
pub const ATLAS: u32 = 4;
/// UV inset of a frame (atlas fractions): the frames carry alpha up to 25/255 on their border, which
/// shows as a faint rectangle on a 3000 m sprite. Not from the original (draft).
const UV_INSET: f32 = 4.0 / 1024.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudSprite {
    pub pos: [f32; 3],
    pub size: f32,
    pub frame: u32,
}

/// One `CPlugVisualSprite` of a cluster solid.
#[derive(Clone, Debug, Default)]
pub struct CloudVisual {
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    pub sprites: Vec<CloudSprite>,
}

#[derive(Clone, Debug, Default)]
pub struct CloudData {
    /// Cluster solids in the order of `CFuncClouds` (chunk 0x0503a004).
    pub clusters: Vec<Vec<CloudVisual>>,
    /// Plain path of the atlas bitmap.
    pub texture: String,
    /// `(distance, height)` stops of chunk 0x0503a002 after the start point.
    pub profile: Vec<[f32; 2]>,
    /// Height at distance 0 (`real_3c`) and after the last stop (`real_4c`).
    pub start_height: f32,
    pub end_height: f32,
    /// `real_50`: wind speed factor in m/s.
    pub wind: f32,
}

impl CloudData {
    /// As the game computes it before rendering: piecewise linear over the stops; past the last one it runs to
    /// `(range, end_height)`.
    pub fn height(&self, distance: f32, range: f32) -> f32 {
        let (mut d0, mut h0) = (0.0, self.start_height);
        for s in &self.profile {
            if distance < s[0] {
                return h0 + (s[1] - h0) * ((distance - d0) / (s[0] - d0).max(1e-3));
            }
            (d0, h0) = (s[0], s[1]);
        }
        let (d1, h1) = (range, self.end_height);
        h0 + (h1 - h0) * ((distance - d0) / (d1 - d0).max(1e-3))
    }
}

/// `SetInstanceCountXZ` per frame: `round(2R / cell + 0.5) + 1`.
pub fn grid_count(range: f32) -> u32 {
    ((2.0 * range / CELL + 0.5).round() as u32) + 1
}

/// `frac` that folds into `[-0.5, 0.5)` times `extent` (`OnRenderBefore`).
fn fold(x: f32, extent: f32) -> f32 {
    let t = x / extent + 0.5;
    (t - t.floor() - 0.5) * extent
}

/// rgb and opacity of one cloud sprite.
/// `light` is the direction the sunlight travels in; `opacity_plane` is not decoded (1.0).
pub fn vertex_color(pos01: Vec3, to_eye: Vec3, light: Vec3, rgb_min: Vec3, rgb_max: Vec3) -> [f32; 4] {
    let passing = passing(to_eye, light);
    finish_color(sprite_intensity(pos01, light), passing, rgb_min, rgb_max)
}

/// Part of the vertex colour that only depends on the sprite and the light.
fn sprite_intensity(pos01: Vec3, light: Vec3) -> f32 {
    const INTENS: [f32; 5] = [0.2, 0.3, 0.4, 0.7, 1.0];
    const HEIGHT: [f32; 5] = [0.0, 0.136, 0.232, 0.384, 1.0];
    let mut layer = 0;
    for i in 1..4 {
        if pos01.y >= HEIGHT[i] {
            layer = i;
        }
    }
    let w1 = ((pos01.y - HEIGHT[layer]) / (HEIGHT[layer + 1] - HEIGHT[layer])).clamp(0.0, 1.0);
    let layer_intens = INTENS[layer] + (INTENS[layer + 1] - INTENS[layer]) * w1;
    let p = pos01 * 2.0 - Vec3::ONE;
    let light_intens = 0.5 + 0.5 * p.dot(-light);
    light_intens * layer_intens
}

/// `LightPassing`: `pow(max(dot(to_eye, light), 0), 100)`; 0.5^100 is below any visible step, so the
/// power is only taken near the sun. `to_eye` is not normalised: `len_sq` is its squared length.
fn passing(to_eye: Vec3, light: Vec3) -> f32 {
    let raw = to_eye.dot(light);
    let len_sq = to_eye.length_squared();
    if raw > 0.0 && raw * raw > 0.25 * len_sq {
        (raw / len_sq.sqrt()).powf(100.0)
    } else {
        0.0
    }
}

fn finish_color(intensity: f32, passing: f32, rgb_min: Vec3, rgb_max: Vec3) -> [f32; 4] {
    let t = (intensity + passing).clamp(0.0, 1.0);
    let c = rgb_min + (rgb_max - rgb_min) * t;
    [c.x, c.y, c.z, 1.0]
}

/// Width (m) over which the clouds fade out before the grid edge `range` (draft: the original's
/// `GbxCloudsVisualToOpacity` is not decoded). Measured by the distance of the cell, not by the view
/// depth, so turning the camera never moves a sprite across the edge.
const FADE_WIDTH: f32 = CELL;

/// Billboards for the camera at `cam`, far to near.
pub fn particles(
    data: &CloudData,
    cam: &Camera3,
    time_ms: f64,
    range: f32,
    light: Vec3,
    rgb: (Vec3, Vec3),
    out: &mut Vec<Particle>,
) {
    let prep = prepare(data, light);
    fill(data, &prep, cam, time_ms, range, light, rgb, out, &mut Scratch::default());
}

/// Per sprite of each cluster visual: local position and light intensity (depends on the light only).
type Prep = Vec<Vec<Vec<(Vec3, f32)>>>;

fn prepare(data: &CloudData, light: Vec3) -> Prep {
    data.clusters
        .iter()
        .map(|c| {
            c.iter()
                .map(|v| {
                    let size = (Vec3::from_array(v.hi) - Vec3::from_array(v.lo)).max(Vec3::splat(1e-3));
                    v.sprites
                        .iter()
                        .map(|s| {
                            let local = Vec3::from_array(s.pos);
                            (local, sprite_intensity((local - Vec3::from_array(v.lo)) / size, light))
                        })
                        .collect()
                })
                .collect()
        })
        .collect()
}

#[derive(Default)]
struct Scratch {
    raw: Vec<Particle>,
    keys: Vec<u64>,
    tmp: Vec<u64>,
}

#[allow(clippy::too_many_arguments)]
fn fill(
    data: &CloudData,
    prep: &Prep,
    cam: &Camera3,
    time_ms: f64,
    range: f32,
    light: Vec3,
    rgb: (Vec3, Vec3),
    out: &mut Vec<Particle>,
    scratch: &mut Scratch,
) {
    let Scratch { raw, keys, tmp } = scratch;
    raw.clear();
    build(data, prep, cam, time_ms, range, FADE_WIDTH, light, rgb, &mut |_, p| raw.push(p));
    // sort indices by squared distance, far first (sorting the 80-byte sprites themselves is slower)
    keys.clear();
    keys.extend(raw.iter().enumerate().map(|(i, p)| {
        let d = (Vec3::from_array(p.position) - cam.position).length_squared();
        u64::from(!d.to_bits()) << 32 | i as u64
    }));
    radix_sort_high(keys, tmp);
    out.clear();
    out.extend(keys.iter().map(|k| raw[(k & 0xffff_ffff) as usize]));
}

/// Sorts keys whose low 32 bits ascend with their position (an index) by the high 32 bits: stable LSD passes
/// give the order of a full sort, in a quarter of the time of `sort_unstable` for the 13 500 cloud sprites.
fn radix_sort_high(keys: &mut Vec<u64>, tmp: &mut Vec<u64>) {
    const BITS: u32 = 11;
    let mut counts = [0usize; 1 << BITS];
    tmp.clear();
    tmp.resize(keys.len(), 0);
    for shift in [32, 32 + BITS, 32 + 2 * BITS] {
        counts.fill(0);
        for &k in keys.iter() {
            counts[((k >> shift) as usize) & ((1 << BITS) - 1)] += 1;
        }
        let mut sum = 0;
        for c in counts.iter_mut() {
            (*c, sum) = (sum, sum + *c);
        }
        for &k in keys.iter() {
            let b = ((k >> shift) as usize) & ((1 << BITS) - 1);
            tmp[counts[b]] = k;
            counts[b] += 1;
        }
        std::mem::swap(keys, tmp);
    }
}

/// `k` quarter turns about Y (`Mat4::from_rotation_y(k * 90 degrees)`), exact.
fn quarter_turn(v: Vec3, k: u32) -> Vec3 {
    match k & 3 {
        0 => v,
        1 => Vec3::new(v.z, v.y, -v.x),
        2 => Vec3::new(-v.x, v.y, -v.z),
        _ => Vec3::new(-v.z, v.y, v.x),
    }
}

/// Calls `emit` for each visible sprite, with a stable id (cell, visual, sprite).
#[allow(clippy::too_many_arguments)]
fn build(
    data: &CloudData,
    prep: &Prep,
    cam: &Camera3,
    time_ms: f64,
    range: f32,
    fade_width: f32,
    light: Vec3,
    rgb: (Vec3, Vec3),
    emit: &mut dyn FnMut(u64, Particle),
) {
    if data.clusters.is_empty() {
        return;
    }
    let n = grid_count(range);
    let extent = n as f32 * CELL;
    let drift = drift(data, time_ms);
    let step = 1.0 / ATLAS as f32;
    for row in 0..n {
        for col in 0..n {
            let k = (row * n + col) as usize % data.clusters.len();
            let origin = Vec3::new(col as f32 * CELL, 0.0, row as f32 * CELL + drift);
            let rel = origin - Vec3::new(cam.position.x, 0.0, cam.position.z);
            let w = Vec3::new(fold(rel.x, extent), 0.0, fold(rel.z, extent));
            let edge = w.x.abs().max(w.z.abs());
            let fade = if fade_width > 0.0 { ((range - edge) / fade_width).clamp(0.0, 1.0) } else { f32::from(edge <= range) };
            if fade <= 0.0 {
                continue;
            }
            let cell_id = u64::from(row) << 40 | u64::from(col) << 32;
            let base = Vec3::new(cam.position.x + w.x, data.height(w.length(), range), cam.position.z + w.z);
            let quarter = (row & 1) + (col & 1) * 2;
            for (vi, v) in data.clusters[k].iter().enumerate() {
                for (si, s) in v.sprites.iter().enumerate() {
                    let (local, intensity) = prep[k][vi][si];
                    let pos = base + quarter_turn(local, quarter);
                    // Entirely under the ground plane: nothing of the Stadium sky shows there (cost only).
                    // No cut by the view: the list is reused while the camera turns.
                    if pos.y + s.size < 0.0 {
                        continue;
                    }
                    let mut color = finish_color(intensity, passing(cam.position - pos, light), rgb.0, rgb.1);
                    color[3] *= fade;
                    let (cx, cy) = ((s.frame % ATLAS) as f32, (s.frame / ATLAS) as f32);
                    emit(
                        cell_id | (vi as u64) << 16 | si as u64,
                        Particle {
                            position: pos.to_array(),
                            rotation: 0.0,
                            size: [s.size, s.size],
                            color,
                            uv_rect: [
                                cx * step + UV_INSET,
                                cy * step + UV_INSET,
                                (cx + 1.0) * step - UV_INSET,
                                (cy + 1.0) * step - UV_INSET,
                            ],
                            axis: [0.0; 3],
                        },
                    );
                }
            }
        }
    }
}

pub struct Camera3 {
    pub position: Vec3,
}

/// Camera and wind movement (m) after which the sprite list is rebuilt. Between rebuilds the list
/// stays fixed in the world: turning never changes it, the wind enters as a shift of the whole list
/// (`CloudCache::shift`), and only the height profile (by distance to the camera) and the draw order
/// lag, by at most a few metres of sprite height.
pub const REBUILD_DISTANCE: f32 = 8.0;

/// The cloud sprites of the last rebuild.
#[derive(Default)]
pub struct CloudCache {
    pub sprites: Vec<Particle>,
    valid: bool,
    pos: Vec3,
    drift: f32,
    key: [f32; 10],
    /// `prepare` for this light; rebuilt when the light changes.
    prep: Option<(Vec3, Prep)>,
    scratch: Scratch,
}

impl CloudCache {
    /// Wind drift of the whole list since the rebuild (m along z), for the vertex shader.
    pub fn shift(&self, data: &CloudData, time_ms: f64) -> f32 {
        drift(data, time_ms) - self.drift
    }

    /// Rebuilds the list when the camera or the wind moved far enough; true when it changed.
    pub fn update(
        &mut self,
        data: &CloudData,
        cam: &Camera3,
        time_ms: f64,
        range: f32,
        light: Vec3,
        rgb: (Vec3, Vec3),
    ) -> bool {
        let d = drift(data, time_ms);
        let key = [light.x, light.y, light.z, rgb.0.x, rgb.0.y, rgb.0.z, rgb.1.x, rgb.1.y, rgb.1.z, range];
        let moved = (cam.position - self.pos).length() + (d - self.drift).abs();
        if self.valid && key == self.key && moved <= REBUILD_DISTANCE {
            return false;
        }
        if self.prep.as_ref().is_none_or(|(l, _)| *l != light) {
            self.prep = Some((light, prepare(data, light)));
        }
        let prep = &self.prep.as_ref().expect("just set").1;
        fill(data, prep, cam, time_ms, range, light, rgb, &mut self.sprites, &mut self.scratch);
        (self.valid, self.pos, self.drift, self.key) = (true, cam.position, d, key);
        true
    }
}

/// `OnRenderBefore`: wind angle 0, (-sin a, 0, -cos a) * t * speed * 0.001.
fn drift(data: &CloudData, time_ms: f64) -> f32 {
    -(time_ms as f32) * data.wind * 0.001
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> CloudData {
        CloudData {
            clusters: Vec::new(),
            texture: String::new(),
            profile: vec![[5000.0, 3000.0], [15000.0, -3000.0]],
            start_height: 3500.0,
            end_height: 3000.0,
            wind: 97.192,
        }
    }

    #[test]
    fn height_profile_matches_the_file_stops() {
        let d = data();
        assert_eq!(d.height(0.0, 30000.0), 3500.0);
        assert_eq!(d.height(5000.0, 30000.0), 3000.0);
        assert_eq!(d.height(10000.0, 30000.0), 0.0);
        assert_eq!(d.height(15000.0, 30000.0), -3000.0);
        assert_eq!(d.height(22500.0, 30000.0), 0.0);
    }

    #[test]
    fn grid_count_follows_the_exe_formula() {
        assert_eq!(grid_count(6000.0), 2);
        assert_eq!(grid_count(30000.0), 5);
    }

    #[test]
    fn radix_sort_matches_a_full_sort() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut keys: Vec<u64> = (0..20_000u64)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                // few distinct distances, so equal high halves must keep the index order
                ((x % 97) | (((x >> 40) % 3) << 29)) << 32 | i
            })
            .collect();
        let mut want = keys.clone();
        want.sort_unstable();
        super::radix_sort_high(&mut keys, &mut Vec::new());
        assert_eq!(keys, want);
    }

    #[test]
    fn fold_stays_inside_half_the_extent() {
        for x in [-90000.0, -1.0, 0.0, 7999.0, 40000.0, 123456.0] {
            let f = fold(x, 80000.0);
            assert!((-40000.0..40000.0).contains(&f), "{x} -> {f}");
        }
        assert!((fold(80000.0 + 123.0, 80000.0) - 123.0).abs() < 1.0);
    }
}

#[cfg(all(test, feature = "pak"))]
mod real_data {
    use crate::TextureSource;

    /// Flight at 100 m/s with 20 degrees/s turning, once with the list rebuilt every frame and once with
    /// the cache: list changes of sprites inside the view (pops), and the screen offset (2560 px, 90 degrees)
    /// of the cached sprites against the exact ones.
    #[test]
    #[ignore = "needs the game packs"]
    fn sky_popping() {
        use super::{build, Camera3, CloudCache};
        use glam::Vec3;
        use std::collections::HashMap;
        let packs = tmf_paths::find_packs(None).expect("Packs");
        let src = crate::pak::PakTextureSource::open(&packs).unwrap();
        let d = src.clouds("Stadium").expect("clouds");
        let light = Vec3::new(-0.4, -0.5, 0.3).normalize();
        let rgb = (Vec3::splat(0.5), Vec3::ONE);
        let range = 80_000.0;
        let mut cache = CloudCache::default();
        let (mut rebuilds, mut appear, mut vanish, mut shown) = (0u32, 0u32, 0u32, 0u32);
        let (mut worst_px, mut sum_px, mut n_px) = (0f32, 0f64, 0u64);
        let mut prev: HashMap<u64, ([f32; 3], f32)> = HashMap::new();
        let mut cpu = std::time::Duration::ZERO;
        for step in 0..3000 {
            let t = step as f64 * 0.005;
            let eye = Vec3::new(500.0, 50.0, 800.0 - 100.0 * t as f32);
            let yaw = (20.0f32 * t as f32).to_radians();
            let dir = Vec3::new(-yaw.sin(), 0.05, -yaw.cos()).normalize();
            let view = glam::camera::rh::view::look_at_mat4(eye, eye + dir, Vec3::Y);
            let cam = Camera3 { position: eye };
            let t0 = std::time::Instant::now();
            rebuilds += u32::from(cache.update(&d, &cam, t * 1000.0, range, light, rgb));
            cpu += t0.elapsed();
            let shift = cache.shift(&d, t * 1000.0);
            let mut exact: Vec<(u64, super::Particle)> = Vec::new();
            build(&d, &super::prepare(&d, light), &cam, t * 1000.0, range, super::FADE_WIDTH, light, rgb, &mut |id, p| exact.push((id, p)));
            let in_view = |p: Vec3| {
                let v = view.transform_point3(p);
                v.z < 0.0 && v.x.abs() < -0.7 * v.z && v.y.abs() < -0.7 * v.z
            };
            // the cache holds every sprite of the list, so identify by position
            let cached: Vec<Vec3> = cache.sprites.iter().map(|p| Vec3::from_array(p.position) + Vec3::new(0.0, 0.0, shift)).collect();
            let now: HashMap<u64, ([f32; 3], f32)> = exact.iter().map(|(id, p)| (*id, (p.position, p.color[3]))).collect();
            if step > 0 {
                appear += now.iter().filter(|(id, (p, a))| *a > 0.05 && in_view(Vec3::from_array(*p)) && !prev.contains_key(*id)).count() as u32;
                vanish += prev.iter().filter(|(id, (p, a))| *a > 0.05 && in_view(Vec3::from_array(*p)) && !now.contains_key(*id)).count() as u32;
                shown += now.iter().filter(|(_, (p, _))| in_view(Vec3::from_array(*p))).count() as u32;
            }
            prev = now;
            if step % 50 == 0 {
                for (_, p) in exact.iter().filter(|(_, p)| in_view(Vec3::from_array(p.position))) {
                    let pe = Vec3::from_array(p.position);
                    let Some(pc) = cached.iter().min_by(|a, b| (**a - pe).length_squared().total_cmp(&(**b - pe).length_squared())) else { continue };
                    let (de, dc) = ((pe - eye).normalize(), (*pc - eye).normalize());
                    let px = de.dot(dc).clamp(-1.0, 1.0).acos().to_degrees() * (2560.0 / 90.0);
                    worst_px = worst_px.max(px);
                    sum_px += f64::from(px);
                    n_px += 1;
                }
            }
        }
        eprintln!(
            "{} sprites per rebuild; frame-exact list: appear {appear} vanish {vanish} of {shown} sprite-frames in view; cache: {rebuilds} rebuilds in 3000 frames,              CPU {:.4} ms/frame, offset to exact: mean {:.2} px, worst {:.2} px",
            cache.sprites.len(),
            cpu.as_secs_f64() * 1000.0 / 3000.0,
            sum_px / n_px.max(1) as f64,
            worst_px
        );
    }

    #[test]
    #[ignore = "needs the game packs"]
    fn stadium_clouds_load() {
        let packs = tmf_paths::find_packs(None).expect("Packs");
        let src = crate::pak::PakTextureSource::open(&packs).unwrap();
        let d = src.clouds("Stadium").expect("clouds");
        eprintln!("clusters {} texture {:?} profile {:?} {} {} {}", d.clusters.len(), d.texture, d.profile, d.start_height, d.end_height, d.wind);
        for (i, c) in d.clusters.iter().enumerate() {
            let n: usize = c.iter().map(|v| v.sprites.len()).sum();
            let s = c.first().and_then(|v| v.sprites.first());
            eprintln!("cluster {i}: {} visuals, {n} sprites, first {:?}", c.len(), s);
        }
    }
}
