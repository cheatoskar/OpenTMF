//! Draws a model into a small picture with a clear background and a dark rim that keeps it readable on any scenery.

use glam::{Vec2, Vec3};
use tmf_modes::items::Item;

use crate::models;
use crate::shape::Shape;

/// Samples per pixel along a side.
const SUB: usize = 3;
/// Half the picture in units of the model.
const HALF: f32 = 1.14;
/// Width of the rim, part of the picture.
const RIM: f32 = 0.012;

/// RGBA8, rows top to bottom, `side` pixels square.
pub fn of(item: Item, side: usize) -> Vec<u8> {
    draw(&models::posed(item), side)
}

pub fn draw(shape: &Shape, side: usize) -> Vec<u8> {
    let n = side * SUB;
    let mut depth = vec![f32::MIN; n * n];
    let mut color = vec![Vec3::ZERO; n * n];
    let to_px = |p: Vec3| Vec2::new((p.x / HALF + 1.0) * 0.5 * n as f32, (1.0 - p.y / HALF) * 0.5 * n as f32);
    for (t, normals) in shape.0.iter().zip(shape.normals()) {
        let [a, b, c] = t.p.map(to_px);
        let area = (b - a).perp_dot(c - a);
        // The front runs the other way round with y down.
        if area.is_nan() || area >= 0.0 {
            continue;
        }
        let last = Vec2::splat(n as f32 - 1.0);
        let (lo, hi) = (a.min(b).min(c).clamp(Vec2::ZERO, last), a.max(b).max(c).clamp(Vec2::ZERO, last));
        for (y, x) in (lo.y as usize..=hi.y as usize).flat_map(|y| (lo.x as usize..=hi.x as usize).map(move |x| (y, x))) {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let w = [(c - b).perp_dot(p - b) / area, (a - c).perp_dot(p - c) / area, (b - a).perp_dot(p - a) / area];
            let z: f32 = (0..3).map(|i| w[i] * t.p[i].z).sum();
            if w.iter().all(|w| *w >= -1e-4) && z > depth[y * n + x] {
                depth[y * n + x] = z;
                let base = (0..3).map(|i| Vec3::from_array(t.c[i]) * w[i]).sum();
                color[y * n + x] = light(base, (0..3).map(|i| normals[i] * w[i]).sum::<Vec3>().normalize_or(Vec3::Z));
            }
        }
    }
    let there: Vec<bool> = depth.iter().map(|d| *d > f32::MIN).collect();
    let around = widen(&there, n, (RIM * n as f32).round() as usize);
    let mut out = Vec::with_capacity(side * side * 4);
    for (y, x) in (0..side).flat_map(|y| (0..side).map(move |x| (y, x))) {
        let (mut sum, mut all) = (Vec3::ZERO, 0.0);
        for (j, i) in (0..SUB).flat_map(|j| (0..SUB).map(move |i| (j, i))) {
            let k = (y * SUB + j) * n + x * SUB + i;
            sum += if there[k] { color[k].min(Vec3::ONE) } else { Vec3::splat(0.03) } * f32::from(u8::from(around[k]));
            all += f32::from(u8::from(around[k]));
        }
        out.extend((sum / f32::max(all, 1.0)).to_array().map(|v| (v * 255.0) as u8));
        out.push((all / (SUB * SUB) as f32 * 255.0) as u8);
    }
    out
}

/// In display values: the colours are already meant for the screen.
fn light(base: Vec3, n: Vec3) -> Vec3 {
    let sun = Vec3::new(-0.45, 0.75, 0.6).normalize();
    let half = (sun + Vec3::Z).normalize();
    let shade = 0.5 + 0.22 * (0.5 + 0.5 * n.y) + 0.42 * n.dot(sun).max(0.0);
    base * shade + Vec3::splat(0.5) * n.dot(half).max(0.0).powi(32)
}

/// The mask with a round brush of radius `r` around it.
fn widen(mask: &[bool], n: usize, r: usize) -> Vec<bool> {
    // Running sums: a row under the brush is asked in one step.
    let mut sums = vec![0u32; (n + 1) * n];
    for (y, x) in (0..n).flat_map(|y| (0..n).map(move |x| (y, x))) {
        sums[y * (n + 1) + x + 1] = sums[y * (n + 1) + x] + u32::from(mask[y * n + x]);
    }
    let under = |y: usize, x: usize| {
        (y.saturating_sub(r)..=(y + r).min(n - 1)).any(|j| {
            let half = ((r * r - j.abs_diff(y).pow(2)) as f32).sqrt() as usize;
            let row = &sums[j * (n + 1)..];
            row[(x + half + 1).min(n)] > row[x.saturating_sub(half)]
        })
    };
    (0..n).flat_map(|y| (0..n).map(move |x| (y, x))).map(|(y, x)| under(y, x)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_has_a_picture_of_its_own_inside_the_frame() {
        const SIDE: usize = 48;
        let all = Item::ALL.map(|i| of(i, SIDE));
        for (k, p) in all.iter().enumerate() {
            let item = Item::ALL[k];
            assert_eq!(p.len(), SIDE * SIDE * 4);
            let shown = p.chunks(4).filter(|c| c[3] > 200).count();
            assert!(shown > SIDE * SIDE / 10, "{item:?} fills {shown} pixels");
            let mut edge = (0..SIDE).flat_map(|i| [i, (SIDE - 1) * SIDE + i, i * SIDE, i * SIDE + SIDE - 1]);
            assert!(edge.all(|i| p[i * 4 + 3] < 40), "{item:?} runs out of the picture");
            for (l, q) in all.iter().enumerate().skip(k + 1) {
                let far = p.iter().zip(q).map(|(a, b)| u32::from(a.abs_diff(*b))).sum::<u32>() / p.len() as u32;
                assert!(far > 8, "{item:?} looks like {:?}: {far}", Item::ALL[l]);
            }
        }
    }
}
