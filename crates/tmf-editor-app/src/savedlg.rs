//! "Save" of the editor in the game's own dialog (`FrameDialogSaveAs` of `GameDialogsUnited.Menu.Gbx`).
//!
//! In the original, the challenge main loop answers the
//! editor's save request by preparing the save dialog, showing the "Save as" dialog
//! and, when it is confirmed, saving the challenge. The dialog's handlers select a
//! file from the list to fill the name, validate, cancel or move up the folder hierarchy.
//! Draft: the list rows are drawn with egui (the original draws them; their look is not in the data) and the path
//! line stays empty (the folder names are not read).

use egui::{Color32, Pos2, Rect, Sense, Vec2};
use tmf_menu::scene::Runtime;

use crate::orig::{EditBox, Map, OrigUi, Panel};

pub const FRAME: &str = "FrameDialogSaveAs";
/// Rows the list shows per page (fits the list box of the frame at our row height).
const ROWS: usize = 12;

pub struct SaveDialog {
    panel: Panel,
    files: Vec<String>,
    page: usize,
    pub name: String,
    edit: Option<EditBox>,
    /// The question before another track is replaced.
    question: Option<Panel>,
}

/// What the dialog asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Open,
    Cancel,
    Save(String),
    /// The same, and the player knows of the file there.
    Replace(String),
}

/// Track names (file names without `.Challenge.Gbx`) in `dir`, sorted.
pub fn track_files(dir: Option<&std::path::Path>) -> Vec<String> {
    let Some(rd) = dir.and_then(|d| std::fs::read_dir(d).ok()) else { return Vec::new() };
    let mut v: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let l = n.to_ascii_lowercase();
            l.ends_with(".challenge.gbx").then(|| n[..n.len() - ".challenge.gbx".len()].to_string())
        })
        .collect();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

impl SaveDialog {
    pub fn open(orig: &OrigUi, name: &str, files: Vec<String>) -> Option<SaveDialog> {
        let root = orig.set.frame(FRAME)?.clone();
        let mut rt = Runtime::default();
        rt.modal = Some(FRAME.to_string());
        rt.set("ButtonSave/EntryStrInt1", "Save");
        rt.set("ButtonCancel/EntryStrInt1", "Cancel");
        Some(SaveDialog { panel: Panel::new(root, rt), files, page: 0, name: name.to_string(), edit: None, question: None })
    }

    /// Above the bar, like the objectives dialog.
    fn map(screen: Rect) -> Map {
        let h = screen.height() * 0.70;
        Map::stretched(Rect::from_center_size(Pos2::new(screen.center().x, screen.top() + screen.height() * 0.37), Vec2::new(h * 4.0 / 3.0, h)))
    }

    pub fn center_of(&self, screen: Rect, id: &str) -> Option<Pos2> {
        self.question.as_ref().unwrap_or(&self.panel).rect_of(&Self::map(screen), id).map(|r| r.center())
    }

    /// Asks before the track in `file` is replaced; `false`: the game's data has no such question.
    pub fn ask(&mut self, orig: &OrigUi, file: &str) -> bool {
        let text = orig.set.assets.catalog.tr("The file '$<%1$>'\nalready exists. Overwrite it ?").replace("$<%1$>", file);
        self.question = tmf_menu::screens::ask_yes_no(&orig.set, &text).map(|s| Panel::new(s.root, s.runtime));
        self.question.is_some()
    }

    fn question_ui(&mut self, orig: &mut OrigUi, ui: &egui::Ui) -> Outcome {
        let (screen, Some(panel)) = (ui.max_rect(), self.question.as_mut()) else { return Outcome::Open };
        let map = Self::map(screen);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("save-question")));
        painter.rect_filled(screen, 0.0, Color32::from_black_alpha(110));
        panel.paint(orig, &painter, &map);
        let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
        match pos.and_then(|p| panel.pointer(&map, p, down, up)).as_deref() {
            Some("ButtonYes") => Outcome::Replace(self.name.trim().to_string()),
            Some("ButtonNo") => {
                self.question = None;
                Outcome::Open
            }
            _ => Outcome::Open,
        }
    }

    fn pages(&self) -> usize {
        self.files.len().div_ceil(ROWS).max(1)
    }

    pub fn ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, panels: &mut Vec<Rect>) -> Outcome {
        let screen = ui.max_rect();
        let map = Self::map(screen);
        panels.push(screen);
        if self.question.is_some() {
            return self.question_ui(orig, ui);
        }
        let counter = format!("{}/{}", self.page + 1, self.pages());
        let rt = &mut self.panel.runtime;
        rt.set_literal("/EntryFileName", &self.name);
        rt.set("/ListLabelPage", &counter);
        rt.set_literal("/EntryPath", "");
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("save-dialog")));
        painter.rect_filled(screen, 0.0, Color32::from_black_alpha(110));
        self.panel.paint(orig, &painter, &map);

        // File rows inside the list background (`QuadBg1`; the list control itself has no box of its own).
        if let Some(list) = self.panel.rect_of(&map, "QuadBg1") {
            let row_h = (list.height() - 8.0) / (ROWS as f32 + 1.5);
            let font = egui::FontId::proportional((row_h * 0.7).clamp(9.0, 22.0));
            for (k, f) in self.files.iter().skip(self.page * ROWS).take(ROWS).enumerate() {
                let r = Rect::from_min_size(Pos2::new(list.left() + 8.0, list.top() + 6.0 + k as f32 * row_h), Vec2::new(list.width() - 16.0, row_h));
                let resp = ui.interact(r, egui::Id::unique(("save-row", k)), Sense::click());
                let col = if *f == self.name || resp.hovered() { Color32::from_rgb(40, 122, 255) } else { Color32::from_gray(235) };
                painter.text(r.left_center(), egui::Align2::LEFT_CENTER, f, font.clone(), col);
                if resp.clicked() {
                    self.name.clone_from(f);
                }
            }
        }
        if let Some(r) = self.panel.rect_of(&map, "EntryFileName") {
            let resp = ui.interact(r, egui::Id::unique("save-name"), Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
            if resp.clicked() && self.edit.is_none() {
                self.edit = Some(EditBox::new("EntryFileName", self.name.clone()));
            }
        }
        if let Some(mut e) = self.edit.take() {
            match e.show(ui.ctx()) {
                Some(true) => self.name = e.buf.trim().to_string(),
                Some(false) => {}
                None => self.edit = Some(e),
            }
            return Outcome::Open;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            return Outcome::Cancel;
        }
        let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
        let Some(id) = pos.and_then(|p| self.panel.pointer(&map, p, down, up)) else { return Outcome::Open };
        match id.as_str() {
            "ButtonCancel" => Outcome::Cancel,
            "ButtonSave" if !self.name.trim().is_empty() => Outcome::Save(self.name.trim().to_string()),
            "ListButtonNext" => {
                self.page = (self.page + 1).min(self.pages() - 1);
                Outcome::Open
            }
            "ListButtonPrev" => {
                self.page = self.page.saturating_sub(1);
                Outcome::Open
            }
            _ => Outcome::Open,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_only_tracks() {
        let d = std::env::temp_dir().join(format!("tmf-savedlg-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for n in ["b.Challenge.Gbx", "A.challenge.gbx", "x.Replay.Gbx"] {
            std::fs::write(d.join(n), b"").unwrap();
        }
        assert_eq!(super::track_files(Some(&d)), vec!["A".to_string(), "b".to_string()]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
