//! Checks the allocation order against a game atlas: our baked terms of each cell should correlate
//! with the game's texels in the *same* cell, and much less with its neighbours in allocation order.

use crate::CorpusTable;
use crate::alloc::{Mapping, cell_edges};
use crate::bake::Features;

const P: usize = 16;
/// Minimum spread (0..255) of a thumbnail channel to take part (flat cells say nothing).
const MIN_STD: f32 = 6.0;
const MIN_STD_OURS: f32 = 12.0;

/// Mean per-cell correlation between our sun/sky terms and the game atlas's G/R when each of our
/// cells is compared with the game cell `shift` positions further in row-major order, for every
/// `shift`. Returns the number of cells used (structured cells with all shifts in range) and the
/// means. A correct allocation peaks sharply at shift 0.
pub fn shift_profile(f: &Features, table: &CorpusTable, mapping: &Mapping, game_rgba: &[u8], shifts: &[i32]) -> (usize, Vec<f32>) {
    let size = f.size;
    let (cols, rows) = (mapping.cols, mapping.rows);
    if cols == 0 || rows == 0 || game_rgba.len() < (size * size * 4) as usize {
        return (0, vec![0.0; shifts.len()]);
    }
    let (xs, _) = cell_edges(cols, size);
    let (ys, _) = cell_edges(rows, size);
    let edge = |e: &[u32], i: u32| e.get(i as usize).copied().unwrap_or(size);
    let sample_at = |cx: u32, cy: u32| -> Vec<usize> {
        let (x0, x1, y0, y1) = (edge(&xs, cx), edge(&xs, cx + 1), edge(&ys, cy), edge(&ys, cy + 1));
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let mut idx = Vec::with_capacity(P * P);
        for j in 0..P {
            for i in 0..P {
                let y = y0 as usize + ((j * 2 + 1) * h / (2 * P)).min(h.saturating_sub(1));
                let x = x0 as usize + ((i * 2 + 1) * w / (2 * P)).min(w.saturating_sub(1));
                idx.push(y * size as usize + x);
            }
        }
        idx
    };
    let mut sums = vec![0.0f64; shifts.len()];
    let mut used = 0usize;
    for (b, cell) in mapping.cells.iter().enumerate() {
        let Some((x, y)) = *cell else { continue };
        let Some(c) = table.corpora.get(b) else { continue };
        if c.outside {
            continue;
        }
        for k in 0..c.tile_count_u {
            let idx = sample_at(x + k, y);
            let mut ours: Vec<(usize, [f32; 2])> = Vec::new();
            for (j, &t) in idx.iter().enumerate() {
                let s = f.index[t];
                if s != u32::MAX {
                    let v = f.samples[s as usize];
                    ours.push((j, [v[0] * 255.0, v[2] * 255.0]));
                }
            }
            if ours.len() < P * P * 3 / 10 {
                continue;
            }
            let spread = |ch: usize| std(ours.iter().map(|o| o.1[ch]));
            let ch_ok = [spread(0) >= MIN_STD, spread(1) >= MIN_STD];
            if spread(0) < MIN_STD_OURS && spread(1) < MIN_STD_OURS {
                continue;
            }
            let lin = (y * cols + x + k) as i64;
            let mut vals = Vec::with_capacity(shifts.len());
            for &s in shifts {
                let l = lin + s as i64;
                if l < 0 || l >= (cols * rows) as i64 {
                    break;
                }
                let gidx = sample_at((l % cols as i64) as u32, (l / cols as i64) as u32);
                let mut cs = Vec::new();
                // sun ~ G, sky ~ R
                for (ch, gch) in [(0usize, 1usize), (1, 0)] {
                    if !ch_ok[ch] {
                        continue;
                    }
                    let a: Vec<f32> = ours.iter().map(|o| o.1[ch]).collect();
                    let g: Vec<f32> = ours.iter().map(|o| game_rgba[gidx[o.0] * 4 + gch] as f32).collect();
                    if std(g.iter().copied()) >= MIN_STD {
                        cs.push(corr(&a, &g));
                    }
                }
                vals.push(if cs.is_empty() { 0.0 } else { cs.iter().sum::<f32>() / cs.len() as f32 });
            }
            if vals.len() == shifts.len() {
                used += 1;
                for (s, v) in sums.iter_mut().zip(vals) {
                    *s += v as f64;
                }
            }
        }
    }
    (used, sums.iter().map(|s| (s / used.max(1) as f64) as f32).collect())
}

fn std(v: impl Iterator<Item = f32> + Clone) -> f32 {
    let n = v.clone().count().max(1) as f32;
    let m = v.clone().sum::<f32>() / n;
    (v.map(|x| (x - m) * (x - m)).sum::<f32>() / n).sqrt()
}

fn corr(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().max(1) as f32;
    let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma) * (x - ma);
        bb += (y - mb) * (y - mb);
    }
    ab / (aa * bb).sqrt().max(1e-6)
}
