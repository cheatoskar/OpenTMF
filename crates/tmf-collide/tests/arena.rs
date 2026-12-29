use std::time::{Duration, Instant};

use tmf_collide::Tuning;
use tmf_collide::arena::{Arena, Entry};
use tmf_collide::clock::Raster;
use tmf_collide::solver::Shape;
use tmf_scene::{CarBody, CarMotion, Ellipsoid};

fn arena(wait: Duration) -> Arena {
    let body = CarBody { mass: 800.0, inverse_inertia: [0.001; 3], center_of_mass: [0.0; 3], max_angular_speed: 0.0 };
    let ball = Ellipsoid { center: [0.0; 3], radii: [1.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] };
    Arena::with_wait(vec![Shape::new(vec![ball], body); 2], Default::default(), Tuning::default(), wait)
}

fn car(x: f32) -> Entry {
    let motion = CarMotion { position: [x, 0.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
    Entry { motion, grounded: true, solid: 0, moving: Vec::new() }
}

#[test]
fn a_missing_player_holds_a_tick_up_once() {
    let a = arena(Duration::from_millis(50));
    a.meet(0, 1, car(0.0));
    a.meet(1, 1, car(9.0));
    let t = Instant::now();
    assert_eq!(a.meet(0, 2, car(0.0)), Some(car(0.0).motion));
    assert!(t.elapsed() >= Duration::from_millis(50), "waited for the player of the tick before");
    // Not waited for again: 200 ticks would take 10 s.
    let t = Instant::now();
    for tick in 3..203 {
        a.meet(0, tick, car(0.0));
    }
    assert!(t.elapsed() < Duration::from_secs(5));
    // The late player passes the solved ticks and is back in the race.
    assert_eq!(a.meet(1, 2, car(9.0)), None);
}

#[test]
fn threads_started_at_any_moment_tick_together() {
    let epoch = Instant::now();
    let r = Raster::new(epoch);
    let us = Duration::from_micros;
    for (at, start) in [(0, 0), (9_999, 0), (10_000, 10_000), (1_234_567, 1_230_000)] {
        assert_eq!(r.start(epoch + us(at)), epoch + us(start));
    }
    assert_eq!(r.number(epoch + us(1_240_000)), 124);
    assert_eq!(r.number(epoch + us(1_239_999)), 124);
    assert_eq!(r.number(epoch + us(1_240_800)), 124);
}
