//! Cards of the built-in add-ons (`tmf_ui::addons`) at the top of the Mods page: picture, name, text and switch, and the
//! page of one behind its picture. Own feature of OpenTMF, no counterpart in the original.

use std::sync::Arc;

use egui::epaint::{CornerRadius, RectShape};
use egui::{Align, Align2, Color32, Galley, Layout, Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureId, Ui, UiBuilder, pos2, vec2};
use tmf_ui::addons::{ALL, Addon, Addons};

use crate::example::{self, Example};
use crate::mods::decode_picture;
use crate::strings::addon::{self as SD, Pairs};
use crate::strings::mods as S;
use crate::theme::{ACCENT, ACCENT_LIGHT, BORDER, CARD_GAP, R_ROW, SURFACE_ROW, TEXT, TEXT_DIM, WARN, ty};
use crate::widgets::{BtnSize, activated, alpha, button, draw_focus_ring, font, r, section_card, setting_row, text, toggle};

/// `PICTURES: &[(id, file)]`, made by `build.rs` from `assets/addons/<id>.jpg`.
mod pictures {
    include!(concat!(env!("OUT_DIR"), "/addon_pictures.rs"));
}

const PAD: f32 = 12.0;
const SWITCH_H: f32 = 28.0;
/// Line with the example track.
const EXAMPLE_H: f32 = 40.0;
/// Pictures and covers are 16:9 and kept no larger than this.
pub const PICTURE: [u32; 2] = [960, 540];

/// Cards side by side on a page of this width: one on a phone, up to three on a desktop.
fn columns(width: f32) -> usize {
    ((width / 270.0) as usize).clamp(1, 3)
}

/// `open`: the add-on whose page is shown instead of the cards. Returns whether the choice changed.
pub fn show(ui: &mut Ui, addons: &mut Addons, track: &mut Example, open: &mut Option<&'static str>) -> bool {
    if let Some(a) = open.and_then(tmf_ui::addons::find)
        && let Some(page) = SD::page(a.id)
    {
        return details(ui, a, &page, addons, open);
    }
    let mut changed = false;
    section_card(ui, S::SEC_ADDONS(), |ui| {
        text(ui, S::ADDONS_HINT(), ty::CONTROL, TEXT_DIM);
        ui.add_space(6.0);
        let full = ui.available_width();
        let n = columns(full);
        let mut get = false;
        let w = (full - CARD_GAP * (n - 1) as f32) / n as f32;
        for line in ALL.chunks(n) {
            let texts: Vec<_> = line.iter().map(|a| Texts::new(ui, a, w)).collect();
            let named = |a: &Addon| track.is_shown() && example::CARDS.contains(&a.id);
            let extra = if line.iter().any(named) { EXAMPLE_H } else { 0.0 };
            let h = texts.iter().map(Texts::height).fold(0.0, f32::max) + picture_height(w) + extra;
            let (rect, _) = ui.allocate_exact_size(vec2(full, h), Sense::hover());
            for (i, (a, t)) in line.iter().zip(texts).enumerate() {
                let at = Rect::from_min_size(rect.min + vec2(i as f32 * (w + CARD_GAP), 0.0), vec2(w, h));
                let with_track = named(a);
                changed |= card(ui, at, a, t, addons, open);
                if with_track {
                    let bottom = at.bottom() - PAD - SWITCH_H - 4.0;
                    get = example_line(ui, Rect::from_min_max(pos2(at.left() + PAD, bottom - EXAMPLE_H + 8.0), pos2(at.right() - PAD, bottom)), a.id, track) || get;
                }
            }
            ui.add_space(CARD_GAP);
        }
        if get {
            track.get();
        }
        if track.is_shown() {
            if let Example::Failed(e) = track {
                text(ui, format!("{}: {e}", S::EXAMPLE_FAILED()), ty::SMALL, WARN);
            }
            text(ui, format!("{}: {}", S::EXAMPLE_TRACK(), example::CREDIT), ty::SMALL, TEXT_DIM);
        }
    });
    changed
}

