//! What is new: the points of this version and the mods of the hub that are new, for the line at the foot of the start page
//! and the list that opens from it.

use egui::epaint::RectShape;
use egui::{Color32, Rect, Sense, Stroke, StrokeKind, TextureId, Ui, Vec2, pos2, vec2};

use super::addons::{PICTURE, picture};
use super::mods::ModKey;
use crate::mods::{ModsState, host_version};
use crate::news::{self, Picture};
use crate::strings::news as S;
use crate::strings::play as SP;
use crate::theme::{ACCENT_LIGHT, BORDER, BORDER_STRONG, R_CARD, R_ROW, SURFACE_POPUP, TEXT, TEXT_DIM, ty};
use crate::widgets::{BtnSize, Icon, button, icon, link, r, semi, text};

/// Versions in the hub younger than this are news, the newest first and no more than [`MAX_MODS`].
const NEW_DAYS: i64 = 30;
const MAX_MODS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    /// Page of this release on GitHub.
    Notes,
    /// Details on the Mods page.
    Mod(ModKey),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub title: String,
    text: String,
    picture: Picture,
    go: Go,
}

/// The points of this version, then the mods of the hub that are new and not installed. Without `with_mods` only what is
/// new in the plain game.
pub fn items(version: &str, mods: &ModsState, now: i64, with_mods: bool) -> Vec<Item> {
    let own = news::of(version, with_mods).iter().map(|p| Item { title: p.title.into(), text: p.text.into(), picture: p.picture, go: Go::Notes });
    let host = host_version();
    let fits = |o: &&_| mods.offered_by_hub(o) && crate::mods::index::Offer::needs_host(o, &host).is_none();
    let mut offers: Vec<_> = mods
        .available()
        .into_iter()
        .filter(fits)
        .filter_map(|o| Some((o.published.filter(|t| now - t < NEW_DAYS * 86_400)?, o)))
        .collect();
    offers.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    let new = offers.into_iter().take(if with_mods { MAX_MODS } else { 0 }).map(|(_, o)| Item {
        title: o.name.clone(),
        text: o.description.clone(),
        picture: Picture::Icon(Icon::Mods),
        go: Go::Mod(ModKey::Mod(o.id.clone())),
    });
    own.chain(new).collect()
}

/// The titles as one line; only names of mods keep their capital after a comma.
pub fn in_a_row(items: &[Item]) -> String {
    let mut line = String::new();
    for i in items {
        let mut c = i.title.chars();
        match c.next().filter(|_| !line.is_empty()) {
            None => line.push_str(&i.title),
            Some(first) if i.go == Go::Notes => line.extend(", ".chars().chain(first.to_lowercase()).chain(c)),
            Some(_) => line.extend([", ", &i.title]),
        }
    }
    line
}

/// For `ModsState::load_offer_pictures`.
pub fn first_mod(items: &[Item]) -> Option<&str> {
    items.iter().find_map(|i| match &i.go {
        Go::Mod(ModKey::Mod(id)) => Some(id.as_str()),
        _ => None,
    })
}

/// Part of a picture of the shape `has` that fills `size` without distortion, cut evenly on both sides.
pub(super) fn cut(has: f32, size: Vec2) -> Rect {
    let wants = size.x / size.y.max(1.0);
    let part = if wants > has { vec2(1.0, has / wants) } else { vec2(wants / has, 1.0) };
    Rect::from_center_size(pos2(0.5, 0.5), part)
}

/// All points above the page; where one leads that was chosen, and whether the list stays open.
pub fn show(ui: &mut Ui, items: &[Item], mods: &ModsState) -> (Option<Go>, bool) {
    let window = ui.ctx().content_rect().size();
    let w = (window.x - 96.0).clamp(320.0, 620.0);
    let frame = egui::Frame::new().fill(SURFACE_POPUP).stroke(Stroke::new(1.0, BORDER_STRONG)).corner_radius(r(R_CARD)).inner_margin(24.0);
    let modal = egui::Modal::new(egui::Id::unique("news")).frame(frame).backdrop_color(Color32::from_black_alpha(160));
    let (mut go, mut stays) = (None, true);
    let out = modal.show(ui.ctx(), |ui| {
        ui.set_width(w);
        ui.label(egui::RichText::new(SP::NEW_IN().replace("{version}", news::NEWS_OF)).font(semi(ty::PLAY)).color(TEXT));
        ui.add_space(10.0);
        egui::ScrollArea::vertical().max_height((window.y - 220.0).max(120.0)).show(ui, |ui| {
            for item in items {
                let line = point(ui, w - 8.0, item, mods);
                go = line.or(go.take());
            }
        });
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if button(ui, SP::CLOSE(), BtnSize::Regular, true, true) {
                stays = false;
            }
            if button(ui, S::BTN_NOTES(), BtnSize::Regular, false, true) {
                go = Some(Go::Notes);
            }
        });
    });
    (go.clone(), stays && go.is_none() && !out.backdrop_response.clicked())
}

