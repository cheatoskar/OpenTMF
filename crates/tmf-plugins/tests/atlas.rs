//! Size of the main font atlas (horizon-ui-core fonts plus the Noto fallback) at the UI scales a phone reaches.
//! Own process, because the host is a process-wide singleton. ui-core 1.0.3 and 1.0.4 at content scale 125 %: 1024 x 2048
//! (scale 1.25), 2048 x 2048 (1.67), 2048 x 4096 (2.5); 1.0.2 needed up to 4096 x 8192. 2.5 still exceeds the
//! 2048 downlevel limit; the check keeps every phone scale within 2048 x 4096.

use std::path::{Path, PathBuf};

fn lib_name(stem: &str) -> String {
    if cfg!(windows) { format!("{stem}.dll") } else if cfg!(target_os = "macos") { format!("lib{stem}.dylib") } else { format!("lib{stem}.so") }
}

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

fn atlas_at(monitor_h: f32) -> Option<(u32, u32)> {
    let input = tmf_plugins::FrameInput {
        width: monitor_h * 16.0 / 9.0,
        height: monitor_h,
        monitor_height: monitor_h,
        dpi_scale: 1.0,
        dt: 1.0 / 60.0,
        focused: true,
        ..Default::default()
    };
    let mut size = None;
    for _ in 0..3 {
        tmf_plugins::frame(&input);
        for op in tmf_plugins::take_texture_ops() {
            if let tmf_plugins::TextureOp::Upload { id: 1, width, height, .. } = op {
                size = Some((width, height));
            }
        }
    }
    size
}

#[test]
fn font_atlas_size_per_scale() {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-atlas-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let ex = data.join("plugins").join("otmf-example");
    std::fs::create_dir_all(&ex).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/plugin-api/examples/native-example/plugin.json");
    std::fs::copy(root, ex.join("plugin.json")).unwrap();
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib_name("otmf_example")), ex.join(lib_name("otmf_example"))).unwrap();
    // The phone default (api.rs host_default): content scale 125 %, the maximum.
    std::fs::create_dir_all(data.join("plugins/settings")).unwrap();
    std::fs::write(data.join("plugins/settings/host.json"), r#"{"ui.content_scale":125}"#).unwrap();
    assert!(tmf_plugins::start(config(&data)));

    let mut over = Vec::new();
    // Scale = clamp(monitor height / 1080, 1, 2) * 1.25: 1.25 (720p/1080p phones), 1.67 (1440p), 2.5 (2160p and up).
    for h in [1080.0, 1440.0, 2160.0] {
        let (w, hh) = atlas_at(h).expect("atlas uploaded");
        let scale = (h / 1080.0f32).clamp(1.0, 2.0) * 1.25;
        println!("monitor {h} px, scale {scale:.2}: atlas {w} x {hh}");
        if w > 2048 || hh > 4096 {
            over.push(format!("scale {scale:.2}: {w} x {hh}"));
        }
    }
    tmf_plugins::shutdown();
    let _ = std::fs::remove_dir_all(&data);
    assert!(over.is_empty(), "atlas larger than 2048 x 4096: {over:?}");
}
