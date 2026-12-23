//! The test drive in the game's own race interface instead of an editor panel: the solo race HUD
//! (`UiDriving2SingleRootCommon`, `tmf_menu::screens::race_hud`), the race menu on Escape
//! (`FrameDialogQuitRace`) and the result after the finish (`FrameDialogChallengeResult`).
//!
//! In the original the editor's test drive switches the application into the normal race, so the HUD is the
//! race's own. `FrameDialogQuitRace` stores a card `ButtonEditor` on the row
//! of `ButtonSelectOpponents` (alternatives share a row), with a handler that returns to the editor (`DialogQuitRace`
//! analysis of the original executable shows it in play mode Puzzle only and drops the opponents there, analysis of the original executable);
//! `FrameDialogChallengeResult` has `ButtonEdit` on the slot of `ButtonSendScore` with the same kind of handler.
//! The frame labels `ButtonEditor` "Modify Track".

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::{Color32, Rect, Vec2};
use tmf_menu::scene;
use tmf_menu::screens::{self, CheckpointHud, RaceHudValues, ResultValues, Screen, race_clock};

use crate::orig::{Map, OrigUi, Panel};

/// Time from the finish to the result dialog (tmf-client's `RESULT_DELAY`, estimated there).
pub const RESULT_DELAY: Duration = Duration::from_millis(1500);
/// How long a checkpoint time stays up (as in tmf-client's race HUD feed).
const CHECKPOINT_SHOW: Duration = Duration::from_secs(3);

/// What the test drive shows this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DriveHud {
    pub time_ms: u32,
    pub checkpoints: u32,
    pub speed_kmh: f32,
    pub finish_ms: Option<u32>,
    pub track: String,
    /// Author, gold, silver, bronze of a validated track (for the medals of the result).
    pub medals: Option<[i32; 4]>,
}

/// What a click in the race interface asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Resume,
    Retry,
    BackToEditor,
    /// Leave the race and the puzzle (analysis of the original executable; only `ButtonEditor` leads back to the editor).
    Leave,
}

#[derive(Default)]
pub struct RaceUi {
    hud: Option<Screen>,
    shown: Option<(RaceHudValues, (u32, u32))>,
    list: tmf_menu::draw::DrawList,
    menu: Option<Panel>,
    result: Option<Panel>,
    cp: (u32, Option<(Instant, CheckpointHud)>),
    finished_at: Option<(u32, Instant)>,
    best: Option<u32>,
}

/// Medals a time earns on a validated track: 1 bronze .. 4 author.
pub fn medals_of(ms: u32, m: Option<[i32; 4]>) -> u8 {
    let Some(m) = m else { return 0 };
    let t = ms as i64;
    m.iter().position(|&lim| lim > 0 && t <= i64::from(lim)).map_or(0, |i| 4 - i as u8)
}

impl RaceUi {
    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub fn result_open(&self) -> bool {
        self.result.is_some()
    }

    /// Escape in the race of Solo > Puzzle: opens the race menu, or closes it again.
    pub fn toggle_menu(&mut self, orig: &OrigUi) {
        if self.menu.take().is_some() {
            return;
        }
        let Some(mut s) = screens::race_menu(&orig.set) else { return };
        let row = s.root.find("ButtonSelectOpponents").map(|i| i.pos);
        if let (Some(t), Some(card)) = (row, s.root.find_mut("ButtonEditor")) {
            let (dx, dy) = (t[0] - card.pos[0], t[1] - card.pos[1]);
            card.translate(dx, dy);
        }
        s.runtime.hidden.remove("ButtonEditor");
        s.runtime.hide("ButtonSelectOpponents");
        s.runtime.set("ButtonEditor/EntryStrInt1", "Modify Track");
        // Active in the original; these dialogs live in the client's menu, which does not run under the editor.
        for id in ["ButtonInputSettings", "ButtonStereoscopySettings"] {
            s.runtime.disabled.insert(id.to_string());
        }
        self.menu = Some(Panel::new(s.root, s.runtime));
    }

    /// A new run (retry): the HUD starts over, the session best stays.
    pub fn restart(&mut self) {
        self.result = None;
        self.menu = None;
        self.finished_at = None;
        self.cp = (0, None);
    }

    fn hud_values(&mut self, d: &DriveHud, now: Instant) -> RaceHudValues {
        if d.checkpoints != self.cp.0 {
            let new_cp = d.checkpoints > self.cp.0 && d.finish_ms.is_none();
            self.cp = (d.checkpoints, new_cp.then(|| (now, CheckpointHud { time: race_clock(d.time_ms), delta: None, lap_time: None })));
        }
        RaceHudValues {
            time: race_clock(d.finish_ms.unwrap_or(d.time_ms)),
            speed: format!("{}", d.speed_kmh.max(0.0).round() as i32),
            distance: None,
            challenge_name: d.track.clone(),
            // The editor shows no author (usually the account login, see NOTIZEN "Datenschutz").
            author: String::new(),
            checkpoint: self.cp.1.as_ref().filter(|(at, _)| now.duration_since(*at) < CHECKPOINT_SHOW).map(|(_, c)| c.clone()),
            best: self.best.map(race_clock),
            ..RaceHudValues::default()
        }
    }

