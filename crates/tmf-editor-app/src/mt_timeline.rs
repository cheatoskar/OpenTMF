//! The MediaTracker's time line: control "TimeLine2" (`CControlTimeLine2`) of `UIMediaTracker.Frame.Gbx`.
//! Geometry and colours are the control's chunk 0x07022000..05 values in that frame; drawing, picking and dragging
//! follow the original's time-line behaviour (time↔x mapping, track y, item picking, dragging, panning,
//! scaling and full-time-line view). Values without a data source are measured on the reference
//! images (407 px per menu unit).

use egui::{Color32, PointerButton, Pos2, Rect, Sense, Vec2};
use tmf_gbx::mediatracker::Block;
use tmf_media::{edit, overview};

use crate::replay::ReplayMode;

// Chunk 0x07022000 (width, height, row height, ruler height), 0x07022001 (block height), 0x07022002 (key size),
// 0x07022005 (rows shown), in menu units.
const WIDTH: f32 = 1.44;
const HEIGHT: f32 = 0.27;
const ROW_H: f32 = 0.04;
const RULER_H: f32 = 0.03;
const BLOCK_H: f32 = 0.03;
const KEY: f32 = 0.02;
pub const ROWS: usize = 6;
// Measured on the reference: first/last key meshes are 6 px wide and span the row, the cursor's ruler mark is 15 px.
const EDGE_KEY_W: f32 = 0.015;
const CURSOR_MARK_W: f32 = 0.037;
// The view is kept at least this long.
const MIN_SPAN: f32 = 0.01;
// Show full timeline: lower bound of the end and the end of an empty clip without time limit.
const FULL_MIN_END: f32 = 0.1;
const EMPTY_END: f32 = 20.0;

// Chunk 0x07022000 colours: ticks (0.7529 grey), track lines, cursor.
const TICK: Color32 = Color32::from_rgb(192, 192, 192);
const TRACK_LINE: Color32 = Color32::from_rgb(122, 99, 5);
/// Ground of the rows (reference 16).
const ROWS_BG: Color32 = Color32::from_rgb(53, 53, 53);
const CURSOR: Color32 = Color32::from_rgb(255, 0, 0);
// The frame stores no material for keys and ruler (null noderefs); colours measured on the reference.
const KEY_COLOR: Color32 = Color32::from_rgb(240, 189, 15);
const RULER_BG: Color32 = Color32::from_rgb(128, 128, 128);

/// `CGameCtnMediaBlock*::GetTimeLineColor`.
pub fn block_color(b: &Block) -> Color32 {
    let c = |r: f32, g: f32, b: f32| Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8);
    match b {
        Block::CameraCustom { .. } | Block::CameraOrbital { .. } => c(1.0, 0.0, 0.0),
        Block::CameraPath { .. } => c(0.0, 1.0, 1.0),
        Block::Shake { .. } | Block::FxBlurMotion { .. } | Block::FxBloom { .. } | Block::Sound(_) => c(1.0, 1.0, 0.0),
        Block::Triangles2D(_) | Block::Triangles3D(_) | Block::Image { .. } => c(0.0, 0.5, 0.0),
        Block::Text { .. } => c(0.0, 1.0, 0.0),
        Block::Fade { .. } => c(0.0, 0.0, 0.5),
        Block::Time { .. } => c(0.5, 0.5, 0.5),
        Block::Stereo3d { .. } | Block::FxColors { .. } => c(1.0, 0.0, 1.0),
        Block::FxBlurDepth { .. } => c(0.7, 1.0, 0.0),
        Block::MusicEffect { .. } => c(0.5, 0.5, 0.0),
        Block::CameraGame { .. } | Block::Ghost { .. } | Block::Trails { .. } => Color32::WHITE,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    Key(usize, usize, usize),
    Block(usize, usize),
    Cursor,
    Empty,
}

