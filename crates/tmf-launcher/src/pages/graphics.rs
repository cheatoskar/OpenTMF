//! Graphics page: Optik-Stufen presets, monitor/window, quality, effects, world and interface options.

use egui::Ui;
use tmf_ui::settings::{LightmapQuality, Quality, Settings, TextureDetail};

use crate::app::LauncherState;
use crate::pages::Filter;
use crate::presets::{self, OpticPreset};
use crate::strings::graphics as S;
use crate::theme::TEXT;
use crate::widgets::{StatusKind, chip, combo, control_text, section_card, setting_row, slider_with_value, status_badge};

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
    let gpu_name = st.gpu_name.clone();
    let monitors = st.monitors.clone();

    // 1. Preset & GPU card
    let mut preset_buf = Filter::new(f.query);
    let show_gpu = preset_buf.visible(S::GPU_LABEL(), None);
    let show_preset = preset_buf.visible(S::PRESET_LABEL(), Some(S::PRESET_HINT()));
    if show_gpu || show_preset {
        section_card(ui, S::SEC_PRESET(), |ui| {
            if show_gpu {
                setting_row(ui, S::GPU_LABEL(), None, false, |ui| {
                    let label = if gpu_name.is_empty() { S::GPU_UNKNOWN() } else { gpu_name.as_str() };
                    control_text(ui, label, TEXT);
                });
            }
            if show_preset {
                let active = presets::detect(&st.settings.graphics);
                setting_row(ui, S::PRESET_LABEL(), Some(S::PRESET_HINT()), false, |ui| {
                    for p in OpticPreset::SELECTABLE {
                        if chip(ui, p.label(), active == p) {
                            presets::apply(&mut st.settings.graphics, p);
                            f.changed = true;
                        }
                    }
                    if active == OpticPreset::Custom {
                        status_badge(ui, StatusKind::Neutral, S::PRESET_CUSTOM());
                    }
                });
            }
        });
        f.matches += preset_buf.matches;
    }

    // 2. Display & Window card
    show_display_card(ui, &mut st.settings, &monitors, f);

    // 3. Quality & Rendering card
    show_quality_card(ui, &mut st.settings, f);

    // 4. Effects & World card
    show_effects_card(ui, &mut st.settings, f);

    // 5. Interface card
    show_hud_card(ui, &mut st.settings, f);
}

fn show_display_card(
    ui: &mut Ui,
    s: &mut Settings,
    monitors: &[crate::system::MonitorInfo],
    f: &mut Filter,
) {
    let mut probe = Filter::new(f.query);
    let v_mode = probe.visible(S::DISPLAY_MODE(), None);
    let v_mon = probe.visible(S::MONITOR(), Some(S::MONITOR_HINT()));
    let v_res = probe.visible(S::RESOLUTION(), Some(S::RESOLUTION_HINT()));
    let v_vsync = probe.visible(S::VSYNC(), Some(S::VSYNC_HINT()));
    let v_fps = probe.visible(S::FPS_LIMIT(), Some(S::FPS_LIMIT_HINT()));
    if !(v_mode || v_mon || v_res || v_vsync || v_fps) {
        return;
    }
    f.matches += probe.matches;

    section_card(ui, S::SEC_DISPLAY(), |ui| {
        let g = &mut s.graphics;

        if v_mode {
            setting_row(ui, S::DISPLAY_MODE(), None, false, |ui| {
                if chip(ui, S::MODE_WINDOW(), !g.fullscreen) {
                    g.fullscreen = false;
                    f.changed = true;
                }
                if chip(ui, S::MODE_FULLSCREEN(), g.fullscreen) {
                    g.fullscreen = true;
                    f.changed = true;
                }
            });
        }

        if v_mon {
            setting_row(ui, S::MONITOR(), Some(S::MONITOR_HINT()), false, |ui| {
                let mut opts: Vec<(Option<String>, String)> = vec![(None, S::MONITOR_DEFAULT().to_string())];
                for m in monitors {
                    opts.push((Some(m.name.clone()), m.name.clone()));
                }
                if let Some(cur) = &g.monitor
                    && !monitors.iter().any(|m| &m.name == cur)
                {
                    opts.push((Some(cur.clone()), format!("{cur}{}", S::MONITOR_SAVED_SUFFIX())));
                }
                let selected = g.monitor.as_deref().unwrap_or(S::MONITOR_DEFAULT()).to_string();
                if combo(ui, "gfx_monitor", &selected, 280.0, opts, &mut g.monitor) {
                    f.changed = true;
                }
            });
        }

        if v_res {
            setting_row(ui, S::RESOLUTION(), Some(S::RESOLUTION_HINT()), false, |ui| {
                let mut res_list: Vec<[u32; 2]> = Vec::new();
                if let Some(m) = g
                    .monitor
                    .as_deref()
                    .and_then(|name| monitors.iter().find(|m| m.name == name))
                    .or_else(|| monitors.first())
                {
                    res_list.extend_from_slice(&m.resolutions);
                }
                for r in STANDARD_RESOLUTIONS {
                    if !res_list.contains(&r) {
                        res_list.push(r);
                    }
                }
                if !res_list.contains(&g.resolution) {
                    res_list.push(g.resolution);
                }
                res_list.sort_unstable();
                res_list.dedup();
                let selected = format!("{} × {}", g.resolution[0], g.resolution[1]);
                let items = res_list.into_iter().map(|r| (r, format!("{} × {}", r[0], r[1])));
                if combo(ui, "gfx_resolution", &selected, 200.0, items, &mut g.resolution) {
                    f.changed = true;
                }
            });
        }

        if v_vsync {
            setting_row(ui, S::VSYNC(), Some(S::VSYNC_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut g.vsync);
            });
        }

        if v_fps {
            let hint = if g.vsync { Some(S::FPS_LIMIT_VSYNC_HINT()) } else { Some(S::FPS_LIMIT_HINT()) };
            setting_row(ui, S::FPS_LIMIT(), hint, g.vsync, |ui| {
                let custom = !FPS_LIMITS.contains(&g.fps_limit);
                for limit in FPS_LIMITS {
                    let lbl = if limit == 0 { S::FPS_UNLIMITED().to_string() } else { limit.to_string() };
                    if chip(ui, &lbl, g.fps_limit == limit) {
                        g.fps_limit = limit;
                        f.changed = true;
                    }
                }
                if custom {
                    chip(ui, &g.fps_limit.to_string(), true);
                }
            });
        }
    });
}

