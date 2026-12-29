//! Graphics page: preset, window and monitor, quality, effects and world, interface.

use egui::Ui;
use tmf_ui::settings::{LightmapQuality, Quality, TextureDetail};

use crate::edition::Half;
use crate::app::LauncherState;
use crate::pages::Filter;
use crate::presets::{self, OpticPreset};
use crate::strings::graphics as S;
use crate::system::MonitorInfo;
use crate::theme::TEXT_DIM;
use crate::widgets::{choice_row, control_text, section_card, setting_row};

const STANDARD_RESOLUTIONS: [[u32; 2]; 7] = [
    [1280, 720],
    [1600, 900],
    [1920, 1080],
    [1920, 1200],
    [2560, 1080],
    [2560, 1440],
    [3840, 2160],
];

const FPS_LIMITS: [u32; 7] = [0, 60, 120, 144, 165, 240, 360];

pub fn show(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    display(ui, st, f);
    quality(ui, st, f);
    effects(ui, st, f);
    interface(ui, st, f);
}

fn names<T: Copy>(all: &[T], name: impl Fn(T) -> String) -> Vec<(T, String)> {
    all.iter().map(|v| (*v, name(*v))).collect()
}

/// What the chosen monitor can, the usual ones and the current one.
fn resolutions(monitor: Option<&str>, monitors: &[MonitorInfo], now: [u32; 2]) -> Vec<[u32; 2]> {
    let named = monitor.and_then(|name| monitors.iter().find(|m| m.name == name));
    let own = named.or(monitors.first()).map(|m| m.resolutions.clone()).unwrap_or_default();
    let mut all: Vec<[u32; 2]> = own.into_iter().chain(STANDARD_RESOLUTIONS).chain([now]).collect();
    all.sort_unstable();
    all.dedup();
    all
}

fn display(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    let rows = [
        (S::PRESET_LABEL(), Some(S::PRESET_HINT())),
        (S::DISPLAY_MODE(), None),
        (S::MONITOR(), Some(S::MONITOR_HINT())),
        (S::RESOLUTION(), Some(S::RESOLUTION_HINT())),
        (S::VSYNC(), Some(S::VSYNC_HINT())),
        (S::FPS_LIMIT(), Some(S::FPS_LIMIT_HINT())),
    ];
    let card = !f.beside && f.any(&[(S::GPU_LABEL(), None)]);
    if !card && !f.any(&rows) {
        return;
    }
    let (g, monitors) = (&mut st.settings.graphics, &st.monitors);
    section_card(ui, S::SEC_DISPLAY(), |ui| {
        if f.visible(S::PRESET_LABEL(), Some(S::PRESET_HINT())) {
            let mut now = presets::detect(g);
            if choice_row(ui, S::PRESET_LABEL(), Some(S::PRESET_HINT()), false, &names(&OpticPreset::SELECTABLE, |p| p.label().into()), &mut now, S::PRESET_CUSTOM()) {
                presets::apply(g, now);
                f.changed = true;
            }
        }
        f.choice(ui, S::DISPLAY_MODE(), None, false, &names(&[false, true], |full| if full { S::MODE_FULLSCREEN() } else { S::MODE_WINDOW() }.into()), &mut g.fullscreen);
        let mut all: Vec<(Option<String>, String)> = vec![(None, S::MONITOR_DEFAULT().to_string())];
        all.extend(monitors.iter().map(|m| (Some(m.name.clone()), m.name.clone())));
        if let Some(cur) = g.monitor.as_ref().filter(|cur| !monitors.iter().any(|m| m.name == **cur)) {
            all.push((Some(cur.clone()), format!("{cur}{}", S::MONITOR_SAVED_SUFFIX())));
        }
        f.choice(ui, S::MONITOR(), Some(S::MONITOR_HINT()), false, &all, &mut g.monitor);
        let all = resolutions(g.monitor.as_deref(), monitors, g.resolution);
        f.choice(ui, S::RESOLUTION(), Some(S::RESOLUTION_HINT()), false, &names(&all, |r| format!("{} × {}", r[0], r[1])), &mut g.resolution);
        f.toggle(ui, S::VSYNC(), Some(S::VSYNC_HINT()), false, &mut g.vsync);
        let hint = if g.vsync { S::FPS_LIMIT_VSYNC_HINT() } else { S::FPS_LIMIT_HINT() };
        let own = (!FPS_LIMITS.contains(&g.fps_limit)).then_some(g.fps_limit);
        let all: Vec<u32> = FPS_LIMITS.into_iter().chain(own).collect();
        let name = |n: u32| if n == 0 { S::FPS_UNLIMITED().to_string() } else { n.to_string() };
        f.choice(ui, S::FPS_LIMIT(), Some(hint), g.vsync, &names(&all, name), &mut g.fps_limit);
        if card && f.visible(S::GPU_LABEL(), None) {
            let name = if st.gpu_name.is_empty() { S::GPU_UNKNOWN() } else { &st.gpu_name };
            setting_row(ui, S::GPU_LABEL(), None, false, |ui| control_text(ui, name, TEXT_DIM));
        }
    });
}

