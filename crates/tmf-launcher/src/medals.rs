//! The medals of the original game, read from the player's own install when the launcher runs and never kept or shipped.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use egui::{ColorImage, Context, Rect, TextureHandle, TextureOptions, Ui, pos2};

/// Eight pictures of 512 px in two rows; the lower one is bronze, silver, gold, author.
const FILE: &str = "GameData/MenuForever/Media/Texture/Image/MedalsBig.dds";
const CELL: usize = 512;
/// The medal inside its cell.
const INSET: usize = 24;
const SIDE: usize = CELL - 2 * INSET;
/// Kept this large: twice the largest place, for scaled screens.
const KEPT: usize = 68;

#[derive(Default)]
pub struct Medals {
    /// Bronze, silver, gold, author.
    pictures: Option<[TextureHandle; 4]>,
    /// The `Packs` folder they are from.
    from: Option<PathBuf>,
    loading: Option<Receiver<Option<[ColorImage; 4]>>>,
}

impl Medals {
    /// Loads them once for each install.
    pub fn look(&mut self, ctx: &Context, packs: Option<&Path>) {
        if self.from.as_deref() != packs {
            *self = Medals { from: packs.map(Path::to_path_buf), ..Default::default() };
            if let Some(dir) = packs.and_then(Path::parent).map(Path::to_path_buf) {
                let (tx, rx) = channel();
                std::thread::spawn(move || _ = tx.send(read(&dir)));
                self.loading = Some(rx);
            }
        }
        let Some(rx) = &self.loading else { return };
        match rx.try_recv() {
            Ok(found) => {
                self.pictures = found.map(|all| {
                    let mut names = ["bronze", "silver", "gold", "author"].into_iter();
                    all.map(|img| ctx.load_texture(format!("medal-{}", names.next().unwrap_or_default()), img, TextureOptions::LINEAR))
                });
                self.loading = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(_) => self.loading = None,
        }
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// 1 bronze to 4 author. `false`: there is no picture, the caller writes the name.
    pub fn paint(&self, ui: &Ui, medal: u8, rect: Rect) -> bool {
        let Some(tex) = usize::from(medal).checked_sub(1).and_then(|i| self.pictures.as_ref()?.get(i)) else { return false };
        ui.painter().image(tex.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
        true
    }
}

fn read(install: &Path) -> Option<[ColorImage; 4]> {
    let bytes = std::fs::read(tmf_paths::resolve_ci(install, FILE)?).ok()?;
    let sheet = tmf_skin::dds::read(&bytes).ok()?;
    let sheet = sheet.base();
    cut([sheet.width as usize, sheet.height as usize], &sheet.data)
}

fn cut(size: [usize; 2], rgba: &[u8]) -> Option<[ColorImage; 4]> {
    if size != [4 * CELL, 2 * CELL] || rgba.len() < size[0] * size[1] * 4 {
        return None;
    }
    Some([0, 1, 2, 3].map(|i| smaller(rgba, size[0], [i * CELL + INSET, CELL + INSET])))
}

/// Mean of the covered pixels, weighted with their opacity so that the edge takes no colour from outside.
fn smaller(rgba: &[u8], stride: usize, [x0, y0]: [usize; 2]) -> ColorImage {
    let span = |i: usize| (i * SIDE / KEPT, ((i + 1) * SIDE).div_ceil(KEPT));
    let mut out = Vec::with_capacity(KEPT * KEPT * 4);
    for y in 0..KEPT {
        for x in 0..KEPT {
            let ((xa, xb), (ya, yb)) = (span(x), span(y));
            let mut sum = [0u32; 4];
            for py in ya..yb {
                for px in xa..xb {
                    let at = ((y0 + py) * stride + x0 + px) * 4;
                    let a = u32::from(rgba[at + 3]);
                    for k in 0..3 {
                        sum[k] += u32::from(rgba[at + k]) * a;
                    }
                    sum[3] += a;
                }
            }
            let n = ((xb - xa) * (yb - ya)) as u32;
            out.extend([0, 1, 2].map(|k| (sum[k] / (n * 255)) as u8));
            out.push((sum[3] / n) as u8);
        }
    }
    ColorImage::from_rgba_premultiplied([KEPT, KEPT], &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lower_row_becomes_four_medals() {
        let (w, h) = (4 * CELL, 2 * CELL);
        let mut sheet = vec![0u8; w * h * 4];
        for y in CELL..h {
            for x in 0..w {
                // Half transparent: premultiplied, a quarter of the full value stays.
                sheet[(y * w + x) * 4..][..4].copy_from_slice(&[(x / CELL * 60) as u8, 200, 0, 128]);
            }
        }
        let all = cut([w, h], &sheet).unwrap();
        for (i, m) in all.iter().enumerate() {
            let c = m.pixels()[KEPT * KEPT / 2 + KEPT / 2];
            assert_eq!((c.r(), c.g(), c.a()), ((i * 60 * 128 / 255) as u8, 100, 128), "{i}");
        }
        assert!(cut([w, CELL], &sheet).is_none(), "another picture is not cut");
    }

    /// `cargo test -p tmf-launcher -- --ignored medals_of_the_install`
    #[test]
    #[ignore = "needs the installed game"]
    fn medals_of_the_install() {
        let packs = tmf_paths::find_packs(None).expect("installed game");
        let all = read(packs.parent().unwrap()).expect("four medals");
        assert!(all.iter().all(|m| m.pixels()[KEPT * KEPT / 2 + KEPT / 2].a() == 255 && m.pixels()[0].a() < 40));
    }
}