enum Drag {
    Cursor,
    Key { track: usize, block: usize, key: usize, lo: f32, hi: f32 },
    Block { track: usize, block: usize, orig: Block, grab: f32, lo: f32, hi: f32 },
    Pan { x0: f32, s0: f32, e0: f32 },
    Scale { x0: f32, s0: f32, e0: f32, g: f32 },
}

#[derive(Default)]
pub struct View {
    start: f32,
    end: f32,
    fitted: bool,
    /// First track shown (the track list's page). A new track does not turn the page (reference 12: page 1 of 4).
    pub first: usize,
    /// Selected key (track, block, key): `SelectItem` with a key; a click on a block clears it.
    pub key: Option<(usize, usize, usize)>,
    drag: Option<Drag>,
    /// Centres of the shown blocks, for scripts that click with real window messages.
    pub shown: Vec<((usize, usize), Pos2)>,
}

struct Geo {
    r: Rect,
    sx: f32,
    sy: f32,
    start: f32,
    span: f32,
}

impl Geo {
    fn x(&self, t: f32) -> f32 {
        self.r.left() + (t - self.start) / self.span * self.r.width()
    }
    fn t(&self, x: f32) -> f32 {
        self.start + (x - self.r.left()) / self.r.width() * self.span
    }
    fn row(&self, i: usize) -> Rect {
        let top = self.r.top() + i as f32 * ROW_H * self.sy;
        Rect::from_min_max(Pos2::new(self.r.left(), top), Pos2::new(self.r.right(), top + ROW_H * self.sy))
    }
    fn ruler(&self) -> Rect {
        Rect::from_min_max(Pos2::new(self.r.left(), self.r.bottom() - RULER_H * self.sy), self.r.max)
    }
    fn block(&self, row: Rect, b: &Block) -> Rect {
        let (a, z) = b.range();
        let m = (ROW_H - BLOCK_H) * 0.5 * self.sy;
        Rect::from_min_max(Pos2::new(self.x(a), row.top() + m), Pos2::new(self.x(z), row.bottom() - m))
    }
    /// Key meshes: the first and last key are bars inside the block's ends, the others squares.
    fn keys(&self, row: Rect, b: &Block) -> Vec<Rect> {
        let kt = overview::key_times(b);
        let n = kt.len();
        let (ew, k) = (EDGE_KEY_W * self.sx, KEY * self.sx.min(self.sy));
        kt.iter()
            .enumerate()
            .map(|(j, &t)| {
                let x = self.x(t);
                if j == 0 {
                    Rect::from_min_max(Pos2::new(x, row.top()), Pos2::new(x + ew, row.bottom()))
                } else if j + 1 == n {
                    Rect::from_min_max(Pos2::new(x - ew, row.top()), Pos2::new(x, row.bottom()))
                } else {
                    Rect::from_center_size(Pos2::new(x, row.center().y), Vec2::splat(k))
                }
            })
            .collect()
    }
}

impl View {
    /// `ShowFullTimeLine`: from 0 to the latest block end, else to the replay's length, else 20 s.
    pub fn show_full(&mut self, rm: &ReplayMode) {
        let ends = rm.clip.tracks.iter().filter_map(|t| t.blocks.last()).map(|b| b.range().1);
        let end = ends.fold(None, |m: Option<f32>, e| Some(m.map_or(e, |m| m.max(e))));
        let limit = rm.ghost_duration();
        self.start = 0.0;
        self.end = match end {
            Some(e) => e.max(FULL_MIN_END),
            None if limit > 0.0 => limit,
            None => EMPTY_END,
        };
        self.fitted = true;
    }

    fn geo(&self, r: Rect) -> Geo {
        Geo { r, sx: r.width() / WIDTH, sy: r.height() / HEIGHT, start: self.start, span: (self.end - self.start).max(MIN_SPAN) }
    }

