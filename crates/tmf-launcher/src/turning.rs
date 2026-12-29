//! The way from one word of the header to the next. The pages lie below one another: the new one slides in and pushes the
//! old one out, which by then is only its last picture. The wheel at the end of a page leads on too, one page for each
//! movement of the hand.

use egui::epaint::ClippedShape;
use egui::layers::ShapeIdx;
use egui::scroll_area::ScrollAreaOutput;
use egui::{Context, Event, Id, MouseWheelUnit, Pos2, Rangef, Rect, Ui, emath::TSTransform, lerp, vec2};

use crate::app::{Menu, Page};
use crate::edition::Edition;

const SECONDS: f32 = 0.32;
/// Between two pages of the settings.
const FADE: f32 = 0.16;
/// The first frame of a page loads; the way must not begin in its middle.
const LONGEST_FRAME: f32 = 0.034;

/// After this long without the wheel (s) it is a new movement. What a touchpad sends after the fingers left it comes closer.
const QUIET: f64 = 0.2;
/// Between two notches of a mouse wheel that has turned a page, and since then.
const NOTCH_QUIET: f64 = 0.12;
const NOTCH_REST: f64 = 0.35;
/// Notches that turn a page; a touchpad sends parts of one.
const ENOUGH: f32 = 0.9;
/// Points of a touchpad that count as a notch, as for egui.
const NOTCH: f32 = 40.0;

/// Where the menu word of a page is among those of its half.
fn place(e: Edition, p: Page) -> i32 {
    Menu::of(e).iter().position(|m| *m == Menu::of_page(p)).unwrap_or(0) as i32
}

struct Slide {
    /// 0 to 1.
    at: f32,
    last: Option<f64>,
    /// Where the new page begins, below or above. `None`: it stays and only appears.
    from: Option<f32>,
    old: Vec<ClippedShape>,
    line: Rangef,
}

pub struct Turning {
    shown: Option<(Edition, Page)>,
    /// What the last frame painted below the header.
    kept: Vec<ClippedShape>,
    slide: Option<Slide>,
    /// How far the page is from its place.
    offset: f32,
    line: Rangef,
    pub wheel: Wheel,
    /// Pictures only: holds the way at this point.
    pub shot_t: Option<f32>,
}

impl Default for Turning {
    fn default() -> Turning {
        Turning { shown: None, kept: Vec::new(), slide: None, offset: 0.0, line: Rangef::point(0.0), wheel: Wheel::default(), shot_t: None }
    }
}

impl Turning {
    pub fn moves(&self) -> bool {
        self.slide.is_some()
    }

    /// Before the page is drawn: whether it is another one than before, and the next step on the way to it.
    pub fn step(&mut self, ctx: &Context, now: (Edition, Page), height: f32, animate: impl Fn() -> bool) {
        if let Some(before) = self.shown.replace(now).filter(|b| *b != now) {
            let way = place(now.0, now.1) - place(now.0, before.1);
            if before.0 != now.0 || !(self.shot_t.is_some() || animate()) {
                self.slide = None;
            } else if way != 0 {
                // From where the page before is by now, so that nothing jumps.
                let from = self.offset + way.signum() as f32 * height;
                self.slide = Some(Slide { at: 0.0, last: None, from: Some(from), old: std::mem::take(&mut self.kept), line: self.line });
            } else if self.slide.as_ref().is_none_or(|s| s.from.is_none()) {
                self.slide = Some(Slide { at: 0.0, last: None, from: None, old: Vec::new(), line: self.line });
            }
        }
        if let Some(s) = &mut self.slide {
            let time = ctx.input(|i| i.time);
            let d = ((time - s.last.replace(time).unwrap_or(time)) as f32).clamp(0.0, LONGEST_FRAME);
            s.at = self.shot_t.unwrap_or(s.at + d / if s.from.is_some() { SECONDS } else { FADE });
            if s.at >= 1.0 {
                self.slide = None;
            } else {
                ctx.request_repaint();
            }
        }
        let far = self.slide.as_ref().and_then(|s| Some(s.from? * (1.0 - s.eased()))).unwrap_or(0.0);
        // Whole pixels keep the letters sharp.
        self.offset = (far * ctx.pixels_per_point()).round() / ctx.pixels_per_point();
    }