/// Returns whether the player asked for the track.
fn example_line(ui: &mut Ui, rect: Rect, id: &str, track: &Example) -> bool {
    let area = UiBuilder::new().id_salt(("example", id)).max_rect(rect).layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(area, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        text(ui, format!("{}: {}", S::EXAMPLE_TRACK(), example::NAME), ty::SMALL, TEXT_DIM);
        match track {
            Example::Offered | Example::Failed(_) => return button(ui, S::EXAMPLE_GET(), BtnSize::Small, false, true),
            Example::Loading(_) => _ = text(ui, S::EXAMPLE_LOADING(), ty::SMALL, TEXT_DIM),
            Example::Here => _ = text(ui, S::EXAMPLE_HERE(), ty::SMALL, ACCENT_LIGHT),
            Example::Hidden => {}
        }
        false
    })
    .inner
}

fn picture_height(w: f32) -> f32 {
    (w * 9.0 / 16.0).round()
}

struct Texts {
    name: Arc<Galley>,
    about: Arc<Galley>,
}

impl Texts {
    fn new(ui: &Ui, a: &Addon, w: f32) -> Texts {
        let lay = |s: &str, size, color| ui.painter().layout(s.to_string(), font(size), color, w - 2.0 * PAD);
        Texts { name: lay(a.name, ty::NAV, TEXT), about: lay(a.text, ty::CONTROL, TEXT_DIM) }
    }

    /// Everything below the picture.
    fn height(&self) -> f32 {
        10.0 + self.name.size().y + 4.0 + self.about.size().y + 10.0 + SWITCH_H + PAD
    }
}

/// Everything about one add-on.
fn details(ui: &mut Ui, a: &'static Addon, page: &SD::Page, addons: &mut Addons, open: &mut Option<&'static str>) -> bool {
    let mut changed = false;
    section_card(ui, S::SEC_ADDONS(), |ui| {
        if button(ui, SD::BACK(), BtnSize::Small, false, true) {
            *open = None;
        }
        ui.add_space(8.0);
        let w = ui.available_width().min(PICTURE[0] as f32);
        let (rect, _) = ui.allocate_exact_size(vec2(w, picture_height(w)), Sense::hover());
        let tex = picture(ui, a.id);
        paint_picture(ui, rect, tex, a.name, r(R_ROW));
        ui.add_space(8.0);
        text(ui, a.name, ty::TITLE, TEXT);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mut on = addons.has(a.id);
            if toggle(ui, &mut on) {
                addons.set(a.id, on);
                changed = true;
            }
            text(ui, if on { S::ADDED() } else { S::ADD() }, ty::CONTROL, TEXT);
        });
    });
    section_card(ui, SD::DOES(), |ui| {
        for t in &page.does {
            text(ui, *t, ty::CONTROL, TEXT);
            ui.add_space(4.0);
        }
    });
    let pairs = |ui: &mut Ui, title: &str, all: &Pairs, none: &str| {
        section_card(ui, title, |ui| {
            for (name, about) in all {
                setting_row(ui, name, None, false, |ui| _ = text(ui, *about, ty::CONTROL, TEXT_DIM));
            }
            if all.is_empty() {
                text(ui, none, ty::CONTROL, TEXT_DIM);
            }
        });
    };
    pairs(ui, SD::TURN_ON(), &page.turn_on, "");
    pairs(ui, SD::KEYS(), &page.keys, SD::NO_KEYS());
    pairs(ui, SD::PLACES(), &page.places, "");
    pairs(ui, SD::SETTINGS(), &page.settings, SD::NO_SETTINGS());
    changed
}

