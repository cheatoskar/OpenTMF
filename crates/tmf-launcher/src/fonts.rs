//! Fonts of the system for the characters the built-in ones lack: names of players and tracks use all of Unicode.

use std::collections::BTreeSet;
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};
use skrifa::{FontRef, MetadataProvider};

/// Tried in this order until every character has a font; the large ones for East Asia last.
const FILES: &[&str] = &[
    "segoeui.ttf", "seguisym.ttf", "arial.ttf", "DejaVuSans.ttf", "NotoSans-Regular.ttf", "NotoSansSymbols-Regular.ttf",
    "NotoSansSymbols2-Regular.ttf", "Arial Unicode.ttf", "Apple Symbols.ttf", "ebrima.ttf", "gadugi.ttf", "leelawui.ttf", "Nirmala.ttc",
    "Nirmala.ttf", "sylfaen.ttf", "himalaya.ttf", "msgothic.ttc", "malgun.ttf", "msyh.ttc", "NotoSansCJK-Regular.ttc", "seguihis.ttf",
];

#[derive(Default)]
pub struct Extra {
    fonts: Vec<(&'static str, FontData)>,
}

/// The characters of `of` that `font` can draw.
fn covered(font: &FontData, of: &BTreeSet<char>) -> Vec<char> {
    let Ok(f) = FontRef::from_index((*font.font).as_ref(), font.index) else { return Vec::new() };
    let map = f.charmap();
    of.iter().copied().filter(|c| map.map(*c).is_some_and(|g| g.to_u32() != 0)).collect()
}

/// Private use and controls: no font of the system means the same by them.
fn has_no_meaning(c: char) -> bool {
    c.is_control() || matches!(u32::from(c), 0xE000..=0xF8FF | 0xF0000..)
}

fn read(name: &str) -> Option<FontData> {
    let path = crate::system::font_file(name)?;
    Some(FontData::from_owned(std::fs::read(path).ok()?))
}

impl Extra {
    /// The fonts `names` need. Characters without any font are taken out of them.
    pub fn for_names(names: &mut [&mut String]) -> Extra {
        Self::pick(names, read)
    }

    fn pick(names: &mut [&mut String], read: impl Fn(&str) -> Option<FontData>) -> Extra {
        let mut missing: BTreeSet<char> = names.iter().flat_map(|n| n.chars()).filter(|c| !c.is_ascii() || c.is_control()).collect();
        for f in FontDefinitions::default().font_data.values() {
            covered(f, &missing).iter().for_each(|c| _ = missing.remove(c));
        }
        let mut hopeless: BTreeSet<char> = missing.iter().copied().filter(|c| has_no_meaning(*c)).collect();
        missing.retain(|c| !hopeless.contains(c));
        let mut fonts = Vec::new();
        for name in FILES {
            if missing.is_empty() {
                break;
            }
            let Some(font) = read(name) else { continue };
            let has = covered(&font, &missing);
            if !has.is_empty() {
                has.iter().for_each(|c| _ = missing.remove(c));
                fonts.push((*name, font));
            }
        }
        hopeless.append(&mut missing);
        if !hopeless.is_empty() {
            names.iter_mut().for_each(|n| n.retain(|c| !hopeless.contains(&c)));
        }
        Extra { fonts }
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.fonts.len()
    }

    /// Behind the built-in fonts, so that all other text stays as it is.
    fn definitions(self) -> FontDefinitions {
        let mut d = FontDefinitions::default();
        for (name, font) in self.fonts {
            d.font_data.insert(name.into(), Arc::new(font));
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                d.families.entry(family).or_default().push(name.into());
            }
        }
        d
    }

    pub fn install(self, ctx: &egui::Context) {
        if !self.fonts.is_empty() {
            ctx.set_fonts(self.definitions());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_need_no_font() {
        let mut a = "Ann Ünal 100% ×".to_string();
        let e = Extra::pick(&mut [&mut a], |_| panic!("no file is read"));
        assert_eq!((e.count(), a.as_str()), (0, "Ann Ünal 100% ×"));
    }

    #[test]
    fn characters_without_a_font_are_left_out() {
        let mut a = "a\u{E123}b\u{4E00}c\u{1}".to_string();
        Extra::pick(&mut [&mut a], |_| None);
        assert_eq!(a, "abc");
    }

    #[cfg(windows)]
    #[test]
    fn windows_has_fonts_for_foreign_names() {
        let mut a = "Гонщик ƒαкє ツ 走る人 ๏̯͡๏ ŧįŧ".to_string();
        let was = a.clone();
        let e = Extra::for_names(&mut [&mut a]);
        assert_eq!(a, was);
        let ctx = egui::Context::default();
        e.install(&ctx);
        let mut full = ctx.run_ui(egui::RawInput::default(), |_| {});
        full.textures_delta.clear();
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.0), &a)));
    }
}
