//! Race HUD, arranged as in the original: time bottom centre, speed bottom right, best time top left,
//! track name top right. Pure painting with the painter, no widgets and no layout system: costs only
//! a handful of short texts per frame. Font sizes never change from frame to frame (the glyph atlas would grow).

use egui::{Align2, Color32, Pos2, Rect, Ui, vec2};

use super::widgets::*;
use super::{Io, Menus};
use crate::colorcode;
use crate::input::NavKey;
use crate::model::*;

#[derive(Default)]
pub struct HudAnim {
    split_seq: u32,
    split_seen_at: f64,
    cd_digit: u8,
    cd_since: f64,
    go_since: Option<f64>,
}

const SPLIT_SHOW_S: f64 = 3.0;

impl Menus {
    pub(super) fn race(&mut self, ui: &mut Ui, rect: Rect, st: &UiState, io: &mut Io, out: &mut Vec<UiAction>) {
        let hud = &mut self.hud;
        let r = &st.race;
        let p = ui.painter().clone();
        let cx = rect.center().x;

        // ------------------------------------------------ Keys (Esc/Start)
        for k in &io.keys {
            match k {
                NavKey::Back | NavKey::Pause => out.push(UiAction::OpenPause),
                NavKey::ToggleFps => {
                    let mut s = st.settings.clone();
                    s.interface.show_fps = !s.interface.show_fps;
                    out.push(UiAction::ApplySettings(Box::new(s)));
                }
                _ => {}
            }
        }

        if st.original_hud || st.hud_hidden {
            if st.settings.interface.show_fps {
                let txt = format!("{:>4.0} FPS  {:>5.2} ms", st.fps, st.frame_ms);
                p.text(rect.left_bottom() + vec2(18.0, -14.0), Align2::LEFT_BOTTOM, &txt, mono(20.0), Color32::from_rgb(180, 255, 190));
            }
            return;
        }

        // ------------------------------------------------ Best time (top left), track (top right)
        if let Some(b) = r.best_time_ms {
            let pos = rect.left_top() + vec2(24.0, 16.0);
            shadow_text(&p, pos, Align2::LEFT_TOP, "Best time", font(22.0), TEXT_DIM);
            shadow_text(&p, pos + vec2(0.0, 28.0), Align2::LEFT_TOP, &format_time(b), mono(34.0), GOLD);
        }
        if !st.current_track_name.is_empty() {
            let name = colorcode::strip(&st.current_track_name);
            shadow_text(&p, Pos2::new(rect.right() - 24.0, rect.top() + 16.0), Align2::RIGHT_TOP, &name, font(30.0), TEXT);
        }

        // ------------------------------------------------ FPS (bottom left)
        if st.settings.interface.show_fps {
            let txt = format!("{:>4.0} FPS  {:>5.2} ms", st.fps, st.frame_ms);
            p.text(rect.left_bottom() + vec2(18.0, -14.0), Align2::LEFT_BOTTOM, &txt, mono(20.0), Color32::from_rgb(180, 255, 190));
        }

        // ------------------------------------------------ Race time bottom centre, CP and split above
        let time_txt = match r.phase {
            RacePhase::Finished(f) => format_race_time(f.time_ms as i32),
            RacePhase::Countdown(_) => format_race_time(r.time_ms.min(0)),
            _ => format_race_time(r.time_ms.max(0)),
        };
        let mut y = rect.bottom() - 18.0;
        shadow_text(&p, Pos2::new(cx, y), Align2::CENTER_BOTTOM, &time_txt, mono(64.0), TEXT);
        if r.show_respawns {
            let pos = Pos2::new(cx - 190.0, y);
            shadow_text(&p, pos, Align2::RIGHT_BOTTOM, &r.respawns.to_string(), mono(64.0), Color32::from_rgb(255, 170, 60));
            shadow_text(&p, pos - vec2(0.0, 70.0), Align2::RIGHT_BOTTOM, "Respawns", font(22.0), TEXT_DIM);
        }
        y -= 76.0;
        if r.show_laps && !matches!(r.phase, RacePhase::Finished(_)) {
            let lap = format!("Lap {} / {}   {}", r.lap, r.laps_total, format_race_time(r.lap_time_ms.min(i32::MAX as u32) as i32));
            shadow_text(&p, Pos2::new(cx, y), Align2::CENTER_BOTTOM, &lap, font(28.0), TEXT);
            y -= 36.0;
        }
        if r.checkpoints_total > 0 {
            let cp = format!("CP {} / {}", r.checkpoint, r.checkpoints_total);
            shadow_text(&p, Pos2::new(cx, y), Align2::CENTER_BOTTOM, &cp, font(26.0), Color32::from_rgb(210, 220, 235));
            y -= 34.0;
        }

        // ------------------------------------------------ Split difference (3 s after a checkpoint)
        if let Some(sp) = r.split {
            if sp.seq != hud.split_seq {
                hud.split_seq = sp.seq;
                hud.split_seen_at = io.time;
            }
            let age = io.time - hud.split_seen_at;
            if age < SPLIT_SHOW_S && matches!(r.phase, RacePhase::Running) {
                let fade = ((SPLIT_SHOW_S - age) / 0.6).clamp(0.0, 1.0) as f32;
                let base = if sp.diff_ms <= 0 { GOOD } else { BAD };
                let c = alpha(base, (255.0 * fade) as u8);
                let sh = Color32::from_black_alpha((170.0 * fade) as u8);
                let txt = format_delta(sp.diff_ms);
                shadow_text_c(&p, Pos2::new(cx, y - 6.0), Align2::CENTER_BOTTOM, &txt, mono(48.0), c, sh);
            }
        }

        // ------------------------------------------------ Stunts: points top centre, remaining time below
        if let Some(points) = r.stunts_score {
            let top = rect.top() + 14.0;
            shadow_text(&p, Pos2::new(cx, top), Align2::CENTER_TOP, "Points", font(22.0), TEXT_DIM);
            shadow_text(&p, Pos2::new(cx, top + 24.0), Align2::CENTER_TOP, &points.to_string(), mono(72.0), GOLD);
            if let Some(left) = r.stunts_time_left_ms {
                let over = left < 0;
                let txt = format_race_time(left.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32);
                shadow_text(&p, Pos2::new(cx, top + 108.0), Align2::CENTER_TOP, &txt, mono(40.0), if over { BAD } else { TEXT });
            }
        }

        // ------------------------------------------------ Speed (bottom right)
        let speed = format!("{:>3}", r.speed_kmh.max(0.0).round() as i32);
        let base = Pos2::new(rect.right() - 36.0, rect.bottom() - 28.0);
        shadow_text(&p, base, Align2::RIGHT_BOTTOM, "km/h", font(30.0), Color32::from_rgb(200, 210, 225));
        shadow_text(&p, base - vec2(112.0, 0.0), Align2::RIGHT_BOTTOM, &speed, mono(130.0), Color32::WHITE);

        // ------------------------------------------------ Countdown / GO / finish
        match r.phase {
            RacePhase::Countdown(n) => {
                if hud.cd_digit != n {
                    hud.cd_digit = n;
                    hud.cd_since = io.time;
                }
                hud.go_since = None;
                let t = ((io.time - hud.cd_since) / 1.0).clamp(0.0, 1.0);
                let a = (255.0 * (1.0 - 0.55 * t)) as u8;
                // Three fixed sizes instead of continuous scaling.
                let size = if t < 0.12 { 300.0 } else if t < 0.30 { 270.0 } else { 240.0 };
                let pos = Pos2::new(cx, rect.top() + rect.height() * 0.42);
                shadow_text_c(&p, pos, Align2::CENTER_CENTER, &n.to_string(), mono(size), alpha(Color32::from_rgb(255, 214, 80), a), Color32::from_black_alpha(a / 2));
            }
            RacePhase::Go => {
                hud.cd_digit = 0;
                let since = *hud.go_since.get_or_insert(io.time);
                let t = ((io.time - since) / 1.0).clamp(0.0, 1.0);
                let a = (255.0 * (1.0 - t * t)) as u8;
                let pos = Pos2::new(cx, rect.top() + rect.height() * 0.42);
                shadow_text_c(&p, pos, Align2::CENTER_CENTER, "GO!", mono(240.0), alpha(GOOD, a), Color32::from_black_alpha(a / 2));
            }
            RacePhase::Running => {
                hud.cd_digit = 0;
                hud.go_since = None;
            }
            RacePhase::Finished(f) => {
                hud.go_since = None;
                finish_panel(&p, rect, &f, io);
            }
        }
    }
}

