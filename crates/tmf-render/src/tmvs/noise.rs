//! The clouds' 3D noise volume: port of TMVS `src/noise.cpp:8-98` (`noise::cloudVolume`).

fn hash(x: i32, y: i32, z: i32, seed: i32) -> u32 {
    let h = (x as u32)
        .wrapping_mul(374761393)
        .wrapping_add((y as u32).wrapping_mul(668265263))
        .wrapping_add((z as u32).wrapping_mul(2147483647))
        .wrapping_add((seed as u32).wrapping_mul(144665));
    let h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^ (h >> 16)
}

fn unit(h: u32) -> f32 {
    (h & 0xFFFFFF) as f32 / 16777216.0
}

fn wrap(i: i32, period: i32) -> i32 {
    ((i % period) + period) % period
}

fn worley(x: f32, y: f32, z: f32, cells: i32, seed: i32) -> f32 {
    let (px, py, pz) = (x * cells as f32, y * cells as f32, z * cells as f32);
    let (cx, cy, cz) = (px.floor() as i32, py.floor() as i32, pz.floor() as i32);
    let mut best = 9.0f32;
    for k in -1..=1 {
        for j in -1..=1 {
            for i in -1..=1 {
                let (gx, gy, gz) = (cx + i, cy + j, cz + k);
                let h = hash(wrap(gx, cells), wrap(gy, cells), wrap(gz, cells), seed);
                let fx = gx as f32 + unit(h) - px;
                let fy = gy as f32 + unit(h.wrapping_mul(747796405).wrapping_add(1)) - py;
                let fz = gz as f32 + unit(h.wrapping_mul(2891336453).wrapping_add(7)) - pz;
                best = best.min(fx * fx + fy * fy + fz * fz);
            }
        }
    }
    best.sqrt().min(1.0)
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

const GRADIENTS: [[f32; 3]; 12] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

fn gradient(x: i32, y: i32, z: i32, period: i32, dx: f32, dy: f32, dz: f32) -> f32 {
    let g = GRADIENTS[(hash(wrap(x, period), wrap(y, period), wrap(z, period), 99) % 12) as usize];
    g[0] * dx + g[1] * dy + g[2] * dz
}

fn perlin(x: f32, y: f32, z: f32, period: i32) -> f32 {
    let (px, py, pz) = (x * period as f32, y * period as f32, z * period as f32);
    let (ix, iy, iz) = (px.floor() as i32, py.floor() as i32, pz.floor() as i32);
    let (fx, fy, fz) = (px - ix as f32, py - iy as f32, pz - iz as f32);
    let (u, v, w) = (fade(fx), fade(fy), fade(fz));
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let g = |i: i32, j: i32, k: i32| gradient(ix + i, iy + j, iz + k, period, fx - i as f32, fy - j as f32, fz - k as f32);
    let x00 = lerp(g(0, 0, 0), g(1, 0, 0), u);
    let x10 = lerp(g(0, 1, 0), g(1, 1, 0), u);
    let x01 = lerp(g(0, 0, 1), g(1, 0, 1), u);
    let x11 = lerp(g(0, 1, 1), g(1, 1, 1), u);
    lerp(lerp(x00, x10, v), lerp(x01, x11, v), w)
}

fn worley_fbm(x: f32, y: f32, z: f32, cells: i32, seed: i32) -> f32 {
    (1.0 - worley(x, y, z, cells, seed)) * 0.625 + (1.0 - worley(x, y, z, cells * 2, seed + 1)) * 0.25 + (1.0 - worley(x, y, z, cells * 4, seed + 2)) * 0.125
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// `size`³ texels as RGBA8 bytes, x fastest: r = Perlin-Worley, g/b/a = Worley fBm at 4, 8 and 16 cells (TMVS stores
/// them as A8R8G8B8 with the same channel meaning).
pub(crate) fn cloud_volume(size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size * size * size * 4];
    let n = size as f32;
    for z in 0..size {
        for y in 0..size {
            for x in 0..size {
                let (fx, fy, fz) = ((x as f32 + 0.5) / n, (y as f32 + 0.5) / n, (z as f32 + 0.5) / n);
                let p = (0.5 + 0.5 * (perlin(fx, fy, fz, 4) + 0.5 * perlin(fx, fy, fz, 8) + 0.25 * perlin(fx, fy, fz, 16))).clamp(0.0, 1.0);
                let w = worley_fbm(fx, fy, fz, 4, 1);
                let pw = ((p - (w - 1.0)) / (1.0 - (w - 1.0)) - 0.25).clamp(0.0, 1.0) / 0.75;
                let o = ((z * size + y) * size + x) * 4;
                out[o] = byte(pw);
                out[o + 1] = byte(worley_fbm(fx, fy, fz, 4, 11));
                out[o + 2] = byte(worley_fbm(fx, fy, fz, 8, 21));
                out[o + 3] = byte(worley_fbm(fx, fy, fz, 16, 31));
            }
        }
    }
    out
}
