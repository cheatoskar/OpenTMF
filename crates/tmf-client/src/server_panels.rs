//! Panels of a server over the race (`tmf_mp::panel`, docs/SERVER-PANELS.md): stacked in two strips at the edges that the
//! race display leaves free, in its look. What comes here has been through `tmf_mp::panel::Board` and keeps its limits. An
//! addition; without a server that sends some nothing is drawn.

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tmf_menu::draw::{Quad, Rgba};
use tmf_menu::scene::{self, Assets};
use tmf_mp::panel::{self, Anchor, Area, Color, Icon, Item, Panel};
use winit::event::{ElementState, MouseButton, WindowEvent};

use crate::App;

/// Free of every part of the race display, in parts of the window: left, top, right, bottom. The display is stretched with
/// the window, so they hold for any shape of it (`the_strips_are_free`).
const LEFT: [f32; 4] = [0.0, 0.205, panel::MAX_WIDE, 0.745];
const RIGHT: [f32; 4] = [1.0 - panel::MAX_WIDE, 0.32, 1.0, 0.745];
const GAP: f32 = 0.008;
/// Height of a card at the top left: more than two of them push the left strip down.
const CARD: f32 = 0.0825;

/// Text size in a line of height 1.
const TEXT: f32 = 0.78;
/// A text is made so much narrower at most, then it loses its end.
const SQUEEZE: f32 = 1.3;
const GLASS: [f32; 4] = [0.13, 0.15, 0.18, 0.62];
const OWN: [f32; 4] = [1.0, 1.0, 1.0, 0.2];
const BAR: [f32; 4] = [0.0, 0.0, 0.0, 0.35];
const BUTTON: Color = Color([2, 6, 11, 12]);
const WHITE: [f32; 4] = [1.0; 4];

/// Between two clicks.
const PAUSE: Duration = Duration::from_millis(300);

const SIDE: usize = 64;

#[derive(Clone, Debug)]
pub struct View {
    pub panels: Arc<[Panel]>,
    /// Number of the own seat.
    pub me: u8,
    /// The button under the pointer.
    pub over: Option<(usize, usize)>,
    /// Where the left strip begins ([`left_top`]); `None`: the large chat lies over it.
    pub left: Option<f32>,
}

/// Under so many cards of the race display.
pub fn left_top(cards: usize) -> f32 {
    LEFT[1].max(cards as f32 * CARD + GAP)
}

impl PartialEq for View {
    fn eq(&self, o: &View) -> bool {
        Arc::ptr_eq(&self.panels, &o.panels) && (self.me, self.over, self.left) == (o.me, o.over, o.left)
    }
}

/// Where the panels stand, in parts of the window. What finds no room is left out.
fn place(panels: &[Panel], left_top: Option<f32>) -> Vec<(usize, [f32; 4])> {
    let mut out = Vec::new();
    for (strip, [first, middle, last]) in [(LEFT, [Anchor::LeftTop, Anchor::Left, Anchor::LeftBottom]), (RIGHT, [Anchor::RightTop, Anchor::Right, Anchor::RightBottom])] {
        let left = strip[0] == 0.0;
        let Some(start) = (if left { left_top } else { Some(strip[1]) }) else { continue };
        let (mut top, mut bottom) = (start, strip[3]);
        let mut put = |i: usize, y: f32| {
            let [w, h] = panels[i].size;
            let x = if left { 0.0 } else { 1.0 - w };
            out.push((i, [x, y, x + w, y + h]));
        };
        let at = |a: Anchor| panels.iter().enumerate().filter(move |(_, p)| p.at == a).map(|(i, p)| (i, p.size[1]));
        for (i, h) in at(first) {
            if top + h <= bottom {
                put(i, top);
                top += h + GAP;
            }
        }
        for (i, h) in at(last) {
            if top + h <= bottom {
                put(i, bottom - h);
                bottom -= h + GAP;
            }
        }
        let mut group = Vec::new();
        let mut high = 0.0;
        for (i, h) in at(middle) {
            if top + high + h <= bottom {
                group.push((i, high));
                high += h + GAP;
            }
        }
        let start = ((strip[1] + strip[3] - (high - GAP)) * 0.5).clamp(top, (bottom - (high - GAP)).max(top));
        group.into_iter().for_each(|(i, y)| put(i, start + y));
    }
    out
}

