//! BC1 (DXT1) and BC3 (DXT5) block decoding and encoding on RGBA8 images, and box-filter mip chains.

use crate::Rgba8;

fn expand565(v: u16) -> [u8; 3] {
    let (r, g, b) = ((v >> 11) & 31, (v >> 5) & 63, v & 31);
    [((r << 3) | (r >> 2)) as u8, ((g << 2) | (g >> 4)) as u8, ((b << 3) | (b >> 2)) as u8]
}

fn expand_f(v: u16) -> [f32; 3] {
    let c = expand565(v);
    [c[0] as f32, c[1] as f32, c[2] as f32]
}

fn pack565(c: [f32; 3]) -> u16 {
    let q = |v: f32, max: f32| (v.clamp(0.0, 255.0) / 255.0 * max + 0.5) as u16;
    (q(c[0], 31.0) << 11) | (q(c[1], 63.0) << 5) | q(c[2], 31.0)
}

fn bc1_palette(c0: u16, c1: u16) -> [[u8; 4]; 4] {
    let (a, b) = (expand565(c0), expand565(c1));
    let mix = |wa: u32, wb: u32, d: u32| std::array::from_fn::<u8, 3, _>(|i| ((wa * a[i] as u32 + wb * b[i] as u32) / d) as u8);
    let (p2, p3) = if c0 > c1 { (mix(2, 1, 3), mix(1, 2, 3)) } else { (mix(1, 1, 2), [0, 0, 0]) };
    [[a[0], a[1], a[2], 255], [b[0], b[1], b[2], 255], [p2[0], p2[1], p2[2], 255], [p3[0], p3[1], p3[2], if c0 > c1 { 255 } else { 0 }]]
}

fn bc3_alpha_palette(a0: u8, a1: u8) -> [u8; 8] {
    let (x, y) = (a0 as u32, a1 as u32);
    let mut p = [a0, a1, 0, 0, 0, 0, 0, 0];
    if a0 > a1 {
        for k in 2..8u32 {
            p[k as usize] = (((8 - k) * x + (k - 1) * y) / 7) as u8;
        }
    } else {
        for k in 2..6u32 {
            p[k as usize] = (((6 - k) * x + (k - 1) * y) / 5) as u8;
        }
        p[6] = 0;
        p[7] = 255;
    }
    p
}

fn decode_color_block(b: &[u8], out: &mut [[u8; 4]; 16]) {
    let (c0, c1) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
    let pal = bc1_palette(c0, c1);
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    for (i, px) in out.iter_mut().enumerate() {
        *px = pal[((bits >> (2 * i)) & 3) as usize];
    }
}

fn decode_alpha_block(b: &[u8], out: &mut [[u8; 4]; 16]) {
    let pal = bc3_alpha_palette(b[0], b[1]);
    let mut bits = 0u64;
    for (i, v) in b[2..8].iter().enumerate() {
        bits |= (*v as u64) << (8 * i);
    }
    for (i, px) in out.iter_mut().enumerate() {
        px[3] = pal[((bits >> (3 * i)) & 7) as usize];
    }
}

/// Decodes one mip level of BC1 (`alpha_block = false`, 8 bytes per block) or BC3 (16 bytes per block).
pub fn decode(data: &[u8], width: u32, height: u32, bc3: bool) -> Option<Rgba8> {
    let (w, h) = (width as usize, height as usize);
    let bytes = if bc3 { 16 } else { 8 };
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    if data.len() < bw * bh * bytes {
        return None;
    }
    let mut out = vec![0u8; w * h * 4];
    for by in 0..bh {
        for bx in 0..bw {
            let b = &data[(by * bw + bx) * bytes..][..bytes];
            let mut px = [[0u8; 4]; 16];
            if bc3 {
                decode_color_block(&b[8..], &mut px);
                decode_alpha_block(b, &mut px);
            } else {
                decode_color_block(b, &mut px);
            }
            for (i, p) in px.iter().enumerate() {
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x < w && y < h {
                    out[(y * w + x) * 4..][..4].copy_from_slice(p);
                }
            }
        }
    }
    Some(Rgba8 { width, height, data: out })
}

