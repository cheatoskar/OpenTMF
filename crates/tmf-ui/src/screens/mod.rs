//! Screens. `Menus` holds the whole UI state (navigation, selection, scrolling); the client state
//! (`UiState`) is only read.

mod hud;
mod menus;
mod replays;
mod settings;
mod tracks;
pub mod widgets;

use egui::{Color32, Pos2, Rect, Sense, Ui, UiBuilder, vec2};

use crate::input::{InputDevice, NavKey};
use crate::model::{Screen, UiAction, UiState};
use crate::settings::GpButton;
use widgets::{Nav, TEXT, TEXT_DIM, font, radius};

/// Input of this frame (collected by `UiLayer`).
pub struct Io {
    pub keys: Vec<NavKey>,
    pub captured_key: Option<String>,
    pub captured_pad: Option<GpButton>,
    /// Seconds since UI start (for animations).
    pub time: f64,
    pub device: InputDevice,
    pub pointer_moved: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    Play,
    Replays,
}

pub struct Menus {
    pub shown: Screen,
    last_state_screen: Option<Screen>,
    back_stack: Vec<Screen>,
    nav: Nav,
    pub(crate) tracks: tracks::TracksView,
    replays: replays::ReplaysView,
    pub(crate) settings: settings::SettingsView,
    hud: hud::HudAnim,
    /// The last known race phase was "finish" (controls which keys the UI swallows while racing).
    pub finished: bool,
    /// Track whose replays are shown.
    pub(crate) replays_for: Option<std::path::PathBuf>,
}

impl Default for Menus {
    fn default() -> Self {
        Menus {
            shown: Screen::MainMenu,
            last_state_screen: None,
            back_stack: Vec::new(),
            nav: Nav::default(),
            tracks: tracks::TracksView::default(),
            replays: replays::ReplaysView::default(),
            settings: settings::SettingsView::default(),
            hud: hud::HudAnim::default(),
            finished: false,
            replays_for: None,
        }
    }
}

impl Menus {
    pub fn capturing(&self) -> bool {
        self.settings.capture.is_some() && self.shown == Screen::Settings
    }

    /// Is a text field waiting for keyboard input? (search field)
    pub fn wants_text(&self) -> bool {
        self.shown == Screen::TrackSelect && self.tracks.search_focus
    }

    fn goto(&mut self, s: Screen) {
        self.shown = s;
        self.nav.reset();
    }

    /// Switches to `s` and remembers the current screen as the "Back" target.
    fn push(&mut self, s: Screen) {
        self.back_stack.push(self.shown);
        self.goto(s);
    }

    fn back(&mut self, default: Screen) {
        let target = self.back_stack.pop().unwrap_or(default);
        self.goto(target);
    }

    /// Forces a screen (demo/screenshots).
    pub fn force(&mut self, s: Screen) {
        self.back_stack.clear();
        self.goto(s);
    }

    pub fn run(&mut self, ui: &mut Ui, st: &UiState, io: &mut Io, out: &mut Vec<UiAction>) {
        if self.last_state_screen != Some(st.screen) {
            self.last_state_screen = Some(st.screen);
            if self.shown != st.screen {
                // Pause -> settings should lead "Back" to the pause menu: the stack is only cleared on an external change.
                self.back_stack.clear();
                self.goto(st.screen);
            }
        }
        self.finished = matches!(st.race.phase, crate::model::RacePhase::Finished(_));
        let rect = ui.max_rect();
        match self.shown {
            Screen::MainMenu => self.main_menu(ui, rect, st, io, out),
            Screen::TrackSelect => self.track_select(ui, rect, st, io, out),
            Screen::Replays => self.replays_screen(ui, rect, st, io, out),
            Screen::Settings => self.settings_screen(ui, rect, st, io, out),
            Screen::Pause => self.pause(ui, rect, st, io, out),
            Screen::Race => self.race(ui, rect, st, io, out),
            Screen::Loading => self.loading(ui, rect, st, io, out),
        }
    }
}

/// Centred content area with margin.
pub fn content_rect(rect: Rect, max_w: f32, max_h: f32) -> Rect {
    let w = (rect.width() - 80.0).min(max_w);
    let h = (rect.height() - 60.0).min(max_h);
    Rect::from_center_size(rect.center(), vec2(w, h))
}

/// Splits a rectangle into areas.
pub fn child<R>(ui: &mut Ui, rect: Rect, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope_builder(UiBuilder::new().max_rect(rect), f).inner
}

