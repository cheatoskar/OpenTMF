//! The items as models. What flies or lies has +Y up and is about one unit big; signs stand in the XY plane.

use std::f32::consts::{PI, TAU};

use glam::{Mat4, Quat, Vec2, Vec3};
use tmf_modes::items::Item;

use crate::shape::{Color, Shape};

pub const GREEN: Color = [0.12, 0.72, 0.2];
pub const RED: Color = [0.88, 0.1, 0.1];
pub const BLUE: Color = [0.1, 0.35, 0.95];
pub const AMBER: Color = [1.0, 0.45, 0.05];
pub const ORANGE: Color = [1.0, 0.42, 0.04];
pub const GOLD: Color = [1.0, 0.76, 0.12];
pub const CYAN: Color = [0.2, 0.72, 1.0];
const CHROME: Color = [0.86, 0.88, 0.92];
const STEEL: Color = [0.5, 0.53, 0.58];
const SHADE: Color = [0.2, 0.21, 0.25];
const DARK: Color = [0.06, 0.06, 0.08];
const WHITE: Color = [1.0, 1.0, 1.0];
const PEEL: Color = [1.0, 0.83, 0.1];
const FLESH: Color = [1.0, 0.95, 0.72];
const STEM: Color = [0.4, 0.27, 0.08];

/// What the middle of a hubcap says about its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Straight on.
    Arrow,
    /// Aims at somebody.
    Target,
    /// Goes for the first.
    Crown,
    /// Says nothing.
    Nut,
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn points<const N: usize>(p: [(f32, f32); N]) -> [Vec2; N] {
    p.map(|(x, y)| Vec2::new(x, y))
}

/// A wheel cover, radius 1: chrome rim, seven coloured blades with gaps between them, a flat middle for the mark.
pub fn hubcap(color: Color, mark: Mark) -> Shape {
    const BLADES: f32 = 7.0;
    const RINGS: [f32; 12] = [0.0, 0.4, 0.44, 0.5, 0.57, 0.65, 0.73, 0.79, 0.83, 0.9, 0.96, 1.0];
    let mut s = Shape::relief(&RINGS, 112, DARK, |r, a| {
        if r <= 0.42 {
            (0.34, mix(color, WHITE, 0.12))
        } else if r <= 0.45 {
            (0.33, CHROME)
        } else if r >= 0.8 {
            // Polished: the dark horizon runs around the rim, and the edge to the road lies in the shade.
            let band = 1.0 - ((r - 0.9) / 0.1).abs();
            (0.14 + 0.1 * (1.0 - ((r - 0.9) / 0.1).powi(2)).max(0.0), mix(if r > 0.9 { SHADE } else { STEEL }, WHITE, smooth(0.1, 0.75, band)))
        } else {
            let wave = ((a * BLADES / TAU + 0.35 * r).fract() - 0.5).abs() * 2.0;
            let gap = smooth(0.62, 0.8, wave);
            (0.33 - 0.17 * (r - 0.45) / 0.35 - 0.1 * gap, mix(color, DARK, gap))
        }
    });
    s.add(&sign(mark), Mat4::from_rotation_translation(Quat::from_rotation_x(-PI / 2.0), Vec3::Y * 0.35));
    s
}

/// The mark, half a unit high.
fn sign(mark: Mark) -> Shape {
    let mut s = Shape::default();
    match mark {
        Mark::Arrow => s.add(&arrow(WHITE), Mat4::from_scale(Vec3::splat(0.33))),
        Mark::Target => {
            let ring: Vec<(Vec3, f32)> = (0..=28).map(|i| i as f32 / 28.0 * TAU).map(|a| (Vec3::new(a.cos(), a.sin(), 0.0) * 0.22, 0.036)).collect();
            s.add(&Shape::tube(&ring, 6, |_| WHITE), Mat4::IDENTITY);
            let bar = Shape::slab(&points([(-0.036, 0.13), (0.036, 0.13), (0.036, 0.36), (-0.036, 0.36)]), Vec2::new(0.0, 0.24), 0.04, 0.008, WHITE, WHITE);
            for i in 0..4 {
                s.add(&bar, Mat4::from_rotation_z(i as f32 * PI / 2.0));
            }
            s.add(&Shape::ball(5, WHITE), Mat4::from_scale(Vec3::splat(0.06)));
        }
        Mark::Crown => {
            let p = points([(-0.3, -0.22), (0.3, -0.22), (0.34, 0.2), (0.15, 0.02), (0.0, 0.3), (-0.15, 0.02), (-0.34, 0.2)]);
            s.add(&Shape::slab(&p, Vec2::new(0.0, -0.1), 0.05, 0.015, GOLD, GOLD), Mat4::IDENTITY);
        }
        Mark::Nut => s.add(&Shape::ball(8, CHROME), Mat4::from_scale(Vec3::new(0.24, 0.24, 0.12))),
    }
    s
}