    /// Where the line below the chosen word is, whose place is `to`.
    pub fn line(&mut self, to: Rangef) -> Rangef {
        self.line = match &self.slide {
            Some(s) if s.from.is_some() => Rangef::new(lerp(s.line.min..=to.min, s.eased()), lerp(s.line.max..=to.max, s.eased())),
            _ => to,
        };
        self.line
    }

    /// How much of a page of the settings has appeared.
    pub fn shown(&self) -> f32 {
        self.slide.as_ref().filter(|s| s.from.is_none()).map_or(1.0, Slide::eased)
    }

    /// Paints the page before and gives the place for the new one, then what [`Self::drawn`] needs.
    pub fn draw(&mut self, ui: &mut Ui, rest: Rect, back: egui::Color32) -> (Rect, Rect, ShapeIdx) {
        let (clip, start) = (ui.clip_rect(), next(ui));
        let page = rest.translate(vec2(0.0, self.offset));
        if let Some((s, from)) = self.slide.as_ref().and_then(|s| Some((s, s.from?))) {
            let by = TSTransform::from_translation(vec2(0.0, self.offset - from));
            let moved = s.old.iter().filter_map(|c| {
                let mut c = c.clone();
                c.transform(by);
                c.clip_rect = c.clip_rect.intersect(rest);
                (c.clip_rect.is_positive() && c.shape.visual_bounding_rect().intersects(c.clip_rect)).then_some(c)
            });
            let moved: Vec<_> = moved.collect();
            ui.ctx().graphics_mut(|g| {
                let list = g.entry(ui.layer_id());
                moved.into_iter().for_each(|c| _ = list.add(c.clip_rect, c.shape));
            });
            ui.set_clip_rect(clip.intersect(rest));
            ui.painter().rect_filled(page, 0.0, back);
        }
        (page, clip, start)
    }

    /// After the page: keeps its picture for the way to another one.
    pub fn drawn(&mut self, ui: &mut Ui, clip: Rect, start: ShapeIdx) {
        ui.set_clip_rect(clip);
        self.kept.clear();
        ui.ctx().graphics(|g| self.kept.extend(g.get(ui.layer_id()).into_iter().flat_map(|l| l.all_entries().skip(start.0)).cloned()));
    }
}

impl Slide {
    /// Fast at first, then slower and slower.
    fn eased(&self) -> f32 {
        1.0 - (1.0 - self.at.clamp(0.0, 1.0)).powi(3)
    }
}

fn next(ui: &Ui) -> ShapeIdx {
    ui.ctx().graphics(|g| g.get(ui.layer_id()).map_or(ShapeIdx(0), |l| l.next_idx()))
}

// ---------------------------------------------------------------------------------------- What a page can scroll

#[derive(Clone, Copy)]
struct Region {
    rect: Rect,
    up: bool,
    down: bool,
}

fn regions() -> Id {
    Id::unique("scroll-regions")
}

fn add(ctx: &Context, r: Region) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Region>>(regions()).push(r));
}

/// Before each page.
pub fn forget_regions(ctx: &Context) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Region>>(regions()).clear());
}

/// A list the page consists of: the wheel turns the page only at its end.
pub fn note<R>(ui: &Ui, out: &ScrollAreaOutput<R>) {
    let (y, room) = (out.state.offset().y, out.content_size.y - out.inner_rect.height());
    add(ui.ctx(), Region { rect: out.inner_rect, up: y > 0.5, down: y < room - 0.5 });
}

/// The page is changing and nothing turns it.
pub fn hold(ui: &Ui) {
    add(ui.ctx(), Region { rect: Rect::EVERYTHING, up: true, down: true });
}

/// Whether the list under the pointer has more in the direction of `turn`; beside all lists, whether any has.
pub fn has_room(ctx: &Context, pointer: Option<Pos2>, turn: f32) -> bool {
    let all: Vec<Region> = ctx.data(|d| d.get_temp(regions())).unwrap_or_default();
    let more = |r: &Region| if turn > 0.0 { r.up } else { turn < 0.0 && r.down };
    match all.iter().find(|r| pointer.is_some_and(|p| r.rect.contains(p))) {
        Some(r) => more(r),
        None => all.iter().any(more),
    }
}

