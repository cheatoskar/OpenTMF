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
    /// Film sequences and music of the track (`FrameDialogSequences`).
    Sequences,
    /// "Choose custom music" (`FrameDialogGrid`).
    Music,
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
    /// A music was chosen (or none); read it with [`Dialog::music`].
    MusicChosen,
}

pub struct Dialog {
    pub kind: Kind,
    panel: Panel,
    value: String,
    edit: Option<crate::orig::EditBox>,
    music: Musics,
}

/// The music list: stored paths, the track's music, the page and the choice.
#[derive(Default)]
struct Musics {
    paths: Vec<String>,
    chosen: Option<usize>,
    page: usize,
}

impl Musics {
    fn new(paths: Vec<String>, now: Option<&str>) -> Musics {
        let chosen = now.and_then(|n| paths.iter().position(|p| p.eq_ignore_ascii_case(n)));
        Musics { page: (chosen.map_or(0, |c| c + 1)) / screens::MUSIC_PAGE, paths, chosen }
    }

    /// Cards of all pages: "Default" first.
    fn pages(&self) -> usize {
        (self.paths.len() + 1).div_ceil(screens::MUSIC_PAGE)
    }

    fn screen(&self, orig: &OrigUi) -> Option<screens::Screen> {
        let first = self.page * screens::MUSIC_PAGE;
        let cards: Vec<Option<&str>> =
            std::iter::once(None).chain(self.paths.iter().map(|p| Some(crate::trackfiles::title(p)))).skip(first).take(screens::MUSIC_PAGE).collect();
        let chosen = self.chosen.map_or(0, |c| c + 1).checked_sub(first);
        screens::choose_music(&orig.set, &cards, chosen, (self.page as u32 + 1, self.pages() as u32))
    }

    /// The music of card `i` of the shown page: `Some(None)` is "Default".
    fn card(&self, i: usize) -> Option<Option<usize>> {
        let at = self.page * screens::MUSIC_PAGE + i;
        (at <= self.paths.len()).then(|| at.checked_sub(1))
    }
}

/// Longest comment the game's ask-string accepts (the 0x64 passed to `AskString`).
pub const COMMENTS_MAX: usize = 100;

/// Buttons the editor menu shows but we cannot serve yet (greyed like the game greys unavailable entries).
const MENU_UNAVAILABLE: [&str; 1] = ["ButtonEditSnapCamera"];

impl Dialog {
    pub fn open(orig: &OrigUi, kind: Kind, helpers_shown: bool, track: &tmf_editor::Challenge) -> Option<Dialog> {
        let mut music = Musics::default();
        let mut s = match kind {
            Kind::Menu => screens::editor_menu(None, &orig.set, helpers_shown)?,
            Kind::Help => screens::editor_help(None, &orig.set)?,
            Kind::Quit => screens::quit_editor(None, &orig.set)?,
            Kind::Wait => {
                let text = format!("{}...", orig.set.assets.catalog.tr(crate::shadows::COMPUTING));
                let mut s = screens::wait_message(None, &orig.set, &text, Some(0.0), true)?;
                s.runtime.set("ButtonAbort/EntryStrInt1", crate::shadows::ABORT);
                s
            }
            Kind::ShadowsOff => screens::message(&orig.set, crate::shadows::DISABLED)?,
            Kind::Message(m) => screens::message(&orig.set, m)?,
            Kind::Comments => ask_string(orig, "Track comments:")?,
            Kind::Sequences => screens::sequences(None, &orig.set)?,
            Kind::Music => {
                music = Musics::new(orig.musics(), track.music().map(|m| m.path).as_deref());
                music.screen(orig)?
            }
        };
        if kind == Kind::Menu {
            for id in MENU_UNAVAILABLE {
                s.runtime.disabled.insert(id.to_string());
            }
        }
        Some(Dialog { kind, panel: Panel::new(s.root, s.runtime), value: String::new(), edit: None, music })
    }

    /// Stored path of the chosen music, `None` for "Default".
    pub fn music(&self) -> Option<&str> {
        self.music.chosen.map(|c| self.music.paths[c].as_str())
    }

    fn turn_page(&mut self, orig: &OrigUi, by: isize) {
        self.music.page = self.music.page.saturating_add_signed(by).min(self.music.pages() - 1);
        if let Some(s) = self.music.screen(orig) {
            self.panel = Panel::new(s.root, s.runtime);
        }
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
            (Kind::Sequences, "ButtonOk") | (Kind::Music, "ButtonCancel") => Outcome::Close,
            (Kind::Sequences, "ButtonChooseCustomMusic") => Outcome::Open(Kind::Music),
            (Kind::Music, "ButtonPrev" | "ButtonNext") => {
                self.turn_page(orig, if id == "ButtonNext" { 1 } else { -1 });
                Outcome::None
            }
            (Kind::Music, card) => {
                let Some(m) = card.strip_prefix("GridContainer#").and_then(|i| i.parse().ok()).and_then(|i| self.music.card(i)) else {
                    return Outcome::None;
                };
                self.music.chosen = m;
                Outcome::MusicChosen
            }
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
    for (id, dx, dy) in [("LabelMessage", 0.0, 0.12), ("Entry", 0.0, 0.67), ("FrameButtons", 0.45, 1.27)] {
        if let Some(it) = s.root.find_mut(id) {
            it.translate(dx, dy);
        }
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_cards_start_with_default_and_run_over_the_pages() {
        let paths: Vec<String> = (0..9).map(|i| format!("ChallengeMusics\\{i}.ogg")).collect();
        let m = Musics::new(paths.clone(), Some("challengemusics\\7.ogg"));
        assert_eq!((m.chosen, m.page, m.pages()), (Some(7), 1, 2));
        assert_eq!((m.card(0), m.card(1), m.card(2)), (Some(Some(7)), Some(Some(8)), None));
        let m = Musics::new(paths, Some("ChallengeMusics\\gone.ogg"));
        assert_eq!((m.chosen, m.page, m.card(0), m.card(1)), (None, 0, Some(None), Some(Some(0))));
        assert_eq!(Musics::new(Vec::new(), None).pages(), 1);
    }
}