fn inside(r: [f32; 4], a: &Area) -> [f32; 4] {
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    [r[0] + a[0] * w, r[1] + a[1] * h, r[0] + (a[0] + a[2]) * w, r[1] + (a[1] + a[3]) * h]
}

/// The button at a point of the window (in parts of it), by its panel and its place there.
pub fn button_at(panels: &[Panel], left_top: Option<f32>, [x, y]: [f32; 2]) -> Option<(usize, usize)> {
    let hit = |r: [f32; 4]| x >= r[0] && x < r[2] && y >= r[1] && y < r[3];
    let (i, r) = place(panels, left_top).into_iter().find(|(_, r)| hit(*r))?;
    // What is drawn last lies on top.
    let k = panels[i].items.iter().rposition(|b| matches!(b, Item::Button { .. }) && hit(inside(r, b.area())))?;
    Some((i, k))
}

/// Adds the quarter of a disc for round corners and the symbols to the menu's textures: number of the first.
pub fn textures(all: &mut Vec<Rgba>) -> usize {
    all.push(mask(|x, y| x.hypot(y) < 1.0));
    all.extend(Icon::ALL.map(|i| mask(|x, y| symbol(i, x * 2.0 - 1.0, y * 2.0 - 1.0))));
    all.len() - 1 - Icon::ALL.len()
}

/// White where `is` holds for a point in 0..1, with soft edges.
fn mask(is: impl Fn(f32, f32) -> bool) -> Rgba {
    const SUB: usize = 4;
    let at = |p: usize, s: usize| (p as f32 + (s as f32 + 0.5) / SUB as f32) / SIDE as f32;
    let cover = |i: usize| (0..SUB * SUB).filter(|s| is(at(i % SIDE, s % SUB), at(i / SIDE, s / SUB))).count() * 255 / (SUB * SUB);
    let pixels = (0..SIDE * SIDE).flat_map(|i| [255, 255, 255, cover(i) as u8]).collect();
    Rgba { width: SIDE as u32, height: SIDE as u32, pixels }
}

