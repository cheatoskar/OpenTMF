//! Prints the clips of a challenge, replay or `.Clip.Gbx`: tracks and blocks, in-game trigger zones, and the camera
//! and effect state over time.
//!
//! `clipdump <file> [--clip all|intro|podium|ingame[:N]|end[:N]|replay|root] [--step SECONDS] [--no-time]`

use tmf_media::overview;
use tmf_media::session::{ClipSource, Session};
use tmf_media::{Camera, Context, OverlayContent, evaluate, forward};

fn main() {
    let mut args = std::env::args().skip(1);
    let mut path = None;
    let (mut which, mut step, mut timeline) = ("all".to_string(), 0.5f32, true);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--clip" => which = args.next().unwrap_or_default(),
            "--step" => step = args.next().and_then(|v| v.parse().ok()).unwrap_or(0.5),
            "--no-time" => timeline = false,
            _ => path = Some(a),
        }
    }
    let Some(path) = path else {
        eprintln!("usage: clipdump <file> [--clip all|intro|podium|ingame[:N]|end[:N]|replay|root] [--step S] [--no-time]");
        std::process::exit(2);
    };
    let bytes = std::fs::read(&path).unwrap_or_else(|e| {
        eprintln!("{path}: {e}");
        std::process::exit(1);
    });
    let clips = tmf_gbx::media_clips(&bytes).unwrap_or_else(|e| {
        eprintln!("{path}: {e}");
        std::process::exit(1);
    });
    let session = Session::new(clips, [32.0, 8.0, 32.0]);
    let sources = session.sources();
    if sources.is_empty() {
        println!("{path}: no clips");
        return;
    }
    for g in [("in-game", &session.clips.in_game), ("end-race", &session.clips.end_race)] {
        if let Some(group) = g.1 {
            println!("{} group: {} clips", g.0, group.clips.len());
            for (i, t) in group.triggers.iter().enumerate() {
                let (lo, hi) = bounds(&t.coords);
                println!("  [{i}] {} cells {lo:?}..{hi:?} condition {} {}", t.coords.len(), t.condition, t.condition_value);
            }
        }
    }
    for source in sources.into_iter().filter(|s| selected(&which, *s)) {
        let clip = session.clip(source).expect("listed");
        println!("\n== {source:?} \"{}\" duration {:.3} s, {} tracks", clip.name, clip.duration(), clip.tracks.len());
        for (i, t) in overview::tracks(clip).iter().enumerate() {
            println!("  track {i} \"{}\"{}", t.name, if t.keep_playing { " (keep playing)" } else { "" });
            for b in &t.blocks {
                println!("    {:<18} {:8.3} .. {:8.3}  {:>3} keys  {}", b.kind, b.start, b.end, b.keys, b.detail);
            }
        }
        if !timeline {
            continue;
        }
        println!("  time    camera / effects");
        let end = clip.duration();
        let n = (end / step.max(0.01)).ceil() as usize;
        for i in 0..=n {
            let t = (i as f32 * step).min(end);
            let f = evaluate(clip, t, &Context::default());
            let mut line = String::new();
            match &f.camera {
                Some(Camera::Free(c)) => {
                    let fw = forward(c.rotation);
                    line += &format!(
                        "cam ({:8.1} {:7.1} {:8.1}) fwd ({:5.2} {:5.2} {:5.2}) fov {:4.1}",
                        c.position[0], c.position[1], c.position[2], fw[0], fw[1], fw[2], c.fov
                    );
                }
                Some(Camera::Game { name }) => line += &format!("cam game \"{name}\""),
                None => line += "cam -",
            }
            if let Some(fade) = f.fade {
                line += &format!(" | fade {:.2} ({:.1} {:.1} {:.1})", fade.alpha, fade.color[0], fade.color[1], fade.color[2]);
            }
            for o in &f.overlays {
                match &o.content {
                    OverlayContent::Text { text, .. } => line += &format!(" | text \"{text}\" a {:.2}", o.opacity),
                    OverlayContent::Image { path } => line += &format!(" | image {path} a {:.2}", o.opacity),
                    OverlayContent::Triangles { triangles, .. } => line += &format!(" | tris {}", triangles.len()),
                }
            }
            if f.time_speed != 1.0 || f.game_time.is_some() {
                line += &format!(" | time x{:.2}", f.time_speed);
            }
            if let Some(s) = f.shake {
                line += &format!(" | shake {:.2}/{:.1}", s.intensity, s.speed);
            }
            if let Some(v) = f.volumes {
                line += &format!(" | vol music {:.2} sound {:.2}", v.music, v.sound);
            }
            if let Some(c) = f.colors {
                line += &format!(" | colors i {:.2}", c.intensity);
            }
            if let Some(b) = f.bloom {
                line += &format!(" | bloom {:.2}/{:.2}", b.intensity, b.sensitivity);
            }
            if let Some(b) = f.blur_depth {
                line += &format!(" | dof lens {:.2} focus {:.1}", b.lens_size, b.focus_z);
            }
            if f.motion_blur {
                line += " | motion blur";
            }
            if f.trails {
                line += " | trails";
            }
            for s in &f.sounds {
                line += &format!(" | sound {} @{:.2} vol {:.2}", s.path, s.position, s.volume);
            }
            for g in &f.ghosts {
                line += &format!(" | ghost {} @{:.2}", g.ghost_node, g.ghost_time);
            }
            println!("  {t:7.3}  {line}");
        }
    }
}

fn selected(which: &str, s: ClipSource) -> bool {
    let (name, idx) = which.split_once(':').map_or((which, None), |(n, i)| (n, i.parse::<usize>().ok()));
    match (name, s) {
        ("all", _) => true,
        ("intro", ClipSource::Intro) | ("podium", ClipSource::Podium) | ("replay", ClipSource::Replay) | ("root", ClipSource::Root) => true,
        ("ingame", ClipSource::InGame(i)) | ("end", ClipSource::EndRace(i)) => idx.is_none_or(|n| n == i),
        _ => false,
    }
}

fn bounds(coords: &[[i32; 3]]) -> ([i32; 3], [i32; 3]) {
    let mut lo = [i32::MAX; 3];
    let mut hi = [i32::MIN; 3];
    for c in coords {
        for k in 0..3 {
            lo[k] = lo[k].min(c[k]);
            hi[k] = hi[k].max(c[k]);
        }
    }
    (lo, hi)
}