/// Straight up, one unit from the middle to the tip.
pub fn arrow(color: Color) -> Shape {
    let side = mix(color, DARK, 0.45);
    let mut s = Shape::slab(&points([(-0.8, 0.05), (0.8, 0.05), (0.0, 1.0)]), Vec2::new(0.0, 0.35), 0.14, 0.04, color, side);
    s.add(&Shape::slab(&points([(-0.32, -0.9), (0.32, -0.9), (0.32, 0.12), (-0.32, 0.12)]), Vec2::new(0.0, -0.4), 0.14, 0.04, color, side), Mat4::IDENTITY);
    s
}

/// `n` angles on top of each other that point up.
pub fn chevrons(n: usize, color: Color) -> Shape {
    let mut s = Shape::default();
    let side = mix(color, DARK, 0.4);
    for i in 0..n {
        let y = (i as f32 - (n as f32 - 1.0) / 2.0) * 0.62;
        let c = mix(color, [1.0, 0.95, 0.35], 0.75 * i as f32 / n.max(2) as f32);
        for x in [1.0, -1.0] {
            let half = points([(0.0, 0.36 + y), (0.86 * x, -0.3 + y), (0.86 * x, -0.72 + y), (0.0, -0.06 + y)]);
            s.add(&Shape::slab(&half, Vec2::new(0.43 * x, y - 0.18), 0.17, 0.05, c, side), Mat4::IDENTITY);
        }
    }
    s
}

/// Five points, every one with a ridge from the tip to the middle.
pub fn star() -> Shape {
    let rim: Vec<Vec3> = (0..10).map(|i| (Vec2::from_angle(PI / 2.0 + i as f32 * PI / 5.0) * if i % 2 == 0 { 1.0 } else { 0.46 }).extend(0.0)).collect();
    let mut s = Shape::default();
    for z in [1.0f32, -1.0] {
        let middle = Vec3::Z * z * 0.36;
        for i in 0..10 {
            // The two sides of a ridge differ, so that the edges show in any light.
            let c = if i % 2 == 0 { [1.0, 0.86, 0.3] } else { GOLD };
            s.tri([middle, rim[i], rim[(i + 1) % 10]], [c; 3], Vec3::Z * z);
        }
    }
    s
}

