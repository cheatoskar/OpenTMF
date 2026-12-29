//! The logo of the original game, read from the player's own install when the launcher runs and never kept or shipped.

use std::path::{Path, PathBuf};

use egui::{Color32, ColorImage, Context, Rect, TextureHandle, TextureOptions, Vec2, pos2, vec2};

/// The picture the game starts with: the large sign of Forever, dark on light metal, with "TrackMania Nations" above it.
const START: &str = "GameData/Menu/Media/Texture/Image/MenuStartUpBg.tga";
const SIDE: usize = 1024;
/// The part of it that is the logo: left, top, width, height.
const PART: [usize; 4] = [168, 384, 718, 244];
/// Rows of the part: the words, the sign, "FOREVER".
const ROWS: [usize; 3] = [50, 206, 216];
/// The green boxes of "Nations" in the part: from this column, these rows.
const BOXES: (usize, std::ops::Range<usize>) = (365, 8..40);
/// The letters of "FOREVER" in the part, all as wide.
const LETTERS: [usize; 7] = [6, 116, 228, 340, 452, 562, 674];
const LETTER: usize = 36;
/// "TrackMania United" in white and colours on nothing.
const FILE: &str = "GameData/Menu/Media/Texture/Image/LogoUnited.DDS";
/// The sign of the trade mark stands alone at the left end, part of the width; the words begin behind it.
const WORDS_FROM: f32 = 0.07;

#[derive(Default)]
pub struct Logo {
    picture: Option<TextureHandle>,
    /// The `Packs` folder it is from.
    from: Option<PathBuf>,
}

impl Logo {
    /// Loads it once for each install.
    pub fn look(&mut self, ctx: &Context, packs: Option<&Path>) {
        if self.from.as_deref() != packs {
            let picture = packs.and_then(read).map(|img| ctx.load_texture("game-logo", img, TextureOptions::LINEAR));
            *self = Logo { from: packs.map(Path::to_path_buf), picture };
        }
    }

    /// The texture and its shape, as wide as `width`.
    pub fn sized(&self, width: f32) -> Option<(&TextureHandle, Vec2)> {
        let tex = self.picture.as_ref()?;
        let [w, h] = tex.resolution();
        Some((tex, vec2(width, width * h as f32 / w as f32)))
    }
}

pub const WHOLE: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1.0, 1.0) };

/// The whole logo; where the start picture is missing or another one, the words of United alone.
fn read(packs: &Path) -> Option<ColorImage> {
    let file = |name: &str| std::fs::read(tmf_paths::resolve_ci(packs.parent()?, name)?).ok();
    // Nations has the words of United too, but they are not its name: only United has the other environments.
    let united = tmf_paths::resolve_ci(packs, "Bay.pak").and_then(|_| words(&file(FILE)?));
    let start = file(START).and_then(|b| light(&b));
    match (start, united) {
        (Some(sign), Some(words)) => Some(with_words(sign, &words)),
        (Some(sign), None) => Some(sign),
        (None, words) => words,
    }
}

fn words(dds: &[u8]) -> Option<ColorImage> {
    let sheet = tmf_skin::dds::read(dds).ok()?;
    let sheet = sheet.base();
    let (w, h) = (sheet.width as usize, sheet.height as usize);
    cut([w, h], (w as f32 * WORDS_FROM) as usize, &sheet.data)
}

/// The logo out of the start picture, turned from dark on light to light on nothing.
fn light(tga: &[u8]) -> Option<ColorImage> {
    let size = |at: usize| usize::from(u16::from_le_bytes([tga[at], tga[at + 1]]));
    // Plain 24 bit, the lowest row first.
    if tga.len() < 18 + SIDE * SIDE * 3 || (tga[1], tga[2], tga[16], tga[17] & 0x20) != (0, 2, 24, 0) || (size(12), size(14)) != (SIDE, SIDE) {
        return None;
    }
    let first = 18 + usize::from(tga[0]);
    let [left, top, w, h] = PART;
    let mut out = Vec::with_capacity(w * h);
    let mut plates = 0;
    for y in 0..h {
        for x in 0..w {
            let at = first + ((SIDE - 1 - top - y) * SIDE + left + x) * 3;
            let [b, g, r] = *tga.get(at..at + 3)?.first_chunk()?;
            let grey = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
            let dark = ((140.0 - grey) / 70.0).clamp(0.0, 1.0);
            let (value, seen) = if y < ROWS[0] {
                if x >= BOXES.0 && BOXES.1.contains(&y) && x < w - 45 {
                    out.push(Color32::from_rgb(r, g, b));
                    continue;
                }
                (240.0, dark)
            } else if y < ROWS[1] {
                plates += usize::from(dark > 0.9);
                (((238.0 - grey * 1.5).clamp(90.0, 238.0)) * (1.06 - 0.28 * (y - ROWS[0]) as f32 / (ROWS[1] - ROWS[0]) as f32), dark)
            } else if y >= ROWS[2] && LETTERS.iter().any(|l| (*l..l + LETTER).contains(&x)) {
                (205.0, ((grey - 198.0) / 22.0).clamp(0.0, 1.0))
            } else {
                (0.0, 0.0)
            };
            let v = (value * seen).min(255.0) as u8;
            out.push(Color32::from_rgba_premultiplied(v, v, v, (seen * 255.0) as u8));
        }
    }
    // Of the sign a good third is plate; another picture is not turned into one.
    let share = plates as f32 / (w * (ROWS[1] - ROWS[0])) as f32;
    (0.25..0.75).contains(&share).then(|| ColorImage::new([w, h], out))
}

