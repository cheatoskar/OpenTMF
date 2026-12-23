//! Even light over block borders: in the game's RGB lightmaps (sunset, night) a block with levels of detail has the sun
//! and the lamps once per level, for the levels lie on the same texels (inferred from the atlases: texels of only one
//! level are as bright as the next block's). Its floor ends in a hard bright edge. [`even_out`] finds such floors by
//! their levels and by the jump towards a neighbour without levels and takes the extra light out; what no neighbour
//! confirms stays. A wanted deviation: the original shows the edges. The game's files are only read.
//!
//! Only platforms, where the campaign's tracks bear this out: the jumps of dirt and inflatables just move to the next
//! block, and most roads with one are brighter than one neighbour and darker than another.

use std::collections::{BTreeMap, HashMap};

use glam::{Mat4, Vec2, Vec3};
use tmf_scene::{RenderLayer, RenderScene};

use crate::texture::{TexFormat, TextureImage};

/// Spacing of the samples along a block border and their distance from it (m); a texel is about 0.8 m.
const STEP: f32 = 0.5;
/// Smallest jump that counts and how many samples have to show one.
const JUMP: f32 = 12.0;
const MIN_JUMPS: usize = 8;
/// Rings of texels around a floor that filtering reads, too.
const GUTTER: usize = 2;
const GRID: f32 = 8.0;

type Key = [u32; 4];

fn is_platform(path: &str) -> bool {
    path.rsplit(['\\', '/']).next().is_some_and(|f| f.starts_with("StadiumPlatform"))
}

struct Tri {
    p: [Vec3; 3],
    uv: [Vec2; 3],
    key: Key,
    material: u32,
}

struct Sample {
    at: Vec3,
    base: Vec3,
}

fn key(r: [f32; 4]) -> Key {
    r.map(f32::to_bits)
}

/// Barycentric weights of `q` in the 2D triangle, `None` outside.
fn weights(t: [Vec2; 3], q: Vec2) -> Option<[f32; 3]> {
    let (a, b, c) = (t[1] - t[0], t[2] - t[0], q - t[0]);
    let d = a.perp_dot(b);
    if d.abs() < 1e-9 {
        return None;
    }
    let (u, v) = (c.perp_dot(b) / d, a.perp_dot(c) / d);
    (u >= -1e-4 && v >= -1e-4 && u + v <= 1.0002).then_some([1.0 - u - v, u, v])
}

fn mix3(v: [Vec3; 3], w: [f32; 3]) -> Vec3 {
    v[0] * w[0] + v[1] * w[1] + v[2] * w[2]
}

fn flat(p: [Vec3; 3]) -> bool {
    let n = (p[1] - p[0]).cross(p[2] - p[0]);
    n.length() > 1e-5 && n.y > 0.98 * n.length()
}

/// One level of the atlas, its BC1 blocks decoded when they are needed.
struct Level<'a> {
    w: usize,
    h: usize,
    data: &'a [u8],
    px: Vec<u8>,
    ready: Vec<bool>,
    touched: Vec<bool>,
}

impl Level<'_> {
    fn at(&mut self, uv: Vec2) -> Vec3 {
        let x = ((uv.x * self.w as f32).max(0.0) as usize).min(self.w - 1);
        let y = ((uv.y * self.h as f32).max(0.0) as usize).min(self.h - 1);
        self.get(x, y)
    }

    fn get(&mut self, x: usize, y: usize) -> Vec3 {
        let b = y / 4 * self.w.div_ceil(4) + x / 4;
        if !std::mem::replace(&mut self.ready[b], true) {
            let block = crate::texture::decode_bc(TexFormat::Bc1, &self.data[b * 8..b * 8 + 8], 4, 4).expect("a whole block");
            let (x0, y0) = (x / 4 * 4, y / 4 * 4);
            for n in 0..4.min(self.h - y0) {
                let (o, len) = (((y0 + n) * self.w + x0) * 4, 4.min(self.w - x0) * 4);
                self.px[o..o + len].copy_from_slice(&block[n * 16..n * 16 + len]);
            }
        }
        let o = (y * self.w + x) * 4;
        Vec3::new(f32::from(self.px[o]), f32::from(self.px[o + 1]), f32::from(self.px[o + 2]))
    }

    fn set(&mut self, x: usize, y: usize, v: Vec3) {
        let o = (y * self.w + x) * 4;
        for (d, s) in self.px[o..o + 3].iter_mut().zip(v.to_array()) {
            *d = s.round().clamp(0.0, 255.0) as u8;
        }
        self.touched[y / 4 * self.w.div_ceil(4) + x / 4] = true;
    }
}

