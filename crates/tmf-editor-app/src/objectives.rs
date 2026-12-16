//! The objectives window in the game's own dialog (`FrameDialogCreateObjectives` of the menu data): time limit,
//! laps, the medal times and the password of the track. Medal times are set after the track is validated.

use egui::{Color32, Pos2, Rect, Sense, Vec2};
use tmf_menu::scene::Runtime;

use crate::orig::{EditBox, Map, OrigUi, Panel};
use crate::replay::fmt_time;
use crate::state::EditorState;
use crate::ui::{UiAction, format_time};

pub const FRAME: &str = "FrameDialogCreateObjectives";

pub struct Objectives {
    panel: Panel,
    edit: Option<EditBox>,
}

impl Objectives {
    pub fn load(orig: &OrigUi) -> Option<Objectives> {
        let root = orig.set.frame(FRAME)?.clone();
        let mut rt = Runtime::default();
        // The track has no difficulty field of its own; the game derives it when it saves.
        rt.hidden.insert("FrameDifficulty".into());
        rt.hidden.insert("FrameChallengeType".into());
        Some(Objectives { panel: Panel::new(root, rt), edit: None })
    }

    /// Centre of a control (window points) when the dialog sits in `screen`.
    pub fn center_of(&self, screen: Rect, id: &str) -> Option<Pos2> {
        self.rect(&Map::stretched(dialog_area(screen)), id).map(|r| r.center())
    }

    fn rect(&self, map: &Map, id: &str) -> Option<Rect> {
        self.panel.rect_of(map, id)
    }

    /// Draws the dialog over the window; returns `false` once it is closed.
    pub fn ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, st: &EditorState, out: &mut Vec<UiAction>, panels: &mut Vec<Rect>) -> bool {
        let screen = ui.max_rect();
        let map = Map::stretched(dialog_area(screen));
        let p = &st.map.challenge.parameters;
        let validated = st.is_validated() && p.author_time > 0;
        panels.push(screen);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("obj-dialog")));
        painter.rect_filled(screen, 0.0, Color32::from_black_alpha(110));

        let rt = &mut self.panel.runtime;
        rt.texts.clear();
        let time = |ms: i32| if validated && ms > 0 { ms.to_string() } else { "---".to_string() };
        rt.texts.insert("/EntryTimeLimit".into(), fmt_limit(p.time_limit));
        rt.texts.insert("/EntryNbLaps".into(), st.map.challenge.laps.max(1).to_string());
        rt.texts.insert("/EntryAuthor".into(), time(p.author_time));
        rt.texts.insert("/EntryGold".into(), time(p.gold));
        rt.texts.insert("/EntrySilver".into(), time(p.silver));
        rt.texts.insert("/EntryBronze".into(), time(p.bronze));
        rt.texts.insert("/EntryPassword".into(), st.map.challenge.common.password.clone());
        rt.texts.insert("ButtonOk/EntryStrInt1".into(), "OK".into());
        self.panel.paint(orig, &painter, &map);

        let mut keep = true;
        let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
        if let Some(pos) = pos
            && self.edit.is_none()
            && let Some(id) = self.panel.pointer(&map, pos, down, up)
            && (id == "ButtonSelection" || id == "ButtonOk")
        {
            keep = false;
        }

        // Entries: a click edits the value, the medals only after validation.
        let mut start = None;
        for (id, editable) in [("EntryTimeLimit", true), ("EntryNbLaps", true), ("EntryGold", validated), ("EntrySilver", validated), ("EntryBronze", validated), ("EntryPassword", true)] {
            let Some(r) = self.rect(&map, id) else { continue };
            if !editable {
                continue;
            }
            let resp = ui.interact(r, egui::Id::unique(("obj-entry", id)), Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
            if resp.clicked() {
                start = Some((id, self.panel.runtime.texts.get(&format!("/{id}")).cloned().unwrap_or_default()));
            }
        }
        if let Some((id, buf)) = start {
            self.edit = Some(EditBox::new(id, if buf == "---" { String::new() } else { buf }));
        }
        if let Some(mut e) = self.edit.take() {
            match e.show(ui.ctx()) {
                Some(true) => commit(st, &e.id, &e.buf, out),
                Some(false) => {}
                None => self.edit = Some(e),
            }
        }
        // The author time is read only; the game shows who set it.
        if let Some(r) = self.rect(&map, "EntryAuthor")
            && validated
        {
            ui.interact(r, egui::Id::unique("obj-author"), Sense::hover()).on_hover_text(format_time(p.author_time as u64));
        }
        keep && !ui.input(|i| i.key_pressed(egui::Key::Escape))
    }
}

/// The dialog is laid out for the menu's 4:3 space; it sits in the middle of the window.
fn dialog_area(screen: Rect) -> Rect {
    // Above the bar at the bottom of the editor window.
    let h = screen.height() * 0.70;
    Rect::from_center_size(Pos2::new(screen.center().x, screen.top() + screen.height() * 0.37), Vec2::new(h * 4.0 / 3.0, h))
}

fn fmt_limit(ms: i32) -> String {
    let t = fmt_time(ms.max(0) as f32 / 1000.0);
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn commit(st: &EditorState, id: &str, text: &str, out: &mut Vec<UiAction>) {
    let p = &st.map.challenge.parameters;
    let num = text.trim().parse::<i32>().ok();
    match id {
        "EntryTimeLimit" => {
            if let Some(s) = crate::mt::parse_time(text) {
                out.push(UiAction::SetTimeLimit((s * 1000.0).round() as i32));
            }
        }
        "EntryNbLaps" => {
            if let Some(n) = num.filter(|n| (1..=99).contains(n)) {
                out.push(UiAction::SetLaps(n as u32));
            }
        }
        "EntryPassword" => out.push(UiAction::SetPassword(text.to_string())),
        "EntryGold" | "EntrySilver" | "EntryBronze" => {
            let Some(v) = num else { return };
            let mut m = [p.gold, p.silver, p.bronze];
            m[["EntryGold", "EntrySilver", "EntryBronze"].iter().position(|k| *k == id).unwrap_or(0)] = v;
            out.push(UiAction::SetMedals(m[0], m[1], m[2]));
        }
        _ => {}
    }
}
