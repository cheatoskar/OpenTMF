use super::*;
use tmf_gbx::mediatracker::{Effect, FadeKey, FileRef, TimeKey, Track};

fn key(time: f32, interpolation: Interpolation, position: [f32; 3], pyr: [f32; 3], fov: f32) -> CameraKey {
    CameraKey {
        time,
        interpolation,
        position,
        pitch_yaw_roll: pyr,
        fov,
        anchor: -1,
        target: -1,
        anchor_vis: true,
        weight: 1.0,
        ..Default::default()
    }
}

fn clip(tracks: Vec<Vec<Block>>) -> Clip {
    Clip {
        name: String::new(),
        tracks: tracks.into_iter().map(|blocks| Track { name: String::new(), keep_playing: false, blocks, extra: [0, 0] }).collect(),
        local_player_clip_ent_index: -1,
    }
}

fn free(f: &Frame<'_>) -> CameraState {
    match f.camera {
        Some(Camera::Free(c)) => c,
        ref other => panic!("no free camera: {other:?}"),
    }
}

/// Camera of a two-key block holding `k`, halfway.
fn cam_at(k: CameraKey, ctx: &Context) -> CameraState {
    let c = clip(vec![vec![Block::CameraCustom { keys: vec![k, CameraKey { time: 1.0, ..k }] }]]);
    free(&evaluate(&c, 0.5, ctx))
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn close3(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| close(a[i], b[i]))
}

#[test]
fn orientation_matches_stored_camera_path_quaternion() {
    // pyr and quaternion of a GameData CameraPath key.
    let q = rotation_from_pyr([0.06811, -4.687, 0.0]);
    let stored = [0.02377, 0.7155, -0.02437, 0.6978];
    let same = (0..4).all(|i| (q[i] - stored[i]).abs() < 2e-3) || (0..4).all(|i| (q[i] + stored[i]).abs() < 2e-3);
    assert!(same, "{q:?}");
    let f = forward(rotation_from_pyr([0.5, 0.0, 0.0]));
    assert!(f[1] < -0.4 && f[2] > 0.8, "positive pitch looks down: {f:?}");
    let f = forward(rotation_from_pyr([0.0, std::f32::consts::FRAC_PI_2, 0.0]));
    assert!(close3(f, [1.0, 0.0, 0.0]), "{f:?}");
}

#[test]
fn camera_interpolation_modes() {
    let keys = |i| {
        vec![
            key(0.0, i, [0.0, 10.0, 0.0], [0.0, 0.0, 0.0], 60.0),
            key(2.0, i, [20.0, 10.0, 0.0], [0.0, 1.0, 0.0], 80.0),
        ]
    };
    let at = |i, t| free(&evaluate(&clip(vec![vec![Block::CameraCustom { keys: keys(i) }]]), t, &Context::default()));
    let lin = at(Interpolation::Linear, 0.5);
    assert!(close3(lin.position, [5.0, 10.0, 0.0]) && close(lin.fov, 65.0));
    let none = at(Interpolation::None, 1.5);
    assert!(close3(none.position, [0.0, 10.0, 0.0]) && close(none.fov, 60.0));
    // Two Hermite keys: one-sided automatic tangents make the motion linear.
    let her = at(Interpolation::Hermite, 0.5);
    assert!(close3(her.position, [5.0, 10.0, 0.0]), "{:?}", her.position);
    let end = at(Interpolation::Hermite, 2.0);
    assert!(close3(end.position, [20.0, 10.0, 0.0]) && close(end.fov, 80.0));
    assert!(evaluate(&clip(vec![vec![Block::CameraCustom { keys: keys(Interpolation::Linear) }]]), 2.5, &Context::default()).camera.is_none());
}

#[test]
fn hermite_passes_through_keys_and_fixed_tangents_are_used() {
    let mut keys = vec![
        key(0.0, Interpolation::Hermite, [0.0, 0.0, 0.0], [0.0; 3], 70.0),
        key(1.0, Interpolation::Hermite, [10.0, 5.0, 0.0], [0.0; 3], 70.0),
        key(3.0, Interpolation::Hermite, [30.0, 0.0, 0.0], [0.0; 3], 70.0),
    ];
    for k in &keys {
        let (_, p, _, _, _) = camera_key_at(&keys, k.time).unwrap();
        assert!(close3(p, k.position));
    }
    let (_, p, _, _, _) = camera_key_at(&keys, 0.999).unwrap();
    let (_, q, _, _, _) = camera_key_at(&keys, 1.001).unwrap();
    assert!((p[1] - q[1]).abs() < 0.05, "continuous through the middle key");
    keys[0].interpolation = Interpolation::FixedTangent;
    keys[0].right_tangent = [0.0, 40.0, 0.0];
    let (_, p, _, _, _) = camera_key_at(&keys, 0.5).unwrap();
    assert!(p[1] > 5.0, "stored tangent lifts the curve: {p:?}");
}