/// Difference in the mode's main unit with sign; time keeps the usual `+1.234` form.
fn delta_text(mode: GameMode, d: i64) -> String {
    match mode {
        GameMode::Race | GameMode::Puzzle => format_delta(d.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32),
        GameMode::Platform => format!("{d:+} Respawns"),
        GameMode::Stunts => format!("{d:+} points"),
    }
}

fn finish_panel(p: &egui::Painter, rect: Rect, f: &FinishInfo, io: &Io) {
    let w = 760.0;
    let h = 560.0;
    let r = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + rect.height() * 0.46), vec2(w, h));
    panel(p, r);
    let cx = r.center().x;
    p.text(Pos2::new(cx, r.top() + 24.0), Align2::CENTER_TOP, "FINISH", font(42.0), TEXT_DIM);
    let col = if f.new_record { GOLD } else { Color32::WHITE };
    let (main, unit, sub_line) = match (f.mode, f.stunts_score) {
        (GameMode::Platform, _) => (f.respawns.to_string(), Some("Respawns"), Some(format_time(f.time_ms))),
        (GameMode::Stunts, Some(pts)) => (pts.to_string(), Some("Points"), Some(format_time(f.time_ms))),
        _ => (format_time(f.time_ms), None, None),
    };
    p.text(Pos2::new(cx, r.top() + 82.0), Align2::CENTER_TOP, main, mono(120.0), col);
    let mut y = r.top() + 232.0;
    if let Some(unit) = unit {
        p.text(Pos2::new(cx, y - 8.0), Align2::CENTER_TOP, unit, font(30.0), TEXT_DIM);
        y += 34.0;
    }
    if let Some(t) = sub_line {
        p.text(Pos2::new(cx, y - 8.0), Align2::CENTER_TOP, t, mono(34.0), TEXT);
        y += 42.0;
    }
    if f.new_record {
        let txt = if matches!(f.mode, GameMode::Race | GameMode::Puzzle) { "New best time!" } else { "New best score!" };
        p.text(Pos2::new(cx, y), Align2::CENTER_TOP, txt, font(36.0), GOLD);
        y += 44.0;
    }
    if let Some(d) = f.delta {
        let better = if f.mode == GameMode::Stunts { d >= 0 } else { d <= 0 };
        let c = if better { GOOD } else { BAD };
        p.text(Pos2::new(cx, y), Align2::CENTER_TOP, format!("{} vs. best score", delta_text(f.mode, d)), mono(30.0), c);
        y += 40.0;
    }
    if let Some(lap) = f.best_lap_ms {
        p.text(Pos2::new(cx, y), Align2::CENTER_TOP, format!("Fastest lap {}", format_time(lap)), font(26.0), TEXT_DIM);
    }
    // Medal and target of the next one
    let my = r.bottom() - 112.0;
    if f.medal != Medal::None {
        let mut label = format!("{} medal", f.medal.label());
        if f.new_medal {
            label.push_str(" (new)");
        }
        medal_dot(p, Pos2::new(cx - 110.0, my), 16.0, rgb(f.medal.color()), true);
        p.text(Pos2::new(cx - 84.0, my), Align2::LEFT_CENTER, label, font(26.0), TEXT);
    }
    if let Some((m, target)) = f.next_medal {
        let txt = format!("Next medal: {} from {}", m.label(), format_target(f.mode, target));
        p.text(Pos2::new(cx, my + 34.0), Align2::CENTER_CENTER, txt, font(22.0), TEXT_DIM);
    }
    let hints = [hint("Esc", "Start", "Menu")];
    hint_bar(p, Rect::from_min_size(Pos2::new(r.left() + 120.0, r.bottom() - 36.0), vec2(w - 120.0, 30.0)), io.device, &hints);
}
