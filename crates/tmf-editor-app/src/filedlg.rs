//! The game's file dialogs over the MediaTracker (analysis of the original executable): save the
//! replay, export and import a clip. Our folders stand for the original's `Tracks`; its user folder is never touched.

use std::path::{Path, PathBuf};

use egui::{Rect, Sense};
use tmf_menu::screens::{self, SAVE_AS_ROWS};

use crate::orig::{EditBox, Map, OrigUi, Panel};

pub const REPLAY: &str = ".Replay.Gbx";
pub const CLIP: &str = ".Clip.Gbx";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    SaveReplay,
    ExportClip,
    ImportClip,
    ImportGhosts,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Kind::SaveReplay => "Save replay",
            Kind::ExportClip => "Export clip as...",
            Kind::ImportClip => "Import clip as...",
            Kind::ImportGhosts => "Import ghosts...",
        }
    }

    pub fn extension(self) -> &'static str {
        if matches!(self, Kind::SaveReplay | Kind::ImportGhosts) { REPLAY } else { CLIP }
    }

    pub fn opens(self) -> bool {
        matches!(self, Kind::ImportClip | Kind::ImportGhosts)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Open,
    Cancel,
    Take(PathBuf),
    /// The row [`FileDialog::with_all`] added.
    All,
}

pub struct FileDialog {
    pub kind: Kind,
    /// The folder shown as `label` (empty for the original's root); "up" ends there.
    root: PathBuf,
    label: &'static str,
    dir: PathBuf,
    rows: Vec<(String, bool)>,
    all: Option<String>,
    page: usize,
    name: String,
    panel: Panel,
    map: Map,
    edit: Option<EditBox>,
}

/// Sub-folders, then files with `extension` without it, each by name.
fn listing(dir: &Path, extension: &str) -> Vec<(String, bool)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut rows: Vec<(String, bool)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().ok()?.is_dir() {
                return Some((name, true));
            }
            stem(&name, extension).map(|s| (s.to_string(), false))
        })
        .collect();
    rows.sort_by_cached_key(|(n, dir)| (!*dir, n.to_lowercase()));
    rows
}

/// `name` without `extension` (in any case).
pub fn stem<'a>(name: &'a str, extension: &str) -> Option<&'a str> {
    let at = name.len().checked_sub(extension.len()).filter(|&i| name.is_char_boundary(i))?;
    name[at..].eq_ignore_ascii_case(extension).then(|| &name[..at])
}

/// A file name of the player without what a Windows path cannot hold.
fn clean(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '-' } else { c }).collect();
    s.trim().trim_end_matches('.').to_string()
}

