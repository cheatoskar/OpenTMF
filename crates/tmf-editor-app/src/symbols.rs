//! Drawings on the buttons of the added panel, in the plain lines of the editor's bars.

use egui::{Color32, Painter, Rect, Stroke, vec2};

use crate::region_run::Act;
use tmf_scene::Ground;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sym {
    Blocks,
    Objects,
    Take,
    Flag,
    Grid,
    Camera,
    TurnLeft,
    TurnRight,
    Narrow,
    Wide,
    Up,
    Down,
    Remove,
    Lean,
    /// A hole in a wall.
    Opening,
    /// A way that bends into a hill.
    Tunnel,
    /// Two leaves in a hole.
    Gate,
    /// A patch of ground.
    Ground(Ground),
    /// Those of a box of cells.
    Area(Act),
}

/// `r` is a square; the drawings use a grid from 0 to 1.
pub fn draw(p: &Painter, sym: Sym, r: Rect, ink: Color32) {
    let at = |x: f32, y: f32| r.min + vec2(x, y) * r.width();
    let pen = Stroke::new(1.8, ink);
    let line = |a: (f32, f32), b: (f32, f32)| _ = p.line_segment([at(a.0, a.1), at(b.0, b.1)], pen);
    let path = |all: &[(f32, f32)]| all.windows(2).for_each(|w| line(w[0], w[1]));
    let solid = |a: (f32, f32), b: (f32, f32)| _ = p.rect_filled(Rect::from_min_max(at(a.0, a.1), at(b.0, b.1)), 0.0, ink);
    let arrow = |tip: (f32, f32), d: (f32, f32)| {
        for s in [-1.0, 1.0] {
            line(tip, (tip.0 - 0.2 * d.0 + 0.17 * s * d.1, tip.1 - 0.2 * d.1 + 0.17 * s * d.0));
        }
    };
    // Three quarters of a circle; `side` 1 turns with the clock.
    let turn = |side: f32| {
        let on = |k: i32| {
            let a = (k as f32 * 15.0 - 60.0).to_radians();
            (0.5 + 0.4 * side * a.cos(), 0.5 + 0.4 * a.sin())
        };
        (0..18).for_each(|k| line(on(k), on(k + 1)));
        arrow(on(18), (0.5 * side, -0.86));
    };
    match sym {
        Sym::Area(act) => area(p, act, r, ink),
        Sym::Ground(ground) => {
            let [red, green, blue] = match ground {
                Ground::Grass => [86, 128, 52],
                Ground::Asphalt => [84, 84, 88],
                Ground::Sand => [196, 156, 104],
                Ground::Moon => [150, 148, 143],
            };
            let slab = [(0.0, 0.5), (0.5, 0.2), (1.0, 0.5), (0.5, 0.8)].map(|(x, y)| at(x, y));
            p.add(egui::Shape::convex_polygon(slab.to_vec(), Color32::from_rgb(red, green, blue), Stroke::new(1.2, ink)));
        }
        Sym::Blocks => {
            path(&[(0.05, 0.35), (0.7, 0.35), (0.7, 0.95), (0.05, 0.95), (0.05, 0.35), (0.3, 0.08), (0.95, 0.08), (0.95, 0.68), (0.7, 0.95)]);
            line((0.7, 0.35), (0.95, 0.08));
        }
        Sym::Objects => {
            path(&[(0.05, 0.95), (0.05, 0.12), (0.95, 0.12), (0.95, 0.95)]);
            path(&[(0.05, 0.4), (0.95, 0.4)]);
            for x in [0.28, 0.5, 0.72] {
                line((x, 0.4), (x, 0.95));
            }
        }
        Sym::Take => {
            path(&[(0.05, 0.95), (0.12, 0.72), (0.55, 0.29), (0.71, 0.45), (0.28, 0.88), (0.05, 0.95)]);
            line((0.45, 0.2), (0.8, 0.55));
            line((0.66, 0.34), (0.9, 0.1));
        }
        Sym::Flag => {
            line((0.18, 0.03), (0.18, 0.97));
            path(&[(0.18, 0.08), (0.92, 0.08), (0.92, 0.56), (0.18, 0.56)]);
            solid((0.18, 0.08), (0.43, 0.32));
            solid((0.67, 0.08), (0.92, 0.32));
            solid((0.43, 0.32), (0.67, 0.56));
        }
        Sym::Grid => {
            for v in [0.05, 0.35, 0.65, 0.95] {
                line((v, 0.05), (v, 0.95));
                line((0.05, v), (0.95, v));
            }
        }
        Sym::Camera => {
            path(&[(0.03, 0.28), (0.97, 0.28), (0.97, 0.9), (0.03, 0.9), (0.03, 0.28)]);
            path(&[(0.32, 0.28), (0.4, 0.12), (0.6, 0.12), (0.68, 0.28)]);
            p.circle_stroke(at(0.5, 0.59), 0.19 * r.width(), pen);
        }
        Sym::TurnRight => turn(1.0),
        Sym::TurnLeft => turn(-1.0),
        Sym::Wide | Sym::Narrow => {
            for s in [-1.0, 1.0] {
                let (from, to) = if sym == Sym::Wide { (0.1, 0.36) } else { (0.36, 0.1) };
                line((0.5 + s * from, 0.5), (0.5 + s * to, 0.5));
                arrow((0.5 + s * to, 0.5), (if to > from { s } else { -s }, 0.0));
                line((0.5 + s * 0.47, 0.2), (0.5 + s * 0.47, 0.8));
            }
        }
        Sym::Up | Sym::Down => {
            let (from, to, d) = if sym == Sym::Up { (0.78, 0.08, -1.0) } else { (0.08, 0.78, 1.0) };
            line((0.5, from), (0.5, to));
            arrow((0.5, to), (0.0, d));
            line((0.15, 0.95), (0.85, 0.95));
        }
        Sym::Lean => {
            line((0.03, 0.95), (0.97, 0.55));
            path(&[(0.3, 0.78), (0.14, 0.4), (0.56, 0.22), (0.72, 0.6)]);
        }
        Sym::Opening => {
            path(&[(0.05, 0.95), (0.05, 0.08), (0.95, 0.08), (0.95, 0.95), (0.7, 0.95), (0.7, 0.5), (0.62, 0.36), (0.5, 0.31), (0.38, 0.36), (0.3, 0.5), (0.3, 0.95), (0.05, 0.95)]);
        }
        Sym::Tunnel => {
            path(&[(0.04, 0.95), (0.04, 0.5), (0.14, 0.24), (0.32, 0.1), (0.5, 0.05), (0.68, 0.1), (0.86, 0.24), (0.96, 0.5), (0.96, 0.95), (0.04, 0.95)]);
            path(&[(0.22, 0.95), (0.26, 0.66), (0.42, 0.46), (0.66, 0.36)]);
            path(&[(0.56, 0.95), (0.58, 0.78), (0.66, 0.66), (0.78, 0.58)]);
        }
        Sym::Gate => {
            path(&[(0.08, 0.95), (0.08, 0.08), (0.92, 0.08), (0.92, 0.95)]);
            path(&[(0.22, 0.95), (0.22, 0.24), (0.44, 0.24), (0.44, 0.95), (0.22, 0.95)]);
            path(&[(0.56, 0.95), (0.56, 0.24), (0.78, 0.24), (0.78, 0.95), (0.56, 0.95)]);
        }
        Sym::Remove => {
            path(&[(0.2, 0.25), (0.27, 0.96), (0.73, 0.96), (0.8, 0.25)]);
            line((0.08, 0.22), (0.92, 0.22));
            path(&[(0.36, 0.22), (0.4, 0.06), (0.6, 0.06), (0.64, 0.22)]);
            line((0.42, 0.42), (0.44, 0.8));
            line((0.58, 0.42), (0.56, 0.8));
        }
    }
}

