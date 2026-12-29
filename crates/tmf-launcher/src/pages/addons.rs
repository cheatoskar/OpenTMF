//! Pictures and symbols of the built-in add-ons (`tmf_ui::addons`) for the Mods page and the pages that show modes.

use egui::epaint::{CornerRadius, RectShape};
use egui::{Align2, Color32, Context, Painter, Rect, Stroke, TextureHandle, TextureId, Ui, pos2};

use super::agent;
use crate::mods::decode_picture;
use crate::theme::{ACCENT, ACCENT_LIGHT, ty};
use crate::widgets::{alpha, font};

/// `PICTURES` and `ICONS: &[(id, file)]`, made by `build.rs` from `assets/addons/<id>.jpg` and `icons/<id>.png`.
mod pictures {
    include!(concat!(env!("OUT_DIR"), "/addon_pictures.rs"));
}

/// Pictures and covers are 16:9 and kept no larger than this.
pub const PICTURE: [u32; 2] = [960, 540];
/// Symbols are kept this large, about what the largest tile needs on a scaled screen.
const ICON: [u32; 2] = [128, 128];

pub(super) fn picture_height(w: f32) -> f32 {
    (w * 9.0 / 16.0).round()
}

/// The symbol of an add-on, a square picture with round corners.
pub(super) fn paint_icon(p: &Painter, id: &str, rect: Rect, opacity: f32) {
    let corners = CornerRadius::same((rect.width() * 0.22) as u8);
    let Some(tex) = texture(p.ctx(), "icon", pictures::ICONS, id, ICON) else {
        p.rect_filled(rect, corners, ACCENT.gamma_multiply(opacity));
        return;
    };
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    p.add(RectShape::filled(rect, corners, Color32::WHITE.gamma_multiply(opacity)).with_texture(tex, uv));
}

/// A 16:9 picture, or a plain tile with the first letter while there is none.
pub fn paint_picture(ui: &Ui, rect: Rect, tex: Option<TextureId>, name: &str, corners: CornerRadius) {
    let p = ui.painter();
    if let Some(id) = tex {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        p.add(RectShape::filled(rect, corners, Color32::WHITE).with_texture(id, uv));
        return;
    }
    p.rect_filled(rect, corners, alpha(ACCENT, 46));
    for k in [0.24, 0.35, 0.46] {
        p.circle_stroke(rect.center(), rect.height() * k, Stroke::new(1.5, alpha(ACCENT_LIGHT, 46)));
    }
    let initial = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    p.text(rect.center(), Align2::CENTER_CENTER, initial, font(ty::HERO.min(rect.height() * 0.5)), ACCENT_LIGHT);
}

pub(super) fn picture(ui: &Ui, id: &'static str) -> Option<TextureId> {
    texture(ui.ctx(), "picture", if id == agent::ID { agent::PICTURE } else { pictures::PICTURES }, id, PICTURE)
}

fn texture(ctx: &Context, kind: &str, files: &[(&str, &[u8])], id: &str, fit: [u32; 2]) -> Option<TextureId> {
    let name = format!("addon-{kind}-{id}");
    let key = egui::Id::unique(&name);
    if let Some(known) = ctx.data(|d| d.get_temp::<Option<TextureHandle>>(key)) {
        return known.map(|t| t.id());
    }
    let tex = files
        .iter()
        .find(|(file, _)| *file == id)
        .and_then(|(_, bytes)| decode_picture(bytes, 2048, fit))
        .map(|img| ctx.load_texture(name, img, egui::TextureOptions::LINEAR));
    ctx.data_mut(|d| d.insert_temp(key, tex.clone()));
    tex.map(|t| t.id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::addon as SD;
    use tmf_ui::addons::ALL;

    #[test]
    fn every_addon_has_a_page_with_the_settings_of_the_game() {
        for a in &ALL {
            let p = SD::page(a.id).unwrap_or_else(|| panic!("{} has no page", a.id));
            assert!(!p.does.is_empty() && !p.turn_on.is_empty(), "{}", a.id);
            assert_eq!(p.places.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [SD::ALONE(), SD::SPLIT(), SD::SERVER()], "{}", a.id);
            assert_eq!(p.does.contains(&SD::NO_RECORD()), !a.view_only && a.id != "track3d", "{}", a.id);
        }
        assert!(SD::page("later").is_none());
        // Defaults the texts name.
        let o = tmf_modes::options::Options::default();
        assert_eq!((o.items.box_seconds, o.items.checkpoints, o.portal.distance, o.portal.own_only, o.coop.help_after), (5, 1, 0, false, 3));
        assert_eq!(tmf_modes::items::Item::ALL.len(), 13);
    }

    #[test]
    fn every_picture_belongs_to_an_addon_and_is_16_to_9() {
        for (id, bytes) in pictures::PICTURES {
            assert!(tmf_ui::addons::find(id).is_some(), "assets/addons/{id}.jpg has no add-on");
            assert!(bytes.len() <= 400 << 10, "{id}: at most 400 KiB");
            let img = decode_picture(bytes, 2048, [2048, 2048]).unwrap_or_else(|| panic!("{id} is no picture"));
            let [w, h] = img.resolution();
            assert!(w >= 960 && (w * 9).abs_diff(h * 16) <= 16, "{id}: {w}x{h}");
        }
    }

    #[test]
    fn every_addon_has_a_square_symbol() {
        for a in &ALL {
            let (_, bytes) = pictures::ICONS.iter().find(|(id, _)| *id == a.id).unwrap_or_else(|| panic!("{} has no symbol", a.id));
            let [w, h] = decode_picture(bytes, 2048, [2048, 2048]).unwrap_or_else(|| panic!("{} is no picture", a.id)).resolution();
            assert!(w == h && w >= 128, "{}: {w}x{h}", a.id);
        }
        assert_eq!(pictures::ICONS.len(), ALL.len());
    }

    #[test]
    fn the_list_for_other_launchers_is_the_clients() {
        let list: serde_json::Value = serde_json::from_str(include_str!("../../assets/addons/addons.json")).unwrap();
        assert_eq!(list["schema"], 1);
        let list = list["addons"].as_array().unwrap();
        assert_eq!(list.len(), tmf_ui::addons::ALL.len());
        for (l, a) in list.iter().zip(&tmf_ui::addons::ALL) {
            assert_eq!((&l["id"], &l["name"]["en"], &l["text"]["en"]), (&a.id.into(), &a.name.into(), &a.text.into()));
            assert_eq!(l["modes"], serde_json::json!(a.modes));
            assert_eq!(l["picture"], format!("addons/{}.jpg", a.id));
            assert!(["name", "text"].iter().all(|k| l[k]["de"].as_str().is_some_and(|t| !t.is_empty())), "{}", a.id);
        }
    }
}
