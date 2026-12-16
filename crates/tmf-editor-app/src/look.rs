//! Look of the original simple editor, read from the packs at runtime:
//! - the `UIConstructionSimple_Buttons` atlas of the menu style sheet (used by
//!   `Interface\Mobil\Control\Frame\FrameEditorSimple.Frame.Gbx`): save/test buttons, camera pad;
//! - the bar itself: `EditorBackground` (bottom bar and the back/save/test pill in one 2048x512
//!   image) and the icon sheets `EditorButtons{Off,On,OffFocus,OffGrayed}` (512x512, see [`SHEET`]).

use tmf_menu::archive::{Library, Options};
use tmf_menu::style::StyleSheet;
use tmf_menu::texture::Textures;
use tmf_pak::PackSet;

use crate::icons::Icon;

const STYLE: &str = "UIConstructionSimple_Buttons";

/// Atlas icons the editor uses, by style: buttons and info panel icons of `FrameEditorSimple`,
/// the window background of its panels (`Bgs1` / `BgWindow3`) and the menu's copper icon.
const ICONS: [(&str, &[&str]); 2] = [
    (STYLE, &["Save", "Quit", "Validate", "Erase", "Camera", "Up", "Down", "Left", "Right", "Author", "Challenge", "AuthorTime", "BgIcons"]),
    ("Bgs1", &["BgWindow3"]),
];

const TEXTURES: &str = r"Interface\Media\Texture\";

/// Cells of the `EditorButtons*` sheets: name, x, y, size in pixels. Laid out as 4x4 cells of 128,
/// the lower-left quarter split into 64-pixel cells, the folder in the lower-right cell.
pub const SHEET: [(&str, u32, u32, u32); 19] = [
    ("ModeBlocks", 0, 0, 128),
    ("ModeTerrain", 128, 0, 128),
    ("ModeEllipse", 256, 0, 128),
    ("ModeCamera", 384, 0, 128),
    ("Height", 0, 128, 128),
    ("Bulldozer", 128, 128, 128),
    ("Pylon", 256, 128, 128),
    ("CameraHeight", 384, 128, 128),
    ("Undo", 0, 256, 128),
    ("Redo", 128, 256, 128),
    ("Paint", 256, 256, 128),
    ("Text", 384, 256, 128),
    ("Back", 0, 384, 64),
    ("Save", 64, 384, 64),
    ("Plus", 128, 384, 64),
    ("Hammer", 0, 448, 64),
    ("FolderUp", 64, 448, 64),
    ("Minus", 128, 448, 64),
    ("Folder", 384, 384, 128),
];

/// Sheet variants: file suffix and key suffix (normal, selected, hovered, disabled).
const VARIANTS: [(&str, &str); 4] = [("Off", ""), ("On", ":on"), ("OffFocus", ":hover"), ("OffGrayed", ":grey")];

/// Frames behind the block tiles: selected, selected and hovered, disabled.
const FRAMES: [(&str, &str); 3] = [("BlocIconSelected", "BlocSel"), ("BlocIconSelectedFocus", "BlocSelHover"), ("BlocIconDisabled", "BlocOff")];

/// The bar background (`ed:bg`), the four whole sheets (`ed:sheet[:on|:hover|:grey]`) and every [`SHEET`] cell as `ed:<name>[:on|:hover|:grey]`.
/// Empty entries for files that are missing.
pub fn editor_bar(set: &PackSet) -> Vec<(String, Icon)> {
    let mut tex = Textures::new(set);
    let mut out = Vec::new();
    if let Some(img) = tex.get(&format!("{TEXTURES}EditorBackground.Texture.gbx")).map(|i| &tex.images[i]) {
        // The bar body has alpha 163, yet the game shows it opaque (reference screenshot: the grey
        // matches the texel colour), so alpha is doubled; the preview hole (alpha 0) stays clear.
        let mut rgba = img.pixels.clone();
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = px[3].saturating_mul(2);
        }
        out.push(("ed:bg".to_string(), Icon { width: img.width, height: img.height, rgba }));
    }
    for (file, key) in FRAMES {
        if let Some(img) = tex.get(&format!("{TEXTURES}{file}.Texture.gbx")).map(|i| &tex.images[i]) {
            out.push((format!("ed:{key}"), Icon { width: img.width, height: img.height, rgba: img.pixels.clone() }));
        }
    }
    for (file, key) in VARIANTS {
        let Some(img) = tex.get(&format!("{TEXTURES}EditorButtons{file}.Texture.gbx")).map(|i| &tex.images[i]) else { continue };
        // The whole sheet: the bar layout (`barlayout`) addresses it by texture coordinates.
        out.push((format!("ed:sheet{key}"), Icon { width: img.width, height: img.height, rgba: img.pixels.clone() }));
        for (name, x, y, s) in SHEET {
            if let Some(i) = cut(img, x, y, s, s) {
                out.push((format!("ed:{name}{key}"), i));
            }
        }
    }
    out
}