fn quality(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    let rows = [
        (S::MSAA(), Some(S::MSAA_HINT())),
        (S::ANISO(), Some(S::ANISO_HINT())),
        (S::SHADOWS(), Some(S::SHADOWS_HINT())),
        (S::SHADER_QUALITY(), Some(S::SHADER_QUALITY_HINT())),
        (S::TEXTURE_QUALITY(), Some(S::TEXTURE_QUALITY_HINT())),
        (S::DETAIL(), Some(S::DETAIL_HINT())),
        (S::CAR_PARTICLES(), Some(S::CAR_PARTICLES_HINT())),
        (S::LIGHTMAP_QUALITY(), Some(S::LIGHTMAP_QUALITY_HINT())),
    ];
    if !f.any(&rows) {
        return;
    }
    let g = &mut st.settings.graphics;
    section_card(ui, S::SEC_QUALITY(), |ui| {
        let times = |off: &'static str| move |n: u8| if n == 1 { off.to_string() } else { format!("{n}×") };
        let levels = names(&Quality::ALL, |q| crate::i18n::quality(q).into());
        f.choice(ui, S::MSAA(), Some(S::MSAA_HINT()), false, &names(&[1, 2, 4, 8], times(S::OFF())), &mut g.msaa);
        f.choice(ui, S::ANISO(), Some(S::ANISO_HINT()), false, &names(&[1, 2, 4, 8, 16], times(S::TRILINEAR())), &mut g.anisotropy);
        f.choice(ui, S::SHADOWS(), Some(S::SHADOWS_HINT()), false, &levels, &mut g.shadows);
        f.choice(ui, S::SHADER_QUALITY(), Some(S::SHADER_QUALITY_HINT()), false, &levels, &mut g.shader_quality);
        f.choice(ui, S::TEXTURE_QUALITY(), Some(S::TEXTURE_QUALITY_HINT()), false, &names(&TextureDetail::ALL, |t| t.label().into()), &mut g.texture_detail);
        f.choice(ui, S::DETAIL(), Some(S::DETAIL_HINT()), false, &levels, &mut g.detail);
        f.choice(ui, S::CAR_PARTICLES(), Some(S::CAR_PARTICLES_HINT()), false, &levels, &mut g.car_particles);
        f.choice(ui, S::LIGHTMAP_QUALITY(), Some(S::LIGHTMAP_QUALITY_HINT()), false, &names(&LightmapQuality::ALL, |l| l.label().into()), &mut g.lightmap_quality);
    });
}

fn effects(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    let g = &mut st.settings.graphics;
    let all = [
        (S::POST_FX(), S::POST_FX_HINT(), &mut g.post_fx),
        (S::IMPROVED_LOOK(), S::IMPROVED_LOOK_HINT(), &mut g.improved_look),
        (S::FORCE_BLOOM(), S::FORCE_BLOOM_HINT(), &mut g.force_bloom),
        (S::DYNAMIC_COLORS(), S::DYNAMIC_COLORS_HINT(), &mut g.dynamic_colors),
        (S::MOTION_BLUR(), S::MOTION_BLUR_HINT(), &mut g.motion_blur),
        (S::WATER_GEOMETRY(), S::WATER_GEOMETRY_HINT(), &mut g.water_geometry),
        (S::STADIUM_WATER(), S::STADIUM_WATER_HINT(), &mut g.stadium_water_geometry),
        (S::HIGH_TREES(), S::HIGH_TREES_HINT(), &mut g.high_quality_trees),
    ];
    // Not in the original game.
    let with_mods = st.edition.has_mods();
    let all: Vec<_> = all.into_iter().filter(|(l, ..)| with_mods || *l != S::IMPROVED_LOOK()).collect();
    if !all.iter().any(|(l, h, _)| f.any(&[(l, Some(h))])) {
        return;
    }
    section_card(ui, S::SEC_EFFECTS(), |ui| {
        for (label, hint, on) in all {
            f.toggle(ui, label, Some(hint), false, on);
        }
    });
}

fn interface(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    let i = &mut st.settings.interface;
    let start = st.edition.has_mods().then_some((S::START_PAGES(), Some(S::START_PAGES_HINT())));
    let rows: Vec<_> = [(S::UI_SCALE(), None), (S::SHOW_FPS(), Some(S::SHOW_FPS_HINT()))].into_iter().chain(start).collect();
    if !f.any(&rows) {
        return;
    }
    section_card(ui, S::SEC_HUD(), |ui| {
        f.slider(ui, S::UI_SCALE(), None, false, &mut i.ui_scale, (0.6, 2.0), 0.05, |v| format!("{:.0} %", v * 100.0));
        f.toggle(ui, S::SHOW_FPS(), Some(S::SHOW_FPS_HINT()), false, &mut i.show_fps);
        if start.is_some() {
            f.toggle(ui, S::START_PAGES(), Some(S::START_PAGES_HINT()), false, &mut i.start_pages);
        }
    });
}
