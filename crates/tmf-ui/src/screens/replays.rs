//! Replay list of a track.

use egui::{Align2, Color32, Pos2, Rect, Ui, vec2};

use super::widgets::*;
use super::{Io, Menus, VList, content_rect, dim_background, row_bg, row_rect, title};
use crate::colorcode;
use crate::input::NavKey;
use crate::model::*;

#[derive(Default)]
pub struct ReplaysView {
    list: VList,
    last_track: Option<std::path::PathBuf>,
}

const ROW_H: f32 = 46.0;

impl Menus {
    pub(super) fn replays_screen(&mut self, ui: &mut Ui, rect: Rect, st: &UiState, io: &mut Io, out: &mut Vec<UiAction>) {
        dim_background(ui, rect, 110);
        self.nav.begin(&io.keys, io.pointer_moved, false);
        let area = content_rect(rect, 1300.0, 900.0);

        // Track name from the list, if known.
        let track = self.replays_for.clone();
        let name = track
            .as_ref()
            .and_then(|p| st.tracks.iter().find(|t| &t.path == p))
            .map_or_else(String::new, |t| colorcode::strip(&t.name));
        title(ui, area.left_top(), "Replays", &name);

        let ready = track.is_some() && st.replays_track == track;
        let rv = &mut self.replays;
        if rv.last_track != track {
            rv.last_track = track;
            rv.list = VList::default();
        }
        let n = if ready { st.replays.len() } else { 0 };
        rv.list.keys(&mut self.nav, n);
        let mut back = false;
        let mut activate = false;
        for k in self.nav.keys().to_vec() {
            match k {
                NavKey::Back => back = true,
                NavKey::Confirm => activate = true,
                _ => {}
            }
        }

        let body = Rect::from_min_max(Pos2::new(area.left(), area.top() + 72.0), Pos2::new(area.right(), area.bottom() - 52.0));
        panel(ui.painter(), body);
        let inner = body.shrink(16.0);
        let w = inner.width();
        let cols = [0.0, w * 0.07, w * 0.44, w * 0.60, w * 0.76];
        let p = ui.painter();
        for (x, t) in cols.iter().zip(["#", "Player", "Time", "Gap", "Date"]) {
            p.text(Pos2::new(inner.left() + x, inner.top() + 14.0), Align2::LEFT_CENTER, t, font(17.0), TEXT_DIM);
        }
        p.line_segment(
            [Pos2::new(inner.left(), inner.top() + 32.0), Pos2::new(inner.right(), inner.top() + 32.0)],
            egui::Stroke::new(1.0, Color32::from_white_alpha(30)),
        );
        let list_rect = Rect::from_min_max(Pos2::new(inner.left(), inner.top() + 38.0), inner.max);
        if !ready {
            p.text(list_rect.center_top() + vec2(0.0, 60.0), Align2::CENTER_TOP, "Loading replays \u{2026}", font(22.0), TEXT_DIM);
        } else if st.replays.is_empty() {
            p.text(list_rect.center_top() + vec2(0.0, 60.0), Align2::CENTER_TOP, "There are no replays for this track yet.", font(22.0), TEXT_DIM);
        } else {
            let best = st.replays.iter().map(|r| r.time_ms).min().unwrap_or(0);
            let replays = &st.replays;
            super::child(ui, list_rect, |ui| {
                rv.list.show(ui, "replay-list", replays.len(), ROW_H, |ui, i, selected| {
                    let r = &replays[i];
                    let (rr, resp) = row_rect(ui, ROW_H);
                    row_bg(ui, rr, selected, resp.hovered(), i % 2 == 1);
                    let p = ui.painter();
                    let cy = rr.center().y;
                    let own = if r.own { ACCENT } else { TEXT };
                    p.text(Pos2::new(rr.left() + cols[0] + 10.0, cy), Align2::LEFT_CENTER, format!("{}", i + 1), mono(19.0), TEXT_DIM);
                    let spans = colorcode::parse(&r.player);
                    paint_name(p, &spans, rr.left() + cols[1], cy, 21.0, own, cols[2] - cols[1] - 10.0);
                    if r.own {
                        p.text(Pos2::new(rr.left() + cols[2] - 60.0, cy), Align2::RIGHT_CENTER, "du", font(15.0), ACCENT);
                    }
                    p.text(Pos2::new(rr.left() + cols[2], cy), Align2::LEFT_CENTER, format_time(r.time_ms), mono(20.0), own);
                    let d = r.time_ms.saturating_sub(best);
                    let dt = if d == 0 { "\u{2013}".to_string() } else { format!("+{}.{:03}", d / 1000, d % 1000) };
                    p.text(Pos2::new(rr.left() + cols[3], cy), Align2::LEFT_CENTER, dt, mono(18.0), TEXT_DIM);
                    p.text(Pos2::new(rr.left() + cols[4], cy), Align2::LEFT_CENTER, &r.date, font(18.0), TEXT_DIM);
                    resp
                });
            });
            if rv.list.activated.is_some() {
                activate = true;
            }
            if activate
                && let Some(r) = replays.get(rv.list.sel) {
                    out.push(UiAction::WatchReplay { path: r.path.clone() });
                }
        }
        if back {
            self.back(Screen::TrackSelect);
        }
        let hints = [hint("Up/Down", "D-Pad", "Select"), hint("Enter", "A", "Play"), hint("Esc", "B", "Back")];
        super::widgets::hint_bar(ui.painter(), Rect::from_min_size(Pos2::new(area.left(), area.bottom() - 40.0), vec2(area.width(), 36.0)), io.device, &hints);
        self.nav.end();
    }
}