pub fn dim_background(ui: &Ui, rect: Rect, alpha: u8) {
    ui.painter().rect_filled(rect, 0.0, Color32::from_black_alpha(alpha));
}

pub fn title(ui: &Ui, pos: Pos2, big: &str, small: &str) {
    let p = ui.painter();
    let r = p.text(pos, egui::Align2::LEFT_TOP, big, font(44.0), TEXT);
    if !small.is_empty() {
        p.text(Pos2::new(r.right() + 18.0, r.bottom() - 6.0), egui::Align2::LEFT_BOTTOM, small, font(20.0), TEXT_DIM);
    }
}

// ---------------------------------------------------------------- Virtual list

#[derive(Default)]
pub struct VList {
    pub sel: usize,
    pub scroll_to: bool,
    offset: f32,
    view_h: f32,
    row_h: f32,
    pub activated: Option<usize>,
}

impl VList {
    pub fn page(&self) -> usize {
        if self.row_h > 0.0 { ((self.view_h / self.row_h) as usize).saturating_sub(1).max(1) } else { 8 }
    }

    /// Handles up/down/page/home/end. Returns `true` if the selection moved.
    pub fn keys(&mut self, nav: &mut Nav, n: usize) -> bool {
        if n == 0 {
            self.sel = 0;
            return false;
        }
        let before = self.sel;
        let page = self.page();
        let mut sel = self.sel.min(n - 1);
        for k in nav.keys().to_vec() {
            match k {
                NavKey::Up => sel = sel.saturating_sub(1),
                NavKey::Down => sel = (sel + 1).min(n - 1),
                NavKey::PageUp => sel = sel.saturating_sub(page),
                NavKey::PageDown => sel = (sel + page).min(n - 1),
                NavKey::Home => sel = 0,
                NavKey::End => sel = n - 1,
                _ => continue,
            }
            nav.take(k);
        }
        self.sel = sel;
        if sel != before {
            self.scroll_to = true;
        }
        sel != before
    }

    /// Draws the visible rows. `row` draws one row and returns its response.
    pub fn show(&mut self, ui: &mut Ui, id: &str, n: usize, row_h: f32, mut row: impl FnMut(&mut Ui, usize, bool) -> egui::Response) {
        self.row_h = row_h;
        self.activated = None;
        let mut area = egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]);
        if self.scroll_to && n > 0 && self.view_h > 0.0 {
            let top = self.sel as f32 * row_h;
            let bottom = top + row_h;
            let mut off = self.offset;
            if top < off {
                off = top;
            } else if bottom > off + self.view_h {
                off = bottom - self.view_h;
            }
            area = area.vertical_scroll_offset(off.max(0.0));
            self.scroll_to = false;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let sel = self.sel;
        let mut clicked = None;
        let mut activated = None;
        let out = area.show_rows(ui, row_h, n, |ui, range| {
            for i in range {
                let resp = row(ui, i, i == sel);
                if resp.clicked() {
                    clicked = Some(i);
                }
                if resp.double_clicked() {
                    activated = Some(i);
                }
            }
        });
        self.offset = out.state.clamped_offset().y;
        self.view_h = out.inner_rect.height();
        if let Some(i) = clicked {
            self.sel = i;
        }
        self.activated = activated;
    }
}

/// Allocates a row (full width) and returns the click response.
pub fn row_rect(ui: &mut Ui, h: f32) -> (Rect, egui::Response) {
    let w = ui.available_width();
    ui.allocate_exact_size(vec2(w, h), Sense::click())
}

