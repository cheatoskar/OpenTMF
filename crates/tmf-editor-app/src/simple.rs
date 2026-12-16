//! The simple editor's interface (`Interface\Mobil\Control\Frame\FrameEditorSimple.Frame.Gbx`).
//!
//! Positions come from that frame (read with `menu-dump`): the
//! scene is the unit square, x is mirrored (menu convention), a control's box is
//! `[cx, cy, cz, hx, hy, hz]` around `pos + (cx, cy)`, and the frame's children hang below
//! `FrameContent` at (1, 1). The frame is stretched over the window like the advanced bar.

use egui::{Color32, Pos2, Rect, RichText};

use tmf_menu::scene::Catalog;

use crate::state::EditorState;
use crate::ui::{HudInfo, UiAction, ViewFlags, format_time};

type Icons = std::collections::HashMap<String, egui::TextureHandle>;

/// Stand-ins when the style sheet is missing.
const WINDOW: Color32 = Color32::from_rgb(88, 90, 92);
const WINDOW_EDGE: Color32 = Color32::from_rgb(150, 152, 154);
const WELL: Color32 = Color32::from_rgb(184, 186, 186);
const INK: Color32 = Color32::from_rgb(18, 18, 18);
const TILE_ON: Color32 = Color32::from_rgb(235, 235, 235);
/// The entries' text: white in the reference capture of the original; `TextValueSmall` of the
/// style sheet is not used here.
const TEXT: Color32 = Color32::WHITE;
/// Text height of the entries as a share of the window height: the reference's "Unbenannt" is 17 of 1372 pixels
/// from the top of the b to the baseline, about 0.72 of the font size.
const TEXT_SIZE: f32 = 17.0 / 1372.0 / 0.72;
/// In the menus' font: the entries' style `TextValueSmall` (size 0.04 of the 1.5 high menu space, format `$s`).
const MENU_TEXT_SIZE: f32 = 0.04 / 1.5;
/// Corner size of the 9-slice window backgrounds as a share of the window height (reference: corners of about
/// 17 of 1372 pixels; the small save/quit tab is a full pill). The style's own border value is not read [V].
const SLICE: f32 = 17.0 / 1372.0;

/// Scene unit square to the window: centre and half size of a control, x mirrored.
struct Space {
    screen: Rect,
}

impl Space {
    fn rect(&self, cx: f32, cy: f32, hx: f32, hy: f32) -> Rect {
        let (w, h) = (self.screen.width(), self.screen.height());
        let c = Pos2::new(self.screen.left() + (1.0 - cx) / 2.0 * w, self.screen.top() + (1.0 - cy) / 2.0 * h);
        Rect::from_center_size(c, egui::vec2(hx * w, hy * h))
    }
}

// Controls of the frame: centre (mirrored scene x already applied, i.e. as the abs x of the frame) and half size.
const INFO_BAR: (f32, f32, f32, f32) = (0.0, 0.961, 1.0, 0.039);
const ICON_CHALLENGE: (f32, f32) = (0.953, 0.961);
const ENTRY_CHALLENGE: (f32, f32, f32) = (0.656, 0.961, 0.2656);
const ICON_AUTHOR: (f32, f32) = (0.219, 0.961);
const ENTRY_AUTHOR: (f32, f32, f32) = (-0.094, 0.961, 0.281);
const ICON_TIME: (f32, f32) = (-0.734, 0.961);
const ENTRY_TIME: (f32, f32, f32) = (-0.875, 0.961, 0.109);
const ICON_HALF: f32 = 0.031;
const CAMERA_BG: (f32, f32, f32, f32) = (-0.883, -0.899, 0.117, 0.1016);
const CAMERA_ICON: (f32, f32, f32) = (-0.883, -0.8967, 0.039);
const CAMERA_UP: (f32, f32) = (-0.883, -0.844);
const CAMERA_DOWN: (f32, f32) = (-0.883, -0.953);
const CAMERA_LEFT: (f32, f32) = (-0.820, -0.899);
const CAMERA_RIGHT: (f32, f32) = (-0.945, -0.899);
const STRIP_BG: (f32, f32, f32, f32) = (-0.039, -0.898, 0.7266, 0.1016);
const STRIP_WELL: (f32, f32, f32, f32) = (-0.039, -0.898, 0.711, 0.086);
const BUTTONS_BG: (f32, f32, f32, f32) = (0.844, -0.851, 0.156, 0.1016);
const BUTTONS_SMALL_BG: (f32, f32, f32, f32) = (0.922, -0.766, 0.078, 0.031);
const SAVE: (f32, f32) = (0.891, -0.766);
const QUIT: (f32, f32) = (0.953, -0.766);
const VALIDATE: (f32, f32) = (0.914, -0.898);
const ERASE: (f32, f32) = (0.773, -0.898);
const SMALL_HALF: f32 = 0.031;
const BIG_HALF: f32 = 0.0703;