/// Four flaps that hang down from a stem. Two units wide.
pub fn peel() -> Shape {
    const STEPS: usize = 12;
    let mut s = Shape::default();
    let flap = |t: f32| {
        // From the stem over, down and out, the tip a little up again.
        let out = 0.1 + 1.0 * t.powf(0.8);
        let up = 0.62 * (1.0 - t).powf(1.4) + 0.12 * (PI * t).sin() + 0.1 * smooth(0.75, 1.0, t) + 0.15;
        (Vec3::new(out, up, 0.0), 0.33 * (PI * (0.16 + 0.8 * t)).sin().powf(0.8))
    };
    let row = |t: f32, side: f32, lift: f32| {
        let (p, w) = flap(t);
        // The edges bend down.
        p + Vec3::new(0.0, lift - 0.1 * side.abs(), side * w)
    };
    let ripe = |t: f32| mix(PEEL, STEM, smooth(0.88, 1.0, t));
    let mut one = Shape::default();
    for i in 0..STEPS {
        let (a, b) = (i as f32 / STEPS as f32, (i + 1) as f32 / STEPS as f32);
        for (l, r) in [(-1.0, -0.4), (-0.4, 0.4), (0.4, 1.0)] {
            let up = [row(a, l, 0.05), row(b, l, 0.05), row(b, r, 0.05), row(a, r, 0.05)];
            one.tri([up[0], up[1], up[2]], [ripe(a), ripe(b), ripe(b)], Vec3::Y);
            one.tri([up[0], up[2], up[3]], [ripe(a), ripe(b), ripe(a)], Vec3::Y);
            one.quad([row(a, l, 0.0), row(b, l, 0.0), row(b, r, 0.0), row(a, r, 0.0)], FLESH, Vec3::NEG_Y);
        }
        for side in [-1.0f32, 1.0] {
            one.quad([row(a, side, 0.0), row(b, side, 0.0), row(b, side, 0.05), row(a, side, 0.05)], FLESH, Vec3::Z * side);
        }
    }
    // Not all alike, or it looks like a flower.
    for (k, (long, off)) in [(1.0, 0.0), (0.86, 0.16), (1.06, -0.1), (0.92, 0.08)].into_iter().enumerate() {
        s.add(&one, Mat4::from_rotation_y(k as f32 * TAU / 4.0 + off) * Mat4::from_scale(Vec3::new(long, 1.0, 1.0)));
    }
    let stem = [(0.65, 0.24), (0.8, 0.2), (0.93, 0.13), (1.05, 0.1), (1.18, 0.1), (1.22, 0.085)];
    let line: Vec<(Vec3, f32)> = stem.iter().enumerate().map(|(i, (y, r))| (Vec3::new(0.015 * (i * i) as f32, *y, 0.0), *r)).collect();
    s.add(&Shape::tube(&line, 10, |i| if i >= 4 { STEM } else { PEEL }), Mat4::IDENTITY);
    s
}

/// A coat of arms, one unit from the middle to the top.
pub fn shield() -> Shape {
    let half = [(0.0, 0.98), (0.45, 0.84), (0.86, 0.8), (0.84, 0.2), (0.7, -0.3), (0.42, -0.7), (0.0, -1.0)];
    let outline = |k: f32| -> Vec<Vec2> { half.iter().map(|(x, y)| Vec2::new(*x, *y) * k).chain(half[1..6].iter().rev().map(|(x, y)| Vec2::new(-x, *y) * k)).collect() };
    let mut s = Shape::slab(&outline(1.0), Vec2::ZERO, 0.12, 0.06, CHROME, STEEL);
    s.add(&Shape::slab(&outline(0.8), Vec2::ZERO, 0.17, 0.05, CYAN, CYAN), Mat4::IDENTITY);
    s
}

/// A plate with stripes and spikes, two units wide.
pub fn trap() -> Shape {
    let mut s = Shape::default();
    let v = Vec3::new;
    for i in 0..8 {
        let (x, y) = (i as f32 * 0.25 - 1.0, i as f32 * 0.25 - 0.75);
        let c = if i % 2 == 0 { GOLD } else { DARK };
        for (h, out) in [(0.18, Vec3::Y), (0.0, Vec3::NEG_Y)] {
            s.quad([v(x, h, -0.6), v(y, h, -0.6), v(y, h, 0.6), v(x, h, 0.6)], c, out);
        }
        for z in [-0.6f32, 0.6] {
            s.quad([v(x, 0.0, z), v(y, 0.0, z), v(y, 0.18, z), v(x, 0.18, z)], c, Vec3::Z * z);
        }
    }
    for x in [-1.0f32, 1.0] {
        s.quad([v(x, 0.0, -0.6), v(x, 0.0, 0.6), v(x, 0.18, 0.6), v(x, 0.18, -0.6)], STEEL, Vec3::X * x);
    }
    let spike = Shape::tube(&[(Vec3::ZERO, 0.15), (Vec3::Y * 0.55, 0.012)], 10, |_| CHROME);
    for (x, z) in (0..4).flat_map(|i| [-0.3, 0.3].map(|z| (i as f32 * 0.5 - 0.75, z))) {
        s.add(&spike, Mat4::from_translation(v(x, 0.18, z)));
    }
    s
}