fn point(ui: &mut Ui, w: f32, item: &Item, mods: &ModsState) -> Option<Go> {
    const PIC: Vec2 = vec2(144.0, 81.0);
    let mut go = None;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let (pic, _) = ui.allocate_exact_size(PIC, Sense::hover());
        paint(ui, pic, item, mods);
        let words = w - PIC.x - 16.0;
        ui.allocate_ui_with_layout(vec2(words, PIC.y), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.set_width(words);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(egui::RichText::new(&item.title).font(semi(ty::BODY)).color(TEXT));
            text(ui, &item.text, ty::CONTROL, TEXT_DIM);
            if matches!(item.go, Go::Mod(_)) && ui.push_id(&item.title, |ui| link(ui, S::BTN_MOD())).inner {
                go = Some(item.go.clone());
            }
        });
    });
    ui.add_space(12.0);
    go
}

fn paint(ui: &Ui, rect: Rect, item: &Item, mods: &ModsState) {
    let p = ui.painter();
    let offer = match &item.go {
        Go::Mod(ModKey::Mod(id)) => mods.offers.iter().find(|o| &o.id == id),
        _ => None,
    };
    let tex: Option<TextureId> = match item.picture {
        Picture::Addon(id) => picture(ui, id),
        Picture::Icon(_) => offer.and_then(|o| mods.offer_banner_id(o)),
    };
    if let Some(id) = tex {
        let shape = PICTURE[0] as f32 / PICTURE[1] as f32;
        p.add(RectShape::filled(rect, r(R_ROW), Color32::WHITE).with_texture(id, cut(shape, rect.size())));
        return;
    }
    p.rect_stroke(rect, r(R_ROW), Stroke::new(1.0, BORDER), StrokeKind::Inside);
    if let Some(id) = offer.and_then(|o| mods.offer_icon_id(o)) {
        p.image(id, Rect::from_center_size(rect.center(), vec2(44.0, 44.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    } else if let Picture::Icon(i) = item.picture {
        icon(p, i, rect.center(), 15.0, ACCENT_LIGHT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 2_000_000_000;

    fn sample() -> ModsState {
        let mut st = crate::app::LauncherState::new(true);
        crate::pages::mods::sample(&mut st.mods);
        st.mods
    }

    #[test]
    fn only_young_mods_of_the_hub_that_are_not_installed_are_news() {
        let mut mods = sample();
        let names = |m: &mut ModsState, at: Option<i64>| {
            m.offers.iter_mut().for_each(|o| o.published = at);
            items("0.0.0", m, NOW, true).into_iter().map(|i| i.title).collect::<Vec<_>>()
        };
        assert_eq!(names(&mut mods, Some(NOW - 2 * 86_400)), ["Track Map"], "not the installed ones and not that of another index");
        assert!(names(&mut mods, Some(NOW - NEW_DAYS * 86_400)).is_empty());
        assert!(names(&mut mods, None).is_empty(), "no date, no news");
    }

    #[test]
    fn without_mods_the_news_are_those_of_the_plain_game() {
        let mut mods = sample();
        mods.offers.iter_mut().for_each(|o| o.published = Some(NOW - 86_400));
        let plain = items(news::NEWS_OF, &mods, NOW, false);
        assert!(plain.len() >= 2 && first_mod(&plain).is_none());
        assert!(plain.iter().all(|i| i.go == Go::Notes && !matches!(i.picture, Picture::Addon(_))));
        assert_eq!(first_mod(&items(news::NEWS_OF, &mods, NOW, true)), Some("map"));
        assert_eq!(in_a_row(&plain[..2]), "Public servers, eight ghosts at once");
        let of_the_hub = items("0.0.0", &mods, NOW, true);
        assert_eq!(in_a_row(&[plain[0].clone(), of_the_hub[0].clone()]), "Public servers, Track Map");
    }

    #[test]
    fn pictures_keep_their_shape() {
        for size in [vec2(311.0, 137.0), vec2(200.0, 300.0), vec2(960.0, 540.0)] {
            let uv = cut(1.5, size);
            let shape = uv.width() * 1.5 / uv.height();
            assert!((shape - size.x / size.y).abs() < 0.01 && uv.min.x >= 0.0 && uv.min.y >= 0.0, "{size:?}");
        }
    }
}