/// Centre of `ButtonBlockIcon<n>` (n from 1): frame origin 0.6875, child offset -0.03125 - 0.15625 (n - 1), box offset -0.0703.
fn slot_centre(n: usize) -> (f32, f32) {
    (0.586 - 0.15625 * (n as f32 - 1.0), -0.898)
}

/// An atlas cell as a 9-slice like the menu renderer draws bordered icons (`tmf_menu::scene::nine_slice`): the
/// four quadrants of the cell are the corners (`b` points), the middle lines stretch. Straight alpha over the scene:
/// the strip's `BgIcons` over `BgWindow3` then gives the reference's grey (132 against 189 x 0.62 + 42 x 0.38).
fn nine_slice(ui: &egui::Ui, t: &egui::TextureHandle, r: Rect, b: f32) {
    let b = b.min(r.width() * 0.5).min(r.height() * 0.5);
    let xs = [r.left(), r.left() + b, r.right() - b, r.right()];
    let ys = [r.top(), r.top() + b, r.bottom() - b, r.bottom()];
    let uv = [0.0, 0.5, 0.5, 1.0];
    let mut mesh = egui::epaint::Mesh::with_texture(t.id());
    for j in 0..3 {
        for i in 0..3 {
            let rect = Rect::from_min_max(Pos2::new(xs[i], ys[j]), Pos2::new(xs[i + 1], ys[j + 1]));
            mesh.add_rect_with_uv(rect, Rect::from_min_max(Pos2::new(uv[i], uv[j]), Pos2::new(uv[i + 1], uv[j + 1])), Color32::WHITE);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// `Bgs1` / `BgWindow3`, the frame's window background.
fn window(ui: &egui::Ui, icons: &Icons, r: Rect) {
    match icons.get("ui:BgWindow3") {
        Some(t) => nine_slice(ui, t, r, SLICE * ui.ctx().content_rect().height()),
        None => {
            ui.painter().rect(r, 8.0, WINDOW, egui::Stroke::new(2.0, WINDOW_EDGE), egui::StrokeKind::Inside);
        }
    }
}

/// A quad of the frame: its picture fills the control's box, which stretches with the window like the frame.
fn icon_in(ui: &egui::Ui, icons: &Icons, key: &str, r: Rect) -> bool {
    let Some(t) = icons.get(key) else { return false };
    ui.painter().image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    true
}

/// A button of the frame: its icon (or a label when the style sheet is missing) and a hover text.
#[allow(clippy::too_many_arguments)]
fn button(ui: &mut egui::Ui, icons: &Icons, id: &str, r: Rect, key: &str, label: &str, hint: &str, on: bool) -> egui::Response {
    let resp = ui.interact(r, egui::Id::unique(("simple", id)), egui::Sense::click());
    if on || resp.hovered() {
        ui.painter().rect_filled(r.shrink(2.0), 6.0, if on { Color32::from_rgb(120, 110, 40) } else { Color32::from_rgb(110, 112, 116) });
    }
    if !icon_in(ui, icons, key, r) {
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(14.0), Color32::WHITE);
    }
    resp.on_hover_text(hint)
}

#[allow(clippy::too_many_arguments)]
pub fn ui(
    ui: &mut egui::Ui,
    st: &EditorState,
    _hud: &HudInfo,
    _view: &mut ViewFlags,
    icons: &Icons,
    tr: &Catalog,
    name: &mut String,
    out: &mut Vec<UiAction>,
    panels: &mut Vec<Rect>,
    mut orig: Option<&mut crate::orig::OrigUi>,
) {
    let screen = ui.max_rect();
    let sp = Space { screen };
    let t = |msgid: &str| tr.tr(msgid).replace('\n', " ");
    let Some(slots) = st.simple.as_ref() else { return };
    let can_drive = st.map.is_complete(&st.cat);

    // FrameInfos: challenge name (editable), author, author time.
    let bar = sp.rect(INFO_BAR.0, INFO_BAR.1, INFO_BAR.2 * 2.0 / 2.0, INFO_BAR.3);
    let r = egui::Area::new(egui::Id::unique("simple-info")).constrain(false).fixed_pos(bar.min).fade_in(false).show(ui.ctx(), |ui| {
        ui.allocate_exact_size(bar.size(), egui::Sense::hover());
        window(ui, icons, bar);
        // The entries (`TextValueSmall`) have no background of their own: only `QuadBgChallengeInfo` spans the bar.
        let font = egui::FontId::proportional((TEXT_SIZE * screen.height()).max(9.0));
        for (key, (x, y)) in [("ui:Challenge", ICON_CHALLENGE), ("ui:Author", ICON_AUTHOR), ("ui:AuthorTime", ICON_TIME)] {
            icon_in(ui, icons, key, sp.rect(x, y, ICON_HALF, ICON_HALF));
        }
        let entry = |c: (f32, f32, f32)| sp.rect(c.0, c.1, c.2, ICON_HALF);
        // In the menus' font when the interface data is loaded (egui's text only while the name is edited).
        let menu_size = MENU_TEXT_SIZE * screen.height();
        let mut text = |ui: &egui::Ui, s: &str, at: Pos2| {
            if orig.as_deref_mut().and_then(|o| o.text(ui.painter(), s, at, menu_size, 1.0, TEXT, true)).is_none() {
                ui.painter().text(at + egui::vec2(4.0, 0.0), egui::Align2::LEFT_CENTER, s, font.clone(), TEXT);
            }
        };
        let r_name = entry(ENTRY_CHALLENGE);
        let name_id = egui::Id::unique("simple-name");
        let editing = ui.memory(|m| m.has_focus(name_id));
        let edit = ui.put(
            r_name,
            egui::TextEdit::singleline(name).id(name_id).frame(egui::Frame::NONE).font(font.clone()).text_color(if editing { TEXT } else { Color32::TRANSPARENT }),
        );
        if !editing {
            text(ui, name, r_name.left_center());
        }
        if edit.lost_focus() && !name.trim().is_empty() && name.trim() != st.map.challenge.name {
            out.push(UiAction::Rename(name.trim().to_string()));
        } else if !edit.has_focus() && *name != st.map.challenge.name {
            name.clone_from(&st.map.challenge.name);
        }
        let r_author = entry(ENTRY_AUTHOR);
        text(ui, &crate::ui::author_of(st), r_author.left_center());
        let r_time = entry(ENTRY_TIME);
        let p = &st.map.challenge.parameters;
        let validated = st.is_validated() && p.author_time > 0;
        let time = if validated { format_time(p.author_time as u64) } else { "???".into() };
        text(ui, &time, r_time.left_center());
        if validated {
            ui.interact(r_time, egui::Id::unique("simple-time"), egui::Sense::hover()).on_hover_text(format!(
                "gold {}  silver {}  bronze {}",
                format_time(p.gold as u64),
                format_time(p.silver as u64),
                format_time(p.bronze as u64)
            ));
        }
    });
    panels.push(r.response.rect);

    // FrameCamera: the camera pad.
    let r = egui::Area::new(egui::Id::unique("simple-camera")).constrain(false).fixed_pos(sp.rect(CAMERA_BG.0, CAMERA_BG.1, CAMERA_BG.2, CAMERA_BG.3).min).fade_in(false).show(ui.ctx(), |ui| {
        let bg = sp.rect(CAMERA_BG.0, CAMERA_BG.1, CAMERA_BG.2, CAMERA_BG.3);
        ui.allocate_exact_size(bg.size(), egui::Sense::hover());
        window(ui, icons, bg);
        let step = 0.3;
        let small = |c: (f32, f32)| sp.rect(c.0, c.1, SMALL_HALF * 2.0 / 2.0, SMALL_HALF);
        for (id, c, key, label, a) in [
            ("up", CAMERA_UP, "ui:Up", "^", UiAction::Orbit(0.0, step)),
            ("down", CAMERA_DOWN, "ui:Down", "v", UiAction::Orbit(0.0, -step)),
            ("left", CAMERA_LEFT, "ui:Left", "<", UiAction::Orbit(-step, 0.0)),
            ("right", CAMERA_RIGHT, "ui:Right", ">", UiAction::Orbit(step, 0.0)),
        ] {
            if button(ui, icons, id, small(c), key, label, "camera", false).clicked() {
                out.push(a);
            }
        }
        let ci = sp.rect(CAMERA_ICON.0, CAMERA_ICON.1, CAMERA_ICON.2, CAMERA_ICON.2);
        icon_in(ui, icons, "ui:Camera", ci);
    });
    panels.push(r.response.rect);

    // FrameButtons: save, quit, validate, bulldoze.
    let r = egui::Area::new(egui::Id::unique("simple-buttons")).constrain(false).fixed_pos(sp.rect(BUTTONS_BG.0, BUTTONS_BG.1, BUTTONS_BG.2, BUTTONS_BG.3).min).fade_in(false).show(ui.ctx(), |ui| {
        let bg = sp.rect(BUTTONS_BG.0, BUTTONS_BG.1, BUTTONS_BG.2, BUTTONS_BG.3);
        ui.allocate_exact_size(bg.size(), egui::Sense::hover());
        window(ui, icons, bg);
        window(ui, icons, sp.rect(BUTTONS_SMALL_BG.0, BUTTONS_SMALL_BG.1, BUTTONS_SMALL_BG.2, BUTTONS_SMALL_BG.3));
        let small = |c: (f32, f32)| sp.rect(c.0, c.1, SMALL_HALF * 2.0 / 2.0, SMALL_HALF);
        let big = |c: (f32, f32)| sp.rect(c.0, c.1, BIG_HALF, BIG_HALF);
        if button(ui, icons, "save", small(SAVE), "ui:Save", "Save", &t("Save the track [S]"), false).clicked() {
            out.push(UiAction::Save);
        }
        if button(ui, icons, "quit", small(QUIT), "ui:Quit", "Quit", &t("Leave the editor [Escape]"), false).clicked() {
            out.push(UiAction::Quit);
        }
        if button(ui, icons, "validate", big(VALIDATE), "ui:Validate", "Validate", &t("Validate the track"), false).clicked() && can_drive {
            out.push(UiAction::Validate);
        }
        if button(ui, icons, "erase", big(ERASE), "ui:Erase", "Erase", &t("Enter eraser mode [X]"), st.erase).clicked() {
            out.push(UiAction::ToggleErase);
        }
    });
    panels.push(r.response.rect);

    // FrameBlockIcons: the nine blocks of the stock.
    let r = egui::Area::new(egui::Id::unique("simple-strip")).constrain(false).fixed_pos(sp.rect(STRIP_BG.0, STRIP_BG.1, STRIP_BG.2, STRIP_BG.3).min).fade_in(false).show(ui.ctx(), |ui| {
        let bg = sp.rect(STRIP_BG.0, STRIP_BG.1, STRIP_BG.2, STRIP_BG.3);
        ui.allocate_exact_size(bg.size(), egui::Sense::hover());
        window(ui, icons, bg);
        let well = sp.rect(STRIP_WELL.0, STRIP_WELL.1, STRIP_WELL.2, STRIP_WELL.3);
        match icons.get("ui:BgIcons") {
            Some(t) => nine_slice(ui, t, well, SLICE * screen.height()),
            None => {
                ui.painter().rect_filled(well, 6.0, WELL);
            }
        }
        let chosen = if st.erase { None } else { st.simple_slot() };
        for (i, block) in slots.iter().enumerate() {
            let (x, y) = slot_centre(i + 1);
            let cell = sp.rect(x, y, BIG_HALF, BIG_HALF);
            let resp = ui.interact(cell, egui::Id::unique(("simple-slot", i)), egui::Sense::click());
            // The chosen slot has a white frame (reference shot 33); the original has no hover look we know of.
            // The block picture fills the button's box, stretched with the window (reference: wide icons).
            match icons.get(block.as_str()) {
                Some(tex) => {
                    ui.painter().image(tex.id(), cell, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    ui.painter().text(cell.center(), egui::Align2::CENTER_CENTER, block, egui::FontId::proportional(10.0), INK);
                }
            }
            if chosen == Some(i) {
                ui.painter().rect_stroke(cell.shrink(1.0), 3.0, egui::Stroke::new(2.0, TILE_ON), egui::StrokeKind::Inside);
            }
            // No slot numbers: the original simple strip shows none (reference shot 33).
            if resp.on_hover_text(block.as_str()).clicked() {
                out.push(UiAction::SimpleSlot(i));
            }
        }
    });
    panels.push(r.response.rect);

    // A refusal, in the game's words only (draft: no reference shows where the simple editor puts it); our own
    // English status lines are not shown.
    let check = st.cursor_check();
    if let Some(reason) = check.reason.as_deref().and_then(crate::ui::original_reason) {
        let line = t(reason);
        let at = sp.rect(STRIP_BG.0, -0.74, 0.5, 0.03);
        let r = egui::Area::new(egui::Id::unique("simple-line")).constrain(false).fixed_pos(at.min).fade_in(false).show(ui.ctx(), |ui| {
            ui.label(RichText::new(line).color(Color32::WHITE).size(15.0));
        });
        panels.push(r.response.rect);
    }
}