#[test]
fn hermite_keys_blend_angles_and_fov_linearly() {
    // A01 EndRace(1)-like fov 10 -> 54 -> 10: the game blends fov linearly even on Hermite keys.
    let keys = vec![
        key(0.0, Interpolation::Hermite, [0.0; 3], [0.0; 3], 10.0),
        key(1.0, Interpolation::Hermite, [10.0, 0.0, 0.0], [0.0, 1.0, 0.0], 54.0),
        key(5.0, Interpolation::Hermite, [20.0, 0.0, 0.0], [0.0; 3], 10.0),
    ];
    let (_, _, pyr, fov, _) = camera_key_at(&keys, 0.25).unwrap();
    assert!(close(fov, 21.0) && close(pyr[1], 0.25), "{fov} {pyr:?}");
    // Index tangents, not time-weighted: key 1's tangent is (20 - 0) / 2 whatever the segment lengths.
    let (_, p, _, _, _) = camera_key_at(&keys, 0.5).unwrap();
    let want = 0.5 * 0.0 + 0.125 * 10.0 + 0.5 * 10.0 - 0.125 * 10.0;
    assert!(close(p[0], want), "{p:?} {want}");
}

#[test]
fn keys_with_other_anchor_hold() {
    let a = key(0.0, Interpolation::Linear, [0.0; 3], [0.0; 3], 60.0);
    let mut b = key(2.0, Interpolation::Linear, [20.0, 0.0, 0.0], [0.0; 3], 80.0);
    b.anchor = 0;
    let (_, p, _, fov, _) = camera_key_at(&[a, b], 1.0).unwrap();
    assert!(close3(p, [0.0; 3]) && close(fov, 60.0));
}

#[test]
fn anchor_and_target_follow_the_player() {
    let player = Pose { position: [100.0, 20.0, 50.0], rotation: rotation_from_pyr([0.0, std::f32::consts::FRAC_PI_2, 0.0]) };
    let ctx = Context { player: Some(player), follow_targets: true };
    let mut k = key(0.0, Interpolation::None, [0.0, 2.0, -6.0], [0.0; 3], 70.0);
    k.anchor = 0;
    k.anchor_rot = true;
    let c = cam_at(k, &ctx);
    // Car faces +X; 6 m behind it is -X.
    assert!(close3(c.position, [94.0, 22.0, 50.0]), "{:?}", c.position);
    let mut k = key(0.0, Interpolation::None, [100.0, 20.0, 0.0], [0.0; 3], 70.0);
    k.target = 0;
    assert!(close3(forward(cam_at(k, &ctx).rotation), [0.0, 0.0, 1.0]), "looks at the car");
    let c = cam_at(k, &Context::default());
    assert!(close3(c.position, [100.0, 20.0, 0.0]), "without a player the stored values are used");
}

#[test]
fn target_offset_is_in_the_car_frame_and_the_key_angles_are_ignored() {
    // Car at (0, 0, 50) facing +X; target 2 m ahead of it = (2, 0, 50) in the world.
    let player = Pose { position: [0.0, 0.0, 50.0], rotation: rotation_from_pyr([0.0, std::f32::consts::FRAC_PI_2, 0.0]) };
    let ctx = Context { player: Some(player), follow_targets: true };
    let mut k = key(0.0, Interpolation::None, [2.0, 0.0, 0.0], [1.2, -2.0, 0.7], 70.0);
    k.target = 0;
    k.target_position = [0.0, 0.0, 2.0];
    let c = cam_at(k, &ctx);
    assert!(close3(forward(c.rotation), [0.0, 0.0, 1.0]), "{:?}", forward(c.rotation));
    assert!(close(pyr_from_rotation(c.rotation)[2], 0.0), "world up, no roll");
    let off = Context { player: Some(player), follow_targets: false };
    assert!(close3(forward(cam_at(k, &off).rotation), forward(rotation_from_pyr([1.2, -2.0, 0.7]))), "stored angles when off");
}

#[test]
fn fades_interpolate_and_compose() {
    let fade = |c: [f32; 3], a: f32, b: f32| Block::Fade {
        keys: vec![FadeKey { time: 0.0, opacity: a }, FadeKey { time: 2.0, opacity: b }],
        color: c,
        unknown: 1.0,
    };
    let c = clip(vec![vec![fade([0.0; 3], 1.0, 0.0)]]);
    let f = evaluate(&c, 0.5, &Context::default()).fade.unwrap();
    assert!(close(f.alpha, 0.75) && f.color == [0.0; 3]);
    let c = clip(vec![vec![fade([0.0; 3], 0.5, 0.5)], vec![fade([1.0; 3], 0.5, 0.5)]]);
    let f = evaluate(&c, 1.0, &Context::default()).fade.unwrap();
    assert!(close(f.alpha, 0.75) && close(f.color[0], 2.0 / 3.0), "{f:?}");
}

