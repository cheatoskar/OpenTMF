//! The large picture of each half: on the start page, and as a strip on the others. To change one, put another 16:9 JPEG in
//! its place under `assets/hero/` and set the part that has to stay in view.

use egui::epaint::{RectShape, Vertex, WHITE_UV};
use egui::{Color32, ColorImage, Context, CornerRadius, Id, Mesh, Painter, Pos2, Rect, Shape, TextureHandle, TextureOptions, Vec2, pos2, vec2};

use crate::edition::Edition;
use crate::theme::INK;
use crate::widgets::alpha;

struct Hero {
    file: &'static [u8],
    /// Which part stays in view when the picture is cut, 0 to 1 from the left and the top: start page, strip.
    focus: [Vec2; 2],
}

fn hero(e: Edition) -> Hero {
    match e {
        Edition::Original => Hero { file: include_bytes!("../assets/hero/original.jpg"), focus: [vec2(0.5, 0.5), vec2(0.5, 0.34)] },
        Edition::Mods => Hero { file: include_bytes!("../assets/hero/mods.jpg"), focus: [vec2(0.72, 0.6), vec2(0.7, 0.6)] },
    }
}

fn texture(ctx: &Context, e: Edition) -> Option<TextureHandle> {
    let key = Id::unique(("hero", crate::edition::word(e)));
    if let Some(known) = ctx.data(|d| d.get_temp::<Option<TextureHandle>>(key)) {
        return known;
    }
    let tex = image::load_from_memory(hero(e).file).ok().map(|img| {
        let img = img.to_rgb8();
        let size = [img.width() as usize, img.height() as usize];
        ctx.load_texture(format!("hero-{}", crate::edition::word(e)), ColorImage::from_rgb(size, img.as_raw()), TextureOptions::LINEAR)
    });
    ctx.data_mut(|d| d.insert_temp(key, tex.clone()));
    tex
}

/// The part of a picture of the shape `has` that fills `size` without distortion, as near to `focus` as it can be.
pub fn part(has: f32, size: Vec2, focus: Vec2) -> Rect {
    let wants = size.x / size.y.max(1.0);
    let part = if wants > has { vec2(1.0, has / wants) } else { vec2(wants / has, 1.0) };
    Rect::from_min_size(pos2((1.0 - part.x) * focus.x, (1.0 - part.y) * focus.y), part)
}

fn picture(p: &Painter, e: Edition, rect: Rect, focus: Vec2) {
    let Some(tex) = texture(p.ctx(), e) else { return };
    let [w, h] = tex.resolution();
    p.add(RectShape::filled(rect, CornerRadius::ZERO, Color32::WHITE).with_texture(tex.id(), part(w as f32 / h as f32, rect.size(), focus)));
}

/// The picture of the start page over `rect`, with its shade.
pub fn large(p: &Painter, e: Edition, rect: Rect, darker: bool) {
    picture(p, e, rect, hero(e).focus[0]);
    shade(p, rect, darker);
}

/// Lets a picture run out into the ground of the window to the left and below, where words stand on it.
pub fn shade(p: &Painter, rect: Rect, darker: bool) {
    const LEFT: [(f32, u8); 4] = [(0.0, 0xF4), (0.28, 0xDC), (0.48, 0x84), (0.72, 0)];
    const DARKER: [(f32, u8); 4] = [(0.0, 0xF4), (0.5, 0xE0), (0.8, 0xA0), (1.0, 0x60)];
    // All ground before the row of tracks begins, without an edge at either end.
    const RUN: [f32; 2] = [0.40, 0.89];
    const STEPS: usize = 16;
    let below: Vec<(f32, u8)> = [(0.0, 0x40), (0.12, 0)]
        .into_iter()
        .chain((0..=STEPS).map(|i| {
            let t = i as f32 / STEPS as f32;
            (egui::lerp(RUN[0]..=RUN[1], t), (255.0 * t * t * (3.0 - 2.0 * t)).round() as u8)
        }))
        .chain([(1.0, 0xFF)])
        .collect();
    let mut m = Mesh::default();
    let mut bands = |steps: &[(f32, u8)], across: bool| {
        let first = m.vertices.len() as u32;
        for (at, a) in steps {
            let ends = if across {
                let x = egui::lerp(rect.x_range(), *at);
                [pos2(x, rect.top()), pos2(x, rect.bottom())]
            } else {
                let y = egui::lerp(rect.y_range(), *at);
                [pos2(rect.left(), y), pos2(rect.right(), y)]
            };
            m.vertices.extend(ends.map(|pos| Vertex { pos, uv: WHITE_UV, color: alpha(INK, *a) }));
        }
        for k in (0..steps.len() as u32 - 1).map(|i| first + i * 2) {
            m.indices.extend([k, k + 1, k + 3, k, k + 3, k + 2]);
        }
    };
    bands(if darker { &DARKER } else { &LEFT }, true);
    bands(&below, false);
    p.add(Shape::mesh(m));
}

/// The strip at the top of the other pages: the picture to the right, running out into the ground.
pub fn strip(p: &Painter, e: Edition, rect: Rect) {
    let w = (rect.width() * 0.62).min(rect.height() * 11.0);
    let pic = Rect::from_min_max(pos2(rect.right() - w, rect.top()), rect.max);
    picture(p, e, pic, hero(e).focus[1]);
    let mut m = Mesh::default();
    let mut edge = |x: f32, a: u8| {
        for y in [pic.top(), pic.bottom()] {
            m.vertices.push(Vertex { pos: Pos2::new(pic.left() + x * pic.width(), y), uv: WHITE_UV, color: alpha(INK, a) });
        }
    };
    [(0.0, 255), (0.12, 0xF6), (0.4, 0xB0), (0.8, 0x10), (1.0, 0)].into_iter().for_each(|(x, a)| edge(x, a));
    for i in 0..4u32 {
        let k = i * 2;
        m.indices.extend([k, k + 1, k + 3, k, k + 3, k + 2]);
    }
    p.add(Shape::mesh(m));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_half_has_a_wide_picture() {
        for e in crate::edition::BOTH {
            let img = image::load_from_memory(hero(e).file).expect("a picture");
            assert!(img.width() >= 1280 && (img.width() * 9).abs_diff(img.height() * 16) <= 16, "{e:?}: {}x{}", img.width(), img.height());
        }
    }

    #[test]
    fn a_picture_keeps_its_shape_and_its_focus() {
        for size in [vec2(1240.0, 454.0), vec2(300.0, 600.0), vec2(760.0, 92.0)] {
            let uv = part(16.0 / 9.0, size, vec2(1.0, 0.0));
            assert!((uv.width() * 16.0 / 9.0 / uv.height() - size.x / size.y).abs() < 0.01, "{size:?}");
            assert!(uv.min.x >= 0.0 && uv.max.x <= 1.0001 && uv.min.y == 0.0 && uv.max.y <= 1.0001);
        }
    }
}
