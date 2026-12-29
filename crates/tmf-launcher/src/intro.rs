//! The start of the launcher: the logo comes out of streaks of light, then the window behind it appears. The launcher is
//! already running underneath; a click or a key ends it at once.

use egui::{Align2, Color32, ColorImage, Context, Event, FontId, Id, Order, Pos2, Rect, Sense, TextureHandle, TextureOptions, pos2, vec2};

use crate::branding::APP_NAME;

const LIGHT: &[u8] = include_bytes!("../../../assets/brand/opentmf-light.jpg");
const ICON: &[u8] = include_bytes!("../../../assets/brand/opentmf-icon-256.png");
/// When the window behind begins to show, and how long that takes (s).
const LEAVE: f32 = 1.15;
const LEAVING: f32 = 0.4;
/// The program loads during the first frames; a slow one must not skip a part.
const LONGEST_FRAME: f32 = 0.034;

pub struct Intro {
    at: f32,
    last: Option<f64>,
    pictures: Option<[TextureHandle; 2]>,
}

impl Intro {
    /// `None` when Windows shows no animations.
    pub fn new() -> Option<Intro> {
        crate::system::animations_on().then(|| Intro::at(0.0))
    }

    pub fn at(at: f32) -> Intro {
        Intro { at, last: None, pictures: None }
    }
}

fn load(ctx: &Context, name: &str, file: &[u8]) -> Option<TextureHandle> {
    let img = image::load_from_memory(file).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(ctx.load_texture(name, ColorImage::from_rgba_unmultiplied(size, img.as_raw()), TextureOptions::LINEAR))
}

/// 0 to 1 while `t` goes from `a` to `b`, slower towards the end.
fn ease(a: f32, b: f32, t: f32) -> f32 {
    1.0 - (1.0 - ((t - a) / (b - a)).clamp(0.0, 1.0)).powi(3)
}

/// The part of the picture that covers `full`, `zoom` times as large.
fn cover(full: Rect, picture: egui::Vec2, zoom: f32) -> Rect {
    let k = (full.width() / picture.x).max(full.height() / picture.y) * zoom;
    Rect::from_center_size(pos2(0.5, 0.5), vec2(full.width() / (picture.x * k), full.height() / (picture.y * k)))
}

/// Draws the intro over everything; `None` afterwards. `still`: a picture of this moment, time stands.
pub fn show(intro: &mut Option<Intro>, ctx: &Context, still: bool) {
    let Some(i) = intro else { return };
    if i.pictures.is_none() {
        i.pictures = load(ctx, "intro-light", LIGHT).zip(load(ctx, "intro-icon", ICON)).map(|(a, b)| [a, b]);
    }
    let Some([light, icon]) = &i.pictures else {
        *intro = None;
        return;
    };
    let (now, skip) = ctx.input(|x| (x.time, x.events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. } | Event::Key { pressed: true, .. }))));
    if !still {
        i.at += ((now - i.last.replace(now).unwrap_or(now)) as f32).clamp(0.0, LONGEST_FRAME);
        if skip {
            i.at = i.at.max(LEAVE);
        }
    }
    let (t, out) = (i.at, ((i.at - LEAVE) / LEAVING).clamp(0.0, 1.0));
    if out >= 1.0 {
        *intro = None;
        return;
    }
    let full = ctx.content_rect();
    egui::Area::new(Id::unique("intro")).order(Order::Foreground).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        // Nothing underneath gets the click.
        ui.allocate_rect(full, Sense::click_and_drag());
        let p = ui.painter();
        let shown = 1.0 - out * out;
        p.rect_filled(full, 0.0, Color32::from_rgb(10, 8, 22).gamma_multiply(shown));
        let [w, h] = light.resolution();
        let zoom = 1.0 + 0.14 * t + 0.5 * out * out;
        p.image(light.id(), full, cover(full, vec2(w as f32, h as f32), zoom), Color32::WHITE.gamma_multiply(ease(0.0, 0.3, t) * shown));
        let here = 1.0 - ease(0.0, 0.7, out);
        let side = 150.0 * (0.72 + 0.28 * ease(0.08, 0.6, t) + 0.3 * out);
        let middle = full.center() - vec2(0.0, 24.0);
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        p.image(icon.id(), Rect::from_center_size(middle, vec2(side, side)), whole, Color32::WHITE.gamma_multiply(ease(0.08, 0.4, t) * here));
        let word = ease(0.4, 0.85, t);
        let at = middle + vec2(0.0, 118.0 + 14.0 * (1.0 - word));
        p.text(at, Align2::CENTER_CENTER, APP_NAME, FontId::proportional(34.0), Color32::WHITE.gamma_multiply(word * here));
    });
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &Context, intro: &mut Option<Intro>, time: f64, events: Vec<Event>) {
        let raw = egui::RawInput { time: Some(time), events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1240.0, 780.0))), ..Default::default() };
        ctx.run_ui(raw, |ui| show(intro, ui.ctx(), false)).textures_delta.clear();
    }

    #[test]
    fn it_ends_by_itself_and_a_key_ends_it_sooner() {
        let frames = |key: bool| {
            let (ctx, mut intro) = (crate::theme::context(), Some(Intro::at(0.0)));
            for n in 0..400 {
                let press = Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
                frame(&ctx, &mut intro, f64::from(n) / 60.0, if key && n == 5 { vec![press] } else { Vec::new() });
                if intro.is_none() {
                    return n;
                }
            }
            panic!("it never ends");
        };
        assert!((85..=100).contains(&frames(false)));
        assert!(frames(true) < 35);
    }

    #[test]
    fn the_picture_covers_every_window() {
        for size in [vec2(1240.0, 780.0), vec2(600.0, 1400.0), vec2(3440.0, 900.0)] {
            let uv = cover(Rect::from_min_size(Pos2::ZERO, size), vec2(1920.0, 1080.0), 1.0);
            assert!(uv.min.x >= -1e-4 && uv.min.y >= -1e-4 && uv.max.x <= 1.0001 && uv.max.y <= 1.0001, "{uv:?}");
        }
    }
}