fn block_pixels(img: &Rgba8, bx: usize, by: usize) -> [[u8; 4]; 16] {
    let (w, h) = (img.width as usize, img.height as usize);
    std::array::from_fn(|i| {
        let (x, y) = ((bx * 4 + i % 4).min(w - 1), (by * 4 + i / 4).min(h - 1));
        let p = &img.data[(y * w + x) * 4..][..4];
        [p[0], p[1], p[2], p[3]]
    })
}

fn dist2(a: [u8; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] as f32 - b[i]).powi(2)).sum()
}

/// Indices of the nearest palette entries (colour only, the 4th entry counts only in 4-colour mode) and the error.
fn index_pixels(px: &[[f32; 3]; 16], pal: &[[u8; 4]; 4], four: bool) -> ([u8; 16], f32) {
    let mut idx = [0u8; 16];
    let mut err = 0.0;
    for (i, p) in px.iter().enumerate() {
        let (mut best, mut best_d) = (0, f32::MAX);
        for (k, c) in pal.iter().enumerate() {
            if !four && k == 3 {
                continue;
            }
            let d = dist2([c[0], c[1], c[2]], *p);
            if d < best_d {
                (best, best_d) = (k, d);
            }
        }
        idx[i] = best as u8;
        err += best_d;
    }
    (idx, err)
}

/// The two extreme points of `px` along their principal axis.
fn principal_ends(px: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let n = px.len() as f32;
    let mean: [f32; 3] = std::array::from_fn(|c| px.iter().map(|p| p[c]).sum::<f32>() / n);
    let mut cov = [[0.0f32; 3]; 3];
    for p in px {
        let d: [f32; 3] = std::array::from_fn(|c| p[c] - mean[c]);
        for i in 0..3 {
            for j in 0..3 {
                cov[i][j] += d[i] * d[j];
            }
        }
    }
    // Start from the covariance column with the most variance; a fixed start can be orthogonal to the real axis.
    let k = (0..3).max_by(|a, b| cov[*a][*a].total_cmp(&cov[*b][*b])).unwrap_or(0);
    let mut axis = [cov[0][k], cov[1][k], cov[2][k]];
    let len = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
    axis = if len > 1e-6 { [axis[0] / len, axis[1] / len, axis[2] / len] } else { [0.57, 0.58, 0.57] };
    for _ in 0..8 {
        let n: [f32; 3] = std::array::from_fn(|i| (0..3).map(|j| cov[i][j] * axis[j]).sum());
        let len = n.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len < 1e-6 {
            break;
        }
        axis = [n[0] / len, n[1] / len, n[2] / len];
    }
    let proj = |p: &[f32; 3]| (0..3).map(|c| (p[c] - mean[c]) * axis[c]).sum::<f32>();
    let (mut lo, mut hi) = (px[0], px[0]);
    let (mut plo, mut phi) = (f32::MAX, f32::MIN);
    for p in px {
        let t = proj(p);
        if t < plo {
            (plo, lo) = (t, *p);
        }
        if t > phi {
            (phi, hi) = (t, *p);
        }
    }
    (lo, hi)
}

