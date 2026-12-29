//! The way from the workshop or the track editor to a drive and back.

use std::path::PathBuf;

use tmf_scene::Mode;
use winit::event_loop::ActiveEventLoop;

use crate::sim_factory::TrackRequest;
use crate::workshop::Workshop;
use crate::{App, Phase, Screen, split, split_mode};

/// What a race goes back to, instead of the menu.
pub(crate) enum Parked {
    Workshop(Box<Workshop>),
    Editor(Box<tmf_editor_app::App>, EditorDrive),
}

/// A drive of the track editor.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EditorDrive {
    /// The run that validates the track: with the countdown. A test drive starts at once (`UpdateCountDownIndex`
    /// analysis of the original executable has none for the challenge types of the editor).
    pub validate: bool,
    /// Another start than the track's.
    pub from: Option<tmf_modes::objects::Spot>,
    pub best_ms: Option<u32>,
}

impl App {
    /// After a race: back to where it was started from, if not from the menu.
    pub(crate) fn back_to_parked(&mut self) {
        match self.parked.take() {
            Some(Parked::Workshop(w)) => self.show_workshop(w),
            Some(Parked::Editor(mut ed, drive)) => {
                ed.driven(drive.best_ms);
                let Some(gfx) = self.gfx.as_mut() else { return };
                gfx.set_render_scaling(false);
                ed.resume(gfx.size());
                gfx.window.set_cursor_visible(true);
                gfx.window.request_redraw();
                self.cursor_visible = Some(true);
                self.release_driving();
                self.ui.screen = Screen::MainMenu;
                self.phase = Phase::Editor(ed);
            }
            None => {}
        }
    }

    /// The drive under way for the track editor.
    pub(crate) fn editor_drive(&self) -> Option<EditorDrive> {
        match &self.parked {
            Some(Parked::Editor(_, d)) => Some(*d),
            _ => None,
        }
    }

    /// The window is about to close; `true`: not yet, the workshop or the track editor asks about unsaved changes. A drive from
    /// there ends.
    pub(crate) fn unsaved_holds_close(&mut self, el: &ActiveEventLoop) -> bool {
        match &mut self.phase {
            Phase::Workshop(w) => return w.holds_close(),
            Phase::Editor(ed) => return ed.holds_close(),
            _ => {}
        }
        let holds = match &mut self.parked {
            Some(Parked::Workshop(w)) => w.holds_close(),
            Some(Parked::Editor(ed, _)) => ed.holds_close(),
            None => false,
        };
        if holds {
            self.handle_actions(el, vec![tmf_ui::UiAction::LeaveTrack]);
        }
        holds
    }

    /// `false`: not possible, the editor says why.
    pub(crate) fn drive_editor(&mut self, ask: tmf_editor_app::DriveAsk) -> bool {
        let setup = self.seats(ask.players);
        let Phase::Editor(ed) = &mut self.phase else { return false };
        match setup {
            Ok(s) => self.drive_parked(ask.track, s, EditorDrive { validate: ask.validate, from: ask.from, best_ms: None }),
            Err(why) => {
                ed.say(why);
                return false;
            }
        }
        true
    }

    /// `None` for one player.
    pub(crate) fn seats(&mut self, players: usize) -> Result<Option<split::Setup>, String> {
        if players < 2 {
            return Ok(None);
        }
        let devices = split::default_devices(players, &self.pad.device_ids())?;
        Ok(Some(split::Setup { layout: split::Layout::default(), devices, names: Vec::new(), mode: split_mode::Settings::race(), extra: Default::default(), stagger_ms: 0 }))
    }

    /// Puts the running workshop or editor aside and drives.
    pub(crate) fn drive_parked(&mut self, path: PathBuf, setup: Option<split::Setup>, drive: EditorDrive) {
        self.parked = match std::mem::replace(&mut self.phase, Phase::Menu) {
            Phase::Workshop(w) => Some(Parked::Workshop(w)),
            Phase::Editor(ed) => Some(Parked::Editor(ed, drive)),
            other => {
                self.phase = other;
                return;
            }
        };
        if let Some(m) = self.menu.as_mut() {
            m.raced = true;
        }
        self.hotseat = None;
        self.split_next = setup;
        let request = TrackRequest {
            path: Some(path),
            mode: Some(Mode::Live),
            packs: self.packs.clone(),
            mock: false,
            autopilot: false,
            record: false,
            match_run: false,
        };
        self.start_load(request, None, true);
    }
}