impl FileDialog {
    pub fn open(orig: &OrigUi, screen: Rect, kind: Kind, (root, label): (PathBuf, &'static str), dir: PathBuf, name: &str) -> Option<FileDialog> {
        // Reference 07 and 25: the window has the size the frame gives it on the whole screen.
        let map = Map::stretched(screen);
        let empty = screens::save_as_files(None, &orig.set, kind.title(), "", "", &[], (0, 1))?;
        let mut d = FileDialog { kind, root, label, dir, rows: Vec::new(), all: None, page: 0, name: name.into(), panel: Panel::new(empty.root, empty.runtime), map, edit: None };
        d.list(orig);
        Some(d)
    }

    /// Puts a row that stands for many files before the folders of the first one (own addition).
    pub fn with_all(mut self, orig: &OrigUi, row: String) -> FileDialog {
        self.all = Some(row);
        self.list(orig);
        self
    }

    pub fn center_of(&self, id: &str) -> Option<egui::Pos2> {
        self.panel.rect_of(&self.map, &self.id(id)).map(|r| r.center())
    }

    /// The dialog's labels and entries carry a suffix ([`screens::save_as_files`]).
    fn id(&self, id: &str) -> String {
        if id.starts_with("Entry") { format!("{id}Dlg") } else { id.into() }
    }

    fn list(&mut self, orig: &OrigUi) {
        self.rows = listing(&self.dir, self.kind.extension());
        if self.dir == self.root {
            self.rows.splice(0..0, self.all.iter().map(|a| (a.clone(), false)));
        }
        self.page = 0;
        self.fill(orig);
    }

    fn pages(&self) -> usize {
        self.rows.len().div_ceil(SAVE_AS_ROWS).max(1)
    }

    fn fill(&mut self, orig: &OrigUi) {
        let mut path = self.label.to_string();
        for c in self.dir.strip_prefix(&self.root).into_iter().flat_map(Path::components) {
            path.push_str(&c.as_os_str().to_string_lossy());
            path.push('\\');
        }
        let rows: Vec<String> = self.rows.iter().skip(self.page * SAVE_AS_ROWS).take(SAVE_AS_ROWS).map(|(n, dir)| if *dir { format!("{n}\\") } else { n.clone() }).collect();
        let page = (self.page, self.pages());
        let title = self.kind.title();
        let s = if self.kind.opens() {
            screens::open_files(&orig.set, title, &path, &rows, page)
        } else {
            screens::save_as_files(None, &orig.set, title, &path, &self.name, &rows, page)
        };
        if let Some(s) = s {
            self.panel = Panel::new(s.root, s.runtime);
            // References 07, 23 and 25.
            self.panel.state.focus_id("ButtonUp");
        }
    }

    pub fn draw(&mut self, orig: &mut OrigUi, ui: &egui::Ui) {
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("mt-files")));
        self.panel.paint(orig, &painter, &self.map);
    }

    pub fn ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, escape: bool) -> Outcome {
        self.draw(orig, ui);
        if let Some(mut e) = self.edit.take() {
            match e.show(ui.ctx()) {
                Some(true) => {
                    self.name = e.buf.trim().to_string();
                    self.fill(orig);
                }
                Some(false) => {}
                None => self.edit = Some(e),
            }
            return Outcome::Open;
        }
        if !self.kind.opens()
            && let Some(r) = self.panel.rect_of(&self.map, "EntryFileNameDlg")
        {
            let resp = ui.interact(r, egui::Id::unique("mt-file-name"), Sense::click());
            if resp.clicked() {
                self.edit = Some(EditBox::new("EntryFileName", self.name.clone()));
                return Outcome::Open;
            }
        }
        if escape {
            return Outcome::Cancel;
        }
        let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
        let Some(id) = pos.and_then(|p| self.panel.pointer(&self.map, p, down, up)) else { return Outcome::Open };
        match id.as_str() {
            "ButtonCancel" => return Outcome::Cancel,
            "ButtonSave" if self.all.as_ref() == Some(&self.name) => return Outcome::All,
            "ButtonSave" => {
                let name = clean(&self.name);
                if !name.is_empty() {
                    return Outcome::Take(self.dir.join(format!("{name}{}", self.kind.extension())));
                }
            }
            "ButtonUp" if self.dir != self.root && self.dir.starts_with(&self.root) => {
                self.dir.pop();
                self.list(orig);
            }
            "ButtonRefresh" => self.list(orig),
            "ListButtonNext" => {
                self.page = (self.page + 1).min(self.pages() - 1);
                self.fill(orig);
            }
            "ListButtonPrev" => {
                self.page = self.page.saturating_sub(1);
                self.fill(orig);
            }
            id => {
                let row = id.strip_prefix("ListFiles#").and_then(|k| k.parse::<usize>().ok()).and_then(|k| self.rows.get(self.page * SAVE_AS_ROWS + k)).cloned();
                match row {
                    Some((n, true)) => {
                        self.dir.push(n);
                        self.list(orig);
                    }
                    Some((n, false)) => {
                        self.name = n;
                        self.fill(orig);
                    }
                    None => {}
                }
            }
        }
        Outcome::Open
    }

    /// The name typed by a script.
    pub fn set_name(&mut self, orig: &OrigUi, name: &str) {
        self.name = name.into();
        self.fill(orig);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_first_and_only_the_wanted_files() {
        let d = std::env::temp_dir().join(format!("tmf-filedlg-{}", std::process::id()));
        std::fs::create_dir_all(d.join("zz")).unwrap();
        for n in ["b.Replay.Gbx", "A.replay.gbx", "x.Clip.Gbx"] {
            std::fs::write(d.join(n), b"").unwrap();
        }
        assert_eq!(listing(&d, REPLAY), [("zz".to_string(), true), ("A".to_string(), false), ("b".to_string(), false)]);
        assert_eq!(listing(&d, CLIP), [("zz".to_string(), true), ("x".to_string(), false)]);
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(clean(" a:b\\c. "), "a-b-c");
    }
}
