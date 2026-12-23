//! The crosshair for placing portals: an oval of two halves in the colours of the player's portals, filled for a portal
//! that stands. Pale where none fits.

use tmf_menu::draw::{Quad, Rgba};
use tmf_menu::screens::Crosshair;

/// Half height, part of the view's height.
const SIZE: f32 = 0.03;
/// Width of the oval, part of its height; the portals are as slim.
const SLIM: f32 = 0.74;
const SIDE: u32 = 128;

/// Adds the left half to the menu's textures, open and filled; the right one is its mirror image.
pub fn textures(all: &mut Vec<Rgba>) -> [usize; 2] {
    [false, true].map(|filled| {
        all.push(half(filled));
        all.len() - 1
    })
}

/// White, to be coloured, with a dark edge that shows on a bright road.
fn half(filled: bool) -> Rgba {
    const SUB: u32 = 4;
    let inner = if filled { 0.66 } else { 0.84 };
    let pixels = (0..SIDE * SIDE).flat_map(|i| {
        let (mut white, mut dark) = (0u32, 0u32);
        for s in 0..SUB * SUB {
            let at = |k: u32, s: u32| ((k * SUB + s) as f32 + 0.5) / (SIDE * SUB) as f32 * 2.0 - 1.0;
            let (x, y) = (at(i % SIDE, s % SUB), at(i / SIDE, s / SUB));
            let r = (x / SLIM).hypot(y);
            white += u32::from(x < -0.12 && (inner..0.93).contains(&r));
            dark += u32::from(x < -0.06 && (inner - 0.07..1.0).contains(&r));
        }
        let (white, dark) = (white as f32 / (SUB * SUB) as f32, dark as f32 / (SUB * SUB) as f32);
        let alpha = white + (dark - white).max(0.0) * 0.55;
        let light = if alpha > 0.0 { (white / alpha * 255.0) as u8 } else { 0 };
        [light, light, light, (alpha * 255.0) as u8]
    });
    Rgba { width: SIDE, height: SIDE, pixels: pixels.collect() }
}

/// In the middle of `view` (x0, y0, x1, y1).
pub fn quads(c: &Crosshair, textures: [usize; 2], view: [f32; 4]) -> Vec<Quad> {
    let (x, y) = (((view[0] + view[2]) * 0.5).round(), ((view[1] + view[3]) * 0.5).round());
    let r = ((view[3] - view[1]) * SIZE).round().max(8.0);
    let alpha = if c.fits { 1.0 } else { 0.35 };
    let mut out: Vec<Quad> = [[0.0, 0.0, 1.0, 1.0], [1.0, 0.0, 0.0, 1.0]]
        .into_iter()
        .enumerate()
        .map(|(i, uv)| Quad::new([x - r, y - r, x + r, y + r], uv, [c.colors[i][0], c.colors[i][1], c.colors[i][2], alpha], Some(textures[usize::from(c.stands[i])])))
        .collect();
    let d = (r * 0.05).max(1.0);
    out.push(Quad::new([x - d, y - d, x + d, y + d], [0.0; 4], [1.0, 1.0, 1.0, alpha], None));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_halves_in_the_middle_of_the_view() {
        let mut all = Vec::new();
        let tex = textures(&mut all);
        let alpha = |k: usize, x: u32| all[k].pixels[((SIDE / 2 * SIDE + x) * 4 + 3) as usize];
        assert!((0..SIDE / 2).any(|x| alpha(0, x) > 250) && (SIDE / 2..SIDE).all(|x| alpha(0, x) == 0));
        assert!((0..SIDE).filter(|x| alpha(1, *x) > 250).count() > 2 * (0..SIDE).filter(|x| alpha(0, *x) > 250).count());
        let q = quads(&Crosshair { stands: [false, true], fits: true, ..Default::default() }, tex, [0.0, 0.0, 1920.0, 1080.0]);
        assert_eq!((q[0].texture, q[1].texture), (Some(tex[0]), Some(tex[1])));
        assert!(q.iter().all(|q| q.rect[0] + q.rect[2] == 1920.0 && q.rect[1] + q.rect[3] == 1080.0));
    }
}
