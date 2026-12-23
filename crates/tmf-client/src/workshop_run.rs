//! The workshop in the client: its card on the editors page, its frames and events, and the way to a drive and back,
//! which the track editor also takes for tracks with added rules.

use std::path::PathBuf;
use std::time::Instant;

use tmf_menu::screens::Screen as MenuPage;
use tmf_scene::Mode;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;

use crate::gfx::FrameResult;
use crate::sim_factory::TrackRequest;
use crate::track3d::{self, Choice};
use crate::workshop::{Ask, Workshop};
use crate::{App, Phase, Screen, split, split_mode};

pub const CARD: &str = "CardWorkshop";

/// Turns the unused ghost editor card of the editors page into the workshop's.
pub fn add_card(s: &mut MenuPage) {
    let Some(card) = s.root.find_mut("CardGhostEditor") else { return };
    card.id = Some(CARD.into());
    s.runtime.set(&format!("{CARD}/EntryStrInt1"), "|Modes|3D Tracks");
    s.runtime.set(&format!("{CARD}/EnumNat1"), "NewTrack");
}

/// What a race goes back to, instead of the menu.
pub(crate) enum Parked {
    Workshop(Box<Workshop>),
    Editor(Box<tmf_editor_app::App>),
}

impl App {
    pub(crate) fn start_workshop(&mut self) {
        if self.args.automated() {
            println!("Workshop start skipped (automated run)");
            return;
        }
        let Some(textures) = self.textures.get().cloned() else {
            eprintln!("Workshop: the game's files are not read yet");
            return;
        };
        let lang = tmf_ui::lang::selected(self.packs.as_deref().map(tmf_paths::game_dir_of).as_deref());
        let (Some(gfx), Some(mut w)) = (self.gfx.as_mut(), Workshop::new(self.packs.clone(), lang)) else { return };
        // Like the editor it lays out for the window, not for the scaled menu.
        gfx.set_render_scaling(false);
        gfx.attach_workshop(&mut w, textures);
        self.show_workshop(Box::new(w));
    }

    fn show_workshop(&mut self, mut w: Box<Workshop>) {
        let Some(gfx) = self.gfx.as_mut() else { return };
        gfx.set_render_scaling(false);
        w.resume(gfx.size());
        gfx.window.set_cursor_visible(true);
        gfx.window.request_redraw();
        self.cursor_visible = Some(true);
        self.release_driving();
        self.ui.screen = Screen::MainMenu;
        self.phase = Phase::Workshop(w);
    }

    /// After a race: back to where it was started from, if not from the menu.
    pub(crate) fn back_to_parked(&mut self) {
        match self.parked.take() {
            Some(Parked::Workshop(w)) => self.show_workshop(w),
            Some(Parked::Editor(mut ed)) => {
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

    /// The window is about to close; `true`: not yet, the workshop asks about unsaved changes. A drive from there ends.
    pub(crate) fn workshop_holds_close(&mut self, el: &ActiveEventLoop) -> bool {
        if let Phase::Workshop(w) = &mut self.phase {
            return w.holds_close();
        }
        if let Some(Parked::Workshop(w)) = &mut self.parked
            && w.holds_close()
        {
            self.handle_actions(el, vec![tmf_ui::UiAction::LeaveTrack]);
            return true;
        }
        false
    }

    pub(crate) fn workshop_event(&mut self, el: &ActiveEventLoop, event: &WindowEvent) {
        match event {
            WindowEvent::CloseRequested => return self.finish(el),
            WindowEvent::RedrawRequested => return self.redraw(el),
            WindowEvent::Resized(size) => {
                if let Some(g) = &mut self.gfx {
                    g.resize(size.width, size.height);
                }
            }
            WindowEvent::Focused(f) => {
                self.focused = *f;
                self.apply_background_volumes();
            }
            _ => {}
        }
        if !self.plugins.window_event(event)
            && let Phase::Workshop(w) = &mut self.phase
        {
            w.on_window_event(event);
        }
    }

    pub(crate) fn redraw_workshop(&mut self) {
        let start = Instant::now();
        self.last_frame = start;
        let Phase::Workshop(w) = &mut self.phase else { return };
        for ask in w.frame() {
            match ask {
                Ask::Leave | Ask::Quit => {
                    // The next frame ends the program.
                    self.exit |= matches!(ask, Ask::Quit);
                    self.phase = Phase::Menu;
                    if let Some(g) = &self.gfx {
                        g.window.request_redraw();
                    }
                    return;
                }
                Ask::Drive { choice, players } => {
                    if self.drive_workshop(choice, players) {
                        return;
                    }
                }
            }
        }
        self.plugin_frame(start);
        let (Phase::Workshop(w), Some(gfx)) = (&mut self.phase, self.gfx.as_mut()) else { return };
        let want_cursor = !(self.plugins.own_cursor() && self.focused);
        if self.cursor_visible != Some(want_cursor) {
            gfx.window.set_cursor_visible(want_cursor);
            self.cursor_visible = Some(want_cursor);
        }
        if gfx.render_editor(w.as_mut()) == FrameResult::Presented {
            self.frames += 1;
        }
        let shot = self.shot_request.take().map(|p| (p, gfx.capture_editor(w.as_mut())));
        match shot {
            Some((path, Ok(img))) => self.queue_shot(path, img),
            Some((_, Err(e))) => eprintln!("Screenshot not possible: {e}"),
            None => {}
        }
        self.apply_graphics();
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        self.limit_fps(start);
        self.last_end = Instant::now();
    }

    /// `false`: not possible, the workshop says why.
    fn drive_workshop(&mut self, choice: Choice, players: usize) -> bool {
        let ready = self.seats(players).and_then(|s| Ok((s, track3d::choose(choice).ok_or("The track A01-Race of the game is missing, which gives sky and car.")?)));
        let Phase::Workshop(w) = &mut self.phase else { return false };
        let (setup, path) = match ready {
            Ok(r) => r,
            Err(why) => {
                w.say(why);
                return false;
            }
        };
        self.drive_parked(path, setup);
        true
    }

    /// The same for the track editor.
    pub(crate) fn drive_editor(&mut self, ask: tmf_editor_app::DriveAsk) -> bool {
        let setup = self.seats(ask.players);
        let Phase::Editor(ed) = &mut self.phase else { return false };
        match setup {
            Ok(s) => self.drive_parked(ask.track, s),
            Err(why) => {
                ed.say(why);
                return false;
            }
        }
        true
    }

    /// `None` for one player.
    fn seats(&mut self, players: usize) -> Result<Option<split::Setup>, String> {
        if players < 2 {
            return Ok(None);
        }
        let devices = split::default_devices(players, &self.pad.device_ids())?;
        Ok(Some(split::Setup { layout: split::Layout::default(), devices, names: Vec::new(), mode: split_mode::Settings::race(), extra: Default::default(), stagger_ms: 0 }))
    }

    /// Puts the running workshop or editor aside and drives.
    fn drive_parked(&mut self, path: PathBuf, setup: Option<split::Setup>) {
        self.parked = match std::mem::replace(&mut self.phase, Phase::Menu) {
            Phase::Workshop(w) => Some(Parked::Workshop(w)),
            Phase::Editor(ed) => Some(Parked::Editor(ed)),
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