#[test]
fn text_and_image_placement() {
    let ek = |time, x, opacity| EffectKey { time, position: [x, 0.5], scale: [1.0, 1.0], opacity, depth: 0.5, ..Default::default() };
    let effect = |interpolated| Effect { keys: vec![ek(1.0, -1.0, 0.0), ek(3.0, 1.0, 1.0)], centered: true, interpolated, ..Default::default() };
    let c = clip(vec![
        vec![Block::Text { text: "$sHi".into(), effect: effect(true), color: [1.0, 0.5, 0.0] }],
        vec![Block::Image { effect: effect(false), image: FileRef { version: 2, path: "a.tga".into(), locator_url: String::new(), checksum: None } }],
    ]);
    let f = evaluate(&c, 2.0, &Context::default());
    assert_eq!(f.overlays.len(), 2);
    assert!(matches!(f.overlays[0].content, OverlayContent::Text { text: "$sHi", .. }));
    assert!(close(f.overlays[0].position[0], 0.0) && close(f.overlays[0].opacity, 0.5));
    assert!(close(f.overlays[1].position[0], -1.0) && f.overlays[1].track == 1, "not interpolated: holds key");
    assert!(evaluate(&c, 0.5, &Context::default()).overlays.is_empty());
}

#[test]
fn time_speed_shake_ghost_and_keep_playing() {
    let time = Block::Time { keys: vec![TimeKey { time: 0.0, value: 0.0, tangent: 0.5 }, TimeKey { time: 2.0, value: 1.0, tangent: 0.5 }] };
    let shake = Block::Shake {
        keys: vec![
            tmf_gbx::mediatracker::ShakeKey { time: 0.0, intensity: 1.0, speed: 5.0 },
            tmf_gbx::mediatracker::ShakeKey { time: 2.0, intensity: 3.0, speed: 5.0 },
        ],
    };
    let ghost = Block::Ghost { start: 1.0, end: 4.0, ghost_node: 7, inline: false, offset: 2.0, ghost_raw: Vec::new() };
    let mut c = clip(vec![vec![time], vec![shake], vec![ghost]]);
    let f = evaluate(&c, 1.0, &Context::default());
    assert!(close(f.time_speed, 0.5) && close(f.game_time.unwrap(), 0.5));
    let s = f.shake.unwrap();
    assert!(close(s.intensity, 2.0) && s.offset.iter().all(|v| v.abs() <= 0.2 + 1e-6));
    assert_eq!(f.ghosts, vec![GhostState { ghost_node: 7, ghost_time: 2.0 }]);
    assert!(evaluate(&c, 3.0, &Context::default()).shake.is_none());
    c.tracks[1].keep_playing = true;
    assert!(close(evaluate(&c, 3.0, &Context::default()).shake.unwrap().intensity, 3.0));
    assert!(close(c.duration(), 4.0) && !evaluate(&c, 4.5, &Context::default()).running);
}

#[test]
fn triggers_fire_on_entering() {
    let group = ClipGroup {
        clips: vec![Clip::default(), Clip::default()],
        triggers: vec![
            ClipTrigger { coords: vec![[3, 9, 4]], ..Default::default() },
            ClipTrigger { coords: vec![[4, 9, 4], [5, 9, 4]], ..Default::default() },
        ],
    };
    let cell = [32.0, 8.0, 32.0];
    assert_eq!(trigger_at(&group, [100.0, 75.0, 140.0], cell), Some(0));
    assert_eq!(trigger_at(&group, [170.0, 75.0, 140.0], cell), Some(1));
    assert_eq!(trigger_at(&group, [170.0, 90.0, 140.0], cell), None);
    let mut w = TriggerWatcher::default();
    let mut at = |x: f32, z: f32| w.update(&group, &car([x, 75.0, z]), cell);
    assert_eq!(at(100.0, 140.0), Some(0));
    assert_eq!(at(101.0, 140.0), None);
    assert_eq!(at(0.0, 0.0), None);
    assert_eq!(at(100.0, 140.0), None, "back in the zone that fired last");
    assert_eq!(at(140.0, 140.0), Some(1));
    assert_eq!(at(170.0, 140.0), None);
    assert_eq!(at(100.0, 140.0), Some(0), "another zone fired in between");
    w.forget_last();
    assert_eq!(w.update(&group, &car([100.0, 75.0, 140.0]), cell), Some(0), "after a respawn");
}

