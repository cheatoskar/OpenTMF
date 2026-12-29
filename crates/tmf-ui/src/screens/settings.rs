//! Settings: graphics, controls (with "Press a key ..."), camera, sound.

use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, vec2};

use super::widgets::*;
use super::{Io, Menus, child, content_rect, dim_background, title};
use crate::input::NavKey;
use crate::model::*;
use crate::settings::*;

#[derive(Default)]
pub struct SettingsView {
    pub tab: usize,
    /// Binding in progress: action and slot (0, 1 = keys, 2 = gamepad).
    pub capture: Option<(GameAction, usize)>,
    /// Selected slot in the focused binding row.
    slot: usize,
}

impl SettingsView {
    pub fn set_tab(&mut self, t: usize) {
        self.tab = t.min(TABS.len() - 1);
    }
}

const TABS: [&str; 4] = ["Graphics", "Controls", "Camera", "Sound"];

fn cycle<T: PartialEq + Copy>(opts: &[T], cur: T, d: i32) -> T {
    if d == 0 || opts.is_empty() {
        return cur;
    }
    let i = opts.iter().position(|x| *x == cur).unwrap_or(0) as i32;
    opts[(i + d).rem_euclid(opts.len() as i32) as usize]
}

enum BindEvent {
    None,
    Capture(usize),
    Clear(usize),
}

