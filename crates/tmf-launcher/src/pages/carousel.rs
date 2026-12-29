//! The large picture of the start page with mods: the built-in mods one after another, with their name and a sentence.

use egui::epaint::CornerRadius;
use egui::{Color32, Painter, Rect, Sense, Ui, pos2, vec2};

use super::addons;
use super::mods::ModKey;
use crate::hero;
use crate::strings::play as S;
use crate::theme::{TEXT, ty};
use crate::widgets::{Icon, activated, draw_focus_ring, font, icon, semi};

const STAY: f64 = 6.0;
const FADE: f64 = 0.7;
const ORDER: [&str; 8] = ["football", "portal", "kart", "track3d", "machines", "coop", "collision", "firstperson"];
const DOT: egui::Vec2 = vec2(16.0, 24.0);
const ARROW: f32 = 34.0;

#[derive(Default)]
pub struct Carousel {
    at: usize,
    before: usize,
    /// Seconds this one has been shown while nothing held it.
    shown: f64,
    /// Seconds since the last change; the fade is over at [`FADE`].
    fading: f64,
    /// Pass and time of the last frame.
    last: Option<(u64, f64)>,
    held: bool,
}

/// The first sentence.
fn sentence(text: &str) -> &str {
    text.find(". ").map_or(text, |i| &text[..=i])
}

impl Carousel {
    fn go(&mut self, to: usize) {
        if to != self.at {
            (self.before, self.at, self.fading) = (self.at, to, 0.0);
        }
        self.shown = 0.0;
    }

