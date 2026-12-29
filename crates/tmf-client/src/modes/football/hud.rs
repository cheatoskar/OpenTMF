//! The tank of a player on the race display: a row of cells at the lower left that empties to the left, the percentage over
//! it, the keys below, and above all what the player just got points for. Own design.

use tmf_menu::draw::Quad;
use tmf_menu::scene::{self, Align, Assets};
use tmf_menu::screens::FootballHud;

/// In parts of the view's height.
const EDGE: f32 = 0.035;
const WIDE: f32 = 0.34;
const CELL: f32 = 0.034;
const NUMBER: f32 = 0.052;
const WORD: f32 = 0.024;
const KEY: f32 = 0.026;
const PRAISE: f32 = 0.048;
const CELLS: usize = 20;
/// The tank of a kickoff and less is an empty one soon.
const LOW: u8 = 20;

const DARK: [f32; 4] = [0.02, 0.03, 0.05, 0.72];
const WHITE: [f32; 4] = [1.0; 4];

/// In a view `w` x `h` pixels. The first quad is the plate all of it lies on.
pub fn quads(v: &FootballHud, assets: &Assets, w: u32, h: u32) -> Vec<Quad> {
    let tall = h as f32;
    let mut out = Vec::new();
    let bar = |[x0, y0, x1, y1]: [f32; 4], c: [f32; 4]| Quad::new([x0, y0, x1, y1], [0.0; 4], c, None);
    let text = |out: &mut Vec<Quad>, t: &str, at: [f32; 2], size: f32, h_align: u32, c: [f32; 4]| {
        // A shadow, for grass and sky.
        let off = 0.05 * size;
        out.extend(scene::text_quads(assets, w, h, t, [at[0] + off, at[1] + off], size, Align { h: h_align, v: 4 }, [0.0, 0.0, 0.0, 0.8 * c[3]]));
        out.extend(scene::text_quads(assets, w, h, t, at, size, Align { h: h_align, v: 4 }, c));
    };
    let wide = WIDE * tall;
    let (left, bottom) = (EDGE * tall, tall * (1.0 - EDGE));
    let pad = 0.012 * tall;
    let keys_y = bottom - pad - 0.5 * KEY * tall * 1.3;
    let cells = [keys_y - 0.5 * KEY * tall * 1.5 - pad - CELL * tall, keys_y - 0.5 * KEY * tall * 1.5 - pad];
    let number_y = cells[0] - 0.55 * NUMBER * tall;
    let top = if v.tank.is_some() { number_y - 0.6 * NUMBER * tall } else { keys_y - KEY * tall };
    if v.tank.is_some() || !v.keys.is_empty() {
        out.push(bar([left, top, left + wide, bottom], DARK));
    }
    let [r, g, b] = v.color;
    if let Some(tank) = v.tank {
        let lit = (usize::from(tank) * CELLS).div_ceil(100);
        let (from, step) = (left + pad, (wide - 2.0 * pad) / CELLS as f32);
        let bright = if v.boosting { 1.0 } else { 0.82 };
        for i in 0..CELLS {
            let x = from + step * i as f32;
            // Taller to the right: more is more.
            let y = cells[1] - (cells[1] - cells[0]) * (0.55 + 0.45 * (i + 1) as f32 / CELLS as f32);
            let c = match i < lit {
                true if tank <= LOW => [1.0, 0.16, 0.10, 1.0],
                true => [(0.3 + 0.7 * r) * bright, (0.3 + 0.7 * g) * bright, (0.3 + 0.7 * b) * bright, 1.0],
                false => [1.0, 1.0, 1.0, 0.22],
            };
            out.push(bar([x + 0.1 * step, y, x + 0.9 * step, cells[1]], c));
        }
        text(&mut out, &tank.to_string(), [left + pad, number_y], NUMBER * tall, 0, if tank <= LOW { [1.0, 0.45, 0.38, 1.0] } else { WHITE });
        text(&mut out, &v.points, [left + wide - pad, number_y], WORD * tall, 2, [0.85, 0.9, 0.96, 1.0]);
    }
    let mut x = left + pad;
    let cap = |key: &str, size: f32| scene::text_width_px(assets, w, h, key, size) + 0.7 * size;
    // All keys in one line, smaller if they are long.
    let natural = |size: f32| -> f32 { v.keys.iter().map(|(what, caps)| caps.iter().map(|c| cap(c, size) + 0.4 * size).sum::<f32>() + scene::text_width_px(assets, w, h, what, size) + 1.1 * size).sum() };
    let size = KEY * tall * ((wide - pad) / natural(KEY * tall).max(1.0)).min(1.0);
    for (what, caps) in &v.keys {
        for key in caps {
            let cap = cap(key, size);
            out.push(bar([x, keys_y - 0.65 * size, x + cap, keys_y + 0.65 * size], [0.92, 0.92, 0.92, 1.0]));
            out.extend(scene::text_quads(assets, w, h, key, [x + 0.5 * cap, keys_y], size, Align { h: 1, v: 4 }, [0.05, 0.05, 0.05, 1.0]));
            x += cap + 0.4 * size;
        }
        text(&mut out, what, [x, keys_y], size, 0, WHITE);
        x += scene::text_width_px(assets, w, h, what, size) + 1.1 * size;
    }
    for (i, t) in v.praise.iter().rev().enumerate() {
        let size = PRAISE * tall * if i == 0 { 1.0 } else { 0.75 };
        text(&mut out, t, [0.5 * w as f32, tall * 0.33 - i as f32 * PRAISE * tall * 1.2], size, 1, [1.0, 0.92, 0.45, 1.0]);
    }
    out
}