fn show_quality_card(ui: &mut Ui, s: &mut Settings, f: &mut Filter) {
    let mut probe = Filter::new(f.query);
    let v_msaa = probe.visible(S::MSAA(), Some(S::MSAA_HINT()));
    let v_aniso = probe.visible(S::ANISO(), Some(S::ANISO_HINT()));
    let v_sh = probe.visible(S::SHADOWS(), Some(S::SHADOWS_HINT()));
    let v_shd = probe.visible(S::SHADER_QUALITY(), Some(S::SHADER_QUALITY_HINT()));
    let v_tex = probe.visible(S::TEXTURE_QUALITY(), Some(S::TEXTURE_QUALITY_HINT()));
    let v_det = probe.visible(S::DETAIL(), Some(S::DETAIL_HINT()));
    let v_part = probe.visible(S::CAR_PARTICLES(), Some(S::CAR_PARTICLES_HINT()));
    let v_lm = probe.visible(S::LIGHTMAP_QUALITY(), Some(S::LIGHTMAP_QUALITY_HINT()));
    if !(v_msaa || v_aniso || v_sh || v_shd || v_tex || v_det || v_part || v_lm) {
        return;
    }
    f.matches += probe.matches;

    section_card(ui, S::SEC_QUALITY(), |ui| {
        let g = &mut s.graphics;
        if v_msaa {
            setting_row(ui, S::MSAA(), Some(S::MSAA_HINT()), false, |ui| {
                for o in [1u8, 2, 4, 8] {
                    let lbl = if o == 1 { S::OFF().to_string() } else { format!("{o}×") };
                    if chip(ui, &lbl, g.msaa == o) {
                        g.msaa = o;
                        f.changed = true;
                    }
                }
            });
        }
        if v_aniso {
            setting_row(ui, S::ANISO(), Some(S::ANISO_HINT()), false, |ui| {
                for o in [1u8, 2, 4, 8, 16] {
                    let lbl = if o == 1 { S::TRILINEAR().to_string() } else { format!("{o}×") };
                    if chip(ui, &lbl, g.anisotropy == o) {
                        g.anisotropy = o;
                        f.changed = true;
                    }
                }
            });
        }
        if v_sh {
            quality_row(ui, S::SHADOWS(), Some(S::SHADOWS_HINT()), &mut g.shadows, &mut f.changed);
        }
        if v_shd {
            quality_row(ui, S::SHADER_QUALITY(), Some(S::SHADER_QUALITY_HINT()), &mut g.shader_quality, &mut f.changed);
        }
        if v_tex {
            setting_row(ui, S::TEXTURE_QUALITY(), Some(S::TEXTURE_QUALITY_HINT()), false, |ui| {
                for td in TextureDetail::ALL {
                    if chip(ui, td.label(), g.texture_detail == td) {
                        g.texture_detail = td;
                        f.changed = true;
                    }
                }
            });
        }
        if v_det {
            quality_row(ui, S::DETAIL(), Some(S::DETAIL_HINT()), &mut g.detail, &mut f.changed);
        }
        if v_part {
            quality_row(ui, S::CAR_PARTICLES(), Some(S::CAR_PARTICLES_HINT()), &mut g.car_particles, &mut f.changed);
        }
        if v_lm {
            setting_row(ui, S::LIGHTMAP_QUALITY(), Some(S::LIGHTMAP_QUALITY_HINT()), false, |ui| {
                for lm in LightmapQuality::ALL {
                    if chip(ui, lm.label(), g.lightmap_quality == lm) {
                        g.lightmap_quality = lm;
                        f.changed = true;
                    }
                }
            });
        }
    });
}