pub fn row_bg(ui: &Ui, rect: Rect, selected: bool, hovered: bool, alt: bool) {
    let p = ui.painter();
    if selected {
        p.rect_filled(rect.shrink2(vec2(2.0, 1.0)), radius(6), widgets::alpha(widgets::ACCENT, 70));
        p.rect_stroke(
            rect.shrink2(vec2(2.0, 1.0)),
            radius(6),
            egui::Stroke::new(1.5, widgets::alpha(widgets::ACCENT, 170)),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        p.rect_filled(rect, radius(6), Color32::from_white_alpha(16));
    } else if alt {
        p.rect_filled(rect, 0.0, Color32::from_white_alpha(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock;
    use crate::model::*;
    use crate::settings::GameAction;

    struct Rig {
        ctx: egui::Context,
        menus: Menus,
        st: UiState,
        time: f64,
    }

    impl Rig {
        fn new(screen: Screen) -> Rig {
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            let st = UiState { tracks: mock::tracks(300), tracks_version: 1, screen, ..Default::default() };
            let mut r = Rig { ctx, menus: Menus::default(), st, time: 0.0 };
            // Warm-up: layout, entry count and list height must be known once.
            for _ in 0..3 {
                r.step(&[]);
            }
            r
        }

        fn step(&mut self, keys: &[NavKey]) -> Vec<UiAction> {
            self.step_io(keys, None, None)
        }

        fn step_io(&mut self, keys: &[NavKey], key: Option<&str>, pad: Option<GpButton>) -> Vec<UiAction> {
            self.time += 0.016;
            self.ctx.set_pixels_per_point(1.0);
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 900.0))),
                time: Some(self.time),
                ..Default::default()
            };
            let mut io = Io {
                keys: keys.to_vec(),
                captured_key: key.map(str::to_string),
                captured_pad: pad,
                time: self.time,
                device: InputDevice::Keyboard,
                pointer_moved: false,
            };
            let mut out = Vec::new();
            let menus = &mut self.menus;
            let st = &self.st;
            let full = self.ctx.run_ui(raw, |ui| menus.run(ui, st, &mut io, &mut out));
            full.drop_without_applying_deltas();
            // Like the client: apply the settings.
            for a in &out {
                if let UiAction::ApplySettings(s) = a {
                    self.st.settings = (**s).clone();
                }
            }
            out
        }
    }

    #[test]
    fn main_menu_navigates_with_keyboard() {
        let mut r = Rig::new(Screen::MainMenu);
        assert_eq!(r.menus.shown, Screen::MainMenu);
        r.step(&[NavKey::Confirm]); // first entry: Play
        assert_eq!(r.menus.shown, Screen::TrackSelect);
        assert_eq!(r.menus.tracks.purpose, Purpose::Play);
        r.step(&[NavKey::Back]);
        r.step(&[]);
        assert_eq!(r.menus.shown, Screen::MainMenu);
        // There is no settings entry any more (settings live in the launcher): Play, Replays, Quit.
        r.step(&[NavKey::Down, NavKey::Down]);
        let a = r.step(&[NavKey::Confirm]);
        assert!(a.contains(&UiAction::Quit));
    }

    #[test]
    fn track_list_selection_search_and_play() {
        let mut r = Rig::new(Screen::TrackSelect);
        let first = r.menus.tracks.filtered.first().copied().unwrap();
        r.step(&[NavKey::Down, NavKey::Down, NavKey::Down]);
        assert_eq!(r.menus.tracks.list.sel, 3);
        let third = r.menus.tracks.filtered[3];
        assert_ne!(first, third);
        let a = r.step(&[NavKey::Confirm]);
        let want = r.st.tracks[third as usize].path.clone();
        assert_eq!(a, vec![UiAction::PlayTrack { path: want }]);
        // Home/End and page jumps
        r.step(&[NavKey::End]);
        assert_eq!(r.menus.tracks.list.sel, r.menus.tracks.filtered.len() - 1);
        r.step(&[NavKey::Home]);
        assert_eq!(r.menus.tracks.list.sel, 0);
        // Environment filter with arrow right: first step = Stadium
        let all = r.menus.tracks.filtered.len();
        r.step(&[NavKey::Right]);
        r.step(&[]);
        let stadium = r.menus.tracks.filtered.len();
        assert!(stadium < all && stadium > 0);
        for &i in &r.menus.tracks.filtered {
            assert_eq!(r.st.tracks[i as usize].environment, Environment::Stadium);
        }
        r.step(&[NavKey::Secondary]); // clear filter
        r.step(&[]);
        assert_eq!(r.menus.tracks.filtered.len(), all);
        // Typing starts the search
        r.step(&[NavKey::Char('d'), NavKey::Char('i'), NavKey::Char('r'), NavKey::Char('t')]);
        r.step(&[]);
        let hits = r.menus.tracks.filtered.len();
        assert!(hits > 0 && hits < all, "{hits}");
        assert!(r.menus.wants_text());
    }

    #[test]
    fn replay_mode_requests_replays() {
        let mut r = Rig::new(Screen::MainMenu);
        r.step(&[NavKey::Down]);
        r.step(&[NavKey::Confirm]); // Replays
        assert_eq!(r.menus.tracks.purpose, Purpose::Replays);
        let a = r.step(&[NavKey::Confirm]);
        assert!(matches!(a.first(), Some(UiAction::RequestReplays { .. })));
        assert_eq!(r.menus.shown, Screen::Replays);
        let track = r.menus.replays_for.clone().unwrap();
        r.st.replays = mock::replays(&r.st.tracks[0]);
        r.st.replays_track = Some(track);
        r.step(&[]);
        let a = r.step(&[NavKey::Down, NavKey::Confirm]);
        assert!(matches!(a.first(), Some(UiAction::WatchReplay { .. })));
        r.step(&[NavKey::Back]);
        assert_eq!(r.menus.shown, Screen::TrackSelect);
    }

    #[test]
    fn settings_values_change_and_controls_capture() {
        let mut r = Rig::new(Screen::Settings);
        // Row 1: resolution, 2: fullscreen. Toggle fullscreen with Right.
        let a = r.step(&[NavKey::Down, NavKey::Right]);
        let applied = a.iter().find_map(|x| if let UiAction::ApplySettings(s) = x { Some(s.clone()) } else { None });
        assert!(applied.expect("ApplySettings").graphics.fullscreen);
        // Go to controls, row 1 (throttle), slot 1 (key 2), and bind.
        r.step(&[NavKey::NextTab]);
        r.step(&[]);
        r.step(&[NavKey::Right]);
        r.step(&[NavKey::Confirm]);
        assert!(r.menus.capturing());
        // While binding, Esc counts as cancel, not as back.
        r.step(&[NavKey::Back]);
        assert!(!r.menus.capturing());
        assert_eq!(r.menus.shown, Screen::Settings);
        r.step(&[NavKey::Confirm]);
        assert!(r.menus.capturing());
        let a = r.step_io(&[], Some("KeyI"), None);
        assert!(a.contains(&UiAction::SaveSettings));
        assert_eq!(r.st.settings.controls.keys(GameAction::Accelerate), ["ArrowUp".to_string(), "KeyI".to_string()]);
        assert!(!r.menus.capturing());
        // Gamepad slot: Right, confirm, button X
        r.step(&[NavKey::Right]);
        r.step(&[NavKey::Confirm]);
        assert!(r.menus.capturing());
        let a = r.step_io(&[], None, Some(GpButton::West));
        assert!(a.contains(&UiAction::SaveSettings));
        assert_eq!(r.st.settings.controls.buttons(GameAction::Accelerate), [GpButton::West]);
        // X was bound to "Brake" and has been removed there.
        assert_eq!(r.st.settings.controls.buttons(GameAction::Brake), [GpButton::LeftTrigger2]);
    }

    #[test]
    fn pause_and_race_keys() {
        let mut r = Rig::new(Screen::Pause);
        let a = r.step(&[NavKey::Back]);
        assert_eq!(a, vec![UiAction::Resume]);
        let a = r.step(&[NavKey::Down, NavKey::Confirm]);
        assert_eq!(a, vec![UiAction::Restart]);
        // The pause menu no longer has a settings entry (settings live in the launcher).
        r.st.screen = Screen::Race;
        r.step(&[]);
        assert_eq!(r.menus.shown, Screen::Race);
        assert_eq!(r.step(&[NavKey::Back]), vec![UiAction::OpenPause]);
        assert_eq!(r.step(&[NavKey::Pause]), vec![UiAction::OpenPause]);
        // F3 toggles the FPS display via ApplySettings.
        let a = r.step(&[NavKey::ToggleFps]);
        assert!(matches!(&a[..], [UiAction::ApplySettings(s)] if s.interface.show_fps));
        // At the finish the original takes no restart input on the confirm key (respawn does nothing after the finish).
        r.st.race.phase = RacePhase::Finished(FinishInfo::race(1, Medal::None, false, None));
        assert!(r.step(&[NavKey::Confirm]).is_empty());
        r.st.race.phase = RacePhase::Running;
        assert!(r.step(&[NavKey::Confirm]).is_empty());
    }

    #[test]
    fn client_screen_change_is_adopted() {
        let mut r = Rig::new(Screen::MainMenu);
        r.st.screen = Screen::Race;
        r.step(&[]);
        assert_eq!(r.menus.shown, Screen::Race);
        r.st.screen = Screen::TrackSelect;
        r.step(&[]);
        assert_eq!(r.menus.shown, Screen::TrackSelect);
    }
}
