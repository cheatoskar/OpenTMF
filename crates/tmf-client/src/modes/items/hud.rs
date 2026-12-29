//! The item of a player on the race display: its picture in a field at the lower left, the name small below it, a sentence
//! about it the first time, and a warning when something comes at the car. Own design.
//!
//! Pictures and names of one's own go before those that come with OpenTMF: `Kart/<word>.png` and `Kart/names.txt` (lines
//! `word = Name`) in the data folder, with the words of [`Item::word`]. They stay on this computer.

use std::sync::OnceLock;

use tmf_menu::draw::{Quad, Rgba};
use tmf_menu::scene::{self, Align, Assets};
use tmf_menu::screens::ItemHud;
use tmf_modes::items::Item;

/// Side of a picture in pixels; the display shows it at up to this size.
const SIDE: usize = 160;
const MOST_BYTES: u64 = 16 << 20;
const MOST_SIDE: u32 = 4096;

/// In parts of the view's height: side of the field, its distance to the edges, the texts, the warning.
const FIELD: f32 = 0.15;
const EDGE: f32 = 0.035;
const NAME: f32 = 0.026;
const HINT: f32 = 0.028;
const DANGER: f32 = 0.09;
const KEY: f32 = 0.03;

struct Art {
    pictures: Vec<Rgba>,
    names: Vec<Option<String>>,
}

static ART: OnceLock<Art> = OnceLock::new();

/// Draws the pictures off the render thread: a race with items is about to start.
pub fn prepare() {
    if ART.get().is_none() {
        std::thread::spawn(|| drop(art().names.len()));
    }
}

fn art() -> &'static Art {
    ART.get_or_init(|| {
        let own = tmf_paths::shared_dir().map(|d| d.join("Kart"));
        let list = own.as_ref().and_then(|d| std::fs::read(d.join("names.txt")).ok()).map(|b| names(&String::from_utf8_lossy(&b))).unwrap_or_default();
        let picture = |i: Item| {
            let path = own.as_ref()?.join(i.word()).with_extension("png");
            path.is_file().then(|| load(&path).map_err(|e| eprintln!("{}: {e}", path.display())).ok())?
        };
        Art {
            pictures: Item::ALL.map(|i| picture(i).unwrap_or_else(|| Rgba { width: SIDE as u32, height: SIDE as u32, pixels: tmf_kart::icon::of(i, SIDE) })).into(),
            names: Item::ALL.map(|i| list.iter().find(|(w, _)| w == i.word()).map(|(_, n)| n.clone())).into(),
        }
    })
}

/// A name of one's own.
pub fn own_name(i: Item) -> Option<&'static str> {
    art().names.get(i as usize)?.as_deref()
}

fn names(text: &str) -> Vec<(String, String)> {
    let line = |l: &str| {
        let (word, name) = l.trim_start_matches('\u{feff}').split_once('=')?;
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(32).collect();
        (!name.is_empty()).then(|| (word.trim().to_lowercase(), name))
    };
    text.lines().take(200).filter_map(line).collect()
}

fn load(path: &std::path::Path) -> Result<Rgba, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MOST_BYTES {
        return Err("larger than 16 MiB".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MOST_SIDE), Some(MOST_SIDE));
    reader.limits(limits);
    let side = SIDE as u32;
    let small = reader.decode().map_err(|e| e.to_string())?.resize(side, side, image::imageops::FilterType::Triangle).into_rgba8();
    // Always square: the field is.
    let mut out = image::RgbaImage::new(side, side);
    image::imageops::replace(&mut out, &small, i64::from((side - small.width()) / 2), i64::from((side - small.height()) / 2));
    Ok(Rgba { width: side, height: side, pixels: out.into_raw() })
}

/// Adds the field and a picture per item to the menu's textures: the numbers of the field and of the first picture.
pub fn textures(all: &mut Vec<Rgba>) -> (usize, usize) {
    all.push(field());
    let first = all.len();
    all.extend(art().pictures.iter().cloned());
    (first - 1, first)
}