fn car(position: [f32; 3]) -> CarAt {
    CarAt { position, ..Default::default() }
}

/// Zones side by side along x, one cell each, with a camera clip of 3 s (`Some(keep playing)`) or an empty clip.
fn camera_zones(zones: &[Option<bool>]) -> Session {
    let camera = |keep_playing| Clip {
        tracks: vec![Track {
            keep_playing,
            blocks: vec![Block::CameraGame { start: 0.0, end: 3.0, camera: "Internal".into(), clip_ent_id: -1 }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let group = ClipGroup {
        clips: zones.iter().map(|z| z.map(camera).unwrap_or_default()).collect(),
        triggers: (0..zones.len() as i32).map(|i| ClipTrigger { coords: vec![[1 + 2 * i, 0, 0]], ..Default::default() }).collect(),
    };
    Session::new(tmf_gbx::MediaClips { in_game: Some(group), ..Default::default() }, [32.0, 8.0, 32.0])
}

/// One frame at grid cell `x`; whether the clip camera shows.
fn drive(s: &mut Session, x: f32, dt: f32) -> bool {
    s.advance(dt);
    s.car_moved(&car([x * 32.0 + 1.0, 1.0, 1.0]), false);
    s.frame(None).is_some_and(|f| f.camera.is_some())
}

/// B13-Obstacle: the clip at the loop has a track that keeps playing, the one after the loop is empty.
#[test]
fn a_camera_that_keeps_playing_stays_until_another_zone() {
    let mut s = camera_zones(&[Some(true), None]);
    assert!(!drive(&mut s, 0.0, 0.01));
    assert!(drive(&mut s, 1.0, 0.01));
    assert!(drive(&mut s, 2.0, 2.0), "outside the zone");
    assert!(drive(&mut s, 2.0, 5.0), "after the block's 3 s");
    assert!(drive(&mut s, 1.0, 5.0) && drive(&mut s, 2.0, 60.0), "in the same zone again");
    drive(&mut s, 3.0, 0.01);
    assert!(!drive(&mut s, 3.0, 0.01) && s.active().is_none(), "the empty clip hands the camera back");
    assert!(drive(&mut s, 1.0, 0.01), "the first zone fires again");
}

#[test]
fn a_camera_without_keep_playing_ends_with_its_block() {
    let mut s = camera_zones(&[Some(false), None]);
    assert!(drive(&mut s, 1.0, 0.01) && drive(&mut s, 1.0, 2.9));
    assert!(!drive(&mut s, 1.0, 0.2), "over, still in the zone");
    assert!(!drive(&mut s, 2.0, 0.1) && !drive(&mut s, 1.0, 0.1), "no new start before another zone fired");
    drive(&mut s, 3.0, 0.1);
    assert!(drive(&mut s, 1.0, 0.1));
}

#[test]
fn a_respawn_and_a_jump_of_the_watched_car_give_the_camera_back() {
    let mut s = camera_zones(&[Some(true)]);
    assert!(drive(&mut s, 1.0, 0.01));
    s.respawned();
    assert!(!drive(&mut s, 2.0, 0.01));
    assert!(drive(&mut s, 1.0, 0.01), "the same zone may fire after a respawn");
    s.viewer_moved([33.0, 1.0, 1.0]);
    s.viewer_moved([130.0, 1.0, 1.0]);
    assert!(s.active().is_some(), "97 m");
    s.viewer_moved([20.0, 1.0, 1.0]);
    assert!(s.active().is_none(), "110 m");
}

#[test]
fn zone_conditions() {
    let mut w = TriggerWatcher::default();
    let zone = |x, condition, condition_value| ClipTrigger { coords: vec![[x, 0, 0]], condition, condition_value, ..Default::default() };
    let zones = [(0, 0.0), (1, 20.0), (2, 20.0), (3, 0.0), (6, 0.0), (4, 100.0), (5, 100.0), (9, 0.0)];
    let group = ClipGroup {
        clips: vec![Clip::default(); zones.len()],
        triggers: zones.iter().enumerate().map(|(x, z)| zone(x as i32, z.0, z.1)).collect(),
    };
    let mut fires = |x: usize, race_s: f32, speed_kmh: f32| {
        w.forget_last();
        w.update(&group, &CarAt { position: [x as f32 + 0.5, 0.5, 0.5], race_s, speed_kmh }, [1.0; 3]) == Some(x)
    };
    assert!(!fires(3, 0.0, 0.0) && fires(4, 0.0, 0.0), "clip 0 has not fired");
    assert!(fires(0, 0.0, 0.0));
    assert!(fires(3, 0.0, 0.0) && !fires(4, 0.0, 0.0), "clip 0 has fired");
    assert!(fires(1, 19.0, 0.0) && !fires(1, 21.0, 0.0) && !fires(2, 19.0, 0.0) && fires(2, 21.0, 0.0));
    assert!(fires(5, 0.0, 99.0) && !fires(5, 0.0, 101.0) && !fires(6, 0.0, 99.0) && fires(6, 0.0, 101.0));
    assert!(!fires(7, 0.0, 0.0), "unknown condition");
}

/// Evaluates the intro clips of a few campaign challenges over time; prints numbers only.
#[test]
#[ignore = "needs the TMUF GameData folder"]
fn campaign_intros_over_time() {
    let Some(packs) = tmf_paths::find_packs(None) else { return };
    let mut files = Vec::new();
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
                out.push(p);
            }
        }
    }
    walk(&tmf_paths::game_dir_of(&packs).join("GameData").join("Tracks").join("Campaigns"), &mut files);
    files.sort();
    let mut shown = 0;
    for (n, f) in files.iter().enumerate() {
        let Ok(bytes) = std::fs::read(f) else { continue };
        let media = tmf_gbx::media_clips(&bytes).expect("decodes");
        let Some(intro) = media.intro else { continue };
        let d = intro.duration();
        let in_game = media.in_game.as_ref().map_or(0, |g| g.clips.len());
        println!("challenge #{n}: intro {d:.2} s, {} tracks; in-game clips {in_game}", intro.tracks.len());
        for i in 0..=4 {
            let t = d * i as f32 / 4.0;
            let fr = evaluate(&intro, t, &Context::default());
            let cam = match &fr.camera {
                Some(Camera::Free(c)) => {
                    let fw = forward(c.rotation);
                    format!(
                        "pos ({:7.1} {:6.1} {:7.1}) fwd ({:5.2} {:5.2} {:5.2}) fov {:5.1}",
                        c.position[0], c.position[1], c.position[2], fw[0], fw[1], fw[2], c.fov
                    )
                }
                Some(Camera::Game { name }) => format!("game camera ({} chars)", name.len()),
                None => "no camera".into(),
            };
            let fade = fr.fade.map_or(0.0, |f| f.alpha);
            println!("  t {t:6.2}  {cam}  fade {fade:4.2}  overlays {}  speed {:.2}", fr.overlays.len(), fr.time_speed);
            if let Some(Camera::Free(c)) = &fr.camera {
                assert!(c.position.iter().chain(&c.rotation).all(|v| v.is_finite()) && c.fov > 0.0);
            }
        }
        shown += 1;
        if shown == 4 {
            break;
        }
    }
    assert!(shown > 0, "no campaign challenge with an intro");
}

fn real_files(ext: &str) -> Vec<std::path::PathBuf> {
    let Some(packs) = tmf_paths::find_packs(None) else { return Vec::new() };
    fn walk(dir: &std::path::Path, ext: &str, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, ext, out);
            } else if p.to_string_lossy().to_ascii_lowercase().ends_with(ext) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&tmf_paths::game_dir_of(&packs).join("GameData").join("Tracks"), ext, &mut files);
    files.sort();
    files
}

