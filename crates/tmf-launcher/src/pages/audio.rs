//! Audio page: output device enumeration, master/channel volumes, and mute-in-background.

use egui::Ui;

use crate::app::LauncherState;
use crate::pages::Filter;
use crate::strings::audio as S;
use crate::theme::{TEXT_DIM, ty};
use crate::widgets::{BtnSize, button, combo, section_card, setting_row, text, toggle};

pub fn show(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    let mut probe = Filter::new(f.query);
    let v_en = probe.visible(S::ENABLED(), Some(S::ENABLED_HINT()));
    let v_dev = probe.visible(S::DEVICE(), Some(S::DEVICE_HINT()));
    let v_bg = probe.visible(S::MUTE_BG(), Some(S::MUTE_BG_HINT()));
    if v_en || v_dev || v_bg {
        f.matches += probe.matches;
        let mut refresh_audio = false;
        section_card(ui, S::SEC_DEVICE(), |ui| {
            let a = &mut st.settings.audio;
            if v_en {
                setting_row(ui, S::ENABLED(), Some(S::ENABLED_HINT()), false, |ui| {
                    f.changed |= toggle(ui, &mut a.enabled);
                });
            }
            if v_dev {
                setting_row(ui, S::DEVICE(), Some(S::DEVICE_HINT()), !a.enabled, |ui| {
                    let mut opts: Vec<(Option<String>, String)> = vec![(None, S::DEVICE_DEFAULT().to_string())];
                    for d in &st.audio_devices {
                        opts.push((Some(d.clone()), d.clone()));
                    }
                    if let Some(cur) = &a.device
                        && !st.audio_devices.contains(cur)
                    {
                        opts.push((Some(cur.clone()), format!("{cur}{}", S::DEVICE_MISSING_SUFFIX())));
                    }
                    let selected = a.device.as_deref().unwrap_or(S::DEVICE_DEFAULT()).to_string();
                    if combo(ui, "audio_device", &selected, 260.0, opts, &mut a.device) {
                        f.changed = true;
                    }
                    if button(ui, S::REFRESH_DEVICES(), BtnSize::Small, false, true) {
                        refresh_audio = true;
                    }
                });
            }
            if v_bg {
                setting_row(ui, S::MUTE_BG(), Some(S::MUTE_BG_HINT()), !a.enabled, |ui| {
                    f.changed |= toggle(ui, &mut a.mute_in_background);
                });
            }
            ui.add_space(4.0);
            text(ui, S::MIXER_NOTE(), ty::SMALL, TEXT_DIM);
        });
        if refresh_audio {
            st.refresh_audio_devices();
        }
    }

    let mut vprobe = Filter::new(f.query);
    let v_m = vprobe.visible(S::MASTER(), None);
    let v_e = vprobe.visible(S::EFFECTS(), None);
    let v_en = vprobe.visible(S::ENGINE(), None);
    let v_mu = vprobe.visible(S::MUSIC(), None);
    if v_m || v_e || v_en || v_mu {
        let dimmed = !st.settings.audio.enabled;
        let pct = |v: f32| format!("{:.0} %", v * 100.0);
        section_card(ui, S::SEC_VOLUMES(), |ui| {
            let a = &mut st.settings.audio;
            f.slider(ui, S::MASTER(), None, dimmed, &mut a.master, (0.0, 1.0), 0.05, pct);
            f.slider(ui, S::EFFECTS(), None, dimmed, &mut a.effects, (0.0, 1.0), 0.05, pct);
            f.slider(ui, S::ENGINE(), None, dimmed, &mut a.engine, (0.0, 1.0), 0.05, pct);
            f.slider(ui, S::MUSIC(), None, dimmed, &mut a.music, (0.0, 1.0), 0.05, pct);
        });
    }
}
