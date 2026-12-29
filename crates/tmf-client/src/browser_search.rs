//! Search bar of the track and replay lists (`FramePlayChallenge2`, `FrameViewReplay2`), ported from TM Horizon's list
//! search over the original game (`src/host/game/browsersearch.cpp`, `browsersearch_core.h`, `browsersearch_draw.h`).
//! Matching and order are in [`tmf_library::search`]; this is the bar: its place in the list's orange title, its look
//! (Horizon draws it with ImGui; here the same shapes are rasterised into textures of the menu draw list), typing with
//! the pause before the list is filtered, and the order buttons.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tmf_library::search::{Order, Query};
use tmf_menu::draw::{Quad, Rgba};
use tmf_menu::model::Item;
use tmf_menu::scene::{self, Align, Assets, Runtime};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum List {
    Tracks,
    Replays,
}

impl List {
    pub fn of_frame(frame: &str) -> Option<List> {
        match frame {
            "FramePlayChallenge2" => Some(List::Tracks),
            "FrameViewReplay2" => Some(List::Replays),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ where the menu draws the list (browsersearch_core.h)

/// A rectangle in menu units (x0 < x1, y0 < y1; x is mirrored: +1 is the window's left edge).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MenuRect {
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

/// A rectangle in window pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PixRect {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl PixRect {
    pub fn w(&self) -> f32 {
        self.r - self.l
    }
    pub fn h(&self) -> f32 {
        self.b - self.t
    }
    fn contains(&self, p: [f32; 2]) -> bool {
        p[0] >= self.l && p[0] < self.r && p[1] >= self.t && p[1] < self.b
    }
}

/// A control's rectangle: its place plus its box (centre and half size, relative to the place).
pub fn control_rect(place: [f32; 2], bx: &[f32]) -> MenuRect {
    MenuRect { x0: place[0] + bx[0] - bx[3], x1: place[0] + bx[0] + bx[3], y0: place[1] + bx[1] - bx[4], y1: place[1] + bx[1] + bx[4] }
}

pub fn menu_to_pixels(m: &MenuRect, win_w: f32, win_h: f32) -> PixRect {
    PixRect {
        l: win_w * 0.5 * (1.0 - m.x1),
        r: win_w * 0.5 * (1.0 - m.x0),
        t: win_h * 0.5 * (1.0 - m.y1 / 0.75),
        b: win_h * 0.5 * (1.0 - m.y0 / 0.75),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BarInput {
    /// `FrameHeader` (its top edge) and `QuadBgNavBar` (its x range).
    pub header: MenuRect,
    pub nav_bar: MenuRect,
    /// Letters of the title's text, 0: not known (then `start_frac`).
    pub title_chars: usize,
    pub start_frac: f32,
    /// The title row's labels with a letter, to measure with the menu font (`None` result: the estimate is used).
    pub titles: Vec<TitleText>,
    /// Right edge of the longest title text in window pixels, measured (see [`TitleText::right_px`]).
    pub title_end: Option<f32>,
    /// The free round slot of the path row (the hidden `ButtonSelectAll`) for one order switch.
    pub slot: Option<MenuRect>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BarLayout {
    pub title: PixRect,
    pub field: PixRect,
    /// 2: by name and newest in the title; 1: one switch in the path row's slot.
    pub buttons: usize,
    pub btn_x: [f32; 2],
    pub btn_y: f32,
    /// Vertical and horizontal radius: the menu is stretched to the window, the round buttons too.
    pub btn_r: f32,
    pub btn_rx: f32,
}

const TITLE_LETTER: f32 = 0.44;
const TITLE_INDENT: f32 = 0.75;
const COUNT_ROOM: f32 = 2.4;

/// The bar in the list's orange title: the title row is as wide as the path row under it and 0.0625 high under the
/// top of `FrameHeader`; the field starts after the title's text and leaves room for the count. `None`: too small.
pub fn bar_layout(inp: &BarInput, win_w: f32, win_h: f32) -> Option<BarLayout> {
    let tm = MenuRect { x0: inp.nav_bar.x0, x1: inp.nav_bar.x1, y1: inp.header.y1, y0: inp.header.y1 - 0.0625 };
    let tp = menu_to_pixels(&tm, win_w, win_h);
    let t = PixRect { l: tp.l + tp.w() * 0.017, r: tp.r - tp.w() * 0.009, t: tp.t + tp.h() * 0.05, b: tp.b - tp.h() * 0.12 };
    if t.w() < 240.0 || t.h() < 14.0 || t.h() > t.w() {
        return None;
    }
    let mut l = BarLayout { title: t, ..BarLayout::default() };
    let h = t.h();
    let aspect = 0.75 * win_w / win_h;
    // Deviation from Horizon's browsersearch.cpp, which estimates the end as `TITLE_INDENT + TITLE_LETTER * letters`
    // title heights: the menu renderer's own text width is measured instead, so the field also fits at 1920x1080
    // and 2560x1440. The estimate stays as the fallback when no font is loaded.
    let text_end = if let Some(end) = inp.title_end {
        end
    } else if inp.title_chars > 0 { t.l + h * (TITLE_INDENT + TITLE_LETTER * inp.title_chars as f32) } else { t.l + t.w() * inp.start_frac };
    let (start, end) = (text_end + h * 0.3, t.r - h * COUNT_ROOM);
    l.field = PixRect { l: start, r: 0.0, t: t.t + h * 0.13, b: t.b - h * 0.13 };
    l.btn_y = (t.t + t.b) * 0.5;
    match inp.slot {
        Some(slot) => {
            let sp = menu_to_pixels(&slot, win_w, win_h);
            l.buttons = 1;
            l.btn_x[0] = (sp.l + sp.r) * 0.5;
            l.btn_y = (sp.t + sp.b) * 0.5;
            // the game's disk fills about 0.88 of its square
            l.btn_r = sp.h() * 0.5 * 0.88;
            l.btn_rx = sp.w() * 0.5 * 0.88;
            l.field.r = end;
        }
        None => {
            l.buttons = 2;
            l.btn_r = h * 0.42;
            l.btn_rx = l.btn_r * aspect;
            l.btn_x[1] = end - l.btn_rx;
            l.btn_x[0] = l.btn_x[1] - l.btn_rx * 2.0 - h * 0.2;
            l.field.r = l.btn_x[0] - l.btn_rx - h * 0.25;
        }
    }
    // not wider than half the title
    l.field.r = l.field.r.min(l.field.l + t.w() * 0.5);
    if inp.slot.is_none() {
        // the buttons right after the field
        let shift = (l.btn_x[0] - l.btn_rx - h * 0.25) - l.field.r;
        l.btn_x[0] -= shift;
        l.btn_x[1] -= shift;
    }
    (l.field.w() >= h * 3.5).then_some(l)
}

/// The bar's input from the list page: `FrameHeader`, `QuadBgNavBar`, the title label's letters and, for tracks, the
/// slot of the hidden `ButtonSelectAll` (browsersearch.cpp `placeBar`).
pub fn bar_input(root: &Item, runtime: &Runtime, assets: &Assets, list: List) -> Option<BarInput> {
    let rect = |id: &str| -> Option<MenuRect> {
        let it = root.find(id)?;
        let b = it.field("box").and_then(|v| v.as_floats())?;
        if b.len() < 5 || b[3] <= 0.0 || b[4] <= 0.0 || b[3] > 2.0 || b[4] > 2.0 {
            return None;
        }
        Some(control_rect([it.pos[0], it.pos[1]], &b[..]))
    };
    let header = rect("FrameHeader")?;
    let nav_bar = rect("QuadBgNavBar")?;
    let title_chars = root.find("FrameHeader").map_or(0, |h| title_letters(h, runtime, assets, 0));
    let slot = match list {
        List::Tracks => root.find("ButtonSelectAll").filter(|b| runtime.is_hidden(b, None, None)).and_then(|_| rect("ButtonSelectAll")),
        List::Replays => None,
    };
    let mut titles = Vec::new();
    if let Some(h) = root.find("FrameHeader") {
        title_texts(h, runtime, assets, 0, &mut titles);
    }
    Some(BarInput { header, nav_bar, title_chars, start_frac: if list == List::Tracks { 0.62 } else { 0.24 }, titles, title_end: None, slot })
}

/// A title label's text and how the menu draws it (`scene.rs` `draw_item`: anchor from the box and alignment, the
/// style's text size, bold from its normal state).
#[derive(Debug, Clone, PartialEq)]
pub struct TitleText {
    text: String,
    /// Menu x of the text's anchor.
    anchor_x: f32,
    halign: u32,
    size: tmf_menu::style::TextSize,
    bold: bool,
    font: Option<String>,
    max_width: Option<f32>,
}

impl TitleText {
    /// Right end of the drawn text in window pixels (menu x is mirrored: the text runs towards smaller x).
    pub fn right_px(&self, assets: &Assets, w: u32, h: u32) -> Option<f32> {
        let font = assets.font_or_main(self.font.as_deref())?;
        let vp = scene::Viewport::new(w, h);
        let (width, _) = scene::text_width(font, &self.text, self.size, self.bold, self.max_width);
        Some(vp.px(scene::text_start(self.halign, self.anchor_x, width) - width, 0.0)[0])
    }
}

/// The longest right edge of `titles` in window pixels.
pub fn measure_title_end(titles: &[TitleText], assets: &Assets, w: u32, h: u32) -> Option<f32> {
    titles.iter().filter_map(|t| t.right_px(assets, w, h)).reduce(f32::max)
}

fn title_texts(it: &Item, runtime: &Runtime, assets: &Assets, depth: usize, out: &mut Vec<TitleText>) {
    if depth > 2 || runtime.is_hidden(it, None, None) {
        return;
    }
    if it.class == tmf_menu::classes::CCONTROL_LABEL && let Some((c, half)) = scene::geometry(it) {
        let key = format!("/{}", it.id.as_deref().unwrap_or(""));
        let raw = runtime.texts.get(&key).cloned().or_else(|| it.field("label").and_then(|v| v.as_str()).map(str::to_string));
        let style = runtime.styles.get(&key).and_then(|n| assets.styles.get(n)).or_else(|| scene::style_of(assets, it));
        if let (Some(raw), Some(style)) = (raw, style) {
            let text = if runtime.is_literal(&key) { raw } else { assets.catalog.tr(&raw).to_string() };
            if text.chars().any(char::is_alphabetic) {
                let align = Align::of(it);
                out.push(TitleText {
                    anchor_x: scene::text_anchor(align, [it.pos[0], it.pos[1]], c, half)[0],
                    halign: align.h,
                    size: style.letters(),
                    bold: style.normal_text().is_some_and(|t| t.bold()),
                    font: style.font.clone(),
                    max_width: it.field("text_max_width").and_then(|v| v.as_f32()).filter(|w| *w > 0.0),
                    text,
                });
            }
        }
    }
    for c in &it.children {
        title_texts(c, runtime, assets, depth + 1, out);
    }
}

/// The longest text with a letter among the labels in the title row ("Replays", "Available challenges:").
fn title_letters(it: &Item, runtime: &Runtime, assets: &Assets, depth: usize) -> usize {
    if depth > 2 || runtime.is_hidden(it, None, None) {
        return 0;
    }
    let mut best = 0;
    if it.class == tmf_menu::classes::CCONTROL_LABEL {
        let key = format!("/{}", it.id.as_deref().unwrap_or(""));
        let raw = runtime.texts.get(&key).cloned().or_else(|| it.field("label").and_then(|v| v.as_str()).map(str::to_string));
        if let Some(raw) = raw {
            let text = if runtime.is_literal(&key) { raw } else { assets.catalog.tr(&raw).to_string() };
            if text.chars().any(char::is_alphabetic) {
                best = tmf_library::search::visible_letters(&text);
            }
        }
    }
    it.children.iter().map(|c| title_letters(c, runtime, assets, depth + 1)).fold(best, usize::max)
}

// ------------------------------------------------------------------ the look (browsersearch_draw.h)

type Col = [u8; 4];

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Col {
    [r, g, b, a]
}

/// Inside tests of ImGui's shapes in window pixels.
enum Shape {
    RoundRect { l: f32, t: f32, r: f32, b: f32, rad: f32 },
    RoundRectStroke { l: f32, t: f32, r: f32, b: f32, rad: f32, th: f32 },
    Ring { c: [f32; 2], radius: f32, th: f32 },
    Ellipse { c: [f32; 2], rx: f32, ry: f32 },
    EllipseStroke { c: [f32; 2], rx: f32, ry: f32, th: f32 },
    /// The part of an ellipse above the chord at `y`.
    EllipseCap { c: [f32; 2], rx: f32, ry: f32, y: f32 },
    Line { a: [f32; 2], b: [f32; 2], th: f32 },
    Triangle([[f32; 2]; 3]),
}

fn in_round_rect(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32, rad: f32) -> bool {
    if x < l || x > r || y < t || y > b {
        return false;
    }
    let rad = rad.min((r - l) * 0.5).min((b - t) * 0.5).max(0.0);
    let cx = x.clamp(l + rad, r - rad);
    let cy = y.clamp(t + rad, b - rad);
    (x - cx).powi(2) + (y - cy).powi(2) <= rad * rad
}

impl Shape {
    /// Bounds (l, t, r, b) in window pixels, with a pixel to spare.
    fn bounds(&self) -> [f32; 4] {
        let b = match *self {
            Shape::RoundRect { l, t, r, b, .. } => [l, t, r, b],
            Shape::RoundRectStroke { l, t, r, b, th, .. } => [l - th, t - th, r + th, b + th],
            Shape::Ring { c, radius, th } => [c[0] - radius - th, c[1] - radius - th, c[0] + radius + th, c[1] + radius + th],
            Shape::Ellipse { c, rx, ry } | Shape::EllipseCap { c, rx, ry, .. } => [c[0] - rx, c[1] - ry, c[0] + rx, c[1] + ry],
            Shape::EllipseStroke { c, rx, ry, th } => [c[0] - rx - th, c[1] - ry - th, c[0] + rx + th, c[1] + ry + th],
            Shape::Line { a, b, th } => [a[0].min(b[0]) - th, a[1].min(b[1]) - th, a[0].max(b[0]) + th + 1.0, a[1].max(b[1]) + th + 1.0],
            Shape::Triangle(p) => [p[0][0].min(p[1][0]).min(p[2][0]), p[0][1].min(p[1][1]).min(p[2][1]), p[0][0].max(p[1][0]).max(p[2][0]), p[0][1].max(p[1][1]).max(p[2][1])],
        };
        [b[0] - 1.0, b[1] - 1.0, b[2] + 1.0, b[3] + 1.0]
    }

    fn inside(&self, x: f32, y: f32) -> bool {
        match *self {
            Shape::RoundRect { l, t, r, b, rad } => in_round_rect(x, y, l, t, r, b, rad),
            Shape::RoundRectStroke { l, t, r, b, rad, th } => {
                // ImGui strokes the path half a pixel inside the rectangle.
                let (l, t, r, b) = (l + 0.5, t + 0.5, r - 0.5, b - 0.5);
                let rad = rad.min((r - l) * 0.5).min((b - t) * 0.5);
                let k = th * 0.5;
                in_round_rect(x, y, l - k, t - k, r + k, b + k, rad + k) && !in_round_rect(x, y, l + k, t + k, r - k, b - k, (rad - k).max(0.0))
            }
            Shape::Ring { c, radius, th } => ((x - c[0]).hypot(y - c[1]) - radius).abs() <= th * 0.5,
            Shape::Ellipse { c, rx, ry } => ((x - c[0]) / rx).powi(2) + ((y - c[1]) / ry).powi(2) <= 1.0,
            Shape::EllipseStroke { c, rx, ry, th } => {
                let (dx, dy) = (x - c[0], y - c[1]);
                let f = (dx / rx).powi(2) + (dy / ry).powi(2) - 1.0;
                let g = (2.0 * dx / (rx * rx)).hypot(2.0 * dy / (ry * ry)).max(1e-6);
                (f / g).abs() <= th * 0.5
            }
            Shape::EllipseCap { c, rx, ry, y: chord } => y < chord && ((x - c[0]) / rx).powi(2) + ((y - c[1]) / ry).powi(2) <= 1.0,
            Shape::Line { a, b, th } => {
                // ImGui's AddLine: the path half a pixel to the lower right, flat ends.
                let (a, b) = ([a[0] + 0.5, a[1] + 0.5], [b[0] + 0.5, b[1] + 0.5]);
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len = dx.hypot(dy).max(1e-6);
                let (ux, uy) = (dx / len, dy / len);
                let (px, py) = (x - a[0], y - a[1]);
                let along = px * ux + py * uy;
                let across = (px * uy - py * ux).abs();
                (0.0..=len).contains(&along) && across <= th * 0.5
            }
            Shape::Triangle(p) => {
                let s = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
                let (d0, d1, d2) = (s(p[0], p[1]), s(p[1], p[2]), s(p[2], p[0]));
                (d0 >= 0.0 && d1 >= 0.0 && d2 >= 0.0) || (d0 <= 0.0 && d1 <= 0.0 && d2 <= 0.0)
            }
        }
    }
}

/// How a shape is coloured: flat, or a vertical gradient between two rows with the colour's alpha kept
/// (`ShadeVertsLinearColorGradientKeepAlpha`).
#[derive(Clone, Copy)]
enum Paint {
    Flat(Col),
    Gradient { y0: f32, y1: f32, top: Col, bottom: Col, alpha: u8 },
}

impl Paint {
    fn at(&self, y: f32) -> [f32; 4] {
        let f = |c: Col| c.map(|v| f32::from(v) / 255.0);
        match *self {
            Paint::Flat(c) => f(c),
            Paint::Gradient { y0, y1, top, bottom, alpha } => {
                let k = ((y - y0) / (y1 - y0).max(1e-6)).clamp(0.0, 1.0);
                let (a, b) = (f(top), f(bottom));
                [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k, f32::from(alpha) / 255.0]
            }
        }
    }
}

/// A window of the bar rasterised: `rect` in window pixels (whole pixels), the shapes clipped to `clip` like ImGui's
/// window, 4x4 samples per pixel.
struct Canvas {
    x0: i32,
    y0: i32,
    w: usize,
    h: usize,
    clip: PixRect,
    /// Premultiplied colour.
    px: Vec<[f32; 4]>,
}

const SAMPLES: usize = 4;

impl Canvas {
    fn new(clip: PixRect) -> Canvas {
        let (x0, y0) = (clip.l.floor() as i32, clip.t.floor() as i32);
        let (x1, y1) = (clip.r.ceil() as i32, clip.b.ceil() as i32);
        let (w, h) = ((x1 - x0).max(1) as usize, (y1 - y0).max(1) as usize);
        Canvas { x0, y0, w, h, clip, px: vec![[0.0; 4]; w * h] }
    }

    fn fill(&mut self, shape: Shape, paint: Paint) {
        let n = (SAMPLES * SAMPLES) as f32;
        let b = shape.bounds();
        let span = |lo: f32, hi: f32, o: i32, len: usize| ((lo.floor() as i32 - o).clamp(0, len as i32) as usize, (hi.ceil() as i32 - o).clamp(0, len as i32) as usize);
        let (i0, i1) = span(b[0], b[2], self.x0, self.w);
        let (j0, j1) = span(b[1], b[3], self.y0, self.h);
        for j in j0..j1 {
            for i in i0..i1 {
                let (mut cov, mut col) = (0.0f32, [0.0f32; 4]);
                for sy in 0..SAMPLES {
                    let y = (self.y0 + j as i32) as f32 + (sy as f32 + 0.5) / SAMPLES as f32;
                    for sx in 0..SAMPLES {
                        let x = (self.x0 + i as i32) as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                        if self.clip.contains([x, y]) && shape.inside(x, y) {
                            let c = paint.at(y);
                            cov += 1.0;
                            for k in 0..3 {
                                col[k] += c[k] * c[3];
                            }
                            col[3] += c[3];
                        }
                    }
                }
                if cov == 0.0 {
                    continue;
                }
                let d = &mut self.px[j * self.w + i];
                let a = col[3] / n;
                for k in 0..3 {
                    d[k] = col[k] / n + d[k] * (1.0 - a);
                }
                d[3] = a + d[3] * (1.0 - a);
            }
        }
    }

    fn image(&self) -> Rgba {
        let mut pixels = Vec::with_capacity(self.w * self.h * 4);
        for p in &self.px {
            let a = p[3];
            let un = |v: f32| if a > 0.0 { (v / a).clamp(0.0, 1.0) } else { 0.0 };
            pixels.extend([un(p[0]), un(p[1]), un(p[2]), a.clamp(0.0, 1.0)].map(|v| (v * 255.0 + 0.5) as u8));
        }
        Rgba { width: self.w as u32, height: self.h as u32, pixels }
    }

    fn rect(&self) -> [f32; 4] {
        [self.x0 as f32, self.y0 as f32, (self.x0 + self.w as i32) as f32, (self.y0 + self.h as i32) as f32]
    }
}

const SOFT: Col = rgba(118, 150, 172, 255);
/// The path text's blue, the hint's grey (`ImGuiCol_Text`, `ImGuiCol_TextDisabled` of `drawField`).
const TEXT: Col = rgba(126, 196, 238, 255);
const TEXT_HINT: Col = rgba(112, 128, 140, 255);
const INK: Col = rgba(46, 46, 50, 255);
/// The game font's capitals are 22 of its 38 pixel line.
const CAPS_OF_LINE: f32 = 22.0 / 38.0;

/// The field like the game's path row (`drawField`): a dark rounded strip with a light lower lip on the orange, the
/// magnifier, the clear cross when there is text.
fn paint_field(cv: &mut Canvas, f: &PixRect, has_text: bool, clear_hover: bool) {
    let (h, rad) = (f.h(), f.h() * 0.5);
    cv.fill(Shape::RoundRect { l: f.l, t: f.t + 1.0, r: f.r, b: f.b + 1.5, rad }, Paint::Flat(rgba(255, 236, 200, 70)));
    let body = Paint::Gradient { y0: f.t, y1: f.b, top: rgba(18, 16, 15, 255), bottom: rgba(58, 52, 49, 255), alpha: 255 };
    cv.fill(Shape::RoundRect { l: f.l, t: f.t, r: f.r, b: f.b, rad }, body);
    cv.fill(Shape::RoundRectStroke { l: f.l, t: f.t, r: f.r, b: f.b, rad, th: 1.0 }, Paint::Flat(rgba(12, 10, 9, 230)));
    let mc = [f.l + rad * 0.98, f.t + h * 0.45];
    // AddCircle strokes at radius - 0.5
    cv.fill(Shape::Ring { c: mc, radius: h * 0.16 - 0.5, th: (h * 0.06).max(1.2) }, Paint::Flat(SOFT));
    cv.fill(Shape::Line { a: [mc[0] + h * 0.11, mc[1] + h * 0.11], b: [mc[0] + h * 0.26, mc[1] + h * 0.26], th: (h * 0.075).max(1.5) }, Paint::Flat(SOFT));
    if has_text {
        let xc = clear_centre(f);
        let col = if clear_hover { rgba(200, 230, 250, 255) } else { SOFT };
        let (k, th) = (rad * 0.26, (h * 0.07).max(1.5));
        cv.fill(Shape::Line { a: [xc[0] - k, xc[1] - k], b: [xc[0] + k, xc[1] + k], th }, Paint::Flat(col));
        cv.fill(Shape::Line { a: [xc[0] - k, xc[1] + k], b: [xc[0] + k, xc[1] - k], th }, Paint::Flat(col));
    }
}

fn clear_centre(f: &PixRect) -> [f32; 2] {
    [f.r - f.h() * 0.5 * 0.95, (f.t + f.b) * 0.5]
}

/// One round button like the game's (`roundButton`): silver with a vertical sheen, dark rim, the blue selection ring
/// when on; icon 0: A-Z (the letters are text, drawn afterwards), 1: a clock.
#[allow(clippy::too_many_arguments)]
fn paint_button(cv: &mut Canvas, c: [f32; 2], rx: f32, r: f32, on: bool, icon: u8, hover: bool, held: bool) {
    cv.fill(Shape::Ellipse { c: [c[0], c[1] + r * 0.08], rx: rx * 1.02, ry: r * 1.02 }, Paint::Flat(rgba(0, 0, 0, 120)));
    let (top, bottom) = if held { (rgba(190, 190, 192, 255), rgba(236, 236, 238, 255)) } else { (rgba(252, 252, 252, 255), rgba(150, 150, 154, 255)) };
    cv.fill(Shape::Ellipse { c, rx, ry: r }, Paint::Gradient { y0: c[1] - r, y1: c[1] + r, top, bottom, alpha: 255 });
    // the glossy top: the arc from 1.08 pi to 1.92 pi closed by its chord
    let (gc, gry) = ([c[0], c[1] + r * 0.1], r * 0.86);
    let chord = gc[1] + (std::f32::consts::PI * 1.08).sin() * gry;
    let gloss = Paint::Gradient { y0: c[1] - r * 0.92, y1: c[1], top: rgba(255, 255, 255, 255), bottom: rgba(225, 225, 228, 255), alpha: if hover { 150 } else { 110 } };
    cv.fill(Shape::EllipseCap { c: gc, rx: rx * 0.86, ry: gry, y: chord }, gloss);
    cv.fill(Shape::EllipseStroke { c, rx, ry: r, th: (r * 0.07).max(1.0) }, Paint::Flat(rgba(38, 38, 40, 255)));
    if on {
        cv.fill(Shape::EllipseStroke { c, rx: rx + r * 0.06, ry: r * 1.06, th: (r * 0.14).max(2.0) }, Paint::Flat(rgba(36, 146, 255, 255)));
    }
    let lw = (r * 0.11).max(1.5);
    if icon == 0 {
        let ax = c[0] + r * 0.4;
        cv.fill(Shape::Line { a: [ax, c[1] - r * 0.55], b: [ax, c[1] + r * 0.3], th: lw }, Paint::Flat(INK));
        cv.fill(Shape::Triangle([[ax - r * 0.22, c[1] + r * 0.26], [ax + r * 0.22, c[1] + r * 0.26], [ax, c[1] + r * 0.6]]), Paint::Flat(INK));
    } else {
        cv.fill(Shape::Ring { c, radius: r * 0.52 - 0.5, th: lw }, Paint::Flat(INK));
        cv.fill(Shape::Line { a: c, b: [c[0], c[1] - r * 0.34], th: lw }, Paint::Flat(INK));
        cv.fill(Shape::Line { a: c, b: [c[0] + r * 0.26, c[1] + r * 0.08], th: lw }, Paint::Flat(INK));
    }
}

/// Text size in pixels for letters whose capitals are `cap` pixels high (the menu font's capitals are rows 2..24 of
/// its 32 row cell, see `FontMetrics`).
fn size_for_caps(assets: &Assets, cap: f32) -> f32 {
    let cell = assets.font.as_ref().map_or(1536.0 / 1674.0, |f| f.metrics.cell_scale);
    cap * 32.0 / 22.0 / cell
}

fn color(c: Col) -> [f32; 4] {
    c.map(|v| f32::from(v) / 255.0)
}

// ------------------------------------------------------------------ the state

/// The search and order of one list. The search stays for the whole start, the order is kept on disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListSearch {
    pub query: Query,
    pub order: Order,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Field,
    Clear,
    Order(usize),
}

/// What a pointer event did to the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerResult {
    /// Not the bar's: the menu gets it.
    Pass,
    /// Taken by the bar.
    Taken,
}

pub struct Bar {
    pub tracks: ListSearch,
    pub replays: ListSearch,
    /// The list on screen (`None`: no list page).
    list: Option<List>,
    /// The field's text (what was typed).
    text: String,
    pending: Option<Instant>,
    apply_now: bool,
    focused: bool,
    caret_since: Instant,
    caret_on: bool,
    hover: Option<Part>,
    held: Option<Part>,
    /// Layout of the last drawn frame (pointer tests).
    layout: Option<BarLayout>,
    textures: HashMap<String, usize>,
    order_file: Option<PathBuf>,
}

/// The pause after typing before the list is filtered.
const TYPING_PAUSE: Duration = Duration::from_millis(350);
/// Room for the text (the ImGui buffer is 256 bytes with its end).
const MAX_TEXT: usize = 255;
/// ImGui's caret blink: on for 0.8 s of every 1.2 s, steady for 0.3 s after an edit.
const BLINK: f32 = 1.2;
const BLINK_ON: f32 = 0.8;
const BLINK_HOLD: f32 = 0.3;

impl Bar {
    /// `order_file`: where the order of both lists is kept (`None`: not kept).
    pub fn new(order_file: Option<PathBuf>) -> Bar {
        let mut b = Bar {
            tracks: ListSearch::default(),
            replays: ListSearch::default(),
            list: None,
            text: String::new(),
            pending: None,
            apply_now: false,
            focused: false,
            caret_since: Instant::now(),
            caret_on: true,
            hover: None,
            held: None,
            layout: None,
            textures: HashMap::new(),
            order_file,
        };
        if let Some(s) = b.order_file.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
            for line in s.lines() {
                match line.split_once('=') {
                    Some(("tracks", v)) => b.tracks.order = Order::from_setting(v.trim().parse().unwrap_or(0)),
                    Some(("replays", v)) => b.replays.order = Order::from_setting(v.trim().parse().unwrap_or(0)),
                    _ => {}
                }
            }
        }
        b
    }

    pub fn search(&self, list: List) -> &ListSearch {
        match list {
            List::Tracks => &self.tracks,
            List::Replays => &self.replays,
        }
    }

    fn search_mut(&mut self, list: List) -> &mut ListSearch {
        match list {
            List::Tracks => &mut self.tracks,
            List::Replays => &mut self.replays,
        }
    }

    /// The page shown changed: a list page shows its own search in the field.
    pub fn enter(&mut self, list: Option<List>) {
        if list == self.list {
            return;
        }
        if let Some(old) = self.list {
            self.flush(old);
        }
        self.list = list;
        self.focused = false;
        self.hover = None;
        self.held = None;
        self.layout = None;
        self.text = list.map_or(String::new(), |l| self.search(l).query.text.clone());
    }

    /// A pending search of `list` applies now (leaving the page).
    fn flush(&mut self, list: List) {
        if self.pending.take().is_some() {
            let q = Query::parse(&self.text);
            self.search_mut(list).query = q;
        }
        self.apply_now = false;
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    /// '/' on a list page: the cursor goes into the field. `false` without a bar.
    pub fn focus(&mut self) -> bool {
        if self.list.is_none() || self.layout.is_none() {
            return false;
        }
        self.set_focus(true);
        true
    }

    fn set_focus(&mut self, on: bool) {
        self.focused = on;
        self.caret_since = Instant::now();
        self.caret_on = true;
    }

    fn edited(&mut self) {
        self.pending = Some(Instant::now());
        self.caret_since = Instant::now();
        self.caret_on = true;
    }

    pub fn type_text(&mut self, text: &str) {
        let mut changed = false;
        for c in text.chars().filter(|c| !c.is_control()) {
            if self.text.len() + c.len_utf8() <= MAX_TEXT {
                self.text.push(c);
                changed = true;
            }
        }
        if changed {
            self.edited();
        }
    }

    pub fn backspace(&mut self) {
        if self.text.pop().is_some() {
            self.edited();
        }
    }

    /// Enter: the search applies at once and the field lets the cursor go.
    pub fn enter_key(&mut self) {
        self.pending = Some(Instant::now());
        self.apply_now = true;
        self.set_focus(false);
    }

    /// Esc: clears a text, else lets the cursor go (`ImGuiInputTextFlags_EscapeClearsAll`).
    pub fn escape_key(&mut self) {
        if self.text.is_empty() {
            self.set_focus(false);
        } else {
            self.text.clear();
            self.edited();
        }
    }

    /// The search to apply now (the pause after typing is over, or Enter/the cross): the list whose search changed.
    pub fn due(&mut self) -> Option<List> {
        let list = self.list?;
        let at = self.pending?;
        if !self.apply_now && at.elapsed() < TYPING_PAUSE {
            return None;
        }
        self.pending = None;
        self.apply_now = false;
        let q = Query::parse(&self.text);
        let s = self.search_mut(list);
        if q.text == s.query.text {
            return None;
        }
        s.query = q;
        Some(list)
    }

    /// The caret's blink changed: the bar must be drawn again.
    pub fn blink(&mut self) -> bool {
        if !self.focused || self.layout.is_none() {
            return false;
        }
        let t = self.caret_since.elapsed().as_secs_f32() - BLINK_HOLD;
        let on = t <= 0.0 || t % BLINK <= BLINK_ON;
        std::mem::replace(&mut self.caret_on, on) != on
    }

    fn set_order(&mut self, list: List, order: Order) -> bool {
        if self.search(list).order == order {
            return false;
        }
        self.search_mut(list).order = order;
        if let Some(p) = &self.order_file {
            let s = format!("tracks={}\nreplays={}\n", self.tracks.order.setting(), self.replays.order.setting());
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Err(e) = std::fs::write(p, s) {
                eprintln!("List order not saved: {e}");
            }
        }
        true
    }

    fn part_at(&self, p: [f32; 2]) -> Option<Part> {
        let l = self.layout?;
        let f = l.field;
        let rad = f.h() * 0.5;
        if !self.text.is_empty() {
            let xc = clear_centre(&f);
            if (PixRect { l: xc[0] - rad * 0.6, t: xc[1] - rad * 0.6, r: xc[0] + rad * 0.6, b: xc[1] + rad * 0.6 }).contains(p) {
                return Some(Part::Clear);
            }
        }
        let (tl, tr) = text_span(&f, !self.text.is_empty());
        if (PixRect { l: tl, t: f.t, r: tr, b: f.b }).contains(p) {
            return Some(Part::Field);
        }
        (0..l.buttons).find(|&k| (PixRect { l: l.btn_x[k] - l.btn_rx, t: l.btn_y - l.btn_r, r: l.btn_x[k] + l.btn_rx, b: l.btn_y + l.btn_r }).contains(p)).map(Part::Order)
    }

    /// The bar's windows: pointer events in them are not the menu's.
    fn over_windows(&self, p: [f32; 2]) -> bool {
        let Some(l) = self.layout else { return false };
        windows(&l).iter().any(|w| w.contains(p))
    }

    /// Pointer input. `moved`/`down`/`up` as the menu gets them; returns whether the bar took it and, for a click on
    /// an order button, the list whose order changed (it must be built again).
    pub fn pointer(&mut self, p: [f32; 2], down: bool, up: bool) -> (PointerResult, Option<List>, bool) {
        let Some(list) = self.list.filter(|_| self.layout.is_some()) else { return (PointerResult::Pass, None, false) };
        let part = self.part_at(p);
        let mut redraw = false;
        if part != self.hover {
            self.hover = part;
            redraw = true;
        }
        let mut changed = None;
        if down {
            // ImGui: a press anywhere else takes the cursor out of the field.
            let focus = part == Some(Part::Field);
            if focus != self.focused {
                self.set_focus(focus);
                redraw = true;
            }
            if matches!(part, Some(Part::Clear | Part::Order(_))) {
                self.held = part;
                redraw = true;
            }
        }
        if up && let Some(h) = self.held.take() {
            redraw = true;
            if Some(h) == part {
                match h {
                    Part::Clear => {
                        self.text.clear();
                        self.pending = Some(Instant::now());
                        self.apply_now = true;
                    }
                    Part::Order(k) => {
                        let l = self.layout.unwrap_or_default();
                        let now = self.search(list).order;
                        // two buttons: by name, newest; one switch: the other order
                        let want = if l.buttons == 2 { if k == 0 { Order::Name } else { Order::Newest } } else if now == Order::Newest { Order::Name } else { Order::Newest };
                        if self.set_order(list, want) {
                            changed = Some(list);
                        }
                    }
                    Part::Field => {}
                }
            }
        }
        let taken = if self.over_windows(p) || part.is_some() { PointerResult::Taken } else { PointerResult::Pass };
        (taken, changed, redraw)
    }

    /// Quads of the bar over the list page (`None`: no bar on this page). Textures of the shapes are added to
    /// `textures` once per look.
    pub fn quads(&mut self, mut inp: Option<BarInput>, assets: &Assets, textures: &mut Vec<Rgba>, w: u32, h: u32) -> Vec<Quad> {
        if let Some(i) = inp.as_mut() {
            i.title_end = measure_title_end(&i.titles, assets, w, h);
        }
        let (Some(list), Some(inp)) = (self.list, inp) else {
            self.layout = None;
            return Vec::new();
        };
        let Some(l) = bar_layout(&inp, w as f32, h as f32) else {
            self.layout = None;
            return Vec::new();
        };
        self.layout = Some(l);
        let newest = self.search(list).order == Order::Newest;
        let has_text = !self.text.is_empty();
        let f = l.field;
        let mut out = Vec::new();
        let [field_win, slot_win] = windows(&l);
        let hov = |p: Part| self.hover == Some(p);
        let held = |p: Part| self.held == Some(p) && self.hover == Some(p);
        // the field's window (with the two buttons when they are in the title)
        let held_part = self.held.filter(|p| held(*p)).map_or(9, part_index);
        let key = format!("f{:?}{has_text}{}{}{}{held_part}{newest}", (field_win.l, field_win.t, field_win.r, field_win.b, f.l, f.r), hov(Part::Clear), hov(Part::Order(0)), hov(Part::Order(1)));
        let tex = match self.textures.get(&key) {
            Some(t) => *t,
            None => {
                let mut cv = Canvas::new(field_win);
                paint_field(&mut cv, &f, has_text, hov(Part::Clear));
                if l.buttons == 2 {
                    for k in 0..2 {
                        let on = (k == 1) == newest;
                        paint_button(&mut cv, [l.btn_x[k], l.btn_y], l.btn_rx, l.btn_r, on, k as u8, hov(Part::Order(k)), held(Part::Order(k)));
                    }
                }
                textures.push(cv.image());
                let t = textures.len() - 1;
                self.textures.insert(key.clone(), t);
                t
            }
        };
        out.push(Quad::new(Canvas::new(field_win).rect(), [0.0, 0.0, 1.0, 1.0], [1.0; 4], Some(tex)));
        out.extend(self.field_text(assets, &f, w, h));
        if l.buttons == 2 {
            out.extend(az_letters(assets, [l.btn_x[0], l.btn_y], l.btn_r, w, h));
        } else {
            let key = format!("s{:?}{newest}{}{}", (slot_win.l, slot_win.t, slot_win.r, slot_win.b), hov(Part::Order(0)), held(Part::Order(0)));
            let tex = match self.textures.get(&key) {
                Some(t) => *t,
                None => {
                    let mut cv = Canvas::new(slot_win);
                    // one switch: shows the order in use, a click takes the other one
                    paint_button(&mut cv, [l.btn_x[0], l.btn_y], l.btn_rx, l.btn_r, false, u8::from(newest), hov(Part::Order(0)), held(Part::Order(0)));
                    textures.push(cv.image());
                    let t = textures.len() - 1;
                    self.textures.insert(key, t);
                    t
                }
            };
            out.push(Quad::new(Canvas::new(slot_win).rect(), [0.0, 0.0, 1.0, 1.0], [1.0; 4], Some(tex)));
            if !newest {
                out.extend(az_letters(assets, [l.btn_x[0], l.btn_y], l.btn_r, w, h));
            }
        }
        out
    }

    /// The field's text (or the hint "Search") in the menu font, its line as high as the field with the capitals
    /// centred, and the caret while it has the cursor. Text wider than the field scrolls so its end stays in view.
    fn field_text(&self, assets: &Assets, f: &PixRect, w: u32, h: u32) -> Vec<Quad> {
        let has_text = !self.text.is_empty();
        let (tl, tr) = text_span(f, has_text);
        let size = size_for_caps(assets, f.h() * CAPS_OF_LINE);
        let cy = (f.t + f.b) * 0.5;
        let (text, col) = if has_text { (self.text.as_str(), TEXT) } else { ("Search", TEXT_HINT) };
        let width = scene::text_width_px(assets, w, h, text, size);
        let scroll = if has_text { (width - (tr - tl - 1.0)).max(0.0) } else { 0.0 };
        let mut q = scene::text_quads(assets, w, h, text, [tl - scroll, cy], size, Align { h: 0, v: 4 }, color(col));
        if self.focused && self.caret_on {
            let x = (tl - scroll + if has_text { width } else { 0.0 }).floor();
            q.push(Quad::new([x, f.t + 0.5, x + 1.0, f.b - 1.5], [0.0; 4], color(TEXT), None));
        }
        for quad in &mut q {
            quad.clip = Some([tl, f.t, tr, f.b]);
        }
        q
    }

    /// The list whose page shows the bar now.
    pub fn list(&self) -> Option<List> {
        self.list
    }

    /// Whether the bar was drawn on the last frame.
    pub fn shown(&self) -> bool {
        self.layout.is_some()
    }
}

fn part_index(p: Part) -> usize {
    match p {
        Part::Field => 0,
        Part::Clear => 1,
        Part::Order(k) => 2 + k,
    }
}

/// The input text's span in the field: after the magnifier, before the cross.
fn text_span(f: &PixRect, has_text: bool) -> (f32, f32) {
    let rad = f.h() * 0.5;
    (f.l + rad * 2.0, f.r - if has_text { rad * 1.6 } else { rad * 0.7 })
}

/// Horizon's two ImGui windows: the field (with the buttons in the title) and the switch in the path row's slot.
fn windows(l: &BarLayout) -> [PixRect; 2] {
    let f = l.field;
    let right = if l.buttons == 2 { l.btn_x[1] + l.btn_rx * 1.15 } else { f.r + 2.0 };
    let field = PixRect { l: f.l - 2.0, t: l.title.t, r: right, b: l.title.b };
    let slot = if l.buttons == 1 {
        let (r, rx) = (l.btn_r, l.btn_rx);
        let pad = r * 0.2;
        PixRect { l: l.btn_x[0] - rx - pad, t: l.btn_y - r - pad, r: l.btn_x[0] + rx + pad, b: l.btn_y + r + pad }
    } else {
        PixRect::default()
    };
    [field, slot]
}

/// "A" over "Z" of the by-name icon, in the menu font with capitals half the button's radius high.
fn az_letters(assets: &Assets, c: [f32; 2], r: f32, w: u32, h: u32) -> Vec<Quad> {
    let size = size_for_caps(assets, r * 0.5);
    let mut q = scene::text_quads(assets, w, h, "A", [c[0] - r * 0.24, c[1] - r * 0.3], size, Align { h: 1, v: 4 }, color(INK));
    q.extend(scene::text_quads(assets, w, h, "Z", [c[0] - r * 0.24, c[1] + r * 0.34], size, Align { h: 1, v: 4 }, color(INK)));
    q
}

#[cfg(test)]
mod tests {
    use super::*;

    // The numbers of Horizon's layout log (2560x1369 window), tests/unit_tests.cpp testBarGeometry; the boxes are the
    // ones our menu data holds for the two frames.
    #[test]
    fn bar_geometry() {
        let nav_box = [-0.390625, -0.03125, 0.25, 0.390625, 0.03125, 0.0];
        let head_box = [-0.453125, -0.03125, -0.01, 0.453125, 0.03125, 0.0];
        let (nav, head) = (control_rect([0.359375, 0.609375], &nav_box), control_rect([0.359375, 0.6875], &head_box));
        assert!(nav.x0 < nav.x1 && nav.y0 < nav.y1 && (nav.x1 - 0.359375).abs() < 1e-4 && (nav.y0 - 0.546875).abs() < 1e-4);
        let (np, hp) = (menu_to_pixels(&nav, 2560.0, 1369.0), menu_to_pixels(&head, 2560.0, 1369.0));
        assert!((np.l - 820.0).abs() < 1.0 && (np.r - 1820.0).abs() < 1.0);
        assert!((hp.t - 57.0).abs() < 1.0 && (hp.b - 114.0).abs() < 1.0);
        let corner = MenuRect { x0: 1.0, x1: 1.0, y0: 0.75, y1: 0.75 };
        let cp = menu_to_pixels(&corner, 2560.0, 1369.0);
        assert!(cp.l.abs() < 0.01 && cp.t.abs() < 0.01);
        // replays: "Replays" ends at 1017 px, the count starts at 1782 px
        let mut inp = BarInput { header: head, nav_bar: nav, title_chars: 7, start_frac: 0.24, titles: Vec::new(), title_end: None, slot: None };
        let l = bar_layout(&inp, 2560.0, 1369.0).unwrap();
        assert_eq!(l.buttons, 2);
        assert!(l.title.l > np.l && l.title.r < np.r && l.title.t >= hp.t && l.title.b <= hp.b);
        assert!(l.field.l > 1017.0 && l.field.r < l.btn_x[0] - l.btn_rx);
        assert!(l.btn_x[1] + l.btn_rx < 1782.0 - 20.0 && l.btn_rx > l.btn_r * 1.3);
        assert!(l.field.t > l.title.t && l.field.b < l.title.b && l.btn_r * 2.0 < l.title.h());
        assert!(l.field.w() <= l.title.w() * 0.5 + 0.5);
        let s = bar_layout(&inp, 1280.0, 720.0).unwrap();
        assert!((s.field.w() - l.field.w() * 0.5).abs() < 1.0);
        assert!(bar_layout(&inp, 320.0, 200.0).is_none());
        inp.title_chars = 0;
        let n = bar_layout(&inp, 2560.0, 1369.0).unwrap();
        assert!((n.field.l - (n.title.l + n.title.w() * 0.24 + n.title.h() * 0.3)).abs() < 0.5);

        // tracks: "Verfügbare Challenges:" ends at about 1287 px, "151" starts at about 1577 px; the switch in the
        // slot of Select all (-0.140625, 0.578125)
        let t_nav = [-0.328125, -0.03125, 0.25, 0.328125, 0.03125, 0.0];
        let t_head = [-0.234375, -0.015625, -0.01, 0.234375, 0.015625, 0.0];
        let slot_box = [0.0, 0.0, 0.0, 0.03125, 0.03125, 0.0];
        let mut t = BarInput {
            nav_bar: control_rect([0.359375, 0.609375], &t_nav),
            header: control_rect([0.359375, 0.6875], &t_head),
            title_chars: 22,
            start_frac: 0.62,
            titles: Vec::new(),
            title_end: None,
            slot: Some(control_rect([-0.140625, 0.578125], &slot_box)),
        };
        let tl = bar_layout(&t, 2560.0, 1369.0).unwrap();
        assert_eq!(tl.buttons, 1);
        assert!(tl.field.l > 1287.0 + 10.0 && tl.field.r < 1577.0 - 10.0 && tl.field.w() >= tl.title.h() * 3.5);
        assert!((tl.title.t - l.title.t).abs() < 0.5 && (tl.title.b - l.title.b).abs() < 0.5);
        assert!((tl.btn_x[0] - 1460.0).abs() < 1.0 && (tl.btn_y - 157.0).abs() < 1.0 && (tl.btn_r - 25.1).abs() < 0.5 && (tl.btn_rx - 35.2).abs() < 0.5);
        t.title_chars = 30;
        assert!(bar_layout(&t, 2560.0, 1369.0).is_none());
    }

    // With the title's end measured (about 0.5 of the window width for "Verfügbare Challenges:" in the screenshots at
    // 1920x1080 and 2346x1320) the track list has its bar at the common sizes; the estimate alone did not fit there.
    #[test]
    fn track_bar_fits_common_sizes() {
        let t_nav = [-0.328125, -0.03125, 0.25, 0.328125, 0.03125, 0.0];
        let t_head = [-0.234375, -0.015625, -0.01, 0.234375, 0.015625, 0.0];
        let slot_box = [0.0, 0.0, 0.0, 0.03125, 0.03125, 0.0];
        for (w, h) in [(1920.0f32, 1080.0f32), (2560.0, 1440.0)] {
            let mut t = BarInput {
                nav_bar: control_rect([0.359375, 0.609375], &t_nav),
                header: control_rect([0.359375, 0.6875], &t_head),
                title_chars: 22,
                start_frac: 0.62,
                titles: Vec::new(),
                title_end: None,
                slot: Some(control_rect([-0.140625, 0.578125], &slot_box)),
            };
            assert!(bar_layout(&t, w, h).is_none(), "the estimate does not fit at {w}x{h}");
            t.title_end = Some(w * 0.5);
            let l = bar_layout(&t, w, h).unwrap_or_else(|| panic!("no bar at {w}x{h}"));
            assert!(l.field.l > w * 0.5 && l.field.w() >= l.title.h() * 3.5);
        }
    }

    fn bar() -> Bar {
        let mut b = Bar::new(None);
        b.enter(Some(List::Replays));
        b.layout = Some(BarLayout::default());
        b
    }

    #[test]
    fn typing_waits_for_the_pause() {
        let mut b = bar();
        assert!(b.focus() && b.focused());
        b.type_text("a01 ");
        b.type_text("Rac\u{7}e");
        assert_eq!(b.text, "a01 Race");
        assert_eq!(b.due(), None);
        b.pending = Some(Instant::now() - TYPING_PAUSE);
        assert_eq!(b.due(), Some(List::Replays));
        assert_eq!(b.replays.query.words, ["a01", "race"]);
        assert!(b.tracks.query.is_empty());
        // the same search again changes nothing
        b.enter_key();
        assert_eq!(b.due(), None);
        assert!(!b.focused());
    }

    #[test]
    fn escape_clears_then_leaves() {
        let mut b = bar();
        b.focus();
        b.type_text("x");
        b.escape_key();
        assert!(b.text.is_empty() && b.focused());
        b.escape_key();
        assert!(!b.focused());
        b.backspace();
        assert!(b.pending.is_some());
    }

    #[test]
    fn each_list_keeps_its_search() {
        let mut b = bar();
        b.type_text("fast");
        b.enter(Some(List::Tracks));
        // leaving the page applies what was typed
        assert_eq!(b.replays.query.text, "fast");
        assert!(b.text.is_empty());
        b.enter(Some(List::Replays));
        assert_eq!(b.text, "fast");
    }

    #[test]
    fn text_has_a_limit() {
        let mut b = bar();
        b.type_text(&"é".repeat(200));
        assert!(b.text.len() <= MAX_TEXT);
    }

    #[test]
    fn order_is_kept_on_disk() {
        let dir = std::env::temp_dir().join(format!("tmf-order-{}", std::process::id()));
        let file = dir.join("list-order.txt");
        let mut b = Bar::new(Some(file.clone()));
        assert_eq!(b.replays.order, Order::Name);
        assert!(b.set_order(List::Replays, Order::Newest));
        assert!(!b.set_order(List::Replays, Order::Newest));
        let b = Bar::new(Some(file));
        assert_eq!((b.tracks.order, b.replays.order), (Order::Name, Order::Newest));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The shapes of both bars at Horizon's measured layout (2560x1369), for a side-by-side with Horizon's
    /// `tests/bar_preview.cpp`: `TMF_BAR_SHAPES=<dir> cargo test ... bar_shapes_png -- --ignored`.
    #[test]
    #[ignore]
    fn bar_shapes_png() {
        let Some(dir) = std::env::var_os("TMF_BAR_SHAPES").map(PathBuf::from) else { return };
        let nav = control_rect([0.359375, 0.609375], &[-0.390625, -0.03125, 0.25, 0.390625, 0.03125, 0.0]);
        let head = control_rect([0.359375, 0.6875], &[-0.453125, -0.03125, -0.01, 0.453125, 0.03125, 0.0]);
        let l = bar_layout(&BarInput { header: head, nav_bar: nav, title_chars: 7, start_frac: 0.24, titles: Vec::new(), title_end: None, slot: None }, 2560.0, 1369.0).unwrap();
        let mut cv = Canvas::new(windows(&l)[0]);
        paint_field(&mut cv, &l.field, false, false);
        paint_button(&mut cv, [l.btn_x[0], l.btn_y], l.btn_rx, l.btn_r, true, 0, false, false);
        paint_button(&mut cv, [l.btn_x[1], l.btn_y], l.btn_rx, l.btn_r, false, 1, false, false);
        let img = cv.image();
        let r = cv.rect();
        image::RgbaImage::from_raw(img.width, img.height, img.pixels).unwrap().save(dir.join(format!("bar-replays-{}-{}.png", r[0], r[1]))).unwrap();
    }

    #[test]
    fn shapes_cover_what_imgui_fills() {
        let f = PixRect { l: 10.0, t: 10.0, r: 110.0, b: 40.0 };
        let mut cv = Canvas::new(PixRect { l: 0.0, t: 0.0, r: 120.0, b: 50.0 });
        paint_field(&mut cv, &f, true, false);
        let img = cv.image();
        let at = |x: usize, y: usize| &img.pixels[(y * img.width as usize + x) * 4..][..4];
        // inside the strip: dark and opaque; the corner outside the rounding: only the lip or nothing
        assert!(at(60, 25)[3] == 255 && at(60, 25)[0] < 60);
        assert!(at(10, 10)[3] < 40);
        assert_eq!(at(115, 5)[3], 0);
    }
}
