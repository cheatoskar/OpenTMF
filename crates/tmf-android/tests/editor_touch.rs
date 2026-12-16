//! Editor touch gestures (plain Rust, tested on the host).

#[path = "../src/editor_touch.rs"]
#[allow(dead_code)]
mod editor_touch;

use editor_touch::{Gestures, HOLD_S, Out, Phase};

fn g() -> Gestures {
    let mut g = Gestures::new();
    g.set_height(1000.0);
    g
}

#[test]
fn quick_tap_clicks_after_a_frame() {
    let mut g = g();
    assert_eq!(g.on_touch(1, Phase::Down, [100.0, 100.0], 0.0), vec![Out::Pointer([100.0, 100.0])]);
    // Up before any frame: the editor UI has not seen the pointer yet.
    assert_eq!(g.on_touch(1, Phase::Up, [100.0, 100.0], 0.05), vec![Out::Pointer([100.0, 100.0])]);
    assert!(g.frame(0.06).is_empty(), "the frame with the pointer is drawn first");
    assert_eq!(g.frame(0.07), vec![Out::Press, Out::Release, Out::Leave]);
    assert!(g.frame(0.08).is_empty());
}

#[test]
fn tap_after_a_frame_clicks_at_once() {
    let mut g = g();
    g.on_touch(1, Phase::Down, [100.0, 100.0], 0.0);
    assert!(g.frame(0.02).is_empty());
    assert!(g.frame(0.03).is_empty());
    assert_eq!(g.on_touch(1, Phase::Up, [101.0, 100.0], 0.05), vec![Out::Pointer([101.0, 100.0]), Out::Press, Out::Release, Out::Leave]);
}

#[test]
fn held_finger_becomes_the_button_and_drags() {
    let mut g = g();
    g.on_touch(1, Phase::Down, [100.0, 100.0], 0.0);
    assert!(g.frame(0.05).is_empty());
    assert_eq!(g.frame(HOLD_S), vec![Out::Press]);
    assert_eq!(g.on_touch(1, Phase::Move, [150.0, 100.0], 0.2), vec![Out::Pointer([150.0, 100.0])]);
    assert_eq!(g.on_touch(1, Phase::Up, [160.0, 100.0], 0.3), vec![Out::Pointer([160.0, 100.0]), Out::Release, Out::Leave]);
}

#[test]
fn moving_finger_drags_at_once() {
    let mut g = g();
    g.on_touch(1, Phase::Down, [100.0, 100.0], 0.0);
    assert!(g.on_touch(1, Phase::Move, [105.0, 100.0], 0.01).is_empty(), "within the slop");
    assert_eq!(
        g.on_touch(1, Phase::Move, [140.0, 100.0], 0.02),
        vec![Out::Pointer([100.0, 100.0]), Out::Press, Out::Pointer([140.0, 100.0])]
    );
}

#[test]
fn second_finger_makes_a_camera_gesture_without_click() {
    let mut g = g();
    g.on_touch(1, Phase::Down, [400.0, 500.0], 0.0);
    g.frame(0.02);
    assert!(g.on_touch(2, Phase::Down, [600.0, 500.0], 0.05).is_empty());
    assert!(g.frame(0.5).is_empty(), "no press later either");
    // Spread: both fingers move apart horizontally (decides the free mode).
    let a = g.on_touch(1, Phase::Move, [320.0, 500.0], 0.1);
    assert!(a.iter().any(|o| matches!(o, Out::Zoom(z) if *z < 1.0)), "{a:?}");
    assert!(a.iter().any(|o| matches!(o, Out::Pan(_, _))));
    assert!(!a.iter().any(|o| matches!(o, Out::Press)));
    // Twist: finger 2 moves down, the pair turns clockwise on screen.
    let t = g.on_touch(2, Phase::Move, [600.0, 560.0], 0.15);
    assert!(t.iter().any(|o| matches!(o, Out::Turn(y, p) if *y < 0.0 && *p == 0.0)), "{t:?}");
    assert!(g.on_touch(1, Phase::Up, [320.0, 500.0], 0.2).is_empty());
    assert!(g.on_touch(2, Phase::Move, [620.0, 560.0], 0.25).is_empty(), "one finger left does nothing");
    assert_eq!(g.on_touch(2, Phase::Up, [620.0, 560.0], 0.3), vec![Out::Leave]);
    assert_eq!(g.on_touch(3, Phase::Down, [10.0, 10.0], 0.4), vec![Out::Pointer([10.0, 10.0])]);
}

#[test]
fn side_by_side_vertical_slide_tilts() {
    let mut g = g();
    g.on_touch(1, Phase::Down, [400.0, 500.0], 0.0);
    g.on_touch(2, Phase::Down, [600.0, 500.0], 0.01);
    let mut tilt = 0.0;
    for (i, y) in [480.0, 460.0, 440.0, 420.0].into_iter().enumerate() {
        let t = i as f64 * 0.02 + 0.02;
        for out in g.on_touch(1, Phase::Move, [400.0, y], t).into_iter().chain(g.on_touch(2, Phase::Move, [600.0, y], t)) {
            match out {
                Out::Turn(0.0, p) => tilt += p,
                Out::Pan(..) | Out::Zoom(_) | Out::Turn(..) => panic!("tilt only: {out:?}"),
                _ => {}
            }
        }
    }
    assert!(tilt < 0.0, "sliding up lowers the view");
}

#[test]
fn second_finger_ends_a_drag() {
    let mut g = g();
    g.on_touch(1, Phase::Down, [100.0, 100.0], 0.0);
    g.frame(HOLD_S);
    assert_eq!(g.on_touch(2, Phase::Down, [300.0, 100.0], 0.3), vec![Out::Release, Out::Leave]);
}