/// Whether a point is part of the symbol; both axes from -1 to 1, y down.
fn symbol(i: Icon, x: f32, y: f32) -> bool {
    let within = |v: f32, r: Range<f32>| r.contains(&v);
    let r = x.hypot(y);
    // Distance to the line from a to b.
    let line = |a: [f32; 2], b: [f32; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let t = (((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - a[0] - t * dx).hypot(y - a[1] - t * dy)
    };
    match i {
        Icon::Clock => within(r, 0.66..0.86) || line([0.0, 0.0], [0.0, -0.45]) < 0.09 || line([0.0, 0.0], [0.33, 0.15]) < 0.09,
        Icon::Flag => line([-0.6, -0.8], [-0.6, 0.85]) < 0.08 || within(x, -0.55..0.75) && within(y, -0.8..0.15) && ((x + 0.55) / 0.325).floor() as i32 % 2 == ((y + 0.8) / 0.32).floor() as i32 % 2,
        Icon::Cup => {
            let bowl = within(y, -0.75..0.2) && x.abs() < 0.5 - ((y + 0.1).max(0.0) * 1.4);
            let ears = within((x.abs() - 0.5).hypot(y + 0.42), 0.18..0.31) && x.abs() > 0.48;
            bowl || ears || x.abs() < 0.09 && within(y, 0.1..0.6) || x.abs() < 0.4 && within(y, 0.58..0.78)
        }
        Icon::Star => {
            let part = std::f32::consts::TAU / 5.0;
            let a = (x.atan2(-y).rem_euclid(part) - part * 0.5).abs();
            // The edge runs from the outer point to the inner one.
            let (out, inner) = (0.9f32, 0.38f32);
            let (p, q) = ([out * (part * 0.5).cos(), out * (part * 0.5).sin()], [inner, 0.0]);
            let (u, v) = (r * a.cos(), r * a.sin());
            (p[0] - q[0]) * (v - q[1]) - (p[1] - q[1]) * (u - q[0]) > 0.0
        }
        Icon::Person => x.hypot(y + 0.42) < 0.36 || within(y, 0.05..0.8) && (x / 0.68).powi(2) + ((y - 0.8) / 0.75).powi(2) < 1.0,
        Icon::Next => [-0.45, 0.2].iter().any(|s| within(x, *s - 0.25..*s + 0.4) && y.abs() < (*s + 0.4 - x) * 1.05),
        Icon::Check => line([-0.6, 0.05], [-0.18, 0.5]) < 0.15 || line([-0.18, 0.5], [0.62, -0.5]) < 0.15,
        Icon::Cross => line([-0.55, -0.55], [0.55, 0.55]) < 0.15 || line([-0.55, 0.55], [0.55, -0.55]) < 0.15,
    }
}

fn plain(rect: [f32; 4], color: [f32; 4]) -> Quad {
    Quad::new(rect, [0.0; 4], color, None)
}

/// A box with round corners at the left and at the right end.
fn round([x0, y0, x1, y1]: [f32; 4], r: f32, (left, right): (bool, bool), color: [f32; 4], disc: usize, out: &mut Vec<Quad>) {
    let (a, b) = (if left { x0 + r } else { x0 }, if right { x1 - r } else { x1 });
    out.push(plain([a, y0, b, y1], color));
    for (on, side, outer, inner) in [(left, [x0, a], 1.0, 0.0), (right, [b, x1], 0.0, 1.0)] {
        if on {
            out.push(plain([side[0], y0 + r, side[1], y1 - r], color));
            out.push(Quad::new([side[0], y0, side[1], y0 + r], [outer, 1.0, inner, 0.0], color, Some(disc)));
            out.push(Quad::new([side[0], y1 - r, side[1], y1], [outer, 0.0, inner, 1.0], color, Some(disc)));
        }
    }
}

struct Pen<'a> {
    assets: &'a Assets,
    w: u32,
    h: u32,
}

impl Pen<'_> {
    /// The server's own words in the player's language.
    fn say<'t>(&'t self, text: &'t str) -> &'t str {
        if panel::WORDS.contains(&text) { self.assets.catalog.tr(text) } else { text }
    }

    fn width(&self, text: &str, size: f32) -> f32 {
        scene::coded_width_px(self.assets, self.w, self.h, self.say(text), size)
    }

    /// `h`: 0 left, 1 middle, 2 right in `rect`; narrower or shorter where it does not fit.
    fn text(&self, text: &str, [x0, y0, x1, y1]: [f32; 4], h: u32, color: [f32; 4], out: &mut Vec<Quad>) {
        let x = [x0, (x0 + x1) * 0.5, x1][h as usize];
        let size = (y1 - y0) * TEXT;
        let mut text = self.say(text).to_string();
        let most = (x1 - x0) * SQUEEZE;
        if self.width(&text, size) > most {
            // At most `panel::MAX_TEXT` rounds.
            while text.pop().is_some() && self.width(&format!("{text}..."), size) > most {}
            text += "...";
        }
        out.extend(scene::coded_quads(self.assets, self.w, self.h, &text, [x, (y0 + y1) * 0.5], size, scene::Align { h, v: 4 }, color, x1 - x0));
    }

    fn table(&self, r: [f32; 4], rows: &[Vec<String>], players: &[u8], me: u8, out: &mut Vec<Quad>) {
        let high = (r[3] - r[1]) / rows.len().max(1) as f32;
        let (size, room) = (high * TEXT, r[2] - r[0]);
        let gap = size * 0.5;
        // The last text of a row stands at the right end and has no column.
        let columns = rows.iter().map(|l| l.len().saturating_sub(1)).max().unwrap_or(0);
        let mut wide = vec![0f32; columns];
        let mut ends = 0f32;
        for l in rows.iter().filter(|l| l.len() > 1) {
            l[..l.len() - 1].iter().zip(&mut wide).for_each(|(t, w)| *w = w.max(self.width(t, size)));
            ends = ends.max(self.width(&l[l.len() - 1], size));
        }
        let mut over = wide.iter().sum::<f32>() + ends + gap * columns as f32 - room;
        // The widest gives way first, down to a third of the room.
        while over > 0.5 {
            let Some(w) = wide.iter_mut().chain([&mut ends]).max_by(|a, b| a.total_cmp(b)).filter(|w| **w > room / 3.0) else { break };
            let less = over.min(*w - room / 3.0);
            *w -= less;
            over -= less;
        }
        for (k, l) in rows.iter().enumerate() {
            let y = r[1] + k as f32 * high;
            if players.get(k).is_some_and(|p| *p == me) {
                out.push(plain([r[0] - gap * 0.4, y, r[2] + gap * 0.4, y + high], OWN));
            }
            if let [one] = &l[..] {
                self.text(one, [r[0], y, r[2], y + high], 0, WHITE, out);
                continue;
            }
            let mut x = r[0];
            for (t, w) in l[..l.len() - 1].iter().zip(&wide) {
                self.text(t, [x, y, x + w, y + high], 0, WHITE, out);
                x += w + gap;
            }
            if let Some(t) = l.last() {
                self.text(t, [r[2] - ends, y, r[2], y + high], 2, WHITE, out);
            }
        }
    }
}

