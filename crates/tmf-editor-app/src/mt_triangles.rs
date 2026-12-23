//! Corner editor of the MediaTracker's triangle blocks in the 3D view (`CGameCtnMediaBlockEditorTriangles`,
//! analysis of the original executable): create, move and delete corners, colour and opacity of the selected ones. 2D triangles only;
//! the original's 3D triangles need its draw plane.

use egui::{Color32, Pos2, Rect, Sense, Vec2};
use tmf_gbx::mediatracker::{Block, Triangles};
use tmf_media::edit;

use crate::painter::{hsv, to_hsv};
use crate::replay::ReplayMode;

pub const FRAME: &str = "FrameBlockEditorTriangles";
/// Pick distance and drawn half size of a corner, in half heights of the view (0analysis of the original executable).
const PICK: f32 = 0.01;
const SQUARE: f32 = 0.008;
/// Black border of a square (analysis of the original executable).
const BORDER: f32 = 1.1;
/// Colour of a new corner (0analysis of the original executable three times, opaque).
const NEW_COLOR: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Move,
    /// `SetBlock` ends with `ModeCreateTriangles`.
    #[default]
    Create,
    Delete,
}

/// Where the editor works: track, block, key.
pub type At = (usize, usize, usize);

#[derive(Default)]
pub struct View {
    block: Option<(usize, usize)>,
    pub mode: Mode,
    pub selected: Vec<usize>,
    /// Corners of the unfinished triangle; `true`: made for it, removed again by a right click.
    pending: Vec<(usize, bool)>,
    /// Hue, saturation and value of the colour chooser.
    pub hsv: (f32, f32, f32),
    /// Corners are being dragged (last pointer position), or a selection box is open (its first corner).
    grab: Option<Pos2>,
    lasso: Option<Pos2>,
}

fn block(rm: &mut ReplayMode, at: At) -> Option<&mut Triangles> {
    match rm.clip.tracks.get_mut(at.0)?.blocks.get_mut(at.1)? {
        Block::Triangles2D(t) => Some(t),
        _ => None,
    }
}

