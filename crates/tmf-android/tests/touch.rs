//! The touch layout logic is plain Rust: tested on the host, used on Android.

#[path = "../src/touch.rs"]
#[allow(dead_code)]
mod touch;

use touch::*;

fn drive() -> Touch {
    let mut t = Touch::new(None);
    t.set_screen(2000.0, 1000.0);
    t.set_mode(Mode::Drive);
    t
}

fn seam_centre(t: &Touch) -> [f32; 2] {
    t.seam_zone().expect("seam exists in the default layout").centre
}

fn temp_file(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("tmf-android-touch-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.join("touch.txt")
}

#[test]
fn seam_press_holds_gas_and_brake() {
    let mut t = drive();
    let c = seam_centre(&t);
    let o = t.on_touch(1, Phase::Down, c);
    assert!(o.consumed);
    assert_eq!(o.changed, vec![(Btn::Gas, true), (Btn::Brake, true)]);
    assert!(t.is_held(Btn::Gas) && t.is_held(Btn::Brake));
    assert_eq!(t.held(), vec![Btn::Gas, Btn::Brake]);
    let o = t.on_touch(1, Phase::Up, c);
    assert_eq!(o.changed, vec![(Btn::Gas, false), (Btn::Brake, false)]);
    assert!(t.held().is_empty());
}

#[test]
fn roll_from_gas_over_both_to_brake() {
    let mut t = drive();
    let (gas, _) = t.circle(Btn::Gas);
    let (brake, _) = t.circle(Btn::Brake);
    let c = seam_centre(&t);
    assert_eq!(t.on_touch(1, Phase::Down, gas).changed, vec![(Btn::Gas, true)]);
    assert_eq!(t.on_touch(1, Phase::Move, c).changed, vec![(Btn::Brake, true)]);
    assert!(t.is_held(Btn::Gas) && t.is_held(Btn::Brake));
    assert_eq!(t.on_touch(1, Phase::Move, [c[0] + 1.0, c[1]]).changed, vec![], "wobble inside the seam changes nothing");
    assert_eq!(t.on_touch(1, Phase::Move, brake).changed, vec![(Btn::Gas, false)]);
    assert_eq!(t.held(), vec![Btn::Brake]);
    // And back: brake, both, gas.
    assert_eq!(t.on_touch(1, Phase::Move, c).changed, vec![(Btn::Gas, true)]);
    assert_eq!(t.on_touch(1, Phase::Move, gas).changed, vec![(Btn::Brake, false)]);
    assert_eq!(t.on_touch(1, Phase::Up, gas).changed, vec![(Btn::Gas, false)]);
}

#[test]
fn leaving_the_seam_into_empty_space_keeps_the_nearer_button() {
    let mut t = drive();
    let c = seam_centre(&t);
    t.on_touch(1, Phase::Down, c);
    let far = [1000.0, 300.0];
    let o = t.on_touch(1, Phase::Move, far);
    assert_eq!(o.changed.len(), 1);
    assert!(!o.changed[0].1);
    assert_eq!(t.held().len(), 1);
    // The other finger is unaffected.
    let (left, _) = t.circle(Btn::Left);
    t.on_touch(2, Phase::Down, left);
    assert!(t.is_held(Btn::Left));
}

#[test]
fn a_second_finger_keeps_one_button_while_the_seam_finger_lets_go() {
    let mut t = drive();
    let (gas, _) = t.circle(Btn::Gas);
    let c = seam_centre(&t);
    t.on_touch(1, Phase::Down, gas);
    t.on_touch(2, Phase::Down, c);
    assert_eq!(t.on_touch(2, Phase::Up, c).changed, vec![(Btn::Brake, false)]);
    assert!(t.is_held(Btn::Gas));
}

#[test]
fn seam_off_presses_nothing_between_the_buttons() {
    let mut t = drive();
    let c = seam_centre(&t);
    t.layout.seam = Seam::Off;
    assert!(t.seam_zone().is_none());
    let o = t.on_touch(1, Phase::Down, c);
    assert!(!o.consumed && o.changed.is_empty());
    // Sliding still switches between the buttons one at a time.
    let (gas, _) = t.circle(Btn::Gas);
    let (brake, _) = t.circle(Btn::Brake);
    t.on_touch(2, Phase::Down, brake);
    assert_eq!(t.on_touch(2, Phase::Move, gas).changed, vec![(Btn::Brake, false), (Btn::Gas, true)]);
}

#[test]
fn wide_seam_reaches_further_than_narrow() {
    let mut t = drive();
    let narrow = t.seam_zone().unwrap();
    t.layout.seam = Seam::Wide;
    let wide = t.seam_zone().unwrap();
    assert!(wide.half_len > narrow.half_len);
    assert_eq!(wide.centre, narrow.centre);
    let p = [
        narrow.centre[0] + narrow.axis[0] * (narrow.half_len + 5.0),
        narrow.centre[1] + narrow.axis[1] * (narrow.half_len + 5.0),
    ];
    assert!(!narrow.contains(p) && wide.contains(p));
    // Just outside the narrow zone the wide one holds both, the narrow one does not.
    t.layout.seam = Seam::Narrow;
    t.on_touch(1, Phase::Down, p);
    assert!(!(t.is_held(Btn::Gas) && t.is_held(Btn::Brake)));
    t.on_touch(1, Phase::Up, p);
    t.layout.seam = Seam::Wide;
    let o = t.on_touch(2, Phase::Down, p);
    assert_eq!(o.changed, vec![(Btn::Gas, true), (Btn::Brake, true)]);
}

#[test]
fn no_seam_when_gas_and_brake_are_far_apart() {
    let mut t = drive();
    let before = seam_centre(&t);
    t.layout.places[1] = Place { x: 0.30, y: 0.30, size: 0.20 };
    assert!(t.seam_zone().is_none());
    let (gas, _) = t.circle(Btn::Gas);
    let (brake, _) = t.circle(Btn::Brake);
    let mid = [(gas[0] + brake[0]) * 0.5, (gas[1] + brake[1]) * 0.5];
    assert!(!t.on_touch(1, Phase::Down, mid).consumed);
    assert!(!t.on_touch(2, Phase::Down, before).changed.contains(&(Btn::Brake, true)));
}

#[test]
fn seam_follows_buttons_that_overlap() {
    let mut t = drive();
    t.layout.places[1] = Place { x: 0.76, y: 0.74, size: 0.20 };
    let z = t.seam_zone().expect("overlapping hit circles have a seam");
    let o = t.on_touch(1, Phase::Down, z.centre);
    assert_eq!(o.changed, vec![(Btn::Gas, true), (Btn::Brake, true)]);
}

#[test]
fn seam_does_not_swallow_the_other_buttons() {
    let mut t = drive();
    let (respawn, _) = t.circle(Btn::Respawn);
    assert_eq!(t.on_touch(1, Phase::Down, respawn).changed, vec![(Btn::Respawn, true)]);
    t.on_touch(1, Phase::Up, respawn);
    let (pause, _) = t.circle(Btn::Pause);
    assert_eq!(t.on_touch(2, Phase::Down, pause).changed, vec![(Btn::Pause, true)]);
}

#[test]
fn seam_setting_in_the_file_and_old_files_without_it() {
    let old = "gas 0.5000 0.5000 0.2000\nbrake 0.1 0.2 0.3\n";
    let l = Layout::parse(old);
    assert_eq!(l.seam, Seam::Narrow, "files before the seam existed get the default");
    assert_eq!(l.places[0], Place { x: 0.5, y: 0.5, size: 0.2 });
    for s in [Seam::Off, Seam::Narrow, Seam::Wide] {
        let mut l = Layout::default();
        l.seam = s;
        assert_eq!(Layout::parse(&l.to_text()), l);
    }
    assert!(Layout::default().to_text().contains("seam narrow\n"));
    assert_eq!(Layout::parse("seam wide\n").seam, Seam::Wide);
    assert_eq!(Layout::parse("seam sideways\n").seam, Seam::Narrow);
    assert_eq!(Layout::parse("seam\n").seam, Seam::Narrow);

    let path = temp_file("old");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, old).unwrap();
    assert_eq!(Layout::load(&path).seam, Seam::Narrow);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn saved_layouts_keep_their_pause_position() {
    let l = Layout::parse("pause 0.0700 0.1000 0.1100\n");
    assert_eq!(l.places[Btn::Pause.icon() as usize], Place { x: 0.07, y: 0.1, size: 0.11 });
    assert_ne!(l.places[Btn::Pause.icon() as usize], Layout::default().places[Btn::Pause.icon() as usize]);
}

#[test]
fn default_pause_button_clears_the_hud_and_the_edit_controls() {
    let mut t = Touch::new(None);
    for (w, h) in [(2000.0, 1000.0), (2400.0, 1080.0), (3120.0, 1440.0), (1600.0, 1000.0)] {
        t.set_screen(w, h);
        let (c, r) = t.circle(Btn::Pause);
        let r = r * 1.15;
        // HUD: boxes top left and top right (outer 30 % of the width), timer and speed at the bottom.
        assert!(c[0] - r > w * 0.30 && c[0] + r < w * 0.70, "{w}x{h}");
        assert!(c[1] - r > 0.0 && c[1] + r < h * 0.40, "{w}x{h}");
        for icon in [ICON_EDIT, ICON_DONE, ICON_RESET, ICON_SEAM_NARROW, ICON_FPS_60] {
            let (cc, cr) = t.control(icon);
            assert!((c[0] - cc[0]).hypot(c[1] - cc[1]) > r + cr * 1.15, "{w}x{h} icon {icon}");
        }
    }
}

#[test]
fn edit_screen_cycles_the_seam_and_saves_it() {
    let path = temp_file("edit");
    let mut t = Touch::new(Some(path.clone()));
    t.set_screen(2000.0, 1000.0);
    t.set_mode(Mode::Paused);
    let (sw, _) = t.control(ICON_EDIT);
    t.on_touch(1, Phase::Down, sw);
    t.on_touch(1, Phase::Up, sw);
    assert_eq!(t.mode, Mode::Edit);
    assert_eq!(t.layout.seam, Seam::Narrow);
    let hint = |t: &Touch| t.shapes().iter().filter(|s| s.2 == ICON_SEAM_HINT).count();
    assert_eq!(hint(&t), 1, "the zone is hinted in edit mode");

    let (c, _) = t.control(Seam::Narrow.icon());
    assert!(t.shapes().iter().any(|s| s.2 == ICON_SEAM_NARROW && s.0 == c));
    assert!(t.on_touch(2, Phase::Down, c).consumed);
    t.on_touch(2, Phase::Up, c);
    assert_eq!(t.layout.seam, Seam::Wide);
    assert!(t.shapes().iter().any(|s| s.2 == ICON_SEAM_WIDE));
    assert_eq!(Layout::load(&path).seam, Seam::Wide);

    t.on_touch(3, Phase::Down, c);
    t.on_touch(3, Phase::Up, c);
    assert_eq!(t.layout.seam, Seam::Off);
    assert_eq!(hint(&t), 0, "no hint without a zone");
    assert!(t.shapes().iter().any(|s| s.2 == ICON_SEAM_OFF));
    assert_eq!(Layout::load(&path).seam, Seam::Off);

    t.on_touch(4, Phase::Down, c);
    t.on_touch(4, Phase::Up, c);
    assert_eq!(t.layout.seam, Seam::Narrow);

    // The hint exists only in edit mode.
    let (done, _) = t.control(ICON_DONE);
    assert!(t.on_touch(5, Phase::Down, done).edit_done);
    t.set_mode(Mode::Drive);
    assert_eq!(hint(&t), 0);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn edit_screen_cycles_the_frame_rate_limit_and_saves_it() {
    let path = temp_file("fps");
    let mut t = Touch::new(Some(path.clone()));
    assert_eq!(t.layout.fps, 60, "default");
    t.set_screen(2000.0, 1000.0);
    t.set_mode(Mode::Paused);
    let (sw, _) = t.control(ICON_EDIT);
    t.on_touch(1, Phase::Down, sw);
    t.on_touch(1, Phase::Up, sw);
    let (c, _) = t.control(ICON_FPS_60);
    assert!(t.shapes().iter().any(|s| s.2 == ICON_FPS_60 && s.0 == c));
    for (id, want, icon) in [
        (2, 90, ICON_FPS_90),
        (3, 120, ICON_FPS_120),
        (4, 0, ICON_FPS_MAX),
        (5, 30, ICON_FPS_30),
        (6, 40, ICON_FPS_40),
        (7, 60, ICON_FPS_60),
    ] {
        assert!(t.on_touch(id, Phase::Down, c).consumed);
        t.on_touch(id, Phase::Up, c);
        assert_eq!(t.layout.fps, want);
        assert!(t.shapes().iter().any(|s| s.2 == icon));
        assert_eq!(Layout::load(&path).fps, want);
    }
    assert_eq!(Layout::parse("fps 45\n").fps, 60, "only the offered choices");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn moving_a_button_in_edit_mode_is_not_taken_by_the_seam() {
    let mut t = Touch::new(None);
    t.set_screen(2000.0, 1000.0);
    t.set_mode(Mode::Paused);
    let (sw, _) = t.control(ICON_EDIT);
    t.on_touch(1, Phase::Down, sw);
    t.on_touch(1, Phase::Up, sw);
    let c = t.seam_zone().unwrap().centre;
    // A drag that starts in the seam grabs nothing but the empty screen; the buttons stay where they are.
    let before = t.layout.clone();
    t.on_touch(2, Phase::Down, c);
    t.on_touch(2, Phase::Move, [c[0] - 300.0, c[1]]);
    t.on_touch(2, Phase::Up, c);
    assert_eq!(t.layout, before);
}

#[test]
fn pad_use_lets_go_of_a_seam_finger() {
    let mut t = drive();
    let c = seam_centre(&t);
    t.on_touch(1, Phase::Down, c);
    let o = t.pad_used();
    assert_eq!(o.changed, vec![(Btn::Gas, false), (Btn::Brake, false)]);
    assert!(t.held().is_empty());
}

#[test]
fn plugin_button_only_with_plugins() {
    let mut t = drive();
    let (c, _) = t.circle(Btn::Plugins);
    assert!(!t.shapes().iter().any(|s| s.2 == ICON_PLUGINS), "hidden without plugins");
    let o = t.on_touch(1, Phase::Down, c);
    assert!(!o.plugin_menu && !o.consumed, "a hidden button takes no touch");
    t.on_touch(1, Phase::Up, c);

    t.plugins = true;
    assert!(t.shapes().iter().any(|s| s.2 == ICON_PLUGINS && s.0 == c));
    let o = t.on_touch(2, Phase::Down, c);
    assert!(o.consumed && o.plugin_menu);
    assert!(o.changed.is_empty() && t.held().is_empty(), "it opens the menu, it is never held");
    assert!(!t.on_touch(2, Phase::Up, c).plugin_menu, "once per press");
}

#[test]
fn sliding_onto_the_plugin_button_does_not_open_the_menu() {
    let mut t = drive();
    t.plugins = true;
    let (c, _) = t.circle(Btn::Plugins);
    t.layout.places[Btn::Restart as usize] = Place { x: 0.62, y: 0.40, size: 0.12 };
    let (restart, _) = t.circle(Btn::Restart);
    t.on_touch(1, Phase::Down, restart);
    let o = t.on_touch(1, Phase::Move, c);
    assert!(!o.plugin_menu);
    assert_eq!(t.held(), vec![Btn::Restart]);
}

#[test]
fn plugin_button_on_the_pause_screen_beside_the_edit_switch() {
    let mut t = Touch::new(None);
    t.set_screen(2000.0, 1000.0);
    t.set_mode(Mode::Paused);
    assert_eq!(t.shapes().len(), 1, "only the edit switch without plugins");
    t.plugins = true;
    let (c, r) = t.control(ICON_PLUGINS);
    let (e, er) = t.control(ICON_EDIT);
    assert!((c[0] - e[0]).hypot(c[1] - e[1]) > (r + er) * 1.15, "apart from the edit switch");
    assert!(t.shapes().iter().any(|s| s.2 == ICON_PLUGINS && s.0 == c));
    let o = t.on_touch(1, Phase::Down, c);
    assert!(o.consumed && o.plugin_menu);
    assert_eq!(t.mode, Mode::Paused, "the edit mode is not entered");
}

#[test]
fn plugin_button_is_placed_like_the_others_and_saved() {
    let path = temp_file("plugins");
    let mut t = Touch::new(Some(path.clone()));
    t.set_screen(2000.0, 1000.0);
    t.plugins = true;
    t.set_mode(Mode::Paused);
    let (sw, _) = t.control(ICON_EDIT);
    t.on_touch(1, Phase::Down, sw);
    t.on_touch(1, Phase::Up, sw);
    assert_eq!(t.mode, Mode::Edit);
    assert!(t.shapes().iter().any(|s| s.2 == ICON_PLUGINS && s.3 == 2), "drawn as a placeable button");
    let (c, _) = t.circle(Btn::Plugins);
    let o = t.on_touch(2, Phase::Down, c);
    assert!(!o.plugin_menu, "edit mode moves it instead");
    t.on_touch(2, Phase::Move, [1400.0, 300.0]);
    t.on_touch(2, Phase::Up, [1400.0, 300.0]);
    let saved = Layout::load(&path);
    let p = saved.places[Btn::Plugins as usize];
    assert!((p.x - 0.7).abs() < 1e-3 && (p.y - 0.3).abs() < 1e-3, "{p:?}");
    assert!(std::fs::read_to_string(&path).unwrap().contains("plugins 0.7000 0.3000"));

    // Without plugins the edit screen neither shows nor moves it.
    t.plugins = false;
    assert!(!t.shapes().iter().any(|s| s.2 == ICON_PLUGINS));
    let (c, _) = t.circle(Btn::Plugins);
    t.on_touch(3, Phase::Down, c);
    t.on_touch(3, Phase::Move, [200.0, 200.0]);
    t.on_touch(3, Phase::Up, [200.0, 200.0]);
    assert_eq!(t.layout.places[Btn::Plugins as usize], p);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn old_layout_files_get_the_default_plugin_place() {
    let l = Layout::parse("gas 0.5000 0.5000 0.2000\npause 0.0700 0.1000 0.1100\nseam narrow\n");
    assert_eq!(l.places[Btn::Plugins as usize], Layout::default().places[Btn::Plugins as usize]);
}

#[test]
fn default_plugin_button_clears_the_hud_pause_and_the_edit_controls() {
    let mut t = Touch::new(None);
    t.plugins = true;
    for (w, h) in [(2000.0, 1000.0), (2400.0, 1080.0), (3120.0, 1440.0), (1600.0, 1000.0)] {
        t.set_screen(w, h);
        let (c, r) = t.circle(Btn::Plugins);
        let r = r * 1.15;
        assert!(c[0] - r > w * 0.30 && c[0] + r < w * 0.70, "{w}x{h}");
        assert!(c[1] - r > 0.0 && c[1] + r < h * 0.40, "{w}x{h}");
        for b in ALL.into_iter().filter(|b| *b != Btn::Plugins) {
            let (bc, br) = t.circle(b);
            assert!((c[0] - bc[0]).hypot(c[1] - bc[1]) > r + br * 1.15, "{w}x{h} {b:?}");
        }
        for icon in [ICON_EDIT, ICON_DONE, ICON_RESET, ICON_SEAM_NARROW, ICON_FPS_60] {
            let (cc, cr) = t.control(icon);
            assert!((c[0] - cc[0]).hypot(c[1] - cc[1]) > r + cr * 1.15, "{w}x{h} icon {icon}");
        }
    }
}