fn card(ui: &mut Ui, rect: Rect, a: &'static Addon, t: Texts, addons: &mut Addons, open: &mut Option<&'static str>) -> bool {
    let has = addons.has(a.id);
    let pic = Rect::from_min_size(rect.min, vec2(rect.width(), picture_height(rect.width())));
    let tex = picture(ui, a.id);
    // Picture and name lead to the page of the add-on.
    let head = Rect::from_min_max(rect.min, pos2(rect.right(), pic.bottom() + 12.0 + t.name.size().y));
    let resp = ui.interact(head, ui.scope_id().with(("addon-open", a.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if activated(ui, &resp) {
        *open = Some(a.id);
    }
    let p = ui.painter();
    p.rect_filled(rect, r(R_ROW), SURFACE_ROW);
    paint_picture(ui, pic, tex, a.name, CornerRadius { nw: R_ROW, ne: R_ROW, sw: 0, se: 0 });
    let line = if has { alpha(ACCENT_LIGHT, 150) } else { BORDER };
    p.rect_stroke(rect, r(R_ROW), Stroke::new(1.0, line), StrokeKind::Inside);
    let mut at = pos2(rect.left() + PAD, pic.bottom() + 10.0);
    let name_h = t.name.size().y;
    p.galley_with_override_text_color(at, t.name, if resp.hovered() { ACCENT_LIGHT } else { TEXT });
    draw_focus_ring(p, rect, R_ROW, resp.has_focus());
    at.y += name_h + 4.0;
    p.galley(at, t.about, TEXT_DIM);

    let foot = Rect::from_min_max(pos2(at.x, rect.bottom() - PAD - SWITCH_H), pos2(rect.right() - PAD, rect.bottom() - PAD));
    let mut on = has;
    let area = UiBuilder::new().id_salt(("addon", a.id)).max_rect(foot).layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(area, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if toggle(ui, &mut on) {
            addons.set(a.id, on);
        }
        text(ui, if on { S::ADDED() } else { S::ADD() }, ty::CONTROL, TEXT);
    });
    on != has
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
    let key = egui::Id::new(("addon-picture", id));
    if let Some(known) = ui.data(|d| d.get_temp::<Option<TextureHandle>>(key)) {
        return known.map(|t| t.id());
    }
    let tex = pictures::PICTURES
        .iter()
        .find(|(name, _)| *name == id)
        .and_then(|(_, bytes)| decode_picture(bytes, 2048, PICTURE))
        .map(|img| ui.ctx().load_texture(format!("addon-{id}"), img, egui::TextureOptions::LINEAR));
    ui.data_mut(|d| d.insert_temp(key, tex.clone()));
    tex.map(|t| t.id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_column_on_a_phone_and_three_on_a_desktop() {
        assert_eq!([200.0, 330.0, 539.0, 560.0, 800.0, 820.0, 1600.0].map(columns), [1, 1, 1, 2, 2, 3, 3]);
    }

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
        assert_eq!(tmf_modes::items::Item::ALL.len(), 12);
    }

    #[test]
    fn a_click_on_the_picture_opens_the_page_and_the_switch_does_not() {
        let ctx = egui::Context::default();
        let (mut addons, mut open) = (Addons::default(), None);
        let frame = |events: Vec<egui::Event>, addons: &mut Addons, open: &mut Option<&'static str>| {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 4000.0))), events, ..Default::default() };
            let mut changed = false;
            ctx.run_ui(raw, |ui| changed |= show(ui, addons, &mut Example::Hidden, open)).textures_delta.clear();
            changed
        };
        let click = |x: f32, y: f32, addons: &mut Addons, open: &mut Option<&'static str>| {
            let pos = pos2(x, y);
            let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(vec![egui::Event::PointerMoved(pos)], addons, open);
            frame(vec![press(true)], addons, open);
            let changed = frame(vec![press(false)], addons, open);
            frame(Vec::new(), addons, open);
            changed
        };
        assert!(!click(150.0, 150.0, &mut addons, &mut open));
        assert_eq!((open, addons.added.len()), (Some("kart"), 0));
        // The page is shown now; what lay under the pointer is gone.
        assert!(!click(150.0, 150.0, &mut addons, &mut open));
        assert_eq!(open, Some("kart"));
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