fn area(p: &Painter, act: Act, r: Rect, ink: Color32) {
    let at = |x: f32, y: f32| r.min + vec2(x, y) * r.width();
    let pen = Stroke::new(1.8, ink);
    let line = |a: (f32, f32), b: (f32, f32)| p.line_segment([at(a.0, a.1), at(b.0, b.1)], pen);
    let frame = |a: (f32, f32), b: (f32, f32)| {
        for (s, e) in [((a.0, a.1), (b.0, a.1)), ((b.0, a.1), (b.0, b.1)), ((b.0, b.1), (a.0, b.1)), ((a.0, b.1), (a.0, a.1))] {
            line(s, e);
        }
    };
    let solid = |a: (f32, f32), b: (f32, f32)| _ = p.rect_filled(Rect::from_min_max(at(a.0, a.1), at(b.0, b.1)), 0.0, ink);
    let arrow = |tip: (f32, f32), d: (f32, f32)| {
        for s in [-1.0, 1.0] {
            line(tip, (tip.0 - 0.16 * d.0 + 0.14 * s * d.1, tip.1 - 0.16 * d.1 + 0.14 * s * d.0));
        }
    };
    let corners = || {
        for (x, y, dx, dy) in [(0.05, 0.05, 1.0, 1.0), (0.95, 0.05, -1.0, 1.0), (0.05, 0.95, 1.0, -1.0), (0.95, 0.95, -1.0, -1.0)] {
            line((x, y), (x + 0.25 * dx, y));
            line((x, y), (x, y + 0.25 * dy));
        }
    };
    match act {
        Act::Select => corners(),
        Act::Free => {
            frame((0.05, 0.05), (0.65, 0.65));
            frame((0.35, 0.35), (0.95, 0.95));
            solid((0.35, 0.35), (0.65, 0.65));
        }
        Act::Paste => {
            frame((0.15, 0.15), (0.85, 0.97));
            solid((0.32, 0.03), (0.68, 0.25));
            line((0.3, 0.5), (0.7, 0.5));
            line((0.3, 0.72), (0.7, 0.72));
        }
        Act::Fill => {
            corners();
            solid((0.2, 0.2), (0.8, 0.8));
        }
        Act::Replace | Act::ReplaceKind(_) => {
            frame((0.02, 0.05), (0.38, 0.41));
            solid((0.62, 0.59), (0.98, 0.95));
            line((0.5, 0.22), (0.8, 0.22));
            line((0.8, 0.22), (0.8, 0.5));
            arrow((0.8, 0.52), (0.0, 1.0));
        }
        Act::Clear => {
            corners();
            line((0.28, 0.28), (0.72, 0.72));
            line((0.72, 0.28), (0.28, 0.72));
        }
        Act::Copy => {
            frame((0.08, 0.05), (0.65, 0.7));
            frame((0.35, 0.3), (0.92, 0.95));
        }
        Act::Cut => {
            line((0.25, 0.03), (0.68, 0.7));
            line((0.75, 0.03), (0.32, 0.7));
            p.circle_stroke(at(0.24, 0.82), 0.13 * r.width(), pen);
            p.circle_stroke(at(0.76, 0.82), 0.13 * r.width(), pen);
        }
        Act::Move => {
            line((0.5, 0.05), (0.5, 0.95));
            line((0.05, 0.5), (0.95, 0.5));
            for (tip, d) in [((0.5, 0.03), (0.0, -1.0)), ((0.5, 0.97), (0.0, 1.0)), ((0.03, 0.5), (-1.0, 0.0)), ((0.97, 0.5), (1.0, 0.0))] {
                arrow(tip, d);
            }
        }
        Act::Mirror => {
            line((0.5, 0.02), (0.5, 0.98));
            for (x, d) in [(0.38, -1.0), (0.62, 1.0)] {
                line((x, 0.2), (x, 0.8));
                line((x, 0.2), (x + 0.36 * d, 0.8));
                line((x, 0.8), (x + 0.36 * d, 0.8));
            }
        }
        Act::Leave | Act::Taller(_) | Act::Objects => {}
        // A tilted block.
        Act::Own => {
            let top = [(0.42, 0.05), (0.97, 0.3), (0.58, 0.55), (0.03, 0.3)];
            let foot = |(x, y): (f32, f32)| (x + 0.04, y + 0.4);
            (0..4).for_each(|k| _ = line(top[k], top[(k + 1) % 4]));
            (1..4).for_each(|k| _ = line(top[k], foot(top[k])));
            (1..3).for_each(|k| _ = line(foot(top[k]), foot(top[k + 1])));
        }
        Act::Turn => {
            let on = |k: i32| {
                let a = (k as f32 * 15.0 - 60.0).to_radians();
                (0.5 + 0.4 * a.cos(), 0.5 + 0.4 * a.sin())
            };
            (0..18).for_each(|k| _ = line(on(k), on(k + 1)));
            arrow(on(18), (0.5, -0.86));
        }
    }
}