/// The words of United in place of those of Nations.
fn with_words(mut sign: ColorImage, words: &ColorImage) -> ColorImage {
    let ([w, _], [ww, wh]) = (sign.size(), words.size());
    let wide = (w as f32 * 0.8) as usize;
    let high = (wide * wh / ww).min(ROWS[0]);
    let left = (w - wide) / 2;
    let from = words.pixels().to_vec();
    let at = |x: usize, y: usize| egui::Rgba::from(from[y.min(wh - 1) * ww + x.min(ww - 1)]);
    let pixels = sign.pixels_mut();
    pixels[..ROWS[0] * w].fill(Color32::TRANSPARENT);
    for y in 0..high {
        for x in 0..wide {
            let (fx, fy) = (x as f32 * ww as f32 / wide as f32, y as f32 * wh as f32 / high as f32);
            let (ix, iy, tx, ty) = (fx as usize, fy as usize, fx.fract(), fy.fract());
            let above = at(ix, iy) * (1.0 - tx) + at(ix + 1, iy) * tx;
            let below = at(ix, iy + 1) * (1.0 - tx) + at(ix + 1, iy + 1) * tx;
            pixels[y * w + left + x] = (above * (1.0 - ty) + below * ty).into();
        }
    }
    sign
}

/// What is behind `from`, without the empty edge.
fn cut([w, h]: [usize; 2], from: usize, rgba: &[u8]) -> Option<ColorImage> {
    if w == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    let seen = |x: usize, y: usize| rgba[(y * w + x) * 4 + 3] > 8;
    let columns: Vec<usize> = (from..w).filter(|x| (0..h).any(|y| seen(*x, y))).collect();
    let rows: Vec<usize> = (0..h).filter(|y| (from..w).any(|x| seen(x, *y))).collect();
    let (x0, x1, y0, y1) = (*columns.first()?, *columns.last()?, *rows.first()?, *rows.last()?);
    let out: Vec<u8> = (y0..=y1).flat_map(|y| rgba[(y * w + x0) * 4..(y * w + x1 + 1) * 4].iter().copied()).collect();
    Some(ColorImage::from_rgba_unmultiplied([x1 - x0 + 1, y1 - y0 + 1], &out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_loses_its_empty_edge() {
        let mut rgba = vec![0u8; 8 * 4 * 4];
        for (x, y) in [(2, 1), (5, 2)] {
            rgba[(y * 8 + x) * 4..][..4].copy_from_slice(&[255, 0, 0, 255]);
        }
        let img = cut([8, 4], 0, &rgba).unwrap();
        assert_eq!(cut([8, 4], 3, &rgba).unwrap().size(), [1, 1]);
        assert_eq!((img.size(), img.pixels()[0], img.pixels()[7]), ([4, 2], egui::Color32::RED, egui::Color32::RED));
        assert!(cut([8, 4], 0, &[0; 8 * 4 * 4]).is_none(), "nothing to see");
    }

    #[test]
    fn only_the_start_picture_becomes_the_sign() {
        let mut tga = vec![0u8; 18];
        (tga[2], tga[13], tga[15], tga[16]) = (2, 4, 4, 24);
        tga.resize(18 + SIDE * SIDE * 3, 190);
        assert!(light(&tga).is_none(), "no plates");
        let [left, top, w, _] = PART;
        for y in ROWS[0]..ROWS[1] {
            for x in 0..w / 2 {
                let at = 18 + ((SIDE - 1 - top - y) * SIDE + left + x) * 3;
                tga[at..at + 3].fill(10);
            }
        }
        let img = light(&tga).expect("half of it is plate");
        let at = |x: usize, y: usize| img.pixels()[y * w + x];
        assert!(at(20, 100).r() > 180 && at(20, 100).a() == 255 && at(w - 20, 100) == Color32::TRANSPARENT);
        assert!(light(&tga[..5000]).is_none());
        let united = with_words(img, &ColorImage::filled([100, 10], Color32::RED));
        assert_eq!((united.pixels()[20 * w + w / 2], united.size()), (Color32::RED, [w, PART[3]]));
    }

    /// `cargo test -p tmf-launcher -- --ignored logo_of_the_install`
    #[test]
    #[ignore = "needs the installed game"]
    fn logo_of_the_install() {
        let packs = tmf_paths::find_packs(None).expect("installed game");
        assert_eq!(read(&packs).expect("a logo").size(), [PART[2], PART[3]]);
    }
}