    /// Draws HUD, race menu or result over the driving view.
    pub fn ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, d: &DriveHud, panels: &mut Vec<Rect>) -> Outcome {
        let now = Instant::now();
        let screen = ui.max_rect();
        if let Some(f) = d.finish_ms {
            if self.finished_at.is_none_or(|(ms, _)| ms != f) {
                self.finished_at = Some((f, now));
                self.best = Some(self.best.map_or(f, |b| b.min(f)));
            }
        } else if self.finished_at.is_some() {
            self.finished_at = None;
        }
        if self.result.is_none()
            && self.menu.is_none()
            && let Some((f, at)) = self.finished_at
            && now.duration_since(at) >= RESULT_DELAY
        {
            self.result = self.open_result(orig, d, f);
        }

        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("race-hud")));
        if self.menu.is_none() && self.result.is_none() {
            let v = self.hud_values(d, now);
            let size = (screen.width().max(1.0).round() as u32, screen.height().max(1.0).round() as u32);
            if self.hud.is_none() {
                self.hud = screens::race_hud(&orig.set);
            }
            if let Some(s) = self.hud.as_mut() {
                if self.shown.as_ref().is_none_or(|(sv, sz)| *sv != v || *sz != size) {
                    s.set_race_hud(&v);
                    self.list = scene::draw_over_scene(&s.root, &orig.set.assets, &s.runtime, size.0, size.1, &HashMap::new());
                    self.shown = Some((v, size));
                }
                let map = Map { origin: screen.min, sx: screen.width() / size.0 as f32, sy: screen.height() / size.1 as f32 };
                orig.paint(&painter, &self.list, &map);
            }
            return Outcome::None;
        }

        // Menu and result: the 4:3 menu space over the full window height, as the client centres them.
        panels.push(screen);
        let h = screen.height();
        let map = Map::stretched(Rect::from_center_size(screen.center(), Vec2::new(h * 4.0 / 3.0, h)));
        painter.rect_filled(screen, 0.0, Color32::from_black_alpha(60));
        let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
        let (panel, is_menu) = match (self.menu.as_mut(), self.result.as_mut()) {
            (Some(m), _) => (m, true),
            (None, Some(r)) => (r, false),
            _ => return Outcome::None,
        };
        panel.paint(orig, &painter, &map);
        let Some(id) = pos.and_then(|p| panel.pointer(&map, p, down, up)) else { return Outcome::None };
        let out = match (is_menu, id.as_str()) {
            (true, "ButtonResume") => Outcome::Resume,
            (true, "ButtonEditor") => Outcome::BackToEditor,
            (true, "ButtonQuit") => Outcome::Leave,
            (false, "ButtonRetry") => Outcome::Retry,
            (false, "ButtonEdit" | "ButtonQuit") => Outcome::BackToEditor,
            _ => Outcome::None,
        };
        if out == Outcome::Resume {
            self.menu = None;
        }
        out
    }

    /// Centre (window points) of a control of the open menu or result, for scripted clicks.
    pub fn center_of(&self, screen: Rect, id: &str) -> Option<egui::Pos2> {
        let h = screen.height();
        let map = Map::stretched(Rect::from_center_size(screen.center(), Vec2::new(h * 4.0 / 3.0, h)));
        self.menu.as_ref().or(self.result.as_ref())?.rect_of(&map, id).map(|r| r.center())
    }

    fn open_result(&self, orig: &OrigUi, d: &DriveHud, f: u32) -> Option<Panel> {
        let v = ResultValues {
            new_score: race_clock(f),
            best_score: self.best.filter(|&b| b < f).map(race_clock),
            medals: medals_of(f, d.medals),
            track: d.track.clone(),
            author: String::new(),
            points: false,
        };
        let mut s = screens::challenge_result(&orig.set, &v)?;
        s.runtime.hidden.remove("ButtonEdit");
        s.runtime.set("ButtonEdit/EntryStrInt1", "Edit");
        // `ButtonEdit` sits on the slot of `ButtonSendScore` (alternatives, like the race menu's editor card).
        s.runtime.hide("ButtonSendScore");
        // Saving the replay has nothing behind it in the editor.
        s.runtime.disabled.insert("ButtonReplay".to_string());
        Some(Panel::new(s.root, s.runtime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn medals_follow_the_limits() {
        let m = Some([3680, 4000, 5000, 6000]);
        assert_eq!(medals_of(3680, m), 4);
        assert_eq!(medals_of(3900, m), 3);
        assert_eq!(medals_of(5000, m), 2);
        assert_eq!(medals_of(6000, m), 1);
        assert_eq!(medals_of(6001, m), 0);
        assert_eq!(medals_of(3000, None), 0);
    }
}
