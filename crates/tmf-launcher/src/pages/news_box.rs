//! The news on the start page: one point at a time with its picture, which change by themselves. Shows what is new in
//! this version and which mods of the hub are new; the page gives the place and carries out what is clicked.

use egui::epaint::RectShape;
use egui::{Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, TextureId, Ui, UiBuilder, Vec2, pos2, vec2};

use super::addons::{PICTURE, picture};
use super::mods::ModKey;
use crate::mods::{ModsState, host_version};
use crate::news::{self, Picture};
use crate::strings::news as S;
use crate::theme::{ACCENT, ACCENT_LIGHT, BORDER, H_SMALL, R_CARD, SURFACE_CARD, TEXT, TEXT_DIM, ty};
use crate::widgets::{BtnSize, Icon, activated, alpha, button, button_width, draw_focus_ring, font, icon, r};

/// Seconds one point stays, as in the game's main menu, and how long the next one fades in.
const STAY: f64 = 10.0;
const FADE: f64 = 0.24;
/// Versions in the hub younger than this are news, the newest first and no more than [`MAX_MODS`].
const NEW_DAYS: i64 = 30;
const MAX_MODS: usize = 3;
const PAD: f32 = 14.0;
/// Heading, two lines of text and the row with the dots.
const TEXT_H: f32 = 130.0;
const DOT: Vec2 = vec2(18.0, 28.0);

#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    /// Page of this release on GitHub.
    Notes,
    /// Details on the Mods page.
    Mod(ModKey),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    kind: &'static str,
    title: String,
    text: String,
    picture: Picture,
    go: Go,
}

/// The points of this version, then the mods of the hub that are new and not installed.
pub fn items(version: &str, mods: &ModsState, now: i64) -> Vec<Item> {
    let own = news::of(version).iter().map(|p| Item {
        kind: S::IN_VERSION(),
        title: p.title.into(),
        text: p.text.into(),
        picture: p.picture,
        go: Go::Notes,
    });
    let host = host_version();
    let fits = |o: &&_| mods.offered_by_hub(o) && crate::mods::index::Offer::needs_host(o, &host).is_none();
    let mut offers: Vec<_> = mods
        .available()
        .into_iter()
        .filter(fits)
        .filter_map(|o| Some((o.published.filter(|t| now - t < NEW_DAYS * 86_400)?, o)))
        .collect();
    offers.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    let new = offers.into_iter().take(MAX_MODS).map(|(_, o)| Item {
        kind: S::NEW_MOD(),
        title: o.name.clone(),
        text: o.description.clone(),
        picture: Picture::Icon(Icon::Mods),
        go: Go::Mod(ModKey::Mod(o.id.clone())),
    });
    own.chain(new).collect()
}

/// Which point is shown and since when.
#[derive(Default)]
pub struct Carousel {
    at: usize,
    before: usize,
    /// Seconds the point has been shown while nothing held it.
    shown: f64,
    /// Seconds since the last change; the fade is over at [`FADE`].
    fading: f64,
    /// Pass and time of the last frame.
    last: Option<(u64, f64)>,
    held: bool,
}

impl Carousel {
    fn go(&mut self, to: usize) {
        if to != self.at {
            (self.before, self.at, self.fading) = (self.at, to, 0.0);
        }
        self.shown = 0.0;
    }