/// In a window `w` x `h` pixels; `art`: from [`textures`].
pub fn quads(v: &View, art: usize, assets: &Assets, w: u32, h: u32) -> Vec<Quad> {
    let pen = Pen { assets, w, h };
    let (wide, tall) = (w as f32, h as f32);
    let mut out = Vec::new();
    for (i, r) in place(&v.panels, v.left) {
        let r = [r[0] * wide, r[1] * tall, r[2] * wide, r[3] * tall].map(f32::round);
        let (p, left, first) = (&v.panels[i], r[0] <= 0.0, out.len());
        if p.back {
            round(r, (0.016 * tall).min((r[3] - r[1]) * 0.5), (!left, left), GLASS, art, &mut out);
        }
        for (k, item) in p.items.iter().enumerate() {
            let a = inside(r, item.area());
            match item {
                Item::Box { color, .. } => out.push(plain(a, color.rgba())),
                Item::Text { text, align, color, .. } => pen.text(text, a, *align as u32, color.map_or(WHITE, Color::rgba), &mut out),
                Item::Bar { value, color, .. } => {
                    out.push(plain(a, BAR));
                    out.push(plain([a[0], a[1], a[0] + (a[2] - a[0]) * value, a[3]], color.map_or(WHITE, Color::rgba)));
                }
                Item::Icon { icon, color, .. } => {
                    let half = (a[2] - a[0]).min(a[3] - a[1]) * 0.5;
                    let (x, y) = ((a[0] + a[2]) * 0.5, (a[1] + a[3]) * 0.5);
                    out.push(Quad::new([x - half, y - half, x + half, y + half], [0.0, 0.0, 1.0, 1.0], color.map_or(WHITE, Color::rgba), Some(art + 1 + *icon as usize)));
                }
                Item::Table { rows, players, .. } => pen.table(a, rows, players, v.me, &mut out),
                Item::Button { text, color, .. } => {
                    let mut c = color.unwrap_or(BUTTON).rgba();
                    if v.over == Some((i, k)) {
                        c = [c[0] * 0.75 + 0.25, c[1] * 0.75 + 0.25, c[2] * 0.75 + 0.25, c[3].max(0.9)];
                    }
                    let r = (a[3] - a[1]) * 0.25;
                    round(a, r, (true, true), c, art, &mut out);
                    pen.text(text, [a[0] + r, a[1] + r * 0.4, a[2] - r, a[3] - r * 0.4], 1, WHITE, &mut out);
                }
            }
        }
        // Whatever a text does, it stays in its panel.
        out[first..].iter_mut().for_each(|q| q.clip = Some(r));
    }
    out
}

/// Clicks of the player on their way to the server.
#[derive(Debug, Default)]
pub struct Clicks {
    over: Option<(usize, usize)>,
    last: Option<Instant>,
}

impl Clicks {
    /// `false`: too soon after the one before.
    fn take(&mut self, now: Instant) -> bool {
        let ok = self.last.is_none_or(|t| now.saturating_duration_since(t) >= PAUSE);
        if ok {
            self.last = Some(now);
        }
        ok
    }
}