fn finite(f: &Frame<'_>) -> bool {
    let cam = match &f.camera {
        Some(Camera::Free(c)) => c.position.iter().chain(&c.rotation).all(|v| v.is_finite()) && c.fov > 0.0 && c.fov < 180.0,
        _ => true,
    };
    cam && f.fade.is_none_or(|x| x.alpha.is_finite() && (0.0..=1.0).contains(&x.alpha))
        && f.overlays.iter().all(|o| o.position.iter().chain(&o.scale).all(|v| v.is_finite()) && o.opacity.is_finite())
        && f.time_speed.is_finite()
}

/// Every clip of every campaign challenge and every embedded challenge of a campaign replay evaluates to finite
/// values along its whole length, and each in-game/end-race zone fires its clip.
#[test]
#[ignore = "needs the TMUF GameData folder"]
fn campaign_challenges_and_replays_play() {
    let (mut clips, mut samples, mut zones, mut cameras, mut overlays) = (0, 0, 0, 0, 0);
    for ext in [".challenge.gbx", ".replay.gbx"] {
        for f in real_files(ext) {
            let Ok(bytes) = std::fs::read(&f) else { continue };
            let media = tmf_gbx::media_clips(&bytes).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
            let mut session = Session::new(media, [32.0, 8.0, 32.0]);
            for source in session.sources() {
                let clip = session.clip(source).unwrap();
                clips += 1;
                let d = clip.duration();
                for i in 0..=20 {
                    let fr = evaluate(clip, d * i as f32 / 20.0, &Context::default());
                    assert!(finite(&fr), "{} {source:?} at {i}/20: {:?} fade {:?}", f.display(), fr.camera, fr.fade);
                    samples += 1;
                    cameras += usize::from(fr.camera.is_some());
                    overlays += fr.overlays.len();
                }
            }
            for finished in [false, true] {
                let group = if finished { session.clips.end_race.clone() } else { session.clips.in_game.clone() };
                let Some(group) = group else { continue };
                for (i, t) in group.triggers.iter().enumerate() {
                    let Some(c) = t.coords.first() else { continue };
                    session.reset_triggers();
                    // Zone conditions have their own test.
                    if t.condition != 0 {
                        continue;
                    }
                    let p = [(c[0] as f32 + 0.5) * 32.0, (c[1] as f32 + 0.5) * 8.0, (c[2] as f32 + 0.5) * 32.0];
                    let fired = session.car_moved(&car(p), finished);
                    let first = group.triggers.iter().position(|t| t.coords.contains(c)).unwrap();
                    let expect = if finished { ClipSource::EndRace(first) } else { ClipSource::InGame(first) };
                    assert_eq!(fired, Some(expect), "{} zone {i}", f.display());
                    zones += 1;
                }
            }
        }
    }
    println!("{clips} clips, {samples} samples ({cameras} with a camera, {overlays} overlays), {zones} zones fired");
    assert!(clips > 500 && cameras > 0);
}