fn cut(img: &tmf_menu::draw::Rgba, x0: u32, y0: u32, w: u32, h: u32) -> Option<Icon> {
    if img.width != 512 || img.height != 512 {
        return None;
    }
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in y0..y0 + h {
        let row = ((y * img.width + x0) * 4) as usize;
        rgba.extend_from_slice(&img.pixels[row..row + (w * 4) as usize]);
    }
    Some(Icon { width: w, height: h, rgba })
}

/// Crops the atlas cells of [`ICONS`] (normal state). Empty if the style sheet is missing.
pub fn editor_buttons(set: &PackSet) -> Vec<(String, Icon)> {
    let mut lib = Library::new(set, Options::default());
    let mut tex = Textures::new(set);
    let sheet = StyleSheet::load(&mut lib, &mut tex);
    let mut out = Vec::new();
    for (style, names) in ICONS {
        let Some(atlas) = sheet.get(style).and_then(|s| s.atlas.clone()) else { continue };
        let Some(img) = atlas.texture.and_then(|i| tex.images.get(i)) else { continue };
        crop(&atlas, img, names, &mut out);
    }
    out
}

fn crop(atlas: &tmf_menu::style::Atlas, img: &tmf_menu::draw::Rgba, names: &[&str], out: &mut Vec<(String, Icon)>) {
    for &name in names {
        let Some(cell) = atlas.icons.get(name).and_then(|i| i.cell(0)) else { continue };
        let [u0, v0, u1, v1] = atlas.cell_uv(cell);
        let (x0, y0) = ((u0 * img.width as f32).round() as u32, (v0 * img.height as f32).round() as u32);
        let (x1, y1) = ((u1 * img.width as f32).round() as u32, (v1 * img.height as f32).round() as u32);
        if x1 <= x0 || y1 <= y0 || x1 > img.width || y1 > img.height {
            continue;
        }
        let (w, h) = (x1 - x0, y1 - y0);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in y0..y1 {
            let row = ((y * img.width + x0) * 4) as usize;
            rgba.extend_from_slice(&img.pixels[row..row + (w * 4) as usize]);
        }
        out.push((name.to_string(), Icon { width: w, height: h, rgba }));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "needs the game packs; writes PNGs to the temp folder"]
    fn dump_editor_buttons() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let icons = super::editor_buttons(&set);
        for (n, i) in &icons {
            let p = std::env::temp_dir().join(format!("button-{n}.png"));
            image::save_buffer(&p, &i.rgba, i.width, i.height, image::ExtendedColorType::Rgba8).unwrap();
            eprintln!("{n}: {}x{} {}", i.width, i.height, p.display());
        }
        assert!(!icons.is_empty(), "style {} not found", super::STYLE);
    }

    #[test]
    #[ignore = "needs the game packs"]
    fn editor_bar_loads() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let icons = super::editor_bar(&set);
        assert_eq!(icons.len(), 1 + super::FRAMES.len() + 4 * (1 + super::SHEET.len()));
        assert!(icons.iter().any(|(n, i)| n == "ed:bg" && i.width == 2048 && i.height == 512));
    }

    #[test]
    #[ignore = "needs the game packs; lists the styles and their atlas icons"]
    fn list_styles() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let mut lib = super::Library::new(&set, super::Options::default());
        let mut tex = super::Textures::new(&set);
        let sheet = super::StyleSheet::load(&mut lib, &mut tex);
        let mut names: Vec<_> = sheet.styles.keys().cloned().collect();
        names.sort();
        for n in names {
            let icons = sheet.styles[&n].atlas.as_ref().map(|a| a.order.join(" ")).unwrap_or_default();
            eprintln!("{n}: {icons}");
        }
    }

    #[test]
    #[ignore = "needs the game packs; writes the bitmaps named in TMF_DUMP_BITMAPS (`;`-separated pack paths) to the temp folder"]
    fn dump_bitmaps() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let mut tex = super::Textures::new(&set);
        for (k, p) in std::env::var("TMF_DUMP_BITMAPS").unwrap_or_default().split(';').filter(|p| !p.is_empty()).enumerate() {
            match tex.get(p) {
                Some(i) => {
                    let img = &tex.images[i];
                    let out = std::env::temp_dir().join(format!("bitmap-{k}.png"));
                    image::save_buffer(&out, &img.pixels, img.width, img.height, image::ExtendedColorType::Rgba8).unwrap();
                    eprintln!("{p}: {}x{} -> {}", img.width, img.height, out.display());
                }
                None => eprintln!("{p}: {:?}", tex.errors.last()),
            }
        }
    }
}

/// Whether a block info names a pillar block info (`CGameCtnBlockInfo`, the node reference read right after
/// the ident in chunk 0x0304E00x; the editor's pillar placement tests it, Stadium sets it
/// for `StadiumTube` and `StadiumInflatableSupport`). The archive reader calls the field `mobil_root`.
pub fn has_pillars(set: &PackSet, pack_path: &str) -> bool {
    use tmf_gbx::archive::{NodeRef, Value, read_archive};
    let path = pack_path.split_once(':').map_or(pack_path, |(_, p)| p);
    let Ok(st) = set.open_stream(path) else { return false };
    let a = read_archive(st);
    a.root().and_then(|r| r.field("mobil_root")).is_some_and(|v| !matches!(v, Value::Null | Value::Node(NodeRef::Null)))
}
