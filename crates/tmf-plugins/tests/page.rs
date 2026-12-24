//! The client's own page of the plugin menu without any package: the host starts only when it is asked to, and the
//! page is all there is. Own process: the host is a singleton.

use std::path::{Path, PathBuf};
use tmf_plugins::input;
use tmf_plugins::page::{self, Kind, Row};

const SIZE: [f32; 2] = [1280.0, 1000.0];

fn config(data: &Path) -> tmf_plugins::Config {
    tmf_plugins::Config {
        data_dir: data.to_path_buf(),
        host_version: "0.0.0-test".into(),
        language: "en".into(),
        game_folder: String::new(),
        user_folder: String::new(),
        install_folder: String::new(),
        variant: tmf_plugins::abi::OTMF_VARIANT_UNITED,
        environments: 0x7f,
        safe_mode: false,
        started_file: "test".into(),
        clipboard_get: || None,
        clipboard_set: |_| {},
    }
}

fn frame() -> tmf_plugins::FrameOutput {
    let i = tmf_plugins::FrameInput { width: SIZE[0], height: SIZE[1], monitor_height: 1080.0, dpi_scale: 1.0, dt: 1.0 / 60.0, focused: true, ..Default::default() };
    tmf_plugins::frame(&i)
}

fn row(label: &str, kind: Kind, enabled: bool) -> Row {
    Row { label: label.into(), status: String::new(), kind, enabled, sub: false, focus: false }
}

/// Every click the page reports for a sweep of the pointer over the page: a click beside the menu closes it.
fn clicks() -> Vec<(usize, i32)> {
    let mut all = Vec::new();
    for y in (190..880).step_by(12) {
        for x in (320..1140).step_by(20) {
            input::mouse_pos(x as f32, y as f32);
            frame();
            input::mouse_button(0, true);
            frame();
            input::mouse_button(0, false);
            frame();
            all.extend(std::iter::from_fn(page::take_click));
        }
    }
    all.sort();
    all.dedup();
    all
}

#[test]
fn the_page_is_there_without_any_package() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    assert!(!tmf_plugins::start(config(&data)) && !tmf_plugins::active(), "nothing installed: nothing runs");
    assert!(!data.join("plugins").exists() && !data.join("logs").exists(), "and nothing is written");

    assert!(tmf_plugins::start_without_packages(config(&data)));
    let rows = [
        row("Heading", Kind::Heading, true),
        row("Switch", Kind::Switch(false), true),
        row("Fixed", Kind::Switch(true), false),
        row("Value", Kind::Choice("100 m".into()), true),
        row("Button", Kind::Button("Restart".into()), true),
        row("Note", Kind::Note, true),
        row("Loading", Kind::Tile { on: true, picture: 0 }, true),
        row("Not here", Kind::Tile { on: false, picture: 0 }, false),
        row("Package", Kind::Package { on: false, id: "x".into() }, true),
    ];
    page::set("Mods & Graphics", &rows);
    assert!(!frame().drawn && !page::shown(), "closed: no picture");
    input::set_menu(true);
    assert!(input::menu_open(), "the inputs are the menu's before its first frame");
    // The menu fades in: ImGui skips what is invisible, as in its first frame.
    (0..20).for_each(|_| assert!(frame().menu_open));
    assert!(page::shown(), "no first-start page in front of it");
    assert_eq!(clicks(), [(1, 1), (3, -1), (3, 1), (4, 1), (6, 1), (8, 1), (8, page::OPEN)], "what can be used, and nothing else");
    assert!(page::shown(), "no other tab to go to");
    input::key("Escape", true, false, false, false, false);
    frame();
    assert!(!frame().menu_open && !page::shown());
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
}