    /// The mod that is shown, for `ModsState::load_offer_pictures`.
    pub fn shown_mod<'a>(&self, items: &'a [Item]) -> Option<&'a str> {
        match &items.get(self.at)?.go {
            Go::Mod(ModKey::Mod(id)) => Some(id),
            _ => None,
        }
    }

    /// Fills `rect`; nothing without items. `animate` false (Windows without animations) changes only on a click.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, items: &[Item], mods: &ModsState, animate: bool) -> Option<Go> {
        if items.is_empty() {
            return None;
        }
        if self.at >= items.len() {
            (self.at, self.before, self.shown, self.fading) = (0, 0, 0.0, FADE);
        }
        self.pass_time(ui, items.len(), animate);

        let t = if animate { (self.fading / FADE).min(1.0) as f32 } else { 1.0 };
        ui.painter().rect_filled(rect, r(R_CARD), SURFACE_CARD);
        if t < 1.0
            && let Some(old) = items.get(self.before)
        {
            slide(ui, rect, old, mods, 1.0 - t);
        }
        slide(ui, rect, &items[self.at], mods, t);
        ui.painter().rect_stroke(rect, r(R_CARD), Stroke::new(1.0, BORDER), StrokeKind::Inside);

        let (mut to, mut focused) = (None, false);
        let (_, words) = split(rect);
        if items.len() > 1 {
            let first = pos2(words.left() - 5.0, words.bottom() - 11.0 - (H_SMALL + DOT.y) / 2.0);
            for (i, item) in items.iter().enumerate() {
                let at = Rect::from_min_size(first + vec2(i as f32 * DOT.x, 0.0), DOT);
                let resp = ui.interact(at, dot_id(i), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&item.title);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, i == self.at, &item.title));
                if activated(ui, &resp) {
                    to = Some(i);
                }
                focused |= resp.has_focus();
                let color = if i == self.at { Color32::WHITE } else { Color32::from_white_alpha(if resp.hovered() { 140 } else { 86 }) };
                ui.painter().circle_filled(at.center(), 3.5, color);
                draw_focus_ring(ui.painter(), at, 6, resp.has_focus());
            }
        }
        let go = &items[self.at].go;
        let label = match go {
            Go::Notes => S::BTN_NOTES(),
            Go::Mod(_) => S::BTN_MOD(),
        };
        let w = button_width(ui, label, BtnSize::Small);
        let at = Rect::from_min_size(pos2(words.right() - w, words.bottom() - 11.0 - H_SMALL), vec2(w, H_SMALL));
        let clicked = ui.scope_builder(UiBuilder::new().id_salt("news-go").max_rect(at), |ui| button(ui, label, BtnSize::Small, false, true)).inner;
        let focus = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id));
        focused |= focus.is_some_and(|f| at.contains_rect(f.rect));
        self.held = focused || ui.rect_contains_pointer(rect);
        if let Some(i) = to {
            self.go(i);
            ui.ctx().request_repaint();
        }
        clicked.then(|| go.clone())
    }

    /// Time stands still while the pointer or the keyboard focus is on the box and while the window is in the background.
    fn pass_time(&mut self, ui: &Ui, n: usize, animate: bool) {
        let (now, active) = ui.input(|i| (i.time, i.focused));
        let pass = ui.ctx().cumulative_pass_nr();
        // Another page was open in between: the point starts anew.
        let dt = match self.last {
            Some((p, at)) if pass <= p + 1 => now - at,
            _ => {
                (self.shown, self.fading) = (0.0, FADE);
                0.0
            }
        };
        self.last = Some((pass, now));
        self.fading += dt;
        let runs = n > 1 && animate && active && !self.held;
        if runs {
            self.shown += dt;
            if self.shown >= STAY {
                self.go((self.at + 1) % n);
            }
        }
        if animate && self.fading < FADE {
            ui.ctx().request_repaint();
        } else if runs {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(STAY - self.shown));
        }
    }
}

fn dot_id(i: usize) -> Id {
    Id::unique(("news-dot", i))
}

/// Places of the picture and of the words: one above the other, or side by side in a wide box.
fn split(rect: Rect) -> (Rect, Rect) {
    if rect.width() > rect.height() * 1.9 {
        let x = rect.left() + (rect.height() * 16.0 / 9.0).min(rect.width() * 0.55);
        let words = Rect::from_min_max(pos2(x + PAD, rect.top()), rect.max - vec2(PAD, 0.0));
        return (Rect::from_min_max(rect.min, pos2(x, rect.bottom())), words);
    }
    let y = (rect.bottom() - TEXT_H).max(rect.top());
    (Rect::from_min_max(rect.min, pos2(rect.right(), y)), Rect::from_min_max(pos2(rect.left() + PAD, y), rect.max - vec2(PAD, 0.0)))
}

/// Part of a picture of the shape `has` that fills `size` without distortion, cut evenly on both sides.
pub(super) fn cut(has: f32, size: Vec2) -> Rect {
    let wants = size.x / size.y.max(1.0);
    let part = if wants > has { vec2(1.0, has / wants) } else { vec2(wants / has, 1.0) };
    Rect::from_center_size(pos2(0.5, 0.5), part)
}