impl Menus {
    pub(super) fn settings_screen(&mut self, ui: &mut Ui, rect: Rect, st: &UiState, io: &mut Io, out: &mut Vec<UiAction>) {
        dim_background(ui, rect, 150);
        let mut s = st.settings.clone();
        let mut keys = io.keys.clone();
        let mut save = false;

        // Binding in progress: only Esc (cancel) and the captured key count.
        if let Some((action, slot)) = self.settings.capture {
            if keys.contains(&NavKey::Back) {
                self.settings.capture = None;
            } else if slot < 2 {
                if let Some(k) = io.captured_key.take() {
                    s.controls.bind_key(action, slot, &k);
                    self.settings.capture = None;
                    save = true;
                }
            } else if let Some(b) = io.captured_pad.take() {
                s.controls.bind_button(action, b);
                self.settings.capture = None;
                save = true;
            }
            keys.clear();
        }
        let capturing = self.settings.capture.is_some();

        self.nav.begin(&keys, io.pointer_moved, true);
        let sv = &mut self.settings;
        if self.nav.take(NavKey::PrevTab) {
            sv.tab = (sv.tab + TABS.len() - 1) % TABS.len();
            self.nav.focus = 0;
        }
        if self.nav.take(NavKey::NextTab) {
            sv.tab = (sv.tab + 1) % TABS.len();
            self.nav.focus = 0;
        }
        let go_back = self.nav.take(NavKey::Back);

        let area = content_rect(rect, 1120.0, 940.0);
        title(ui, area.left_top(), "Settings", "");
        // Tabs
        let mut x = area.left();
        let tab_y = area.top() + 74.0;
        let mut new_tab = None;
        child(ui, Rect::from_min_size(Pos2::new(x, tab_y), vec2(area.width(), 44.0)), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for (i, t) in TABS.iter().enumerate() {
                    if chip(ui, t, sv.tab == i, ACCENT, 42.0).clicked() {
                        new_tab = Some(i);
                    }
                }
            });
        });
        if let Some(t) = new_tab {
            sv.tab = t;
            self.nav.focus = 0;
        }
        x = area.left();
        let body = Rect::from_min_max(Pos2::new(x, tab_y + 56.0), Pos2::new(area.right(), area.bottom() - 130.0));
        panel(ui.painter(), body);
        let inner = body.shrink2(vec2(18.0, 12.0));

        let tab = sv.tab;
        let mut slot_state = sv.slot;
        let mut new_capture = None;
        let nav = &mut self.nav;
        child(ui, inner, |ui| {
            egui::ScrollArea::vertical().id_salt(("settings-tab", tab)).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                match tab {
                    0 => graphics_tab(ui, nav, &mut s, &st.video),
                    1 => controls_tab(ui, nav, &mut s, sv.capture, &mut slot_state, &mut new_capture),
                    2 => camera_tab(ui, nav, &mut s),
                    _ => audio_tab(ui, nav, &mut s, &st.audio_devices),
                }
            });
        });
        sv.slot = slot_state;
        if let Some(c) = new_capture {
            sv.capture = Some(c);
        }

        // Footer: default / back
        let mut reset = false;
        let mut back = go_back;
        let btn_y = body.bottom() + 14.0;
        child(ui, Rect::from_min_size(Pos2::new(area.left(), btn_y), vec2(area.width(), BTN_H)), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                if menu_button(ui, nav, "Reset this page", vec2(380.0, 50.0)) {
                    reset = true;
                }
                if menu_button(ui, nav, "Back", vec2(260.0, 50.0)) {
                    back = true;
                }
            });
        });
        if reset {
            let d = Settings::default();
            match tab {
                0 => {
                    s.graphics = d.graphics;
                    s.interface = d.interface;
                }
                1 => s.controls = d.controls,
                2 => s.camera = d.camera,
                _ => s.audio = d.audio,
            }
            save = true;
        }
        let hints = [
            hint("Up/Down", "D-Pad", "Select"),
            hint("Left/Right", "D-Pad", "Change value"),
            hint("Enter", "A", "Confirm"),
            hint("Tab", "LB RB", "Page"),
            hint("Del", "", "Clear binding"),
            hint("Esc", "B", "Back"),
        ];
        hint_bar(ui.painter(), Rect::from_min_size(Pos2::new(area.left(), area.bottom() - 36.0), vec2(area.width(), 32.0)), io.device, &hints);

        if capturing || self.settings.capture.is_some() {
            let (a, slot) = self.settings.capture.unwrap_or((GameAction::Accelerate, 0));
            let msg = if slot < 2 {
                format!("Press a key \u{2026}  for \u{201C}{}\u{201D}   (Esc: cancel)", a.label())
            } else {
                format!("Press a gamepad button \u{2026}  for \u{201C}{}\u{201D}   (Esc: cancel)", a.label())
            };
            let r = Rect::from_center_size(Pos2::new(rect.center().x, rect.center().y), vec2(820.0, 90.0));
            let p = ui.painter();
            p.rect_filled(rect, 0.0, Color32::from_black_alpha(150));
            p.rect_filled(r, radius(12), Color32::from_rgb(6, 12, 22));
            p.rect_stroke(r, radius(12), Stroke::new(2.0, ACCENT), StrokeKind::Inside);
            p.text(r.center(), Align2::CENTER_CENTER, msg, font(24.0), TEXT);
        }

        if s != st.settings {
            out.push(UiAction::ApplySettings(Box::new(s)));
        }
        if save {
            out.push(UiAction::SaveSettings);
        }
        if back && self.settings.capture.is_none() {
            out.push(UiAction::SaveSettings);
            self.back(Screen::MainMenu);
        }
        self.nav.end();
    }
}

