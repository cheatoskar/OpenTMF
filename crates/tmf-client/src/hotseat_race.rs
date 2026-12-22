//! The hot seat match ([`crate::hotseat`]) on the running race: message boxes, restarts, end of the match.

use std::time::Instant;

use tmf_menu::screens::{HotSeatCard, race_clock};
use tmf_scene::Mode;
use tmf_ui::{RacePhase, Screen};

use crate::ghost::Ghost;
use crate::hotseat::{self, HotSeat, Message, Next};
use crate::sim_factory::TrackRequest;
use crate::sim_thread::{Cmd, StartPhase};
use crate::{App, Phase, media, race_hud};

impl App {
    /// analysis of the original executable: once per frame, after the HUD took over the simulation's state.
    pub(crate) fn hotseat_frame(&mut self, now: Instant, dt: f32) {
        let Phase::Race(race) = &mut self.phase else { return };
        let Some(h) = self.hotseat.as_mut() else { return };
        let dialog = self.menu.as_ref().is_some_and(|m| m.race_menu_open());
        let intro = self.camera.intro_active() || race.media.as_ref().is_some_and(media::MediaRun::intro_active);
        if race.mode != Mode::Live || race.settle.is_some() || self.ui.screen != Screen::Race || dialog || intro || h.over() {
            return;
        }
        if !h.run_counts(race.view.run_id) {
            return;
        }
        if h.message().is_none() {
            if let (Some(at), RacePhase::Finished(f)) = (race.finished_at, &self.ui.race.phase) {
                if now >= at + race_hud::RESULT_DELAY && self.camera.finish_clip_done() {
                    let next = h.finish(f.time_ms, race.run_outcome.as_ref().map(|o| o.replay.clone()));
                    self.hotseat_next(next);
                }
                return;
            }
            if !race.paused && race.sim.shared.start_phase(now) == StartPhase::Running {
                h.drive(dt * 1000.0);
            }
            h.take_elimination();
        }
        let (msgid, player) = match h.message() {
            Some(Message::Turn(p)) => ("It's $<%1$> turn to play!", *p),
            Some(Message::Eliminated(p)) if h.mode() == hotseat::Mode::Time => ("$<%1$> is eliminated!\nTime expired!", *p),
            Some(Message::Eliminated(p)) => ("$<%1$> is eliminated!", *p),
            None => return,
        };
        if race.begin_sent {
            race.sim.send(Cmd::Pause(true));
            race.paused = true;
        }
        let player = h.players[player].clone();
        let shown = self.menu.as_mut().is_some_and(|m| m.error.is_none() && m.open_hotseat_message(msgid, &player));
        if !shown {
            self.hotseat_confirm();
        }
    }

    /// OK on the message.
    pub(crate) fn hotseat_confirm(&mut self) {
        match self.hotseat.as_mut().and_then(HotSeat::confirm) {
            Some(Next::Again) => {
                // Before the first start the countdown has not begun yet.
                if matches!(&self.phase, Phase::Race(r) if r.begin_sent) {
                    self.hotseat_restart();
                }
            }
            Some(next) => self.hotseat_next(next),
            None => {}
        }
    }

    fn hotseat_next(&mut self, next: Next) {
        match (next, &self.hotseat, self.menu.as_mut()) {
            (Next::Again, ..) => self.hotseat_restart(),
            // The message comes over the finished run; its OK restarts (references `nacht-2212/hs-10`, `hs-18`).
            (Next::Change, ..) => {}
            (Next::Over, Some(h), Some(m)) => {
                m.open_hotseat_result(&h.ranking());
            }
            (Next::Over, ..) => {}
        }
    }

    /// Loads a track of the running match.
    pub(crate) fn hotseat_load(&mut self, path: Option<std::path::PathBuf>) {
        let req = TrackRequest {
            path,
            mode: Some(Mode::Live),
            packs: self.packs.clone(),
            mock: self.args.mock,
            autopilot: false,
            record: true,
            match_run: true,
        };
        self.start_load(req, None, true);
    }

    pub(crate) fn hotseat_revenge(&mut self) {
        if let Some(h) = self.hotseat.as_mut() {
            h.reset();
        }
    }

    fn hotseat_restart(&mut self) {
        if let (Some(h), Phase::Race(race)) = (self.hotseat.as_mut(), &mut self.phase) {
            h.restart_sent(race.view.run_id);
            race.finished_at = None;
            let mut ghosts = h.ghosts().into_iter().filter_map(|(player, name, replay)| {
                Ghost::from_replay(replay, name, player.checked_sub(1)).inspect_err(|e| eprintln!("Ghost not loaded: {e}")).ok()
            });
            race.ghost = ghosts.next();
            race.extra_ghosts = ghosts.collect();
        }
        self.restart_run();
    }

    /// A restart by the player: it costs a try and is not possible between two runs.
    pub(crate) fn hotseat_allows_restart(&mut self) -> bool {
        let (Some(h), Phase::Race(race)) = (self.hotseat.as_mut(), &self.phase) else { return true };
        if race.view.curr.snap.race_completed || !h.restart() {
            return false;
        }
        h.restart_sent(race.view.run_id);
        true
    }
}

/// Test hook `TMF_HOTSEAT=<players>,<m:ss or number of tries>`: an automated live run is a hot seat match.
pub(crate) fn forced(automated: bool) -> Option<HotSeat> {
    let v = std::env::var("TMF_HOTSEAT").ok().filter(|_| automated)?;
    let (n, limit) = v.split_once(',').unwrap_or((&v, "5:00"));
    let n: usize = n.parse().ok().filter(|n| (2..=8).contains(n))?;
    let mut setup = hotseat::Setup::default();
    if limit.contains(':') {
        setup.set_time_limit(limit);
    } else {
        setup.mode = hotseat::Mode::Tries;
        setup.set_rounds(limit);
    }
    Some(HotSeat::new((1..=n).map(|i| format!("Player {i}")).collect(), setup))
}

pub(crate) fn cards(h: &HotSeat) -> Vec<HotSeatCard> {
    h.cards().map(|(name, best, left)| HotSeatCard { name: name.to_string(), score: best.map(race_clock).unwrap_or_default(), left }).collect()
}
