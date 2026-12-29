//! Audio page: output device enumeration, master/channel volumes, and mute-in-background.

use egui::Ui;

use crate::app::LauncherState;
use crate::pages::Filter;
use crate::strings::audio as S;
use crate::theme::{TEXT_DIM, ty};
use crate::widgets::{link, section_card, text};

pub fn show(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    let mut again = false;
    if f.any(&[(S::ENABLED(), Some(S::ENABLED_HINT())), (S::DEVICE(), Some(S::DEVICE_HINT())), (S::MUTE_BG(), Some(S::MUTE_BG_HINT()))]) {
        let (a, devices) = (&mut st.settings.audio, &st.audio_devices);
        section_card(ui, S::SEC_DEVICE(), |ui| {
            f.toggle(ui, S::ENABLED(), Some(S::ENABLED_HINT()), false, &mut a.enabled);
            let mut all: Vec<(Option<String>, String)> = vec![(None, S::DEVICE_DEFAULT().to_string())];
            all.extend(devices.iter().map(|d| (Some(d.clone()), d.clone())));
            if let Some(cur) = a.device.as_ref().filter(|cur| !devices.contains(cur)) {
                all.push((Some(cur.clone()), format!("{cur}{}", S::DEVICE_MISSING_SUFFIX())));
            }
            f.choice(ui, S::DEVICE(), Some(S::DEVICE_HINT()), !a.enabled, &all, &mut a.device);
            f.toggle(ui, S::MUTE_BG(), Some(S::MUTE_BG_HINT()), !a.enabled, &mut a.mute_in_background);
            ui.add_space(8.0);
            again = link(ui, S::REFRESH_DEVICES());
            ui.add_space(4.0);
            text(ui, S::MIXER_NOTE(), ty::SMALL, TEXT_DIM);
        });
    }
    if again {
        st.refresh_audio_devices();
    }
    if f.any(&[(S::MASTER(), None), (S::EFFECTS(), None), (S::ENGINE(), None), (S::MUSIC(), None)]) {
        let a = &mut st.settings.audio;
        let dimmed = !a.enabled;
        section_card(ui, S::SEC_VOLUMES(), |ui| {
            for (label, v) in [(S::MASTER(), &mut a.master), (S::EFFECTS(), &mut a.effects), (S::ENGINE(), &mut a.engine), (S::MUSIC(), &mut a.music)] {
                f.slider(ui, label, None, dimmed, v, (0.0, 1.0), 0.05, |v| format!("{:.0} %", v * 100.0));
            }
        });
    }
}