/// `allow_black`: also try the 3-colour mode whose 4th entry is black (BC3 only, where colour alpha is unused);
/// the game's skins use it for blocks with very dark texels.
fn encode_color_block(rgba: &[[u8; 4]; 16], allow_black: bool) -> [u8; 8] {
    let px: [[f32; 3]; 16] = std::array::from_fn(|i| [rgba[i][0] as f32, rgba[i][1] as f32, rgba[i][2] as f32]);
    let (lo, hi) = principal_ends(&px);
    let mut best: Option<(f32, u16, u16, [u8; 16])> = None;
    let mut ends = (lo, hi);
    for _ in 0..3 {
        let (mut c0, mut c1) = (pack565(ends.1), pack565(ends.0));
        if c0 < c1 {
            std::mem::swap(&mut c0, &mut c1);
        }
        let four = c0 > c1;
        let pal = bc1_palette(c0, c1);
        let (mut idx, err) = index_pixels(&px, &pal, four);
        if four && best.as_ref().is_none_or(|b| err < b.0) || (!four && best.is_none()) {
            if !four {
                idx = [0; 16];
            }
            best = Some((err, c0, c1, idx));
        } else if !four {
            break;
        }
        if err == 0.0 || !four {
            break;
        }
        // Least-squares endpoints for the chosen indices (weights of c0/c1 per index: 1, 0, 2/3, 1/3).
        let w = |k: u8| match k {
            0 => 1.0f32,
            1 => 0.0,
            2 => 2.0 / 3.0,
            _ => 1.0 / 3.0,
        };
        let (mut aa, mut bb, mut ab) = (0.0f32, 0.0f32, 0.0f32);
        let (mut ax, mut bx) = ([0.0f32; 3], [0.0f32; 3]);
        for (p, k) in px.iter().zip(idx) {
            let (a, b) = (w(k), 1.0 - w(k));
            aa += a * a;
            bb += b * b;
            ab += a * b;
            for c in 0..3 {
                ax[c] += a * p[c];
                bx[c] += b * p[c];
            }
        }
        let det = aa * bb - ab * ab;
        if det.abs() < 1e-4 {
            break;
        }
        let e0: [f32; 3] = std::array::from_fn(|c| (ax[c] * bb - bx[c] * ab) / det);
        let e1: [f32; 3] = std::array::from_fn(|c| (bx[c] * aa - ax[c] * ab) / det);
        ends = (e1, e0);
    }
    let (mut err, mut c0, mut c1, mut idx) = best.expect("first iteration always stores a candidate");
    if err > 0.0 {
        // 3-colour mode (c0 <= c1): the midpoint is exact, which the game's compressor uses a lot; the 4th entry
        // is black and only usable where colour alpha does not matter.
        let (e0, e1) = (expand_f(c0), expand_f(c1));
        let mut try_ends = |l: [f32; 3], h: [f32; 3]| {
            let (mut a, mut b) = (pack565(l), pack565(h));
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            let (i3, e3) = index_pixels(&px, &bc1_palette(a, b), allow_black);
            if e3 < err {
                (err, c0, c1, idx) = (e3, a, b, i3);
            }
        };
        try_ends(e0, e1);
        if allow_black {
            let light: Vec<[f32; 3]> = px.iter().copied().filter(|p| !p.iter().all(|v| *v < 24.0)).collect();
            if light.len() < 16 && !light.is_empty() {
                let (l, h) = principal_ends(&light);
                try_ends(l, h);
            }
        }
    }
    let _ = err;
    let mut out = [0u8; 8];
    out[0..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    let bits: u32 = idx.iter().enumerate().map(|(i, k)| (*k as u32) << (2 * i)).sum();
    out[4..8].copy_from_slice(&bits.to_le_bytes());
    out
}

fn encode_alpha_block(a: &[u8; 16]) -> [u8; 8] {
    let (lo, hi) = (*a.iter().min().unwrap(), *a.iter().max().unwrap());
    let mut best: Option<(u32, [u8; 2], [u8; 16])> = None;
    // 8-value mode (first endpoint larger) and 6-value mode with 0/255 (first endpoint smaller or equal).
    for (a0, a1) in [(hi, lo), (lo, hi)] {
        let pal = bc3_alpha_palette(a0, a1);
        let mut idx = [0u8; 16];
        let mut err = 0u32;
        for (i, v) in a.iter().enumerate() {
            let (k, d) = pal.iter().enumerate().map(|(k, p)| (k, (*p as i32 - *v as i32).unsigned_abs().pow(2))).min_by_key(|x| x.1).unwrap();
            idx[i] = k as u8;
            err += d;
        }
        if best.as_ref().is_none_or(|b| err < b.0) {
            best = Some((err, [a0, a1], idx));
        }
    }
    let (_, ends, idx) = best.unwrap();
    let mut bits = 0u64;
    for (i, k) in idx.iter().enumerate() {
        bits |= (*k as u64) << (3 * i);
    }
    let mut out = [0u8; 8];
    out[0] = ends[0];
    out[1] = ends[1];
    out[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
    out
}

/// Encodes one image level as BC1 or BC3 (alpha from the A channel; BC1 ignores it).
pub fn encode(img: &Rgba8, bc3: bool) -> Vec<u8> {
    let (bw, bh) = ((img.width as usize).div_ceil(4), (img.height as usize).div_ceil(4));
    let mut out = Vec::with_capacity(bw * bh * if bc3 { 16 } else { 8 });
    for by in 0..bh {
        for bx in 0..bw {
            let px = block_pixels(img, bx, by);
            if bc3 {
                out.extend_from_slice(&encode_alpha_block(&std::array::from_fn(|i| px[i][3])));
            }
            out.extend_from_slice(&encode_color_block(&px, bc3));
        }
    }
    out
}

/// Next smaller level by averaging 2x2 texels per channel (the skin's alpha is gloss, so no premultiplication).
pub fn half(img: &Rgba8) -> Rgba8 {
    let (w, h) = ((img.width / 2).max(1), (img.height / 2).max(1));
    let mut data = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let mut sum = 0u32;
                let mut n = 0u32;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((x * 2 + dx).min(img.width - 1), (y * 2 + dy).min(img.height - 1));
                    sum += img.data[((sy * img.width + sx) * 4) as usize + c] as u32;
                    n += 1;
                }
                data[((y * w + x) * 4) as usize + c] = ((sum + n / 2) / n) as u8;
            }
        }
    }
    Rgba8 { width: w, height: h, data }
}