/// A bar in red and white on two feet, two units wide.
pub fn barrier() -> Shape {
    let mut s = Shape::default();
    for i in 0..6 {
        let (x, y) = (i as f32 / 3.0 - 1.0, (i + 1) as f32 / 3.0 - 1.0);
        let c = if i % 2 == 0 { RED } else { WHITE };
        // Slanted stripes between straight ends.
        let lean = |edge: usize| if edge == 0 || edge == 6 { 0.0 } else { 0.12 };
        let q = points([(x - lean(i), 0.55), (y - lean(i + 1), 0.55), (y + lean(i + 1), 1.05), (x + lean(i), 1.05)]);
        s.add(&Shape::slab(&q, (q[0] + q[2]) * 0.5, 0.09, 0.0, c, c), Mat4::IDENTITY);
    }
    for x in [-0.7, 0.7] {
        s.add(&Shape::tube(&[(Vec3::new(x, 0.0, -0.08), 0.08), (Vec3::new(x, 1.0, -0.08), 0.08)], 8, |_| STEEL), Mat4::IDENTITY);
        s.add(&Shape::tube(&[(Vec3::new(x, 0.05, -0.4), 0.07), (Vec3::new(x, 0.05, 0.4), 0.07)], 8, |_| STEEL), Mat4::IDENTITY);
    }
    s
}

/// A hook at the end of a rope.
pub fn hook() -> Shape {
    let mut line = vec![(Vec3::new(0.0, 0.45, 0.0), 0.1), (Vec3::new(0.0, 0.25, 0.0), 0.12)];
    for i in 0..=16 {
        let a = (90.0 - i as f32 * 260.0 / 16.0f32).to_radians();
        line.push((Vec3::new(0.42 * a.cos(), -0.28 + 0.42 * a.sin(), 0.0), 0.14 - 0.0075 * i as f32));
    }
    let mut s = Shape::tube(&line, 12, |_| CHROME);
    s.add(&Shape::ball(8, RED), Mat4::from_scale_rotation_translation(Vec3::new(0.24, 0.17, 0.24), Quat::IDENTITY, Vec3::Y * 0.5));
    let rope: Vec<(Vec3, f32)> = (0..=8).map(|i| (Vec3::new(0.05 * (i as f32).sin(), 0.6 + i as f32 * 0.06, 0.0), 0.06)).collect();
    s.add(&Shape::tube(&rope, 8, |i| if i % 2 == 0 { AMBER } else { STEM }), Mat4::IDENTITY);
    s
}

/// What is in an item box: a hubcap that stands upright and looks the same from both sides. One unit wide.
pub fn in_the_box() -> Shape {
    let mut s = Shape::default();
    for turn in [PI / 2.0, -PI / 2.0] {
        s.add(&hubcap([1.0, 0.36, 0.62], Mark::Nut), Mat4::from_rotation_x(turn) * Mat4::from_scale(Vec3::splat(0.5)));
    }
    s
}

/// Where the fuse of [`bomb`] burns.
pub const FUSE_END: Vec3 = Vec3::new(0.45, 2.65, 0.0);

/// A dark ball with a band and a burning fuse. Stands on the ground, two units wide.
pub fn bomb() -> Shape {
    let mut s = Shape::default();
    // Dark lacquer with a red band. It rolls, so what shines on it is drawn with it and not painted on.
    let ball: Vec<(Vec3, f32)> = (0..=24).map(|i| (i as f32 / 24.0 * TAU / 2.0).sin_cos()).map(|(s, c)| (Vec3::Y * (1.0 - c), s.max(1e-4))).collect();
    let steel = |i: usize| match i {
        12 | 13 => [0.85, 0.12, 0.08],
        _ => [0.12, 0.125, 0.15],
    };
    s.add(&Shape::tube(&ball, 32, steel), Mat4::IDENTITY);
    let neck: Vec<(Vec3, f32)> = [(1.9, 0.3), (2.14, 0.3)].map(|(y, r)| (Vec3::Y * y, r)).into();
    s.add(&Shape::tube(&neck, 16, |_| CHROME), Mat4::IDENTITY);
    let fuse: Vec<(Vec3, f32)> = (0..6).map(|i| (Vec3::new(0.09 * (i * i) as f32 * 0.2, 2.1 + 0.11 * i as f32, 0.0), 0.07)).collect();
    s.add(&Shape::tube(&fuse, 8, |_| [0.8, 0.7, 0.5]), Mat4::IDENTITY);
    let tip = fuse[5].0;
    s.add(&Shape::ball(6, [1.0, 0.75, 0.15]), Mat4::from_translation(tip) * Mat4::from_scale(Vec3::splat(0.18)));
    s
}

