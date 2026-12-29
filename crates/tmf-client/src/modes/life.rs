//! The life of a car on a track with towers (`tmf_modes::towers`): a row of cells at the lower right, over the speed and the
//! ranking of a network race. In the look of the tank in car football.

use tmf_menu::draw::Quad;
use tmf_modes::towers::{HURTS, LIFE};

/// In parts of the view's height.
const EDGE: f32 = 0.035;
const BOTTOM: f32 = 0.845;
const WIDE: f32 = 0.24;
const CELL: f32 = 0.028;
const PAD: f32 = 0.01;
const CELLS: usize = 15;

const DARK: [f32; 4] = [0.02, 0.03, 0.05, 0.72];
const EMPTY: [f32; 4] = [1.0, 1.0, 1.0, 0.22];
const FULL: [f32; 4] = [0.36, 0.86, 0.34, 1.0];
/// The next hit sends the car back.
const LAST: [f32; 4] = [1.0, 0.16, 0.10, 1.0];

/// `life`: 0 to 1; in a view `w` x `h` pixels. The first quad is the plate the others lie on.
pub fn quads(life: f32, w: u32, h: u32) -> Vec<Quad> {
    let (w, tall) = (w as f32, h as f32);
    let bar = |r: [f32; 4], c: [f32; 4]| Quad::new(r, [0.0; 4], c, None);
    let (right, bottom, pad) = (w - EDGE * tall, BOTTOM * tall, PAD * tall);
    let (left, top) = (right - WIDE * tall, bottom - CELL * tall - 2.0 * pad);
    let step = (WIDE * tall - 2.0 * pad) / CELLS as f32;
    let lit = (life * CELLS as f32 - 1e-3).ceil() as usize;
    let on = if life <= HURTS as f32 / LIFE as f32 { LAST } else { FULL };
    let cell = |i: usize| {
        let x = left + pad + step * i as f32;
        bar([x + 0.1 * step, top + pad, x + 0.9 * step, bottom - pad], if i < lit { on } else { EMPTY })
    };
    std::iter::once(bar([left, top, right, bottom], DARK)).chain((0..CELLS).map(cell)).collect()
}