fn graphics_tab(ui: &mut Ui, nav: &mut Nav, s: &mut Settings, video: &VideoCaps) {
    let g = &mut s.graphics;
    let mut res = video.resolutions.clone();
    if !res.contains(&g.resolution) {
        res.push(g.resolution);
    }
    res.sort_unstable();
    res.dedup();
    let d = select_row(ui, nav, "Resolution", &format!("{} \u{00D7} {}", g.resolution[0], g.resolution[1]), None);
    g.resolution = cycle(&res, g.resolution, d);
    toggle_row(ui, nav, "Fullscreen", &mut g.fullscreen, None);
    toggle_row(ui, nav, "Vertical sync (VSync)", &mut g.vsync, None);
    let fps_opts = [0u32, 30, 60, 75, 90, 120, 144, 165, 240, 360, 500];
    let txt = if g.fps_limit == 0 { "Unlimited".to_string() } else { format!("{} FPS", g.fps_limit) };
    let d = select_row(ui, nav, "FPS limit", &txt, if g.vsync { Some("applies without VSync only") } else { None });
    g.fps_limit = cycle(&fps_opts, g.fps_limit, d);
    let msaa: Vec<u8> = [1u8, 2, 4, 8].into_iter().filter(|m| *m <= video.max_msaa.max(1)).collect();
    let txt = if g.msaa <= 1 { "Off".to_string() } else { format!("{}\u{00D7} MSAA", g.msaa) };
    let d = select_row(ui, nav, "Antialiasing", &txt, None);
    g.msaa = cycle(&msaa, g.msaa, d);
    let af: Vec<u8> = [1u8, 2, 4, 8, 16].into_iter().filter(|m| *m <= video.max_anisotropy.max(1)).collect();
    let txt = if g.anisotropy <= 1 { "Trilinear".to_string() } else { format!("{}\u{00D7} anisotropic", g.anisotropy) };
    let d = select_row(ui, nav, "Texture filtering", &txt, None);
    g.anisotropy = cycle(&af, g.anisotropy, d);
    let d = select_row(ui, nav, "Shadows", g.shadows.label(), Some("Off disables shadows"));
    g.shadows = cycle(&Quality::ALL, g.shadows, d);
    let d = select_row(ui, nav, "Detail level", g.detail.label(), Some("Geometry details; effect follows in the renderer"));
    g.detail = cycle(&Quality::ALL, g.detail, d);
    let d = select_row(ui, nav, "Car particles", g.car_particles.label(), Some("Tyre smoke, sparks, dust"));
    g.car_particles = cycle(&Quality::ALL, g.car_particles, d);
    let d = select_row(ui, nav, "Texture resolution", g.texture_detail.label(), Some("applies from the next race"));
    g.texture_detail = cycle(&TextureDetail::ALL, g.texture_detail, d);
    toggle_row(ui, nav, "Post-processing (bloom)", &mut g.post_fx, None);
    toggle_row(ui, nav, "Improved visuals", &mut g.improved_look, Some("soft shadows, clouds, light shafts, lamp beams, night sky; off = original look"));
    let d = select_row(ui, nav, "Shader quality", g.shader_quality.label(), Some("effect follows in the renderer"));
    g.shader_quality = cycle(&Quality::ALL, g.shader_quality, d);
    toggle_row(ui, nav, "Dynamic colours", &mut g.dynamic_colors, Some("effect follows in the renderer"));
    toggle_row(ui, nav, "Water as geometry", &mut g.water_geometry, Some("effect follows in the renderer"));
    toggle_row(ui, nav, "High-quality trees", &mut g.high_quality_trees, Some("effect follows in the renderer"));
    let d = select_row(ui, nav, "Lightmap quality", g.lightmap_quality.label(), Some("own bake; applies from the next start, 8k needs a lot of memory"));
    g.lightmap_quality = cycle(&LightmapQuality::ALL, g.lightmap_quality, d);
    slider_row(ui, nav, "Interface size", &mut s.interface.ui_scale, (0.6, 2.0), 0.1, |v| format!("{:.0} %", v * 100.0));
    toggle_row(ui, nav, "FPS display while racing (F3)", &mut s.interface.show_fps, None);
    toggle_row(ui, nav, "Mod menu (Insert)", &mut s.interface.mod_menu, Some("always there while a mod is on"));
}

fn camera_tab(ui: &mut Ui, nav: &mut Nav, s: &mut Settings) {
    let c = &mut s.camera;
    slider_row(ui, nav, "Field of view", &mut c.fov_deg, (50.0, 120.0), 1.0, |v| format!("{v:.0}\u{00B0}"));
    let d = select_row(ui, nav, "Start view", c.default_view.label(), None);
    c.default_view = cycle(&CameraView::ALL, c.default_view, d);
    slider_row(ui, nav, "Distance (chase)", &mut c.distance, (3.0, 20.0), 0.5, |v| format!("{v:.1} m"));
    slider_row(ui, nav, "Height (chase)", &mut c.height, (0.5, 8.0), 0.25, |v| format!("{v:.2} m"));
    slider_row(ui, nav, "Camera smoothing", &mut c.smoothing, (0.0, 1.0), 0.05, |v| format!("{:.0} %", v * 100.0));
    toggle_row(ui, nav, "Camera shake at speed", &mut c.shake, None);
}