impl App {
    /// Once per frame, before the race display.
    pub(super) fn show_server_panels(&mut self) {
        let want = self.ui.settings.game.server_panels;
        let view = self.net.as_mut().and_then(|n| {
            n.watch(want);
            let panels = n.panels.clone();
            (want && !panels.is_empty()).then(|| View { panels, me: n.seat(), over: None, left: (!n.talk.is_large()).then_some(LEFT[1]) })
        });
        let Some(m) = self.menu.as_mut() else { return };
        if view.is_none() {
            self.clicks.over = None;
        }
        // Nothing lights up under a pointer that is not to be seen.
        let over = self.clicks.over.filter(|_| self.cursor_visible == Some(true));
        m.set_server_panels(view.map(|v| View { over: over.filter(|(i, k)| v.panels.get(*i).is_some_and(|p| matches!(p.items.get(*k), Some(Item::Button { .. })))), ..v }));
    }

    pub(super) fn toggle_server_panels(&mut self) {
        let g = &mut self.ui.settings.game;
        g.server_panels = !g.server_panels;
        self.save_settings();
    }

    /// The pointer over a panel; `true`: a button was clicked. Only while the pointer is there to be seen and belongs to
    /// nobody: not when it steers the view, is held in the window or a menu is open (the caller sees to that).
    pub(super) fn panel_event(&mut self, event: &WindowEvent) -> bool {
        let point = match event {
            WindowEvent::CursorMoved { position, .. } => [position.x as f32, position.y as f32],
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => self.menu_cursor,
            _ => return false,
        };
        let free = !self.grabbed && !self.sicht.captured;
        self.clicks.over = self.menu.as_ref().filter(|_| free).and_then(|m| m.panel_button_at(point));
        if !matches!(event, WindowEvent::MouseInput { .. }) || self.cursor_visible != Some(true) {
            return false;
        }
        let Some((i, k)) = self.clicks.over else { return false };
        if self.clicks.take(Instant::now())
            && let Some(n) = &self.net
        {
            n.press(i, k);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(at: Anchor, size: [f32; 2]) -> Panel {
        let json = format!(r#"[{{"id":"a","size":[{},{}],"items":[{{"kind":"button","area":[0.25,0.5,0.5,0.5],"text":"Go","action":7}}]}}]"#, size[0], size[1]);
        Panel { at, ..panel::parse(json.as_bytes()).unwrap().remove(0) }
    }

    fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
        a[0] < b[2] - 1e-4 && b[0] < a[2] - 1e-4 && a[1] < b[3] - 1e-4 && b[1] < a[3] - 1e-4
    }

    #[test]
    fn panels_stay_in_their_strips_and_off_each_other() {
        use Anchor::*;
        for h in [0.03, 0.1, 0.2, 0.3, 0.45] {
            for w in [0.05, panel::MAX_WIDE] {
                let all: Vec<Panel> = [LeftTop, Left, LeftBottom, RightTop, Right, RightBottom, LeftTop, Right, Left, RightBottom].map(|a| panel(a, [w, h])).into();
                let put = place(&all, Some(LEFT[1]));
                assert!(!put.is_empty());
                for (n, (i, r)) in put.iter().enumerate() {
                    let s = if all[*i].at <= LeftBottom { LEFT } else { RIGHT };
                    assert!(r[0] >= s[0] - 1e-4 && r[2] <= s[2] + 1e-4 && r[1] >= s[1] - 1e-4 && r[3] <= s[3] + 1e-4, "{r:?}");
                    assert!(put[..n].iter().all(|(_, o)| !overlap(*o, *r)), "{h} {r:?}");
                }
                assert!(place(&all, None).iter().all(|(_, r)| r[0] > 0.5), "the large chat has the left side");
            }
        }
    }

    #[test]
    fn only_the_button_is_clicked() {
        let all = [panel(Anchor::LeftTop, [0.2, 0.1]), panel(Anchor::RightTop, [0.2, 0.1])];
        let (x, y) = (0.1, LEFT[1] + 0.075);
        assert_eq!(button_at(&all, Some(LEFT[1]), [x, y]), Some((0, 0)));
        assert_eq!(button_at(&all, None, [x, y]), None, "not drawn");
        for miss in [[x, LEFT[1] + 0.02], [0.01, y], [0.5, y], [-1.0, -1.0], [f32::NAN, y]] {
            assert_eq!(button_at(&all, Some(LEFT[1]), miss), None);
        }
        assert_eq!(button_at(&all, Some(LEFT[1]), [0.9, RIGHT[1] + 0.075]), Some((1, 0)));
    }

    #[test]
    fn a_wild_finger_sends_few_clicks() {
        let (mut c, t) = (Clicks::default(), Instant::now());
        let sent = (0..100).filter(|i| c.take(t + Duration::from_millis(i * 10))).count();
        assert_eq!(sent, 4, "in a second");
    }

    #[test]
    fn every_symbol_is_something_and_leaves_its_edge_free() {
        let mut all = Vec::new();
        assert_eq!(textures(&mut all), 0);
        for (t, i) in all[1..].iter().zip(Icon::ALL) {
            let a = |x: usize, y: usize| t.pixels[(y * SIDE + x) * 4 + 3];
            let ink = (0..SIDE * SIDE).filter(|k| a(k % SIDE, k / SIDE) > 128).count();
            assert!((SIDE * SIDE / 12..SIDE * SIDE / 2).contains(&ink), "{i:?} {ink}");
            assert!((0..SIDE).all(|k| a(k, 0) == 0 && a(k, SIDE - 1) == 0 && a(0, k) == 0 && a(SIDE - 1, k) == 0), "{i:?}");
        }
    }

    fn menu_set(lang: &str) -> tmf_menu::set::MenuSet {
        let dir = tmf_paths::find_packs(None).expect("Packs folder");
        tmf_menu::set::MenuSet::load(&tmf_pak::PackSet::open(&dir).unwrap(), &tmf_paths::game_dir_of(&dir), lang).unwrap()
    }

    /// Everything the race display can show at once on a server, with more than usual of it. No score: stunts and
    /// platform tracks are not driven there.
    fn full_display(set: &tmf_menu::set::MenuSet, w: u32, h: u32, cards: usize) -> Vec<Quad> {
        use tmf_menu::screens::*;
        let row = |rank| RankRow { rank, name: "Somebody with 24 letters".into(), score: "+10:00.38".into() };
        let card = |active| PositionCard { name: "Somebody with 24 letters".into(), score: "0:48.69".into(), active, medal: None, icon: None };
        let chat = ChatHud { text: ["$z$s[$<Player 1$>] a line of the chat, and not a short one"; 5].join("\n"), open: false, entry: Some("one more".into()) };
        let mut s = race_hud(set).unwrap();
        s.set_race_hud(&RaceHudValues {
            time: "10:23.45".into(),
            speed: "999".into(),
            distance: Some("12345".into()),
            challenge_name: "A track with a long name".into(),
            author: "Its author".into(),
            checkpoint: Some(CheckpointHud { time: "10:31.27".into(), delta: Some(("+0:10.12".into(), true)), lap_time: Some("10:31.27".into()) }),
            laps: Some((12, 30)),
            best: Some("10:48.69".into()),
            previous: Some("10:49.02".into()),
            positions: (0..cards).map(|i| card(i == 1)).collect(),
            time_left: Some("59:59".into()),
            net: Some(NetHud { rank: Some((Some(31), 32)), rows: (1..=RANK_ROWS).map(row).collect(), chat: Some(chat), vote: Some("$0F0Somebody asks: Next challenge? [F1]Yes=1, [F2]No=0, {25s}".into()) }),
            ..Default::default()
        });
        let mut q = scene::draw_over_scene(&s.root, &set.assets, &s.runtime, w, h, &Default::default()).quads;
        let mut textures = set.textures.clone();
        let art = crate::modes::items::hud::textures(&mut textures);
        let item = ItemHud { picture: Some(0), size: 1.0, name: "Item".into(), key: "Q".into(), hint: Some("What it does.".into()), danger: None };
        q.extend(crate::modes::items::hud::quads(&item, art, &set.assets, w, h));
        q
    }

    const SHAPES: [(u32, u32); 5] = [(1920, 1080), (1024, 768), (1280, 1024), (2560, 1080), (1280, 800)];

    #[test]
    #[ignore = "needs the game's packs"]
    fn the_strips_are_free() {
        let set = menu_set("de");
        for ((w, h), cards) in SHAPES.into_iter().flat_map(|s| [(s, 0), (s, 2), (s, 4)]) {
            let mut hits = Vec::new();
            for q in full_display(&set, w, h, cards).iter().filter(|q| q.color[3] > 0.0) {
                let r = [q.rect[0] / w as f32, q.rect[1] / h as f32, q.rect[2] / w as f32, q.rect[3] / h as f32];
                for (name, s) in [("left", [LEFT[0], left_top(cards), LEFT[2], LEFT[3]]), ("right", RIGHT)] {
                    if overlap(r, s) {
                        hits.push(format!("{name} {:.3} {:.3} {:.3} {:.3}", r[0], r[1], r[2], r[3]));
                    }
                }
            }
            assert!(hits.is_empty(), "{w}x{h}, {cards} cards:\n{}", hits.join("\n"));
        }
    }

    fn sample() -> Vec<Panel> {
        let own = include_bytes!("../../opentmf-server/panels.example.json");
        let theirs = r#"[
            {"id":"track","at":"right_top","size":[0.19,0.1222],"items":[{"kind":"table","area":[0.04,0.0745,0.92,0.851],"rows":[["Track","A01-Race"],["Author time","0:24.50"],["Next track","A track with a rather long name 7"],["Author time","1:02.33"]]}]},
            {"id":"vote","at":"right_top","size":[0.19,0.0364],"back":false,"items":[{"kind":"button","area":[0,0,1,1],"text":"Vote for the next track","action":1}]},
            {"id":"live","at":"left_top","size":[0.19,0.156],"items":[{"kind":"icon","area":[0.03,0.0583,0.1,0.1667],"icon":"flag"},{"kind":"text","area":[0.15,0.0583,0.81,0.1667],"text":"Live ranking"},{"kind":"box","area":[0.04,0.2417,0.92,0.01],"color":"fff6"},{"kind":"table","area":[0.04,0.275,0.92,0.6667],"rows":[["1.","Ada","0:24.91"],["2.","$09fBlue $fffRacer","+0:00.12"],["3.","Somebody with 24 letters","+0:01.38"],["4.","Eve","+0:10.05"]],"players":[3,1,2,0]}]},
            {"id":"welcome","at":"left_bottom","size":[0.19,0.07],"items":[{"kind":"table","area":[0.04,0.13,0.92,0.74],"rows":[["$fc0Welcome to the club!"],["Be nice to each other."]]}]}]"#;
        let mut all = panel::parse(theirs.as_bytes()).unwrap();
        all.extend(panel::parse(own).unwrap());
        assert_eq!(panel::fit(&all), all.len());
        all
    }

    /// Set `TMF_SHOTS=<folder>` to look at them.
    #[test]
    #[ignore = "needs the game's packs"]
    fn all_kinds_are_drawn_inside_their_panels() {
        for lang in ["de", "en"] {
            let mut set = menu_set(lang);
            let art = textures(&mut set.textures);
            let view = View { panels: sample().into(), me: 1, over: None, left: Some(LEFT[1]) };
            for (w, h) in SHAPES {
                let q = quads(&view, art, &set.assets, w, h);
                assert!(q.len() > 100 && q.iter().all(|q| q.clip.is_some()));
                let over = quads(&View { over: Some((1, 0)), ..view.clone() }, art, &set.assets, w, h);
                assert_ne!(format!("{q:?}"), format!("{over:?}"), "the button under the pointer is lighter");
                if let Some(to) = std::env::var_os("TMF_SHOTS") {
                    for (name, with) in [("mit", true), ("ohne", false)] {
                        let mut all = if with { q.clone() } else { Vec::new() };
                        all.extend(full_display(&set, w, h, 2));
                        let mut textures = set.textures.clone();
                        crate::modes::items::hud::textures(&mut textures);
                        let list = tmf_menu::draw::DrawList { width: w, height: h, clear: [0.42, 0.5, 0.56, 1.0], textures, quads: all };
                        let img = tmf_menu::render::render(&tmf_menu::render::offscreen_gpu().unwrap(), &list).unwrap();
                        tmf_menu::render::save_png(&img, &std::path::Path::new(&to).join(format!("offscreen-{lang}-{w}x{h}-{name}.png"))).unwrap();
                    }
                }
            }
        }
    }
}