/// Number of levels down to 1x1.
pub fn mip_count(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: u32, h: u32) -> Rgba8 {
        let mut img = Rgba8::new(w, h, [0; 4]);
        for y in 0..h {
            for x in 0..w {
                img.set_pixel(x, y, [(x * 255 / (w - 1)) as u8, (y * 255 / (h - 1)) as u8, 128, (x * 255 / (w - 1)) as u8]);
            }
        }
        img
    }

    fn mean_err(a: &Rgba8, b: &Rgba8, channels: usize) -> f32 {
        let s: u32 = a.data.chunks(4).zip(b.data.chunks(4)).map(|(p, q)| (0..channels).map(|c| p[c].abs_diff(q[c]) as u32).sum::<u32>()).sum();
        s as f32 / (a.width * a.height) as f32 / channels as f32
    }

    #[test]
    fn solid_colours_and_gradients_survive_bc3() {
        let solid = Rgba8::new(8, 8, [200, 100, 50, 255]);
        let out = decode(&encode(&solid, true), 8, 8, true).unwrap();
        assert!(mean_err(&solid, &out, 4) < 3.0, "{:?}", out.pixel(0, 0));
        let g = gradient(32, 32);
        let out = decode(&encode(&g, true), 32, 32, true).unwrap();
        assert!(mean_err(&g, &out, 4) < 4.0, "{}", mean_err(&g, &out, 4));
    }

    #[test]
    fn bc1_ignores_alpha_and_is_opaque() {
        // A colour ramp along one line fits the two endpoints well; alpha varies but is dropped.
        let mut g = Rgba8::new(16, 16, [0; 4]);
        for y in 0..16 {
            for x in 0..16 {
                g.set_pixel(x, y, [(x * 16) as u8, (x * 8) as u8, 100, (y * 16) as u8]);
            }
        }
        let out = decode(&encode(&g, false), 16, 16, false).unwrap();
        assert!(mean_err(&g, &out, 3) < 4.0, "{}", mean_err(&g, &out, 3));
        assert!(out.data.chunks(4).all(|p| p[3] == 255));
    }

    #[test]
    fn odd_sizes_and_mip_counts() {
        let img = gradient(10, 6);
        let out = decode(&encode(&img, true), 10, 6, true).unwrap();
        assert_eq!((out.width, out.height), (10, 6));
        assert_eq!(mip_count(1024, 1024), 11);
        assert_eq!(mip_count(128, 128), 8);
        assert_eq!(half(&img).width, 5);
        assert_eq!(half(&Rgba8::new(1, 1, [1; 4])).width, 1);
    }

    #[test]
    fn both_alpha_modes_are_exercised() {
        let mut img = Rgba8::new(4, 4, [10, 20, 30, 0]);
        for i in 0..16 {
            img.set_pixel(i % 4, i / 4, [10, 20, 30, if i < 8 { (i * 32) as u8 } else { 255 }]);
        }
        let out = decode(&encode(&img, true), 4, 4, true).unwrap();
        assert!(mean_err(&Rgba8 { data: img.data.iter().skip(3).step_by(4).flat_map(|a| [*a; 4]).collect(), ..img.clone() }, &Rgba8 { data: out.data.iter().skip(3).step_by(4).flat_map(|a| [*a; 4]).collect(), ..out.clone() }, 1) < 6.0);
    }
}