fn audio_tab(ui: &mut Ui, nav: &mut Nav, s: &mut Settings, devices: &[String]) {
    let a = &mut s.audio;
    let pct = |v: f32| format!("{:.0} %", v * 100.0);
    toggle_row(ui, nav, "Sound", &mut a.enabled, Some("applies from the next track start"));
    slider_row(ui, nav, "Master volume", &mut a.master, (0.0, 1.0), 0.05, pct);
    slider_row(ui, nav, "Effects", &mut a.effects, (0.0, 1.0), 0.05, pct);
    slider_row(ui, nav, "Engine", &mut a.engine, (0.0, 1.0), 0.05, pct);
    slider_row(ui, nav, "Music", &mut a.music, (0.0, 1.0), 0.05, pct);
    toggle_row(ui, nav, "Mute when the window is not active", &mut a.mute_in_background, None);
    let opts = device_options(devices, a.device.as_deref());
    let at = opts.iter().position(|o| *o == a.device).unwrap_or(0);
    let shown = a.device.as_deref().unwrap_or("System default");
    let d = select_row(ui, nav, "Output device", shown, Some("applies the next time sound starts"));
    if d != 0 {
        a.device = opts[(at as i32 + d).rem_euclid(opts.len() as i32) as usize].clone();
    }
}

/// System default first, then the devices; a saved device that is not plugged in stays selectable.
fn device_options(devices: &[String], current: Option<&str>) -> Vec<Option<String>> {
    let mut opts: Vec<Option<String>> = vec![None];
    opts.extend(devices.iter().cloned().map(Some));
    if let Some(c) = current
        && !devices.iter().any(|d| d == c)
    {
        opts.push(Some(c.to_string()));
    }
    opts
}

fn controls_tab(
    ui: &mut Ui,
    nav: &mut Nav,
    s: &mut Settings,
    capture: Option<(GameAction, usize)>,
    slot_sel: &mut usize,
    new_capture: &mut Option<(GameAction, usize)>,
) {
    // Spaltenkopf
    let w = ui.available_width();
    let (hdr, _) = ui.allocate_exact_size(vec2(w, 28.0), Sense::hover());
    let slots = slot_rects(hdr);
    let p = ui.painter();
    p.text(hdr.left_center() + vec2(18.0, 0.0), Align2::LEFT_CENTER, "Action", font(17.0), TEXT_DIM);
    for (r, t) in slots.iter().zip(["Key 1", "Key 2", "Gamepad"]) {
        p.text(r.center(), Align2::CENTER_CENTER, t, font(17.0), TEXT_DIM);
    }
    for a in GameAction::ALL {
        let texts: [String; 3] = [
            s.controls.keys(a).first().map_or("\u{2013}".into(), |k| key_label(k)),
            s.controls.keys(a).get(1).map_or("\u{2013}".into(), |k| key_label(k)),
            s.controls.buttons(a).first().map_or("\u{2013}".into(), |b| b.label().to_string()),
        ];
        let cap = capture.filter(|(ca, _)| *ca == a).map(|(_, sl)| sl);
        match bind_row(ui, nav, a.label(), &texts, cap, slot_sel) {
            BindEvent::Capture(sl) => *new_capture = Some((a, sl)),
            BindEvent::Clear(sl) => {
                if sl < 2 {
                    s.controls.clear_key(a, sl);
                } else {
                    s.controls.clear_button(a);
                }
            }
            BindEvent::None => {}
        }
    }
    ui.add_space(8.0);
    slider_row(ui, nav, "Stick dead zone (steering)", &mut s.controls.dead_zone, DEAD_ZONE_RANGE, 0.01, |v| format!("{:.0} %", v * 100.0));
    slider_row(ui, nav, "Stick sensitivity", &mut s.controls.sensitivity, SENSITIVITY_RANGE, 0.1, |v| format!("{v:.1}"));
    ui.add_space(4.0);
    let r = ui.allocate_exact_size(vec2(w, 26.0), Sense::hover()).0;
    ui.painter().text(
        r.left_center() + vec2(18.0, 0.0),
        Align2::LEFT_CENTER,
        "Steering is analogue on the left stick. Rebinding an action replaces all its keys (WASD keeps working in addition unless changed).",
        font(16.0),
        TEXT_DIM,
    );
}

