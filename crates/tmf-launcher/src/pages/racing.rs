//! Racing page: camera, opponents and what a race shows and saves.

use egui::Ui;
use tmf_ui::settings::{CameraView, MAX_OPPONENTS};

use super::Filter;
use crate::edition::Half;
use crate::app::LauncherState;
use crate::strings::controls as S;
use crate::strings::library as SL;
use crate::widgets::section_card;

pub fn show(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    let with_mods = st.edition.has_mods();
    let s = &mut st.settings;
    // Kept among the add-ons, as its tile in the menu on Insert.
    let seat_row = with_mods.then_some((S::CAM3_SEAT(), Some(S::CAM3_SEAT_HINT())));
    let rows = [S::CAM_VIEW(), S::CAM_FOV(), S::CAM_DISTANCE(), S::CAM_HEIGHT(), S::CAM_SMOOTHING(), S::CAM_SHAKE()].map(|l| (l, None));
    if f.any(&rows.into_iter().chain(seat_row).collect::<Vec<_>>()) {
        section_card(ui, S::SEC_CAMERA(), |ui| {
            f.choice(ui, S::CAM_VIEW(), None, false, &CameraView::ALL.map(|v| (v, v.label().to_string())), &mut s.camera.default_view);
            if with_mods {
                let mut seat = s.addons.has("firstperson");
                f.toggle(ui, S::CAM3_SEAT(), Some(S::CAM3_SEAT_HINT()), false, &mut seat);
                s.addons.set_if_changed("firstperson", seat);
            }
            let c = &mut s.camera;
            f.slider(ui, S::CAM_FOV(), None, false, &mut c.fov_deg, (40.0, 140.0), 1.0, |v| format!("{v:.0}°"));
            f.slider(ui, S::CAM_DISTANCE(), None, false, &mut c.distance, (2.0, 30.0), 0.5, |v| format!("{v:.1} m"));
            f.slider(ui, S::CAM_HEIGHT(), None, false, &mut c.height, (0.0, 10.0), 0.25, |v| format!("{v:.2} m"));
            f.slider(ui, S::CAM_SMOOTHING(), None, false, &mut c.smoothing, (0.0, 1.0), 0.05, |v| format!("{:.0} %", v * 100.0));
            f.toggle(ui, S::CAM_SHAKE(), None, false, &mut c.shake);
        });
    }

    let rows = [
        (S::SHOW_GHOSTS(), Some(S::SHOW_GHOSTS_HINT())),
        (S::OPPONENTS(), Some(S::OPPONENTS_HINT())),
        (S::MAX_OPPONENTS(), Some(S::MAX_OPPONENTS_HINT())),
        (S::HIDE_CLOSE(), Some(S::HIDE_CLOSE_HINT())),
        (S::ASK_OPPONENTS(), Some(S::ASK_OPPONENTS_HINT())),
    ];
    if f.any(&rows) {
        section_card(ui, S::SEC_OPPONENTS(), |ui| {
            f.toggle(ui, S::SHOW_GHOSTS(), Some(S::SHOW_GHOSTS_HINT()), false, &mut s.profile.show_ghosts);
            f.toggle(ui, S::OPPONENTS(), Some(S::OPPONENTS_HINT()), false, &mut s.game.opponents);
            let all: Vec<_> = (0..=MAX_OPPONENTS).map(|n| (n, n.to_string())).collect();
            f.choice(ui, S::MAX_OPPONENTS(), Some(S::MAX_OPPONENTS_HINT()), !s.game.opponents, &all, &mut s.game.max_opponents);
            f.toggle(ui, S::HIDE_CLOSE(), Some(S::HIDE_CLOSE_HINT()), false, &mut s.game.hide_close);
            f.toggle(ui, S::ASK_OPPONENTS(), Some(S::ASK_OPPONENTS_HINT()), false, &mut s.profile.solo_opponents);
        });
    }

    let rows = [
        (S::RACE_HELP(), Some(S::RACE_HELP_HINT())),
        (SL::OWN_SPLITS(), Some(SL::OWN_SPLITS_HINT())),
        (SL::TRIES(), Some(SL::TRIES_HINT())),
        (SL::SAVE_TRIES(), Some(SL::SAVE_TRIES_HINT())),
        (SL::SORT_AUTOSAVES(), Some(SL::SORT_AUTOSAVES_HINT())),
    ];
    if f.any(&rows) {
        section_card(ui, SL::SEC_RACE(), |ui| {
            f.toggle(ui, S::RACE_HELP(), Some(S::RACE_HELP_HINT()), false, &mut s.profile.display_race_help);
            let g = &mut s.game;
            f.toggle(ui, SL::OWN_SPLITS(), Some(SL::OWN_SPLITS_HINT()), false, &mut g.own_splits);
            f.toggle(ui, SL::TRIES(), Some(SL::TRIES_HINT()), false, &mut g.count_tries);
            f.toggle(ui, SL::SAVE_TRIES(), Some(SL::SAVE_TRIES_HINT()), false, &mut g.save_tries);
            let sorted = g.sort_autosaves;
            f.toggle(ui, SL::SORT_AUTOSAVES(), Some(SL::SORT_AUTOSAVES_HINT()), false, &mut g.sort_autosaves);
            if g.sort_autosaves != sorted && !st.shot {
                super::library::arrange(!sorted);
            }
        });
    }
}