#[test]
fn session_plays_triggers_and_stops() {
    let group = ClipGroup {
        clips: vec![clip(vec![vec![Block::Trails { start: 0.0, end: 2.0 }]])],
        triggers: vec![ClipTrigger { coords: vec![[1, 1, 1]], ..Default::default() }],
    };
    let clips = tmf_gbx::MediaClips { in_game: Some(group), intro: Some(clip(vec![vec![Block::Trails { start: 0.0, end: 1.0 }]])), ..Default::default() };
    let mut s = Session::new(clips, [32.0, 8.0, 32.0]);
    assert_eq!(s.sources(), vec![ClipSource::Intro, ClipSource::InGame(0)]);
    assert!(s.start(ClipSource::Intro) && s.frame(None).unwrap().trails);
    s.advance(0.5);
    assert!(s.active().is_some());
    s.advance(0.6);
    assert!(s.active().is_none() && s.frame(None).is_none());
    assert_eq!(s.car_moved(&car([40.0, 10.0, 40.0]), false), Some(ClipSource::InGame(0)));
    assert_eq!(s.car_moved(&car([41.0, 10.0, 41.0]), false), None, "no refire inside the zone");
    s.seek(1.5);
    assert!(s.frame(None).unwrap().trails);
    s.stop();
    assert!(s.active().is_none());
}

#[test]
fn edit_operations_keep_clips_well_formed() {
    use crate::edit::*;
    let mut c = Clip::default();
    let t = add_track(&mut c, "Cameras");
    let a = add_block(&mut c, t, new_block(BlockKind::CameraCustom, 4.0, 2.0)).unwrap();
    let b = add_block(&mut c, t, new_block(BlockKind::CameraCustom, 0.0, 2.0)).unwrap();
    assert_eq!((a, b), (0, 0), "blocks stay sorted by start");
    assert_eq!(c.tracks[t].blocks[1].range(), (4.0, 6.0));
    // Moving cannot push a block before 0.
    let i = move_block(&mut c, t, 1, -9.0).unwrap();
    assert_eq!(c.tracks[t].blocks[i].range().0, 0.0);
    let i = move_block(&mut c, t, 0, 3.0).unwrap();
    assert!(close(c.tracks[t].blocks[i].range().0, 3.0) && close(c.tracks[t].blocks[i].range().1, 5.0));
    // Recording a camera key sorts it in and survives evaluation.
    let state = CameraState { position: [1.0, 2.0, 3.0], rotation: rotation_from_pyr([0.2, 0.7, 0.1]), fov: 55.0, anchor_visible: true };
    let k = insert_camera_key(&mut c.tracks[t].blocks[0], 1.0, &state).unwrap();
    assert_eq!(k, 1);
    let Block::CameraCustom { keys } = &c.tracks[t].blocks[0] else { unreachable!() };
    assert!(keys.windows(2).all(|w| w[0].time <= w[1].time));
    let pyr = keys[k].pitch_yaw_roll;
    assert!(close3(pyr, [0.2, 0.7, 0.1]), "{pyr:?}");
    retime(&mut c.tracks[t].blocks[0], 10.0, 12.0);
    assert!(close(c.tracks[t].blocks[0].range().0, 10.0) && close(c.tracks[t].blocks[0].range().1, 12.0));
    assert!(remove_key(&mut c.tracks[t].blocks[0], 0) && c.tracks[t].blocks[0].range().0 > 10.0);
    for kind in BlockKind::ALL {
        let mut b = new_block(kind, 1.0, 2.0);
        assert!(close(b.range().0, 1.0) && close(b.range().1, 3.0), "{kind:?}");
        shift(&mut b, 0.5);
        assert!(close(b.range().0, 1.5), "{kind:?}");
    }
}