fn slot_rects(row: Rect) -> [Rect; 3] {
    let left = row.left() + row.width() * 0.34;
    let right = row.right() - 12.0;
    let gap = 10.0;
    let w = (right - left - 2.0 * gap) / 3.0;
    std::array::from_fn(|i| {
        Rect::from_min_size(Pos2::new(left + i as f32 * (w + gap), row.top() + 6.0), vec2(w, row.height() - 12.0))
    })
}

fn bind_row(ui: &mut Ui, nav: &mut Nav, label: &str, texts: &[String; 3], capture: Option<usize>, slot_sel: &mut usize) -> BindEvent {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 50.0), Sense::click());
    let it = nav.item(&resp);
    let slots = slot_rects(rect);
    let mut ev = BindEvent::None;
    if it.focused {
        if it.left {
            *slot_sel = slot_sel.saturating_sub(1);
        }
        if it.right {
            *slot_sel = (*slot_sel + 1).min(2);
        }
        if it.confirm {
            ev = BindEvent::Capture(*slot_sel);
        }
        if nav.take(NavKey::Clear) {
            ev = BindEvent::Clear(*slot_sel);
        }
    }
    if resp.clicked()
        && let Some(pos) = resp.interact_pointer_pos()
            && let Some(i) = slots.iter().position(|r| r.contains(pos)) {
                *slot_sel = i;
                ev = BindEvent::Capture(i);
            }
    let p = ui.painter();
    if it.focused {
        p.rect_filled(rect, radius(8), alpha(ACCENT, 38));
        p.rect_stroke(rect, radius(8), Stroke::new(1.5, alpha(ACCENT, 160)), StrokeKind::Inside);
    } else {
        p.rect_filled(rect, radius(8), Color32::from_white_alpha(8));
    }
    p.text(rect.left_center() + vec2(18.0, 0.0), Align2::LEFT_CENTER, label, font(22.0), TEXT);
    for (i, r) in slots.iter().enumerate() {
        let active = capture == Some(i);
        let sel = it.focused && *slot_sel == i;
        let fill = if active { alpha(ACCENT, 90) } else if sel { alpha(ACCENT, 50) } else { Color32::from_white_alpha(14) };
        p.rect_filled(*r, radius(6), fill);
        p.rect_stroke(*r, radius(6), Stroke::new(if sel || active { 2.0 } else { 1.0 }, if sel || active { ACCENT } else { Color32::from_white_alpha(35) }), StrokeKind::Inside);
        let text = if active { "\u{2026}" } else { texts[i].as_str() };
        p.text(r.center(), Align2::CENTER_CENTER, text, font(20.0), if texts[i] == "\u{2013}" && !active { TEXT_DIM } else { TEXT });
    }
    if it.focused && nav.moved_by_key {
        ui.scroll_to_rect(rect, None);
    }
    ev
}

#[cfg(test)]
mod device_tests {
    use super::device_options;

    #[test]
    fn default_first_and_missing_device_kept() {
        let devs = ["Speakers".to_string(), "Headset".to_string()];
        assert_eq!(device_options(&devs, None), [None, Some("Speakers".into()), Some("Headset".into())]);
        assert_eq!(device_options(&devs, Some("Headset")).len(), 3);
        assert_eq!(device_options(&devs, Some("USB DAC")).last(), Some(&Some("USB DAC".to_string())));
    }
}