fn slide(ui: &Ui, rect: Rect, item: &Item, mods: &ModsState, opacity: f32) {
    let mut p = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    p.multiply_opacity(opacity);
    let (pic, words) = split(rect);
    let beside = pic.bottom() == rect.bottom();
    let k = R_CARD;
    let corners = if beside { CornerRadius { nw: k, sw: k, ne: 0, se: 0 } } else { CornerRadius { nw: k, ne: k, sw: 0, se: 0 } };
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
        p.add(RectShape::filled(pic, corners, Color32::WHITE).with_texture(id, cut(shape, pic.size())));
    } else {
        p.rect_filled(pic, corners, alpha(ACCENT, 40));
        let rings = p.with_clip_rect(p.clip_rect().intersect(pic));
        for k in [0.34, 0.52, 0.7] {
            rings.circle_stroke(pic.center(), pic.height() * k, Stroke::new(1.5, alpha(ACCENT_LIGHT, 34)));
        }
        let size = (pic.height() * 0.17).clamp(12.0, 40.0);
        if let Some(id) = offer.and_then(|o| mods.offer_icon_id(o)) {
            let at = Rect::from_center_size(pic.center(), Vec2::splat(size * 2.4));
            p.image(id, at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else if let Picture::Icon(i) = item.picture {
            icon(&p, i, pic.center(), size, ACCENT_LIGHT);
        }
    }

    let y = words.top() + if beside { 14.0 } else { 9.0 };
    let kind = p.text(pos2(words.left(), y), Align2::LEFT_TOP, item.kind, font(ty::SMALL), ACCENT_LIGHT);
    let part = |s: &str, size: f32, color: Color32, rows: usize| {
        let mut job = egui::text::LayoutJob::simple(s.to_string(), font(size), color, words.width());
        job.wrap.max_rows = rows;
        p.layout_job(job)
    };
    let title = part(&item.title, ty::NAV, TEXT, 1);
    let below = kind.bottom() + 1.0 + title.size().y + 2.0;
    p.galley(pos2(words.left(), kind.bottom() + 1.0), title, TEXT);
    p.galley(pos2(words.left(), below), part(&item.text, ty::CONTROL, TEXT_DIM, if beside { 4 } else { 2 }), TEXT_DIM);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2};

    const BOX: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(320.0, 270.0));
    const NOW: i64 = 2_000_000_000;

    struct Shown {
        ctx: egui::Context,
        c: Carousel,
        mods: ModsState,
        items: Vec<Item>,
        now: f64,
        animate: bool,
    }

    impl Shown {
        fn new() -> Shown {
            let mut st = crate::app::LauncherState::new(true);
            crate::pages::mods::sample(&mut st.mods);
            let items = items(news::NEWS_OF, &st.mods, NOW);
            let mut s = Shown { ctx: egui::Context::default(), c: Carousel::default(), mods: st.mods, items, now: 0.0, animate: true };
            s.frame(0.1, vec![Event::PointerGone]);
            s.frame(0.1, Vec::new());
            s
        }

        fn frame(&mut self, dt: f64, events: Vec<Event>) -> (Option<Go>, std::time::Duration) {
            self.now += dt;
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0)));
            let raw = egui::RawInput { screen_rect, time: Some(self.now), events, ..Default::default() };
            let (c, items, mods, animate, mut go) = (&mut self.c, &self.items, &self.mods, self.animate, None);
            let mut out = self.ctx.run_ui(raw, |ui| go = c.show(ui, BOX, items, mods, animate));
            out.textures_delta.clear();
            (go, out.viewport_output[&egui::ViewportId::ROOT].repaint_delay)
        }

        fn click(&mut self, pos: Pos2) -> Option<Go> {
            let press = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(0.02, vec![Event::PointerMoved(pos)]);
            self.frame(0.02, vec![press(true)]);
            self.frame(0.02, vec![press(false)]).0
        }
    }

    #[test]
    fn points_change_by_themselves_and_begin_anew_after_the_last() {
        let mut s = Shown::new();
        let n = s.items.len();
        assert!(n > 2);
        for i in 0..=n {
            assert_eq!(s.c.at, i % n);
            s.frame(STAY - 1.0, Vec::new());
            assert_eq!(s.c.at, i % n, "too early");
            s.frame(1.1, Vec::new());
        }
        assert!(s.frame(0.02, Vec::new()).1.is_zero(), "the next frame at once while it fades");
        s.frame(1.0, Vec::new());
        for _ in 0..3 {
            s.frame(0.02, Vec::new());
        }
        assert!(s.frame(0.02, Vec::new()).1.as_secs_f64() > 5.0, "then nothing to draw until the next change");
    }

    #[test]
    fn the_pointer_and_switched_off_animations_hold_the_point() {
        let mut s = Shown::new();
        s.frame(0.1, vec![Event::PointerMoved(BOX.center())]);
        for _ in 0..3 {
            s.frame(STAY, Vec::new());
        }
        assert_eq!(s.c.at, 0);
        s.frame(0.1, vec![Event::PointerMoved(pos2(600.0, 500.0))]);
        s.frame(STAY + 0.1, Vec::new());
        assert_eq!(s.c.at, 1);
        s.animate = false;
        s.frame(STAY + 0.1, Vec::new());
        assert_eq!(s.c.at, 1);
    }

    #[test]
    fn another_page_in_between_does_not_count() {
        let mut s = Shown::new();
        s.now += 100.0;
        for _ in 0..3 {
            let mut out = s.ctx.run_ui(egui::RawInput { time: Some(s.now), ..Default::default() }, |_| {});
            out.textures_delta.clear();
        }
        s.frame(1.0, Vec::new());
        assert_eq!(s.c.at, 0);
    }

    #[test]
    fn dots_choose_a_point_and_the_button_goes_there() {
        let mut s = Shown::new();
        let dot = s.ctx.read_response(dot_id(2)).expect("shown").rect.center();
        assert_eq!(s.click(dot), None);
        assert_eq!(s.c.at, 2);
        assert_eq!(s.click(BOX.right_bottom() - vec2(PAD + 20.0, 25.0)), Some(Go::Notes));
    }

    #[test]
    fn only_young_mods_of_the_hub_that_are_not_installed_are_news() {
        let mut s = Shown::new();
        let days = |d: i64| Some(NOW - d * 86_400);
        s.mods.offers.iter_mut().for_each(|o| o.published = days(2));
        let names = |s: &Shown| items("0.0.0", &s.mods, NOW).into_iter().map(|i| i.title).collect::<Vec<_>>();
        assert_eq!(names(&s), ["Track Map"], "not the installed ones and not that of another index");
        s.mods.offers.iter_mut().for_each(|o| o.published = days(NEW_DAYS));
        assert!(names(&s).is_empty());
        s.mods.offers.iter_mut().for_each(|o| o.published = None);
        assert!(names(&s).is_empty(), "no date, no news");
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