/// `mesh_uv` and `rects` as in `SceneExtras` and `LightmapData`. Only for the game's own RGB atlases. How many of the
/// atlas' BC1 blocks have changed.
pub fn even_out(scene: &RenderScene, mesh_uv: &[Vec<[f32; 2]>], rects: &[[f32; 4]], atlas: &mut TextureImage) -> usize {
    let sizes: Vec<[usize; 2]> = (0..atlas.mips.len()).map(|l| [atlas.width, atlas.height].map(|v| (v >> l).max(1) as usize)).collect();
    let bc1 = |s: &[usize; 2]| s[0].div_ceil(4) * s[1].div_ceil(4);
    if atlas.format != TexFormat::Bc1 || sizes.is_empty() || atlas.mips.iter().zip(&sizes).any(|(d, s)| d.len() < bc1(s) * 8) {
        return 0;
    }
    let mut blocks: HashMap<Key, Vec<usize>> = HashMap::new();
    for (i, inst) in scene.instances.iter().enumerate() {
        if rects.get(i).is_some_and(|r| r[0] > 0.0) && inst.visible && inst.layer == RenderLayer::World {
            blocks.entry(key(rects[i])).or_default().push(i);
        }
    }
    let platform: Vec<bool> = scene.materials.iter().map(|m| is_platform(&m.source_path)).collect();
    if !platform.contains(&true) {
        return 0;
    }
    // Materials by path: every mesh may bring its own entry.
    let mut names: HashMap<&str, u32> = HashMap::new();
    let material: Vec<u32> = scene
        .materials
        .iter()
        .map(|m| {
            let n = names.len() as u32;
            *names.entry(m.source_path.as_str()).or_insert(n)
        })
        .collect();
    let tris = |i: usize| {
        let inst = &scene.instances[i];
        let (mesh, uv) = (&scene.meshes[inst.mesh as usize], &mesh_uv[inst.mesh as usize]);
        let (m, r) = (Mat4::from_cols_array_2d(&inst.transform), rects[i]);
        let (whole, material) = (uv.len() == mesh.vertices.len(), material[inst.material as usize]);
        mesh.indices.chunks_exact(3).filter(move |_| whole).map(move |t| Tri {
            p: [0, 1, 2].map(|k| m.transform_point3(mesh.vertices[t[k] as usize].position.into())),
            uv: [0, 1, 2].map(|k| {
                let u = uv[t[k] as usize];
                Vec2::new(u[0] * r[0] + r[2], u[1] * r[1] + r[3])
            }),
            key: key(r),
            material,
        })
    };
    // Floors with more than one level: (block, material) -> flat triangles per level.
    let mut floors: Vec<(Key, u32, BTreeMap<u32, Vec<Tri>>)> = Vec::new();
    for (&k, list) in &blocks {
        if list.iter().all(|&i| scene.instances[i].lod_level == 0) {
            continue;
        }
        let mut by: HashMap<u32, BTreeMap<u32, Vec<Tri>>> = HashMap::new();
        for &i in list.iter().filter(|&&i| platform[scene.instances[i].material as usize]) {
            for t in tris(i).filter(|t| flat(t.p)) {
                by.entry(t.material).or_default().entry(scene.instances[i].lod_level).or_default().push(t);
            }
        }
        floors.extend(by.into_iter().filter(|(_, l)| l.len() > 1 && l.contains_key(&0)).map(|(m, l)| (k, m, l)));
    }
    if floors.is_empty() {
        return 0;
    }
    floors.sort_by_key(|f| (f.0, f.1));
    let doubled: std::collections::HashSet<(Key, u32)> = floors.iter().map(|f| (f.0, f.1)).collect();
    let wanted: std::collections::HashSet<u32> = floors.iter().map(|f| f.1).collect();

    // Floors without levels, by place.
    let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    let mut single: Vec<Tri> = Vec::new();
    let cell = |v: f32| (v / GRID).floor() as i32;
    for (i, inst) in scene.instances.iter().enumerate() {
        if inst.lod_level != 0 || !wanted.contains(&material[inst.material as usize]) || !rects.get(i).is_some_and(|r| blocks.contains_key(&key(*r))) {
            continue;
        }
        for t in tris(i).filter(|t| flat(t.p) && !doubled.contains(&(t.key, t.material))) {
            let (lo, hi) = (t.p[0].min(t.p[1]).min(t.p[2]), t.p[0].max(t.p[1]).max(t.p[2]));
            for x in cell(lo.x)..=cell(hi.x) {
                for z in cell(lo.z)..=cell(hi.z) {
                    grid.entry((x, z)).or_default().push(single.len() as u32);
                }
            }
            single.push(t);
        }
    }
    let mut levels = Vec::new();
    for (data, s) in atlas.mips.iter().zip(&sizes) {
        levels.push(Level { w: s[0], h: s[1], data, px: vec![0; s[0] * s[1] * 4], ready: vec![false; bc1(s)], touched: vec![false; bc1(s)] });
    }

    let flat_uv = |t: &Tri| t.p.map(|p| Vec2::new(p.x, p.z));
    let hit = |t: &Tri, q: Vec3| {
        let w = weights(flat_uv(t), Vec2::new(q.x, q.z))?;
        ((mix3(t.p, w).y - q.y).abs() < 0.05).then(|| t.uv[0] * w[0] + t.uv[1] * w[1] + t.uv[2] * w[2])
    };
    for (k, mat, by) in &floors {
        let own = &by[&0];
        // Levels of detail on the texel under `q`.
        let count = |uv: Vec2| by.values().filter(|l| l.iter().any(|t| weights(t.uv, uv).is_some())).count() as f32;
        let mut edges: HashMap<[[i32; 3]; 2], (u32, usize, usize)> = HashMap::new();
        for (n, t) in own.iter().enumerate() {
            for e in 0..3 {
                let mut ends = [t.p[e], t.p[(e + 1) % 3]].map(|p| (p * 100.0).round().as_ivec3().to_array());
                ends.sort();
                edges.entry(ends).or_insert((0, n, e)).0 += 1;
            }
        }
        let mut open: Vec<_> = edges.into_values().filter(|e| e.0 == 1).map(|e| (e.1, e.2)).collect();
        open.sort_unstable();
        let (mut samples, mut jumps, mut fits, mut darker) = (Vec::new(), 0, 0, 0);
        for (n, e) in open {
            let t = &own[n];
            let (a, b, c) = (t.p[e], t.p[(e + 1) % 3], t.p[(e + 2) % 3]);
            let along = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
            let len = along.length();
            if len < 0.1 {
                continue;
            }
            let mut out = Vec3::new(along.z, 0.0, -along.x) / len;
            if out.dot(c - a) > 0.0 {
                out = -out;
            }
            let steps = (len / STEP).ceil() as usize;
            for s in 0..steps {
                let p = a.lerp(b, (s as f32 + 0.5) / steps as f32);
                let (inside, beyond) = (p - out * STEP, p + out * STEP);
                let Some(there) = grid
                    .get(&(cell(beyond.x), cell(beyond.z)))
                    .and_then(|l| l.iter().map(|&i| &single[i as usize]).filter(|t| t.key != *k && t.material == *mat).find_map(|t| hit(t, beyond)))
                else {
                    continue;
                };
                let Some(here) = own.iter().find_map(|t| hit(t, inside)) else { continue };
                let times = count(here);
                if times < 2.0 {
                    continue;
                }
                let (v, next) = (levels[0].at(here), levels[0].at(there));
                let jump = (v - next).max_element() > JUMP;
                // v = base + times x light, next = base + light.
                let base = (next * times - v) / (times - 1.0);
                let fit = base.min_element() > -0.1 * v.max_element();
                jumps += usize::from(jump);
                darker += usize::from((next - v).max_element() > JUMP);
                fits += usize::from(jump && fit);
                if fit {
                    samples.push(Sample { at: p, base: base.max(Vec3::ZERO).min(next) });
                }
            }
        }
        // Light added twice is nowhere darker than next to it; a shadow or a lamp at the border goes both ways or is short.
        if jumps < MIN_JUMPS || jumps * 4 < samples.len() || fits * 5 < jumps * 4 || darker * 10 > jumps {
            continue;
        }
        let others: Vec<Tri> = blocks[k].iter().flat_map(|&i| tris(i)).filter(|t| t.material != *mat).collect();
        for (n, l) in levels.iter_mut().enumerate() {
            take_out(l, 1.0 / (1 << n) as f32, by, &others, &samples);
        }
    }

    let mut changed: Vec<(usize, usize, [u8; 8])> = Vec::new();
    for (l, level) in levels.iter_mut().enumerate() {
        let bw = level.w.div_ceil(4);
        for b in 0..level.touched.len() {
            if level.touched[b] {
                let px = std::array::from_fn(|n| level.get((b % bw * 4 + n % 4).min(level.w - 1), (b / bw * 4 + n / 4).min(level.h - 1)));
                changed.push((l, b, encode_bc1(&px)));
            }
        }
    }
    drop(levels);
    for (l, b, block) in &changed {
        atlas.mips[*l][b * 8..b * 8 + 8].copy_from_slice(block);
    }
    changed.len()
}