fn to_color(c: [f32; 4]) -> [u8; 3] {
    [0, 1, 2].map(|i| (c[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

fn to_view(p: Pos2, view: Rect) -> [f32; 2] {
    let h = view.height() * 0.5;
    [(p.x - view.center().x) / h, (view.center().y - p.y) / h]
}

fn to_screen(p: [f32; 3], view: Rect) -> Pos2 {
    let h = view.height() * 0.5;
    view.center() + Vec2::new(p[0] * h, -p[1] * h)
}

/// The nearest corner within [`PICK`].
fn pick(corners: &[[f32; 3]], p: [f32; 2]) -> Option<usize> {
    let d = |c: &[f32; 3]| (c[0] - p[0]).powi(2) + (c[1] - p[1]).powi(2);
    corners.iter().enumerate().map(|(i, c)| (i, d(c))).filter(|(_, d)| *d < PICK * PICK).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

impl View {
    /// Follows the chosen block; another block starts in create mode.
    pub fn follow(&mut self, block: Option<(usize, usize)>) {
        if self.block != block {
            *self = View { block, ..View::default() };
        }
    }

    /// analysis of the original executable: the unfinished triangle and the selection go.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.pending.clear();
        self.selected.clear();
        self.grab = None;
        self.lasso = None;
    }

    /// Undo and key removal can take corners away under the selection.
    pub fn trim(&mut self, corners: usize) {
        if self.selected.iter().chain(self.pending.iter().map(|(i, _)| i)).any(|&i| i >= corners) {
            self.selected.clear();
            self.pending.clear();
        }
    }

    /// analysis of the original executable: a single corner hands its colour to the chooser.
    fn select(&mut self, list: Vec<usize>, tri: &Triangles) {
        self.selected = list;
        if let [one] = self.selected[..]
            && let Some(c) = tri.colors.get(one)
        {
            self.hsv = to_hsv(to_color(*c));
        }
    }

    /// analysis of the original executable: all selected corners, in every key (the block has one colour list).
    pub fn paint(&self, tri: &mut Triangles) {
        let c = hsv(self.hsv.0, self.hsv.1, self.hsv.2);
        for &i in &self.selected {
            if let Some(v) = tri.colors.get_mut(i) {
                for (a, b) in v.iter_mut().zip(c) {
                    *a = f32::from(b) / 255.0;
                }
            }
        }
    }

    /// A left click in create mode: a corner under the pointer or a new one; the third closes the triangle.
    fn add(&mut self, tri: &mut Triangles, p: [f32; 2], key: usize) {
        let hit = pick(edit::corners(tri, key), p);
        if hit.is_some_and(|i| self.pending.iter().any(|(q, _)| *q == i)) {
            return;
        }
        let i = hit.unwrap_or_else(|| edit::add_corner(tri, [p[0], p[1], 0.0], NEW_COLOR));
        self.pending.push((i, hit.is_none()));
        if let [a, b, c] = self.pending[..] {
            tri.triangles.push([a.0 as u32, b.0 as u32, c.0 as u32]);
            self.pending.clear();
        }
    }

    /// A right click in create mode takes the last corner back.
    fn take_back(&mut self, tri: &mut Triangles) {
        if let Some((i, true)) = self.pending.pop() {
            edit::remove_corners(tri, &[i]);
        }
    }

    /// Pointer and drawing in the 3D view `view` for the chosen key.
    pub fn view_ui(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, at: At, view: Rect) {
        let Some(tri) = block(rm, at) else { return };
        self.trim(tri.vertices_per_key);
        let resp = ui.interact(view, egui::Id::unique("mt-triangles"), Sense::click_and_drag());
        let (pos, down, up, right, add, take) = ui.input(|i| {
            let p = &i.pointer;
            (p.interact_pos(), p.primary_pressed(), p.primary_released(), p.secondary_pressed(), i.modifiers.shift || i.modifiers.ctrl, i.modifiers.alt)
        });
        let over = resp.contains_pointer();
        if let Some(p) = pos {
            let q = to_view(p, view);
            match self.mode {
                Mode::Create => {
                    if over && down {
                        rm.checkpoint();
                        if let Some(tri) = block(rm, at) {
                            self.add(tri, q, at.2);
                        }
                    } else if over && right && !self.pending.is_empty() {
                        rm.checkpoint();
                        if let Some(tri) = block(rm, at) {
                            self.take_back(tri);
                        }
                    }
                }
                Mode::Move | Mode::Delete => self.select_ui(rm, at, view, p, (over && down, up), (add, take)),
            }
        }
        self.draw(ui, rm, at, view, pos.filter(|_| over));
    }

    /// analysis of the original executable: a click on a corner or a box selects, replacing, adding (Shift or
    /// Ctrl; which of them the original takes is not read) or removing (Alt); in delete mode the selection goes.
    fn select_ui(&mut self, rm: &mut ReplayMode, at: At, view: Rect, p: Pos2, (down, up): (bool, bool), (add, take): (bool, bool)) {
        let q = to_view(p, view);
        let Some(tri) = block(rm, at) else { return };
        let corners = edit::corners(tri, at.2).to_vec();
        let mut picked = None;
        if down {
            match pick(&corners, q) {
                Some(i) => {
                    if add || take || !self.selected.contains(&i) {
                        picked = Some(vec![i]);
                    }
                    if self.mode == Mode::Move && !take {
                        self.grab = Some(p);
                    }
                }
                None => self.lasso = Some(p),
            }
        } else if up {
            self.grab = None;
            if let Some(from) = self.lasso.take() {
                let r = Rect::from_two_pos(from, p);
                picked = Some((0..corners.len()).filter(|&i| r.contains(to_screen(corners[i], view))).collect());
            }
        }
        if let Some(list) = picked {
            let list = match (add, take) {
                (_, true) => self.selected.iter().copied().filter(|i| !list.contains(i)).collect(),
                (true, _) => {
                    let mut all = self.selected.clone();
                    all.extend(list.into_iter().filter(|i| !self.selected.contains(i)));
                    all
                }
                _ => list,
            };
            if let Some(tri) = block(rm, at) {
                self.select(list, tri);
            }
            if self.mode == Mode::Delete && !self.selected.is_empty() {
                rm.checkpoint();
                let gone = std::mem::take(&mut self.selected);
                if let Some(tri) = block(rm, at) {
                    edit::remove_corners(tri, &gone);
                }
            } else if self.grab.is_some() {
                rm.checkpoint();
            }
        } else if down && self.grab.is_some() {
            rm.checkpoint();
        }
        if let Some(from) = self.grab
            && from != p
        {
            let (a, b) = (to_view(from, view), q);
            let n = corners.len();
            if let Some(tri) = block(rm, at) {
                for &i in &self.selected {
                    if let Some(v) = tri.positions.get_mut(at.2 * n + i) {
                        v[0] += b[0] - a[0];
                        v[1] += b[1] - a[1];
                    }
                }
            }
            self.grab = Some(p);
        }
    }

    /// analysis of the original executable: corners red, selected yellow, under the pointer magenta; in create mode the unfinished
    /// triangle green, the next corner green or, on an existing corner, yellow.
    fn draw(&self, ui: &egui::Ui, rm: &mut ReplayMode, at: At, view: Rect, pos: Option<Pos2>) {
        let Some(tri) = block(rm, at) else { return };
        let corners = edit::corners(tri, at.2);
        let painter = ui.painter().with_clip_rect(view);
        let square = |p: Pos2, c: Color32| {
            let s = SQUARE * view.height();
            painter.rect_filled(Rect::from_center_size(p, Vec2::splat(s * BORDER)), 0.0, Color32::BLACK);
            painter.rect_filled(Rect::from_center_size(p, Vec2::splat(s)), 0.0, c);
        };
        for c in corners {
            square(to_screen(*c, view), Color32::RED);
        }
        let hit = pos.and_then(|p| pick(corners, to_view(p, view)));
        if self.mode == Mode::Create {
            let open: Vec<Pos2> = self.pending.iter().filter_map(|(i, _)| corners.get(*i)).map(|c| to_screen(*c, view)).collect();
            for p in &open {
                square(*p, Color32::GREEN);
            }
            if let Some(p) = pos {
                let next = hit.map_or(p, |i| to_screen(corners[i], view));
                square(next, if hit.is_some() { Color32::YELLOW } else { Color32::GREEN });
                for w in open.windows(2) {
                    painter.line_segment([w[0], w[1]], (1.0, Color32::GREEN));
                }
                if let (Some(a), Some(z)) = (open.first(), open.last()) {
                    painter.line_segment([*z, next], (1.0, Color32::GREEN));
                    painter.line_segment([next, *a], (1.0, Color32::GREEN));
                }
            }
            return;
        }
        for c in self.selected.iter().filter_map(|&i| corners.get(i)) {
            square(to_screen(*c, view), Color32::YELLOW);
        }
        if let Some(i) = hit {
            square(to_screen(corners[i], view), Color32::from_rgb(255, 0, 255));
        }
        // The look of the original's selection box is not read.
        if let (Some(a), Some(b)) = (self.lasso, pos) {
            painter.rect_stroke(Rect::from_two_pos(a, b), 0.0, (1.0, Color32::WHITE), egui::StrokeKind::Middle);
        }
    }

    /// Colour chooser (`CControlColorChooser2`) of the selected corners: hue bar and saturation/value field.
    pub fn chooser_ui(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, at: At, hue: Rect, sv: Rect) {
        if self.selected.is_empty() {
            return;
        }
        let unit = Vec2::new(sv.width() / 0.25, sv.height() / 0.175);
        crate::painter::draw_chooser(ui.painter(), hue, sv, unit, self.hsv);
        let mut hit = false;
        for (rect, id) in [(hue, "mt-tri-hue"), (sv, "mt-tri-sv")] {
            let r = ui.interact(rect, egui::Id::unique(id), Sense::click_and_drag());
            if r.drag_started() || r.clicked() {
                rm.checkpoint();
            }
            if (r.dragged() || r.clicked())
                && let Some(q) = r.interact_pointer_pos()
            {
                let x = ((q.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                if id == "mt-tri-hue" {
                    self.hsv.0 = x;
                } else {
                    self.hsv.1 = x;
                    self.hsv.2 = 1.0 - ((q.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
                }
                hit = true;
            }
        }
        if hit && let Some(tri) = block(rm, at) {
            self.paint(tri);
        }
    }

    /// Opacity slider: all selected corners (analysis of the original executable).
    pub fn opacity_ui(&self, ui: &mut egui::Ui, rm: &mut ReplayMode, at: At, rect: Rect) {
        if self.selected.is_empty() {
            return;
        }
        let r = ui.interact(rect, egui::Id::unique("mt-tri-opacity"), Sense::click_and_drag());
        if r.drag_started() || r.clicked() {
            rm.checkpoint();
        }
        if (r.dragged() || r.clicked())
            && let Some(p) = r.interact_pointer_pos()
            && let Some(tri) = block(rm, at)
        {
            let v = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            for &i in &self.selected {
                if let Some(c) = tri.colors.get_mut(i) {
                    c[3] = v;
                }
            }
        }
    }

    /// The position the inspector shows and edits: only of a single corner (`VertPosGet`/analysis of the original executable).
    pub fn position<'a>(&self, tri: &'a mut Triangles, key: usize) -> Option<&'a mut [f32; 3]> {
        let [one] = self.selected[..] else { return None };
        tri.positions.get_mut(key * tri.vertices_per_key + one)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty() -> Triangles {
        match edit::new_block(edit::BlockKind::Triangles2D, 0.0, 3.0) {
            Block::Triangles2D(t) => t,
            _ => unreachable!(),
        }
    }

    #[test]
    fn three_clicks_make_a_triangle_and_share_corners() {
        let (mut v, mut t) = (View::default(), empty());
        for p in [[0.0, 0.0], [0.5, 0.0], [0.0, 0.5]] {
            v.add(&mut t, p, 0);
        }
        assert_eq!((t.triangles.clone(), t.vertices_per_key), (vec![[0, 1, 2]], 3));
        assert_eq!((t.positions.len(), t.colors.len()), (6, 3), "a corner exists in both keys and has one colour");
        v.add(&mut t, [0.5, 0.004], 0);
        v.add(&mut t, [0.5, 0.0], 0);
        assert_eq!(v.pending.len(), 1, "the same corner counts once");
        v.add(&mut t, [0.004, 0.5], 0);
        v.add(&mut t, [0.6, 0.6], 0);
        assert_eq!((t.triangles.len(), t.vertices_per_key), (2, 4));
        assert_eq!(t.triangles[1], [1, 2, 3]);
        v.add(&mut t, [-0.5, -0.5], 0);
        v.take_back(&mut t);
        assert_eq!((t.vertices_per_key, t.positions.len()), (4, 8));
    }

    #[test]
    fn colour_goes_to_the_selected_corners() {
        let (mut v, mut t) = (View::default(), empty());
        for p in [[0.0, 0.0], [0.5, 0.0], [0.0, 0.5]] {
            v.add(&mut t, p, 0);
        }
        t.colors[1] = [1.0, 0.0, 0.0, 0.5];
        v.select(vec![1], &t);
        assert_eq!(v.hsv, (0.0, 1.0, 1.0));
        v.select(vec![0, 1], &t);
        v.hsv = (1.0 / 3.0, 1.0, 1.0);
        v.paint(&mut t);
        assert_eq!(t.colors, [[0.0, 1.0, 0.0, 1.0], [0.0, 1.0, 0.0, 0.5], NEW_COLOR]);
        assert!(v.position(&mut t, 0).is_none(), "two corners show no position");
    }
}