/// A thin ring of radius 1 that lies flat.
pub fn ring() -> Shape {
    let line: Vec<(Vec3, f32)> = (0..=64).map(|i| (i as f32 / 64.0 * TAU).sin_cos()).map(|(s, c)| (Vec3::new(c, 0.0, s), 0.018)).collect();
    Shape::tube(&line, 8, |_| WHITE)
}

/// The model of what flies or lies there; none for what only happens to the car.
pub fn thing(item: Item) -> Option<Shape> {
    Some(match item {
        Item::Dart | Item::Volley => hubcap(GREEN, Mark::Arrow),
        Item::Tracer => hubcap(RED, Mark::Target),
        Item::Comet => hubcap(BLUE, Mark::Crown),
        Item::Recoil => hubcap(AMBER, Mark::Arrow),
        Item::Oil => peel(),
        Item::Clamp => trap(),
        Item::Fence => barrier(),
        Item::Winch => hook(),
        Item::Bomb => bomb(),
        // Around the car while it works.
        Item::Surge => star(),
        Item::Boost | Item::Shield => return None,
    })
}

/// The model in front of a camera that looks along -Z, inside the unit circle or a little more.
pub fn posed(item: Item) -> Shape {
    let mut s = Shape::default();
    let size = |k: f32| Mat4::from_scale(Vec3::splat(k));
    // Seen half from above; the mark stays upright.
    let tilt = Mat4::from_rotation_z(-0.12) * Mat4::from_rotation_y(0.38) * Mat4::from_rotation_x(1.12);
    let own = thing(item).unwrap_or_default();
    match item {
        Item::Dart | Item::Tracer | Item::Comet => s.add(&own, tilt * size(0.98)),
        // It flies to the rear.
        Item::Recoil => s.add(&own, tilt * Mat4::from_rotation_y(PI) * size(0.98)),
        Item::Volley => {
            for (x, y, z, turn) in [(-0.43, -0.3, -0.5, 0.25), (0.43, -0.3, 0.0, -0.25), (0.0, 0.42, -1.0, 0.0)] {
                s.add(&own, Mat4::from_translation(Vec3::new(x, y, z)) * Mat4::from_rotation_z(turn) * tilt * size(0.6));
            }
        }
        Item::Boost => s.add(&chevrons(2, ORANGE), Mat4::from_rotation_y(-0.3) * Mat4::from_rotation_x(-0.15) * Mat4::from_translation(Vec3::Y * 0.18)),
        Item::Surge => s.add(&star(), Mat4::from_translation(Vec3::Y * -0.06) * Mat4::from_rotation_y(-0.3) * size(1.02)),
        Item::Shield => s.add(&shield(), Mat4::from_rotation_y(-0.35) * size(0.96)),
        Item::Oil => s.add(&own, Mat4::from_translation(Vec3::Y * -0.62) * Mat4::from_rotation_x(0.42) * Mat4::from_rotation_y(0.45) * size(0.94)),
        Item::Clamp => s.add(&own, Mat4::from_translation(Vec3::Y * -0.25) * Mat4::from_rotation_x(0.6) * Mat4::from_rotation_y(0.5) * size(0.9)),
        Item::Fence => s.add(&own, Mat4::from_translation(Vec3::Y * -0.6) * Mat4::from_rotation_x(0.2) * Mat4::from_rotation_y(-0.35) * size(0.95)),
        Item::Bomb => s.add(&own, Mat4::from_translation(Vec3::new(-0.08, -0.96, 0.0)) * Mat4::from_rotation_x(0.12) * size(0.72)),
        Item::Winch => s.add(&own, Mat4::from_translation(Vec3::Y * -0.15) * size(0.95)),
    }
    s
}