/// Takes the extra light off the texels with more than one level of detail. `margin`: that of an atlas cell in texels
/// of this level; what lies beyond it belongs to another block.
fn take_out(l: &mut Level, margin: f32, by: &BTreeMap<u32, Vec<Tri>>, others: &[Tri], samples: &[Sample]) {
    let size = Vec2::new(l.w as f32, l.h as f32);
    let (mut lo, mut hi) = (Vec2::MAX, Vec2::MIN);
    for v in by.values().flatten().flat_map(|t| t.uv) {
        lo = lo.min(v * size);
        hi = hi.max(v * size);
    }
    let (lo, hi) = (lo - margin, hi + margin);
    let ours = |x: usize, y: usize| {
        let c = Vec2::new(x as f32, y as f32) + 0.5;
        c.cmpge(lo - 1e-3).all() && c.cmple(hi + 1e-3).all()
    };
    let (x0, y0) = ((lo.x.max(0.0) as usize).saturating_sub(GUTTER), (lo.y.max(0.0) as usize).saturating_sub(GUTTER));
    let (w, h) = (((hi.x as usize + 1 + GUTTER).min(l.w)).saturating_sub(x0), ((hi.y as usize + 1 + GUTTER).min(l.h)).saturating_sub(y0));
    let fill = |t: &Tri, f: &mut dyn FnMut(usize, Vec3)| {
        let q = t.uv.map(|v| v * size - Vec2::new(x0 as f32, y0 as f32));
        let (lo, hi) = (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]));
        for y in lo.y.max(0.0) as usize..(hi.y.max(0.0) as usize + 1).min(h) {
            for x in lo.x.max(0.0) as usize..(hi.x.max(0.0) as usize + 1).min(w) {
                if let Some(b) = weights(q, Vec2::new(x as f32 + 0.5, y as f32 + 0.5)) {
                    f(y * w + x, mix3(t.p, b));
                }
            }
        }
    };
    // 0: nothing here, else the number of levels; another surface of the block: not ours.
    let (mut times, mut place) = (vec![0u8; w * h], vec![Vec3::ZERO; w * h]);
    let mut taken = vec![false; w * h];
    for t in others {
        fill(t, &mut |o, _| taken[o] = true);
    }
    for list in by.values() {
        let mut seen = vec![false; w * h];
        for t in list {
            fill(t, &mut |o, p| {
                if !std::mem::replace(&mut seen[o], true) {
                    times[o] += 1;
                    place[o] = p;
                }
            });
        }
    }
    for _ in 0..GUTTER {
        let (old, from) = (times.clone(), place.clone());
        for o in (0..w * h).filter(|&o| old[o] == 0 && !taken[o] && ours(x0 + o % w, y0 + o / w)) {
            let (x, y) = (o % w, o / w);
            let near = [(x > 0, o.wrapping_sub(1)), (x + 1 < w, o + 1), (y > 0, o.wrapping_sub(w)), (y + 1 < h, o + w)];
            if let Some(&(_, n)) = near.iter().find(|(ok, n)| *ok && old[*n] > 1) {
                times[o] = old[n];
                place[o] = from[n];
            }
        }
    }
    for o in (0..w * h).filter(|&o| times[o] > 1) {
        let (mut sum, mut total) = (Vec3::ZERO, 0.0);
        for s in samples {
            let k = 1.0 / (s.at.distance_squared(place[o]) + 1.0);
            sum += s.base * k;
            total += k;
        }
        let base = sum / total;
        let (x, y) = (x0 + o % w, y0 + o / w);
        let v = l.get(x, y);
        let even = v - (v - base).max(Vec3::ZERO) * (1.0 - 1.0 / f32::from(times[o]));
        if (v - even).max_element() >= 1.0 {
            l.set(x, y, even);
        }
    }
}