// ---------------------------------------------------------------------------------------- The wheel

/// What the wheel did in this frame, in notches; positive leads up. 0: to the side, or with a key for something else.
pub fn turns(ctx: &Context) -> Vec<f32> {
    let of = |e: &Event| match e {
        Event::MouseWheel { unit, delta, modifiers, .. } => Some(match unit {
            _ if modifiers.any() || delta.x.abs() > delta.y.abs() => 0.0,
            MouseWheelUnit::Point => delta.y / NOTCH,
            _ => delta.y,
        }),
        _ => None,
    };
    ctx.input(|i| i.events.iter().filter_map(of).collect())
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Movement {
    /// Belongs to a list, or to nobody.
    #[default]
    Other,
    /// Began where there was nothing left to scroll.
    AtEnd,
    Turned,
}

pub struct Wheel {
    movement: Movement,
    last: f64,
    turned: f64,
    sum: f32,
    /// Whole notches so far: a mouse.
    notches: bool,
}

impl Default for Wheel {
    fn default() -> Self {
        Wheel { movement: Movement::Other, last: f64::NEG_INFINITY, turned: f64::NEG_INFINITY, sum: 0.0, notches: true }
    }
}

impl Wheel {
    /// Before the page is drawn. `true`: the movement has turned a page, and the new one must not scroll with the rest of it.
    pub fn begin(&mut self, now: f64, turns: &[f32]) -> bool {
        let pause = now - self.last;
        if turns.is_empty() {
            return self.movement == Movement::Turned && pause < QUIET;
        }
        let whole = turns.iter().all(|t| t.abs() >= 1.0 && t.fract() == 0.0);
        let again = self.movement == Movement::Turned && self.notches && whole && pause >= NOTCH_QUIET && now - self.turned >= NOTCH_REST;
        if pause >= QUIET || again {
            (self.movement, self.sum, self.notches) = (Movement::AtEnd, 0.0, true);
        }
        self.notches &= whole;
        self.last = now;
        self.movement == Movement::Turned
    }

    /// After the page was drawn: 1 to the next page, -1 to the one before, else 0. `held`: whether something else has the
    /// wheel in this direction.
    pub fn end(&mut self, now: f64, turns: &[f32], held: impl FnOnce(f32) -> bool) -> i32 {
        if turns.is_empty() || self.movement != Movement::AtEnd {
            return 0;
        }
        let turn: f32 = turns.iter().sum();
        if held(turn) {
            self.movement = Movement::Other;
            return 0;
        }
        self.sum += turn;
        if self.sum.abs() < ENOUGH {
            return 0;
        }
        (self.movement, self.turned) = (Movement::Turned, now);
        if self.sum < 0.0 { 1 } else { -1 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pages turned by these events, each at its time; `room`: how many of the first ones a list takes.
    fn run(events: &[(f64, f32)], room: usize) -> i32 {
        let mut w = Wheel::default();
        let mut sum = 0;
        for (i, (t, d)) in events.iter().enumerate() {
            w.begin(*t, &[*d]);
            sum += w.end(*t, &[*d], |_| i < room);
        }
        sum
    }

    #[test]
    fn a_touchpad_turns_one_page_however_long_it_runs_out() {
        let swipe = |from: f64| (0..90).map(move |i| (from + f64::from(i) * 0.012, -2.3 * 0.95f32.powi(i)));
        let one: Vec<_> = swipe(0.0).collect();
        assert_eq!(run(&one, 0), 1);
        // Slower and slower at the end.
        let tail = (1..8).map(|i| (one[89].0 + f64::from(i) * 0.09, -0.01));
        assert_eq!(run(&one.iter().copied().chain(tail).collect::<Vec<_>>(), 0), 1);
        assert_eq!(run(&one.iter().copied().chain(swipe(1.5)).collect::<Vec<_>>(), 0), 2, "a second one after a pause");
        assert_eq!(run(&[(0.0, -0.1), (0.01, -0.2)], 0), 0, "a touch is not enough");
        let up: Vec<_> = one.iter().map(|(t, d)| (*t, -d)).collect();
        assert_eq!(run(&up, 0), -1);
    }

    #[test]
    fn a_mouse_turns_one_page_with_a_notch_and_one_with_a_flick() {
        assert_eq!(run(&[(0.0, -1.0)], 0), 1);
        let flick: Vec<_> = (0..12).map(|i| (f64::from(i) * 0.05, -1.0)).collect();
        assert_eq!(run(&flick, 0), 1);
        assert_eq!(run(&[(0.0, -1.0), (0.4, -1.0), (0.8, 1.0)], 0), 1, "down, down, up");
    }

    #[test]
    fn a_movement_that_began_in_a_list_stays_there() {
        let long: Vec<_> = (0..30).map(|i| (f64::from(i) * 0.1, -1.0)).collect();
        assert_eq!(run(&long, 3), 0, "the end of the list came during it");
        let then: Vec<_> = long.iter().copied().chain([(3.3, -1.0)]).collect();
        assert_eq!(run(&then, 3), 1);
    }

    #[test]
    fn the_new_page_does_not_scroll_with_the_rest_of_the_movement() {
        let mut w = Wheel::default();
        assert!(!w.begin(0.0, &[-0.95]));
        assert_eq!(w.end(0.0, &[-0.95], |_| false), 1);
        assert!(w.begin(0.05, &[-0.5]) && w.begin(0.2, &[]) && !w.begin(0.3, &[]));
        assert!(!w.begin(0.5, &[-0.5]), "the next movement is the page's");
    }

    fn frame(ctx: &Context, t: &mut Turning, time: f64, page: Page, animate: bool) -> bool {
        let raw = egui::RawInput { time: Some(time), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            t.step(ui.ctx(), (Edition::Mods, page), 500.0, || animate);
            let (rect, clip, start) = t.draw(ui, Rect::from_min_max(egui::pos2(0.0, 100.0), egui::pos2(800.0, 600.0)), egui::Color32::BLACK);
            ui.painter().rect_filled(rect.shrink(10.0), 0.0, egui::Color32::WHITE);
            t.drawn(ui, clip, start);
        });
        out.textures_delta.clear();
        out.viewport_output.get(&egui::ViewportId::ROOT).is_some_and(|v| v.repaint_delay.is_zero())
    }

    #[test]
    fn the_new_page_comes_from_its_side_and_then_everything_rests() {
        let ctx = crate::theme::context();
        let mut t = Turning::default();
        let mut now = 0.0;
        let mut go = |t: &mut Turning, page, n: usize| {
            let mut one = |_| {
                now += 0.016;
                (frame(&ctx, t, now, page, true), t.offset)
            };
            (0..n).map(&mut one).collect::<Vec<_>>()
        };
        go(&mut t, Page::Play, 10);
        assert!(!t.moves());
        let way = go(&mut t, Page::Servers, 40);
        assert_eq!(way[0].1, 500.0, "from below, where nothing of it is seen yet");
        assert!(way.windows(2).all(|w| w[1].1 <= w[0].1));
        let n = way.iter().position(|w| w.1 == 0.0).unwrap();
        assert!((14..=23).contains(&n), "{n}");
        assert!(way[..n - 1].iter().all(|w| w.0) && !way[39].0 && !t.moves(), "drawn again only on the way");
        assert_eq!(go(&mut t, Page::Tracks, 1)[0].1, -500.0, "from above");
        let half = go(&mut t, Page::Tracks, 5)[4].1;
        let next = go(&mut t, Page::Graphics, 1)[0].1;
        assert_eq!(next, half + 500.0, "goes on from where it is");
        assert!(t.slide.as_ref().unwrap().old.len() <= 8);
    }

    #[test]
    fn without_animations_the_page_is_there_at_once() {
        let ctx = crate::theme::context();
        let mut t = Turning::default();
        for page in [Page::Play, Page::Mods, Page::Racing, Page::Audio] {
            frame(&ctx, &mut t, 0.0, page, false);
            assert!(!t.moves() && t.offset == 0.0 && t.shown() == 1.0);
        }
        frame(&ctx, &mut t, 0.1, Page::Racing, true);
        assert!(t.moves() && t.offset == 0.0 && t.shown() == 0.0, "a page of the settings stays in its place");
    }
}
