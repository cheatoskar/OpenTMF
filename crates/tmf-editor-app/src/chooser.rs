//! The MediaTracker's colour chooser (`CControlColorChooser2`): hue bar and saturation/value field, for the colour of a
//! text (`TextColorChooser`), of a fade (`TransFadeColorChooser`) and of triangle corners.

use egui::{Rect, Sense, Vec2};

use crate::orig::{Map, Panel};
use crate::painter::{draw_chooser, hsv, to_hsv};

/// Hue, saturation and value, 0..1 each.
pub type Hsv = (f32, f32, f32);

pub fn to_bytes(c: &[f32]) -> [u8; 3] {
    [0, 1, 2].map(|i| (c[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

pub fn to_floats(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| f32::from(v) / 255.0)
}

/// The two parts of the chooser in `frame`. They are centred on their position; their sizes come from chunk 0x0701e002.
pub fn parts(panel: &Panel, map: &Map, frame: &str) -> Option<(Rect, Rect)> {
    let part = |id: &str, w: f32, h: f32| {
        let p = panel.root.find(frame)?.find(id)?.pos;
        Some(map.menu_rect([p[0] - w * 0.5, p[1] - h * 0.5, p[0] + w * 0.5, p[1] + h * 0.5]))
    };
    Some((part("ColorChooserHue", 0.25, 0.025)?, part("ColorChooserSV", 0.25, 0.175)?))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// A click or drag begins: the moment for an undo step.
    pub begins: bool,
    pub changed: bool,
}

/// Draws the chooser at `at` and lets the pointer move its cursors while `active`.
pub fn ui(ui: &mut egui::Ui, (hue, sv): (Rect, Rect), at: &mut Hsv, id: &str, active: bool) -> Change {
    let unit = Vec2::new(sv.width() / 0.25, sv.height() / 0.175);
    draw_chooser(ui.painter(), hue, sv, unit, *at);
    let mut out = Change::default();
    if !active {
        return out;
    }
    for (rect, bar) in [(hue, true), (sv, false)] {
        let r = ui.interact(rect, egui::Id::unique((id, bar)), Sense::click_and_drag());
        out.begins |= r.drag_started() || r.clicked();
        if (r.dragged() || r.clicked())
            && let Some(q) = r.interact_pointer_pos()
        {
            let x = ((q.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            if bar {
                at.0 = x;
            } else {
                at.1 = x;
                at.2 = 1.0 - ((q.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
            }
            out.changed = true;
        }
    }
    out
}

/// Cursors for `colour`; `now` stays when it already shows that colour (greys and black have no hue of their own).
pub fn follow(now: Hsv, colour: [u8; 3]) -> Hsv {
    if hsv(now.0, now.1, now.2) == colour { now } else { to_hsv(colour) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference images 12 and 19: black and white stand on cyan, the middle of the bar.
    #[test]
    fn greys_stand_in_the_middle_of_the_bar() {
        assert_eq!(to_hsv([255, 255, 255]), (0.5, 0.0, 1.0));
        assert_eq!(to_hsv([0, 0, 0]), (0.5, 0.0, 0.0));
        assert_eq!(follow((0.2, 0.3, 0.0), [0, 0, 0]), (0.2, 0.3, 0.0), "the cursors stay where they were put");
        assert_eq!(follow((0.2, 0.3, 1.0), [255, 0, 0]), (0.0, 1.0, 1.0));
    }
}