fn to565(c: Vec3) -> u16 {
    let q = |v: f32, max: f32| (v.clamp(0.0, 255.0) / 255.0 * max).round() as u16;
    q(c.x, 31.0) << 11 | q(c.y, 63.0) << 5 | q(c.z, 31.0)
}

fn from565(c: u16) -> Vec3 {
    let (r, g, b) = (c >> 11, c >> 5 & 63, c & 31);
    Vec3::new(f32::from(r << 3 | r >> 2), f32::from(g << 2 | g >> 4), f32::from(b << 3 | b >> 2))
}

/// One opaque BC1 block: end points on the main axis of the colours, moved once to the least squares fit.
fn encode_bc1(px: &[Vec3; 16]) -> [u8; 8] {
    let mean = px.iter().sum::<Vec3>() / 16.0;
    let mut axis = Vec3::ONE;
    for _ in 0..8 {
        let next: Vec3 = px.iter().map(|p| (*p - mean) * (*p - mean).dot(axis)).sum();
        axis = next.try_normalize().unwrap_or(axis);
    }
    let axis = axis.normalize();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in px {
        let d = (*p - mean).dot(axis);
        lo = lo.min(d);
        hi = hi.max(d);
    }
    let pack = |a: Vec3, b: Vec3| {
        let (mut c0, mut c1) = (to565(a), to565(b));
        if c0 < c1 {
            std::mem::swap(&mut c0, &mut c1);
        }
        let (p0, p1) = (from565(c0), from565(c1));
        // Equal end points mean the mode with a transparent black: index 0 only.
        let pal = if c0 == c1 { [p0; 4] } else { [p0, p1, (p0 * 2.0 + p1) / 3.0, (p0 + p1 * 2.0) / 3.0] };
        let (mut bits, mut error) = (0u32, 0.0);
        for (n, p) in px.iter().enumerate() {
            let mut best = (0, f32::MAX);
            for (k, c) in pal.iter().enumerate() {
                let d = c.distance_squared(*p);
                if d < best.1 {
                    best = (k, d);
                }
            }
            bits |= (best.0 as u32) << (2 * n);
            error += best.1;
        }
        (c0, c1, bits, error)
    };
    let first = pack(mean + axis * hi, mean + axis * lo);
    let (mut aa, mut ab, mut bb, mut ap, mut bp) = (0.0f32, 0.0f32, 0.0f32, Vec3::ZERO, Vec3::ZERO);
    for (n, p) in px.iter().enumerate() {
        let a = [1.0, 0.0, 2.0 / 3.0, 1.0 / 3.0][(first.2 >> (2 * n) & 3) as usize];
        let b = 1.0 - a;
        aa += a * a;
        ab += a * b;
        bb += b * b;
        ap += *p * a;
        bp += *p * b;
    }
    let det = aa * bb - ab * ab;
    let mut best = first;
    if det.abs() > 1e-3 {
        let second = pack((ap * bb - bp * ab) / det, (bp * aa - ap * ab) / det);
        if second.3 < best.3 {
            best = second;
        }
    }
    let mut out = [0; 8];
    out[..2].copy_from_slice(&best.0.to_le_bytes());
    out[2..4].copy_from_slice(&best.1.to_le_bytes());
    out[4..].copy_from_slice(&best.2.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::{Instance, Material, Mesh, Vertex};

    const SIZE: usize = 256;
    /// Texels of a block's cell; the floor of 32 m fills it up to the margin.
    const CELL: usize = 64;

    fn scene(blocks: &[(f32, u32)]) -> (RenderScene, Vec<Vec<[f32; 2]>>, Vec<[f32; 4]>) {
        let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let v = |u: [f32; 2]| Vertex { position: [u[0] * 32.0, 0.0, u[1] * 32.0], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: u };
        let mut s = RenderScene {
            meshes: vec![Mesh { vertices: uv.map(v).to_vec(), indices: vec![0, 2, 1, 0, 3, 2] }],
            materials: vec![Material { source_path: r"Stadium\Media\Material\StadiumPlatform.Material.Gbx".into(), ..Default::default() }],
            ..Default::default()
        };
        let mut rects = Vec::new();
        for (n, &(x, levels)) in blocks.iter().enumerate() {
            for lod_level in 0..levels {
                s.instances.push(Instance {
                    mesh: 0,
                    material: 0,
                    transform: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)).to_cols_array_2d(),
                    layer: RenderLayer::World,
                    visible: true,
                    lod_level,
                    lod_far_distance: 0.0,
                });
                let c = CELL as f32 / SIZE as f32;
                let t = 1.0 / SIZE as f32;
                rects.push([c - 2.0 * t, c - 2.0 * t, n as f32 * c + t, t]);
            }
        }
        (s, vec![uv.to_vec()], rects)
    }

    /// Block n: `light[n]` in the lit half (v > 0.5), 60 in the shade.
    fn atlas(light: &[f32]) -> TextureImage {
        let level = |s: usize| {
            let (size, cell) = (SIZE / s, CELL / s);
            let at = |x: usize, y: usize| {
                let v = light.get(x / cell).filter(|_| y < cell).map_or(0.0, |l| if y >= cell / 2 { *l } else { 60.0 });
                Vec3::new(v, v, v * 0.8)
            };
            let mut out = Vec::new();
            for y in 0..size / 4 {
                for x in 0..size / 4 {
                    out.extend(encode_bc1(&std::array::from_fn(|n| at(x * 4 + n % 4, y * 4 + n / 4))));
                }
            }
            out
        };
        TextureImage { format: TexFormat::Bc1, width: SIZE as u32, height: SIZE as u32, mips: vec![level(1), level(2)], cube: false }
    }

    fn evened(s: &RenderScene, uv: &[Vec<[f32; 2]>], rects: &[[f32; 4]], a: &TextureImage) -> TextureImage {
        let mut out = a.clone();
        let n = even_out(s, uv, rects, &mut out);
        let differ = a.mips.iter().zip(&out.mips).flat_map(|(a, b)| a.chunks(8).zip(b.chunks(8))).filter(|(a, b)| a != b).count();
        assert!(differ <= n, "{differ} blocks differ, {n} reported");
        out
    }

    fn texel(a: &TextureImage, level: usize, block: usize, v: f32) -> f32 {
        let (s, c) = (SIZE >> level, CELL >> level);
        let px = crate::texture::decode_bc(a.format, &a.mips[level], s as u32, s as u32).unwrap();
        f32::from(px[((v * c as f32) as usize * s + block * c + c / 2) * 4])
    }

    #[test]
    fn light_of_two_levels_is_halved_next_to_a_single_one() {
        // 60 of the sky, 80 of the sun: once on the left, twice on the right; the third block has no neighbour.
        let (s, uv, rects) = scene(&[(0.0, 1), (32.0, 2), (200.0, 2)]);
        let game = atlas(&[140.0, 220.0, 220.0]);
        let even = evened(&s, &uv, &rects, &game);
        for level in 0..2 {
            let t = |b, v| texel(&even, level, b, v);
            assert!((t(1, 0.8) - 140.0).abs() < 8.0, "level {level}: {}", t(1, 0.8));
            assert!((t(1, 0.2) - 60.0).abs() < 8.0, "level {level}: shade {}", t(1, 0.2));
            assert_eq!((t(0, 0.8), t(2, 0.8)), (texel(&game, level, 0, 0.8), texel(&game, level, 2, 0.8)));
        }
        for (level, (a, b)) in game.mips.iter().zip(&even.mips).enumerate() {
            let (row, cell) = ((SIZE >> level) / 4, (CELL >> level) / 4);
            for n in (0..a.len() / 8).filter(|n| a[n * 8..n * 8 + 8] != b[n * 8..n * 8 + 8]) {
                assert!((cell..2 * cell).contains(&(n % row)) && n / row < cell, "only the middle block");
            }
        }
    }

    #[test]
    fn without_a_jump_nothing_changes() {
        let (s, uv, rects) = scene(&[(0.0, 1), (32.0, 2)]);
        assert_eq!(evened(&s, &uv, &rects, &atlas(&[140.0, 144.0])).mips, atlas(&[140.0, 144.0]).mips);
        // Too bright for two times the light.
        assert_eq!(evened(&s, &uv, &rects, &atlas(&[70.0, 250.0])).mips, atlas(&[70.0, 250.0]).mips);
        let (s, uv, rects) = scene(&[(0.0, 1), (32.0, 1)]);
        assert_eq!(evened(&s, &uv, &rects, &atlas(&[140.0, 220.0])).mips, atlas(&[140.0, 220.0]).mips, "one level each");
    }

    /// The floor is brighter than one neighbour and darker than the other, so its light is not doubled.
    #[test]
    fn light_that_jumps_both_ways_stays() {
        let (s, uv, rects) = scene(&[(0.0, 1), (32.0, 2), (64.0, 1)]);
        let game = atlas(&[140.0, 220.0, 250.0]);
        assert_eq!(evened(&s, &uv, &rects, &game).mips, game.mips);
        let doubled = atlas(&[140.0, 220.0, 140.0]);
        assert_ne!(evened(&s, &uv, &rects, &doubled).mips, doubled.mips, "the same floor between two darker ones");
    }

    #[test]
    fn dirt_grass_and_roads_stay() {
        let (mut s, uv, rects) = scene(&[(0.0, 1), (32.0, 2)]);
        let game = atlas(&[140.0, 220.0]);
        assert_ne!(evened(&s, &uv, &rects, &game).mips, game.mips);
        for m in ["StadiumDirt", "StadiumGrass", "StadiumFabric", "StadiumRoad", "StadiumInflatable2"] {
            s.materials[0].source_path = format!(r"Stadium\Media\Material\{m}.Material.Gbx");
            assert_eq!(evened(&s, &uv, &rects, &game).mips, game.mips, "{m}");
        }
    }
}