/// Dark glass with round corners and a light edge.
fn field() -> Rgba {
    const N: usize = 128;
    let pixels = (0..N * N).flat_map(|i| {
        let at = |v: usize| ((v as f32 + 0.5) / N as f32 * 2.0 - 1.0).abs();
        let (x, y) = ((at(i % N) - 0.72).max(0.0), (at(i / N) - 0.72).max(0.0));
        // Distance to the edge in pixels, inside negative.
        let d = (x.hypot(y) - 0.26) * N as f32 * 0.5;
        let (cover, edge) = ((0.5 - d).clamp(0.0, 1.0), (d + 5.0).clamp(0.0, 1.0));
        let light = (edge * 235.0) as u8;
        [light, light, light, ((0.45 + 0.4 * edge) * cover * 255.0) as u8]
    });
    Rgba { width: N as u32, height: N as u32, pixels: pixels.collect() }
}

/// In a view `w` x `h` pixels.
pub fn quads(v: &ItemHud, (field, first): (usize, usize), assets: &Assets, w: u32, h: u32) -> Vec<Quad> {
    let tall = h as f32;
    let uv = [0.0, 0.0, 1.0, 1.0];
    let square = |x: f32, y: f32, half: f32| [x - half, y - half, x + half, y + half];
    let mut out = Vec::new();
    if let Some(i) = v.picture {
        let half = FIELD * tall * 0.5;
        let (x, y) = (EDGE * tall + half, tall * (1.0 - EDGE - 1.6 * NAME) - half);
        out.push(Quad::new(square(x, y, half), uv, [1.0; 4], Some(field)));
        out.push(Quad::new(square(x, y, half * 0.86 * v.size), uv, [1.0; 4], Some(first + i)));
        let left = || Align { h: 0, v: 4 };
        out.extend(scene::text_quads(assets, w, h, &v.name, [x - half, y + half + NAME * tall], NAME * tall, left(), [1.0; 4]));
        if !v.key.is_empty() {
            // A key cap on the upper edge of the field.
            let size = KEY * tall;
            let wide = (scene::text_width_px(assets, w, h, &v.key, size) + 0.8 * size).max(1.4 * size);
            let (left_edge, top) = (x - half + 0.3 * size, y - half);
            let cap = |grow: f32, shade: f32| Quad::new([left_edge - grow, top - 0.75 * size - grow, left_edge + wide + grow, top + 0.75 * size + grow], [0.0; 4], [shade, shade, shade, 1.0], None);
            out.extend([cap(0.08 * size, 0.05), cap(0.0, 0.92)]);
            out.extend(scene::text_quads(assets, w, h, &v.key, [left_edge + wide * 0.5, top], size, Align { h: 1, v: 4 }, [0.05, 0.05, 0.05, 1.0]));
        }
        if let Some(t) = &v.hint {
            let size = HINT * tall;
            let wide = scene::text_width_px(assets, w, h, t, size);
            let at = x + half + 0.02 * tall;
            out.push(Quad::new([at, y - size, at + wide + 1.2 * size, y + size], [0.0; 4], [0.0, 0.0, 0.0, 0.55], None));
            out.extend(scene::text_quads(assets, w, h, t, [at + 0.6 * size, y], size, left(), [1.0; 4]));
        }
    }
    if let Some(d) = &v.danger {
        // In the lower part, on the side it comes from.
        let half = DANGER * tall * 0.5 * (0.8 + 0.4 * d.near);
        let (x, y) = (w as f32 * (0.5 + 0.28 * d.side), tall * 0.74);
        let red = if d.lit { [1.0, 0.12, 0.08, 0.95] } else { [0.35, 0.0, 0.0, 0.8] };
        out.push(Quad::new(square(x, y, half * 1.25), uv, red, Some(field)));
        out.push(Quad::new(square(x, y, half), uv, [1.0; 4], Some(first + d.picture)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_ones_own_come_from_a_small_file() {
        let n = names("\u{feff}dart = Bolt\nnonsense\n Oil=  \ntracer=\u{7}Hunter\r\n");
        assert_eq!(n, [("dart".to_string(), "Bolt".to_string()), ("tracer".to_string(), "Hunter".to_string())]);
        assert_eq!(names(&format!("oil={}", "x".repeat(99)))[0].1.len(), 32);
    }

    /// Set `TMF_SHOTS=<folder>` to look at them.
    #[test]
    #[ignore = "needs the game's packs"]
    fn the_field_and_the_warning_are_drawn_in_every_view() {
        use tmf_menu::screens::ItemDanger;
        let dir = tmf_paths::find_packs(None).expect("Packs folder");
        let mut set = tmf_menu::set::MenuSet::load(&tmf_pak::PackSet::open(&dir).unwrap(), &tmf_paths::game_dir_of(&dir), "de").unwrap();
        let art = textures(&mut set.textures);
        let danger = |picture: Item, side: f32, near: f32| Some(ItemDanger { picture: picture as usize, side, near, lit: true });
        let hud = |i: Item, name: &str| ItemHud { picture: Some(i as usize), size: 1.0, name: name.into(), key: ["Q", "Num 1 / -", "LB"][i as usize % 3].into(), ..Default::default() };
        for (file, n) in [("hud-1.png", 1u32), ("hud-4.png", 2)] {
            let (w, h) = (1920 / n, 1080 / n);
            let views = [
                ItemHud { hint: Some("Rollt geradeaus, prallt an Wänden ab.".into()), danger: danger(Item::Tracer, -0.8, 0.7), ..hud(Item::Dart, "Grüne Radkappe") },
                ItemHud { danger: danger(Item::Comet, 0.0, 1.0), ..hud(Item::Oil, "Bananenschale") },
                hud(Item::Surge, "Stern"),
                hud(Item::Volley, "Dreifach-Radkappe"),
            ];
            let mut list = tmf_menu::draw::DrawList { width: 1920, height: 1080, clear: [0.35, 0.4, 0.42, 1.0], textures: set.textures.clone(), quads: Vec::new() };
            for (k, v) in views.iter().take((n * n) as usize).enumerate() {
                let (x, y) = ((k as u32 % n * w) as f32, (k as u32 / n * h) as f32);
                let mut q = quads(v, art, &set.assets, w, h);
                assert!(q.iter().all(|q| q.rect[0] >= 0.0 && q.rect[2] <= w as f32 && q.rect[3] <= h as f32), "stays in its view");
                q.iter_mut().for_each(|q| q.rect = [q.rect[0] + x, q.rect[1] + y, q.rect[2] + x, q.rect[3] + y]);
                list.quads.append(&mut q);
            }
            if let Some(to) = std::env::var_os("TMF_SHOTS") {
                let img = tmf_menu::render::render(&tmf_menu::render::offscreen_gpu().unwrap(), &list).unwrap();
                tmf_menu::render::save_png(&img, &std::path::Path::new(&to).join(file)).unwrap();
            }
        }
    }

    #[test]
    fn a_broken_picture_is_refused() {
        let dir = std::env::temp_dir().join(format!("tmnf-rust-kart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (bad, wide) = (dir.join("bad.png"), dir.join("wide.png"));
        std::fs::write(&bad, b"no picture").unwrap();
        image::RgbaImage::from_pixel(300, 100, image::Rgba([255; 4])).save(&wide).unwrap();
        assert!(load(&bad).is_err());
        let p = load(&wide).unwrap();
        assert_eq!((p.width, p.height, p.pixels.len()), (SIDE as u32, SIDE as u32, SIDE * SIDE * 4));
        assert_eq!((p.pixels[3], p.pixels[(SIDE / 2 * SIDE + SIDE / 2) * 4 + 3]), (0, 255), "clear above, in the middle the picture");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