    /// The picture over `rect`; name and sentence end above `words`, arrows and dots stand in its lower right corner.
    /// `animate` false (Windows without animations): it changes only on a click. Returns the mod that was clicked.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, words: Rect, small: bool, animate: bool) -> Option<ModKey> {
        self.pass_time(ui, animate);
        let t = if animate { (self.fading / FADE).min(1.0) as f32 } else { 1.0 };
        let id = ORDER[self.at];
        let name = tmf_ui::addons::find(id).map_or("", |a| a.name);
        let resp = ui.interact(rect, egui::Id::unique("carousel"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        let t = t * t * (3.0 - 2.0 * t);
        if t < 1.0 {
            paint(ui, rect, ORDER[self.before], 1.0);
        }
        paint(ui, rect, id, t);
        hero::shade(ui.painter(), rect, false);
        if t < 1.0 {
            title(ui.painter(), words, ORDER[self.before], small, 1.0 - (t * 2.0).min(1.0));
        }
        let at = title(ui.painter(), words, id, small, (t * 2.0 - 1.0).max(0.0));
        draw_focus_ring(ui.painter(), at.expand(8.0), 8, resp.has_focus());

        let n = ORDER.len();
        let (mut to, mut focused) = (None, resp.has_focus());
        let mut x = words.right() - 2.0 * ARROW - n as f32 * DOT.x - 8.0;
        let y = words.bottom() - super::play::BUTTON / 2.0;
        let mut place = |w: f32| {
            x += w;
            Rect::from_center_size(pos2(x - w / 2.0, y), vec2(w, if w == DOT.x { DOT.y } else { ARROW }))
        };
        let mut step = |ui: &mut Ui, at: Rect, kind: Icon, label: &str, go: usize| {
            let resp = ui.interact(at, egui::Id::unique(("carousel-step", label)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            icon(ui.painter(), kind, at.center(), 8.0, if resp.hovered() { Color32::WHITE } else { Color32::from_white_alpha(170) });
            draw_focus_ring(ui.painter(), at, 6, resp.has_focus());
            if activated(ui, &resp) {
                to = Some(go);
            }
            focused |= resp.has_focus();
        };
        step(ui, place(ARROW), Icon::Back, S::BACK_ONE(), (self.at + n - 1) % n);
        for (i, id) in ORDER.iter().enumerate() {
            let at = place(DOT.x);
            let name = tmf_ui::addons::find(id).map_or("", |a| a.name);
            // The arrows are there for the keyboard; the dots only for the pointer.
            let resp = ui.interact(at, egui::Id::unique(("carousel-dot", i)), Sense::CLICK).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(name);
            ui.painter().circle_filled(at.center(), if i == self.at { 4.0 } else { 3.0 }, Color32::from_white_alpha(if i == self.at { 255 } else if resp.hovered() { 170 } else { 100 }));
            if resp.clicked() {
                self.go(i);
            }
        }
        step(ui, place(ARROW), Icon::Forward, S::NEXT_ONE(), (self.at + 1) % n);
        self.held = focused || ui.rect_contains_pointer(rect);
        if let Some(i) = to {
            self.go(i);
            ui.ctx().request_repaint();
        }
        activated(ui, &resp).then_some(ModKey::Addon(id))
    }

    /// Time stands still while the pointer or the keyboard focus is on it and while the window is in the background.
    fn pass_time(&mut self, ui: &Ui, animate: bool) {
        let (now, active) = ui.input(|i| (i.time, i.focused));
        let pass = ui.ctx().cumulative_pass_nr();
        // Another page was open in between: this one starts anew.
        let dt = match self.last {
            Some((p, at)) if pass <= p + 1 => now - at,
            _ => {
                (self.shown, self.fading) = (0.0, FADE);
                0.0
            }
        };
        self.last = Some((pass, now));
        self.fading += dt;
        let runs = animate && active && !self.held;
        if runs {
            self.shown += dt;
            if self.shown >= STAY {
                self.go((self.at + 1) % ORDER.len());
            }
        }
        if animate && self.fading < FADE {
            ui.ctx().request_repaint();
        } else if runs {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64((STAY - self.shown).max(0.0)));
        }
    }
}

fn paint(ui: &Ui, rect: Rect, id: &'static str, opacity: f32) {
    let Some(tex) = addons::picture(ui, id) else { return };
    let uv = hero::part(16.0 / 9.0, rect.size(), vec2(0.5, 0.5));
    let shape = egui::epaint::RectShape::filled(rect, CornerRadius::ZERO, Color32::WHITE.gamma_multiply(opacity));
    ui.painter().add(shape.with_texture(tex, uv));
}

/// Its last line ends at the bottom of `words`, above the Play button.
fn title(p: &Painter, words: Rect, id: &str, small: bool, opacity: f32) -> Rect {
    let Some(a) = tmf_ui::addons::find(id) else { return Rect::NOTHING };
    let w = words.width().min(if small { 380.0 } else { 460.0 });
    let (white, soft) = (Color32::WHITE.gamma_multiply(opacity), TEXT.gamma_multiply(opacity));
    let about = p.layout(sentence(a.text).into(), font(ty::BODY), soft, w);
    let name = p.layout_no_wrap(a.name.into(), semi(if small { ty::HERO } else { ty::HERO * 1.25 }), white);
    let bottom = words.bottom() - super::play::BUTTON - 20.0;
    let top = bottom - about.size().y - 2.0 - name.size().y;
    let at = Rect::from_min_max(pos2(words.left(), top), pos2(words.left() + name.size().x.max(about.size().x), bottom));
    p.galley(pos2(at.left(), bottom - about.size().y), about, soft);
    p.galley(at.min, name, white);
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mod_has_its_turn() {
        for a in &tmf_ui::addons::ALL {
            assert!(ORDER.contains(&a.id), "{}", a.id);
            assert!(sentence(a.text).len() <= 110 && sentence(a.text).ends_with('.'), "{}", sentence(a.text));
        }
        assert_eq!(ORDER.len(), tmf_ui::addons::ALL.len());
    }

    /// Time that passes without a pointer brings the next one, a click on the picture opens its mod.
    #[test]
    fn it_moves_on_by_itself_and_holds_under_the_pointer() {
        let ctx = crate::theme::context();
        let (mut c, mut now) = (Carousel::default(), 0.0);
        let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 420.0));
        let mut frame = |c: &mut Carousel, events: Vec<egui::Event>, animate: bool| {
            now += 0.5;
            let raw = egui::RawInput { screen_rect: Some(rect), events, time: Some(now), focused: true, ..Default::default() };
            let mut hit = None;
            let mut out = ctx.run_ui(raw, |ui| hit = hit.take().or(c.show(ui, rect, rect.shrink(20.0), false, animate)));
            out.textures_delta.clear();
            hit
        };
        (0..15).for_each(|_| _ = frame(&mut c, vec![], true));
        assert_eq!(c.at, 1);
        (0..30).for_each(|_| _ = frame(&mut c, vec![egui::Event::PointerMoved(pos2(500.0, 100.0))], true));
        assert_eq!(c.at, 1, "held");
        let press = |pressed| egui::Event::PointerButton { pos: pos2(500.0, 100.0), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&mut c, vec![press(true)], true);
        assert_eq!(frame(&mut c, vec![press(false)], true), Some(ModKey::Addon(ORDER[1])));
        frame(&mut c, vec![egui::Event::PointerGone], false);
        (0..30).for_each(|_| _ = frame(&mut c, vec![], false));
        assert_eq!(c.at, 1, "still without animations");
    }
}