    fn pick(&self, g: &Geo, rm: &ReplayMode, p: Pos2) -> Pick {
        if g.ruler().contains(p) || (p.x - g.x(rm.t)).abs() <= 2.0 {
            return Pick::Cursor;
        }
        let i = ((p.y - g.r.top()) / (ROW_H * g.sy)).floor();
        if i < 0.0 || i as usize >= ROWS {
            return Pick::Empty;
        }
        let ti = self.first + i as usize;
        let Some(track) = rm.clip.tracks.get(ti) else { return Pick::Empty };
        let row = g.row(i as usize);
        for (bi, b) in track.blocks.iter().enumerate() {
            if let Some(j) = g.keys(row, b).iter().rposition(|k| k.expand(1.0).contains(p)) {
                return Pick::Key(ti, bi, j);
            }
        }
        match track.blocks.iter().position(|b| g.block(row, b).contains(p)) {
            Some(bi) => Pick::Block(ti, bi),
            None => Pick::Empty,
        }
    }

    /// `active` is false while a popup or question covers the screen.
    pub fn ui(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, r: Rect, active: bool) {
        if !self.fitted {
            self.show_full(rm);
        }
        if active {
            self.input(ui, rm, r);
        }
        self.paint(ui, rm, r);
        let g = self.geo(r);
        self.shown.clear();
        for (i, tr) in rm.clip.tracks.iter().enumerate().skip(self.first).take(ROWS) {
            for (bi, b) in tr.blocks.iter().enumerate() {
                self.shown.push(((i, bi), g.block(g.row(i - self.first), b).center()));
            }
        }
    }