#[test]
fn pitch_yaw_roll_inverse() {
    for pyr in [[0.0, 0.0, 0.0], [0.3, -1.2, 0.4], [-0.5, 2.5, -0.9], [1.2, 3.0, 0.0]] {
        let back = pyr_from_rotation(rotation_from_pyr(pyr));
        let again = rotation_from_pyr(back);
        let q = rotation_from_pyr(pyr);
        let same = (0..4).all(|i| (q[i] - again[i]).abs() < 1e-3) || (0..4).all(|i| (q[i] + again[i]).abs() < 1e-3);
        assert!(same, "{pyr:?} -> {back:?}");
    }
}

#[test]
fn new_block_kinds_evaluate() {
    use crate::edit::*;
    let blocks: Vec<Vec<Block>> = BlockKind::ALL.iter().map(|k| vec![new_block(*k, 0.0, 2.0)]).collect();
    let c = clip(blocks);
    let f = evaluate(&c, 1.0, &Context::default());
    assert!(f.camera.is_some() && f.fade.is_some() && f.bloom.is_some() && f.blur_depth.is_some() && f.stereo.is_some());
    assert!(f.motion_blur && f.trails && f.colors.is_some() && f.shake.is_some() && f.volumes.is_some());
    assert_eq!(f.sounds.len(), 1);
    assert!(finite(&f));
    let bytes = tmf_gbx::write_clip_file(&c).unwrap();
    assert_eq!(tmf_gbx::media_clips(&bytes).unwrap().root.unwrap(), c);
}

#[test]
fn orbital_camera_looks_at_its_target() {
    let key = |t| tmf_gbx::mediatracker::OrbitalKey { time: t, radius: 10.0, longitude: 0.0, latitude: 0.0, target_position: [5.0, 1.0, 5.0], fov: 60.0, clip_ent_id: -1, ..Default::default() };
    let c = clip(vec![vec![Block::CameraOrbital { keys: vec![key(0.0), key(1.0)] }]]);
    let cam = free(&evaluate(&c, 0.5, &Context::default()));
    let to_target = [5.0 - cam.position[0], 1.0 - cam.position[1], 5.0 - cam.position[2]];
    let len = (to_target[0].powi(2) + to_target[1].powi(2) + to_target[2].powi(2)).sqrt();
    assert!(close(len, 10.0));
    let fw = forward(cam.rotation);
    assert!((0..3).all(|i| close(fw[i], to_target[i] / len)), "{fw:?} vs {to_target:?}");
}

#[test]
fn key_drag_and_insert_rules() {
    use crate::edit::*;
    let mut c = Clip::default();
    let t = add_track(&mut c, "Cameras");
    add_block(&mut c, t, new_block(BlockKind::CameraGame, 0.0, 2.0)).unwrap();
    add_block(&mut c, t, new_block(BlockKind::CameraGame, 5.0, 1.0)).unwrap();
    assert_eq!(free_span(&c.tracks[t], 0), (0.0, 5.0));
    assert_eq!(free_span(&c.tracks[t], 1), (2.0, f32::INFINITY));
    assert!(!can_insert(&c.tracks[t], 1.0, 3.0), "start inside the first block");
    assert!(!can_insert(&c.tracks[t], 3.0, 5.5), "end inside the second block");
    assert!(can_insert(&c.tracks[t], 2.5, 4.5));
    for kind in BlockKind::ALL {
        let mut b = new_block(kind, 1.0, 2.0);
        assert!(set_key_time(&mut b, 0, 0.5), "{kind:?}");
        assert!(close(b.range().0, 0.5) && close(b.range().1, 3.0), "{kind:?} start only");
        let last = tmf_media_key_count(&b) - 1;
        assert!(set_key_time(&mut b, last, 4.0), "{kind:?}");
        assert!(close(b.range().1, 4.0), "{kind:?} end");
    }
    // Keys clamp onto their neighbour (UpdateDragging); the dragged one stays addressable by index.
    let mut b = new_block(BlockKind::Shake, 0.0, 2.0);
    assert!(set_key_time(&mut b, 1, 0.0));
    assert!(set_key_time(&mut b, 1, 1.5));
    assert_eq!(crate::overview::key_times(&b), [0.0, 1.5]);
    // KeyInsert copies the shown key's values; blocks with only start and end take no keys.
    let mut s = new_block(BlockKind::Stereo3d, 0.0, 2.0);
    assert_eq!(insert_key(&mut s, 1.0), Some(1));
    assert_eq!(insert_key(&mut s, 3.0), None, "outside the block");
    assert_eq!(crate::overview::key_times(&s), [0.0, 1.0, 2.0]);
    for kind in BlockKind::ALL {
        let mut b = new_block(kind, 0.0, 2.0);
        let n = crate::overview::key_times(&b).len();
        let added = insert_key(&mut b, 1.0).is_some();
        assert_eq!(crate::overview::key_times(&b).len(), n + usize::from(added), "{kind:?}");
    }
}

