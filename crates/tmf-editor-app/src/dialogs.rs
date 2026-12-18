//! The editor's own dialogs in the game's frames: the editor menu (`FrameDialogEditorMenu`), its help
//! (`FrameDialogEditorHelp`) and the question when leaving (`FrameDialogQuitEditor`). `tmf-menu` fills the frames;
//! here they are drawn over the editor and their buttons become editor actions.

use egui::{Color32, Pos2, Rect};
use tmf_menu::screens;

use crate::orig::{Map, OrigUi, Panel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Menu,
    Help,
    Quit,
    /// "Compute shadows" is running (`FrameWaitMessage`).
    Wait,
    /// The computation failed or was aborted (`FrameMessage`).
    ShadowsOff,
    /// A message of the game with an OK button (`FrameMessage`); the text is the game's English msgid.
    Message(&'static str),
    /// "Edit comments" of the editor menu: the game's string prompt (`FrameAskString`) with "Track comments:",
    /// the challenge's comments, at most 100 characters.
    Comments,
}

/// What a click in the dialog asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Close,
    /// Replace this dialog by another.
    Open(Kind),
    EraseAll,
    ToggleHelpers,
    KeepAndQuit,
    DiscardAndQuit,
    ComputeShadows,
    AbortShadows,
    /// The comments of the ask-string dialog were confirmed; read them with [`Dialog::value`].
    CommentsOk,
}

pub struct Dialog {
    pub kind: Kind,
    panel: Panel,
    value: String,
    edit: Option<crate::orig::EditBox>,
}

/// Longest comment the game's ask-string accepts (the 0x64 passed to `AskString`).
pub const COMMENTS_MAX: usize = 100;

/// Buttons the editor menu shows but we cannot serve yet (greyed like the game greys unavailable entries).
const MENU_UNAVAILABLE: [&str; 1] = ["ButtonEditSnapCamera"];

impl Dialog {
    pub fn open(orig: &OrigUi, kind: Kind, helpers_shown: bool) -> Option<Dialog> {
        let mut s = match kind {
            Kind::Menu => screens::editor_menu(None, &orig.set, helpers_shown)?,
            Kind::Help => screens::editor_help(None, &orig.set)?,
            Kind::Quit => screens::quit_editor(None, &orig.set)?,
            Kind::Wait => {
                let mut s = screens::wait_message(None, &orig.set, crate::shadows::COMPUTING, Some(0.0), true)?;
                s.runtime.set("ButtonAbort/EntryStrInt1", crate::shadows::ABORT);
                s
            }
            Kind::ShadowsOff => screens::message(&orig.set, crate::shadows::DISABLED)?,
            Kind::Message(m) => screens::message(&orig.set, m)?,
            Kind::Comments => ask_string(orig, "Track comments:")?,
        };
        if kind == Kind::Menu {
            for id in MENU_UNAVAILABLE {
                s.runtime.disabled.insert(id.to_string());
            }
        }
        Some(Dialog { kind, panel: Panel::new(s.root, s.runtime), value: String::new(), edit: None })
    }

    /// Text of the ask-string entry.
    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn set_value(&mut self, v: &str) {
        self.value = v.chars().take(COMMENTS_MAX).collect();
    }

    /// The editor's dialogs span the whole window, stretched to its aspect: in 16:9 reference captures the help
    /// window covers 0.54 of the width and 0.72 of the height, the message window 0.51 of the width, the same
    /// fractions of the nominal space our dialogs have.
    fn map(screen: Rect) -> Map {
        Map::stretched(screen)
    }

    /// Progress bar of the wait message (0..=1).
    pub fn set_progress(&mut self, p: f32) {
        if self.kind == Kind::Wait {
            self.panel.runtime.sliders.insert("/Progress".to_string(), p.clamp(0.0, 1.0));
            self.panel.touch();
        }
    }

    pub fn center_of(&self, screen: Rect, id: &str) -> Option<Pos2> {
        self.panel.rect_of(&Self::map(screen), id).map(|r| r.center())
    }

    pub fn ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, panels: &mut Vec<Rect>) -> Outcome {
        let screen = ui.max_rect();
        let map = Self::map(screen);
        panels.push(screen);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("editor-dialog")));
        painter.rect_filled(screen, 0.0, Color32::from_black_alpha(110));
        if self.kind == Kind::Comments {
            self.panel.runtime.set_literal("/Entry", &self.value);
            self.panel.touch();
        }
        self.panel.paint(orig, &painter, &map);
        if self.kind == Kind::Comments {
            if let Some(r) = self.panel.rect_of(&map, "Entry") {
                let resp = ui.interact(r, egui::Id::unique("ask-entry"), egui::Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                }
                if resp.clicked() && self.edit.is_none() {
                    self.edit = Some(crate::orig::EditBox::new("Entry", self.value.clone()));
                }
            }
            if let Some(mut e) = self.edit.take() {
                match e.show(ui.ctx()) {
                    Some(true) => self.set_value(&e.buf),
                    Some(false) => {}
                    None => self.edit = Some(e),
                }
                return Outcome::None;
            }
        }
        let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
        let Some(id) = pos.and_then(|p| self.panel.pointer(&map, p, down, up)) else { return Outcome::None };
        match (self.kind, id.as_str()) {
            (Kind::Menu, "ButtonHelp") => Outcome::Open(Kind::Help),
            (Kind::Menu, "ButtonEraseAllBlocks") => Outcome::EraseAll,
            (Kind::Menu, "ButtonHelpers") => Outcome::ToggleHelpers,
            (Kind::Menu, "ButtonComputeShadows") => Outcome::ComputeShadows,
            (Kind::Wait, "ButtonAbort") => Outcome::AbortShadows,
            (Kind::ShadowsOff | Kind::Message(_), "ButtonOk") => Outcome::Close,
            (Kind::Menu, "ButtonReturn") | (Kind::Help, "ButtonOk") => Outcome::Close,
            (Kind::Menu, "ButtonEditComments") => Outcome::Open(Kind::Comments),
            (Kind::Comments, "ButtonOk") => Outcome::CommentsOk,
            (Kind::Comments, "ButtonCancel") => Outcome::Close,
            (Kind::Quit, "ButtonQuitAndKeep") => Outcome::KeepAndQuit,
            (Kind::Quit, "ButtonQuitAndDelete") => Outcome::DiscardAndQuit,
            _ => Outcome::None,
        }
    }
}

/// `FrameAskString` with `label`. The original stacks the grid rows at run time; the data stores them 0.625 apart (off the
/// window). Draft: label on top, entry, then the two cards side by side, inside the window quad of the data.
fn ask_string(orig: &OrigUi, label: &str) -> Option<screens::Screen> {
    let mut s = screens::Screen::new(&orig.set, "FrameAskString")?;
    s.runtime.modal = Some("FrameAskString".to_string());
    s.runtime.set("/LabelMessage", label);
    s.runtime.set("ButtonOk/EntryStrInt1", "Ok");
    s.runtime.set("ButtonCancel/EntryStrInt1", "Cancel");
    s.runtime.hide("UrlLinks");
    for (id, dx, dy) in [("LabelMessage", 0.0, 0.12), ("Entry", 0.0, 0.645), ("FrameButtons", 0.45, 1.19)] {
        if let Some(it) = s.root.find_mut(id) {
            it.translate(dx, dy);
        }
    }
    Some(s)
}