    fn input(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, r: Rect) {
        let resp = ui.interact(r, egui::Id::unique("mt-timeline2"), Sense::click_and_drag());
        let g = self.geo(r);
        let origin = ui.input(|i| i.pointer.press_origin());
        let limit = rm.duration();
        // The press origin is gone once the button is up, which is when a click is reported.
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            match self.pick(&g, rm, p) {
                Pick::Key(ti, bi, j) => {
                    rm.selected = Some((ti, bi));
                    rm.track_sel = ti;
                    self.key = Some((ti, bi, j));
                    if let Some(&t) = overview::key_times(&rm.clip.tracks[ti].blocks[bi]).get(j) {
                        rm.t = t;
                    }
                }
                Pick::Block(ti, bi) => {
                    rm.selected = Some((ti, bi));
                    rm.track_sel = ti;
                    self.key = None;
                }
                Pick::Cursor | Pick::Empty => rm.t = g.t(p.x).clamp(0.0, limit),
            }
        }
        if let Some(p) = origin
            && resp.drag_started()
        {
            self.drag = if resp.dragged_by(PointerButton::Secondary) {
                Some(Drag::Pan { x0: p.x, s0: self.start, e0: self.end })
            } else if resp.dragged_by(PointerButton::Middle) {
                Some(Drag::Scale { x0: p.x, s0: self.start, e0: self.end, g: g.t(p.x) })
            } else {
                match self.pick(&g, rm, p) {
                    Pick::Key(track, block, key) => {
                        let tr = &rm.clip.tracks[track];
                        let kt = overview::key_times(&tr.blocks[block]);
                        let (blo, bhi) = edit::free_span(tr, block);
                        // The drag clamps to the neighbour key itself.
                        let lo = if key == 0 { blo } else { kt[key - 1] };
                        let hi = if key + 1 == kt.len() { bhi } else { kt[key + 1] };
                        rm.checkpoint();
                        rm.selected = Some((track, block));
                        rm.track_sel = track;
                        self.key = Some((track, block, key));
                        Some(Drag::Key { track, block, key, lo, hi: hi.max(lo) })
                    }
                    Pick::Block(track, block) => {
                        let tr = &rm.clip.tracks[track];
                        let (lo, hi) = edit::free_span(tr, block);
                        let orig = tr.blocks[block].clone();
                        rm.checkpoint();
                        rm.selected = Some((track, block));
                        rm.track_sel = track;
                        self.key = None;
                        Some(Drag::Block { track, block, orig, grab: g.t(p.x), lo, hi })
                    }
                    Pick::Cursor | Pick::Empty => Some(Drag::Cursor),
                }
            };
        }
        let Some(p) = ui.input(|i| i.pointer.interact_pos()) else { return };
        if !resp.dragged() {
            self.drag = None;
            return;
        }
        match &self.drag {
            Some(Drag::Cursor) => rm.t = g.t(p.x).clamp(0.0, limit),
            Some(Drag::Key { track, block, key, lo, hi }) => {
                let t = g.t(p.x).clamp(*lo, *hi);
                if let Some(b) = rm.clip.tracks.get_mut(*track).and_then(|tr| tr.blocks.get_mut(*block)) {
                    edit::set_key_time(b, *key, t);
                    rm.t = t;
                }
            }
            Some(Drag::Block { track, block, orig, grab, lo, hi }) => {
                let (a, z) = orig.range();
                let dt = (g.t(p.x) - grab).clamp(lo - a, (hi - z).max(lo - a));
                let mut b = orig.clone();
                edit::shift(&mut b, dt);
                if let Some(slot) = rm.clip.tracks.get_mut(*track).and_then(|tr| tr.blocks.get_mut(*block)) {
                    *slot = b;
                }
            }
            Some(Drag::Pan { x0, s0, e0 }) => {
                let dt = (p.x - x0) / r.width() * (e0 - s0);
                (self.start, self.end) = (s0 - dt, e0 - dt);
            }
            Some(Drag::Scale { x0, s0, e0, g: gt }) => {
                // Draft: the original's scale factor is not in the frame; one time-line width doubles the span.
                let d = (p.x - x0) / r.width();
                let s = s0 - d * (gt - s0);
                let e = (e0 + d * (e0 - gt)).max(s + MIN_SPAN);
                (self.start, self.end) = (s, e);
            }
            None => {}
        }
    }

    fn paint(&self, ui: &egui::Ui, rm: &ReplayMode, r: Rect) {
        let g = self.geo(r);
        let painter = ui.painter_at(r);
        let ruler = g.ruler();
        painter.rect_filled(r, 0.0, ROWS_BG);
        painter.rect_filled(ruler, 0.0, RULER_BG);
        // Major ticks every power of ten of the shown span in ms, minor ticks a tenth of it, at half height.
        let major = 10f32.powf((g.span * 1000.0).log10().floor()) / 1000.0;
        let minor = major / 10.0;
        let (k0, k1) = ((self.start / minor).ceil() as i64, (self.end / minor).floor() as i64);
        if k1 - k0 < 2000 {
            for k in k0..=k1 {
                let x = g.x(k as f32 * minor).round() + 0.5;
                let top = if k % 10 == 0 { ruler.top() } else { ruler.top() + ruler.height() * 0.5 };
                painter.line_segment([Pos2::new(x, top), Pos2::new(x, ruler.bottom())], (1.0, TICK));
            }
        }
        for i in 0..ROWS {
            let row = g.row(i);
            if let Some(track) = rm.clip.tracks.get(self.first + i) {
                for (bi, b) in track.blocks.iter().enumerate() {
                    let block = g.block(row, b);
                    // Reference 02: the chosen block has a white bar of the row's height behind it.
                    if rm.selected == Some((self.first + i, bi)) {
                        painter.rect_filled(Rect::from_x_y_ranges(block.x_range(), row.y_range()), 0.0, Color32::WHITE);
                    }
                    painter.rect_filled(block, 0.0, block_color(b));
                    for k in g.keys(row, b) {
                        painter.rect_filled(k, 0.0, KEY_COLOR);
                    }
                }
            }
            painter.line_segment([Pos2::new(r.left(), row.bottom()), Pos2::new(r.right(), row.bottom())], (1.0, TRACK_LINE));
        }
        let x = g.x(rm.t);
        painter.line_segment([Pos2::new(x, r.top()), Pos2::new(x, ruler.top())], (2.0, CURSOR));
        painter.rect_filled(Rect::from_center_size(Pos2::new(x, ruler.center().y), Vec2::new(CURSOR_MARK_W * g.sx, ruler.height())), 0.0, CURSOR);
    }
}