#[test]
fn a_cut_end_holds_the_value_of_that_moment() {
    use crate::edit::*;
    let mut b = Block::Fade { keys: vec![FadeKey { time: 0.0, opacity: 0.0 }, FadeKey { time: 4.0, opacity: 1.0 }], color: [0.0; 3], unknown: 0.0 };
    assert!(cut(&mut b, 1.0, 3.0));
    let Block::Fade { keys, .. } = &b else { unreachable!() };
    assert_eq!(keys.iter().map(|k| (k.time, k.opacity)).collect::<Vec<_>>(), [(1.0, 0.25), (3.0, 0.75)]);
    assert!(!cut(&mut b.clone(), 5.0, 6.0));
    extend(&mut b, 9.0);
    assert_eq!(b.range(), (1.0, 9.0));
    for kind in BlockKind::ALL {
        let mut b = new_block(kind, 0.0, 4.0);
        assert!(cut(&mut b, 1.0, 3.0));
        assert_eq!(b.range(), (1.0, 3.0), "{kind:?}");
        extend(&mut b, 5.0);
        assert_eq!(b.range(), (1.0, 5.0), "{kind:?}");
    }
}

fn tmf_media_key_count(b: &Block) -> usize {
    crate::overview::key_times(b).len()
}

#[test]
fn a_cut_camera_keeps_its_path_with_fixed_tangents() {
    use tmf_gbx::mediatracker::{CameraKey, Interpolation};
    let key = |time: f32, x: f32, z: f32| CameraKey { time, position: [x, 2.0 * x, z], anchor: -1, target: -1, fov: 60.0, ..Default::default() };
    let keys = vec![key(0.0, 0.0, 5.0), key(2.0, 10.0, 0.0), key(5.0, 4.0, 9.0), key(6.0, 0.0, 1.0)];
    let whole = Block::CameraCustom { keys };
    let place = |b: &Block, t: f32| match crate::edit::at(b, t) {
        Some(Block::CameraCustom { keys }) => keys[0].position,
        other => panic!("{other:?}"),
    };
    let mut part = whole.clone();
    assert!(crate::edit::cut(&mut part, 1.0, 4.0));
    assert_eq!(part.range(), (1.0, 4.0));
    for i in 0..=30 {
        let t = 1.0 + 0.1 * i as f32;
        let (a, b) = (place(&whole, t), place(&part, t));
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3), "{t}: {a:?} {b:?}");
    }
    let Block::CameraCustom { keys } = &part else { unreachable!() };
    assert!(keys.iter().all(|k| k.interpolation == Interpolation::FixedTangent), "reference 02 shows the first cut camera so");
    let mut same = whole.clone();
    assert!(crate::edit::cut(&mut same, 0.0, 9.0));
    assert_eq!(same, whole);
}

#[test]
fn zones_passed_again_and_again_bring_no_endless_clip() {
    use crate::from_replay::{Ghost, Names, clip as made};
    use tmf_gbx::mediatracker::{ClipGroup, ClipTrigger};
    let mut group = ClipGroup::default();
    for x in 0..2 {
        group.clips.push(clip(vec![vec![Block::Trails { start: 0.0, end: 1.0 }]; 10]));
        group.triggers.push(ClipTrigger { coords: vec![[x, 0, 0]], ..Default::default() });
    }
    let positions = (0..100_000).map(|i| [16.0 + 32.0 * (i % 2) as f32, 1.0, 16.0]).collect();
    let ghost = Ghost { positions, period: 0.1, ..Default::default() };
    let names = Names { time: "T".into(), camera: "C".into(), ghost: "%1".into() };
    let n = made(&[ghost], Some(&group), [32.0, 8.0, 32.0], &names).unwrap().tracks.len();
    assert!((1000..100_000).contains(&n), "{n}");
}