fn show_effects_card(ui: &mut Ui, s: &mut Settings, f: &mut Filter) {
    let mut probe = Filter::new(f.query);
    let v_pfx = probe.visible(S::POST_FX(), Some(S::POST_FX_HINT()));
    let v_il = probe.visible(S::IMPROVED_LOOK(), Some(S::IMPROVED_LOOK_HINT()));
    let v_bl = probe.visible(S::FORCE_BLOOM(), Some(S::FORCE_BLOOM_HINT()));
    let v_dc = probe.visible(S::DYNAMIC_COLORS(), Some(S::DYNAMIC_COLORS_HINT()));
    let v_mb = probe.visible(S::MOTION_BLUR(), Some(S::MOTION_BLUR_HINT()));
    let v_wg = probe.visible(S::WATER_GEOMETRY(), Some(S::WATER_GEOMETRY_HINT()));
    let v_sw = probe.visible(S::STADIUM_WATER(), Some(S::STADIUM_WATER_HINT()));
    let v_tr = probe.visible(S::HIGH_TREES(), Some(S::HIGH_TREES_HINT()));
    if !(v_pfx || v_il || v_bl || v_dc || v_mb || v_wg || v_sw || v_tr) {
        return;
    }
    f.matches += probe.matches;

    section_card(ui, S::SEC_EFFECTS(), |ui| {
        let g = &mut s.graphics;
        if v_pfx {
            setting_row(ui, S::POST_FX(), Some(S::POST_FX_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut g.post_fx);
            });
        }
        if v_il {
            setting_row(ui, S::IMPROVED_LOOK(), Some(S::IMPROVED_LOOK_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut g.improved_look);
            });
        }
        if v_bl {
            setting_row(ui, S::FORCE_BLOOM(), Some(S::FORCE_BLOOM_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut g.force_bloom);
            });
        }
        if v_dc {
            setting_row(ui, S::DYNAMIC_COLORS(), Some(S::DYNAMIC_COLORS_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut g.dynamic_colors);
            });
        }
        if v_mb {
            setting_row(ui, S::MOTION_BLUR(), Some(S::MOTION_BLUR_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut g.motion_blur);
            });
        }
        if v_wg {
            setting_row(ui, S::WATER_GEOMETRY(), Some(S::WATER_GEOMETRY_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut g.water_geometry);
            });
        }
        if v_sw {
            setting_row(ui, S::STADIUM_WATER(), Some(S::STADIUM_WATER_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut g.stadium_water_geometry);
            });
        }
        if v_tr {
            setting_row(ui, S::HIGH_TREES(), Some(S::HIGH_TREES_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut g.high_quality_trees);
            });
        }
    });
}

fn show_hud_card(ui: &mut Ui, s: &mut Settings, f: &mut Filter) {
    let mut probe = Filter::new(f.query);
    let v_scale = probe.visible(S::UI_SCALE(), None);
    let v_fps = probe.visible(S::SHOW_FPS(), Some(S::SHOW_FPS_HINT()));
    let v_start = probe.visible(S::START_PAGES(), Some(S::START_PAGES_HINT()));
    if !(v_scale || v_fps || v_start) {
        return;
    }
    f.matches += probe.matches;

    section_card(ui, S::SEC_HUD(), |ui| {
        if v_scale {
            setting_row(ui, S::UI_SCALE(), None, false, |ui| {
                f.changed |= slider_with_value(ui, &mut s.interface.ui_scale, (0.6, 2.0), 0.05, |v| format!("{:.0} %", v * 100.0));
            });
        }
        if v_fps {
            setting_row(ui, S::SHOW_FPS(), Some(S::SHOW_FPS_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut s.interface.show_fps);
            });
        }
        if v_start {
            setting_row(ui, S::START_PAGES(), Some(S::START_PAGES_HINT()), false, |ui| {
                f.changed |= crate::widgets::toggle(ui, &mut s.interface.start_pages);
            });
        }
    });
}

fn quality_row(ui: &mut Ui, label: &str, hint: Option<&str>, v: &mut Quality, changed: &mut bool) {
    setting_row(ui, label, hint, false, |ui| {
        for q in Quality::ALL {
            if chip(ui, crate::i18n::quality(q), *v == q) {
                *v = q;
                *changed = true;
            }
        }
    });
}
