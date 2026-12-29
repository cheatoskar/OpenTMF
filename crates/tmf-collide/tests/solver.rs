//! The solver alone: cars of about the Stadium car's size, 10 ms ticks.

use tmf_collide::Tuning;
use tmf_collide::solver::{Block, Car, Shape, apart, solve, solve_with_blocks};
use tmf_scene::{CarBody, CarMotion, Ellipsoid};

const DT: f32 = 0.01;
const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// Length of the test car: the body ellipsoid.
const LENGTH: f32 = 4.0;
const WIDTH: f32 = 2.4;
const MASS: f32 = 800.0;
const INVERSE_INERTIA: [f32; 3] = [0.0009, 0.0008, 0.003];

fn shape() -> Shape {
    let wheel = |x: f32, z: f32| Ellipsoid { center: [x, 0.35, z], radii: [0.35; 3], rotation: IDENTITY };
    let mut parts: Vec<Ellipsoid> = [(-0.85, 1.4), (0.85, 1.4), (0.85, -1.3), (-0.85, -1.3)].map(|(x, z)| wheel(x, z)).into();
    parts.push(Ellipsoid { center: [0.0, 0.6, 0.0], radii: [0.8, 0.4, LENGTH / 2.0], rotation: IDENTITY });
    Shape::new(parts, CarBody { mass: MASS, inverse_inertia: INVERSE_INERTIA, center_of_mass: [0.0, 0.4, 0.1], max_angular_speed: 100.0 })
}

fn at(position: [f32; 3], velocity: [f32; 3]) -> CarMotion {
    CarMotion { position, rotation: IDENTITY, velocity, angular_velocity: [0.0; 3] }
}

/// Turned by `t` = tan(half angle) about the up axis.
fn yawed(mut m: CarMotion, t: f32) -> CarMotion {
    let c = 1.0 / (1.0 + t * t).sqrt();
    m.rotation = [0.0, t * c, 0.0, c];
    m
}

fn all_pairs(n: usize) -> Vec<(usize, usize)> {
    (0..n).flat_map(|b| (0..b).map(move |a| (a, b))).collect()
}

fn hit(shape: &Shape, motions: &[CarMotion], t: &Tuning) -> Vec<CarMotion> {
    let cars: Vec<Car> = motions.iter().map(|m| Car { shape, motion: *m, grounded: true }).collect();
    solve(&cars, &all_pairs(cars.len()), DT, t)
}

/// Moves every car on by a tick. The wheels hold it level: only the turn about the up axis stays. The position is that
/// of the car origin, close enough for these tests.
fn drive(motions: &mut [CarMotion]) {
    for m in motions {
        m.angular_velocity = [0.0, m.angular_velocity[1], 0.0];
        m.position = std::array::from_fn(|i| m.position[i] + m.velocity[i] * DT);
        let ([x, y, z, w], [a, b, c]) = (m.rotation, m.angular_velocity.map(|s| s * DT * 0.5));
        let q = [x + a * w + b * z - c * y, y - a * z + b * w + c * x, z + a * y - b * x + c * w, w - a * x - b * y - c * z];
        let l = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        m.rotation = q.map(|v| v / l);
    }
}

fn momentum(m: &[CarMotion]) -> [f32; 3] {
    std::array::from_fn(|i| m.iter().map(|c| c.velocity[i]).sum())
}

/// Per kilogram, twice; the spin about the up axis with the inertia the tuning leaves the car.
fn energy(m: &[CarMotion], t: &Tuning) -> f32 {
    let spin = 1.0 / (MASS * INVERSE_INERTIA[1] * t.spin_yaw as f32);
    m.iter().map(|c| c.velocity.iter().map(|v| v * v).sum::<f32>() + c.angular_velocity[1].powi(2) * spin).sum()
}

fn close(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < eps)
}

#[test]
fn momentum_is_kept_and_energy_never_grows() {
    let (s, t) = (shape(), Tuning::default());
    for (offset, turn) in [(0.0, 0.0), (0.5, 0.1), (-0.9, 0.4), (1.2, -0.3), (0.2, 1.0)] {
        let mut m = [at([offset, 0.0, -LENGTH - 0.3], [1.0, 0.0, 60.0]), yawed(at([0.0; 3], [-2.0, 0.0, 10.0]), turn)];
        let (before, start) = (momentum(&m), energy(&m, &t));
        let mut touched = false;
        for _ in 0..30 {
            let was = energy(&m, &t);
            let next = hit(&s, &m, &t);
            touched |= next[1].velocity != m[1].velocity;
            assert!(close(momentum(&next), before, 1e-2), "offset {offset}: {:?} -> {:?}", before, momentum(&next));
            assert!(energy(&next, &t) <= was * 1.001, "offset {offset}: {was} -> {}", energy(&next, &t));
            m.copy_from_slice(&next);
            drive(&mut m);
        }
        assert!(touched, "offset {offset}: no contact");
        assert!(energy(&m, &t) < start);
        assert!(m[1].velocity[2] > 12.0, "offset {offset}: the push is felt, {:?}", m[1].velocity);
    }
}

#[test]
fn the_order_of_the_players_changes_no_bit() {
    let (s, t) = (shape(), Tuning::default());
    let m = [
        yawed(at([0.3, 0.02, -3.9], [2.0, 0.0, 70.0]), 0.05),
        at([0.0, 0.0, 0.0], [0.0, 0.0, 40.0]),
        yawed(at([1.7, 0.0, 0.4], [-9.0, 0.1, 41.0]), -0.2),
        at([-1.65, 0.0, 0.2], [7.0, 0.0, 39.0]),
    ];
    let straight = hit(&s, &m, &t);
    assert!(straight.iter().zip(&m).all(|(a, b)| a != b), "every car is hit: {straight:?}");
    for order in [[3, 2, 1, 0], [1, 0, 3, 2], [2, 3, 0, 1], [1, 2, 3, 0]] {
        let mixed = hit(&s, &order.map(|i| m[i]), &t);
        for (k, i) in order.into_iter().enumerate() {
            assert_eq!(mixed[k], straight[i], "order {order:?}, car {i}");
        }
    }
}

#[test]
fn a_mirrored_hit_gives_mirrored_motions() {
    let (s, t) = (shape(), Tuning::default());
    // Side by side, sliding into each other.
    let out = hit(&s, &[at([-1.2, 0.0, 0.0], [5.0, 0.0, 50.0]), at([1.2, 0.0, 0.0], [-5.0, 0.0, 50.0])], &t);
    assert!(out[0].velocity[0] < 0.0, "bounced apart: {out:?}");
    assert!((out[0].velocity[0] + out[1].velocity[0]).abs() < 1e-3 && (out[0].velocity[2] - out[1].velocity[2]).abs() < 1e-3, "{out:?}");
    assert!((out[0].angular_velocity[1] + out[1].angular_velocity[1]).abs() < 1e-3, "{out:?}");
}

#[test]
fn two_noses_that_meet_side_by_side_turn_alike() {
    let (s, t) = (shape(), Tuning::default());
    for (offset, speed) in [(0.8, 28.0), (0.8, 83.0), (0.4, 139.0), (1.3, 50.0)] {
        for gap in [0.0, 0.1, 0.27, 0.6] {
            let mut m = [
                at([offset, 0.0, 0.0], [0.0, 0.0, speed]),
                CarMotion { rotation: [0.0, 1.0, 0.0, 0.0], ..at([0.0, 0.0, LENGTH + gap], [0.0, 0.0, -speed]) },
            ];
            for _ in 0..20 {
                let next = hit(&s, &m, &t);
                m.copy_from_slice(&next);
                drive(&mut m);
            }
            let turn = m.map(|c| c.angular_velocity[1]);
            assert!(turn[0].abs() > 0.1 && (turn[0] - turn[1]).abs() < 0.02 * turn[0].abs(), "{offset} m beside, {speed} m/s, gap {gap}: {turn:?}");
        }
    }
}

#[test]
fn cars_leaning_on_each_other_stay_quiet() {
    let (s, t) = (shape(), Tuning::default());
    let mut m = [at([-WIDTH / 2.0 - 0.05, 0.0, 0.0], [0.0; 3]), at([WIDTH / 2.0 + 0.05, 0.0, 0.0], [0.0; 3])];
    for tick in 0..600 {
        // Both steer into each other the whole time.
        m[0].velocity[0] += 8.0 * DT;
        m[1].velocity[0] -= 8.0 * DT;
        let next = hit(&s, &m, &t);
        m.copy_from_slice(&next);
        drive(&mut m);
        if tick > 100 {
            assert!(m[1].position[0] - m[0].position[0] > WIDTH - 0.1, "tick {tick}: sinking in, {m:?}");
            assert!(m[0].velocity[0].abs() < 0.3, "tick {tick}: jitter {:?}", m[0].velocity);
        }
    }
    assert!((m[0].position[0] + m[1].position[0]).abs() < 1e-2, "{m:?}");
}

#[test]
fn overlapping_cars_come_apart_slowly_and_without_speed() {
    let (s, t) = (shape(), Tuning::default());
    let mut m = [at([-0.8, 0.0, 0.0], [0.0; 3]), at([0.8, 0.0, 0.0], [0.0; 3])];
    for _ in 0..200 {
        let next = hit(&s, &m, &t);
        for (a, b) in next.iter().zip(&m) {
            let way = (0..3).map(|i| (a.position[i] - b.position[i]).powi(2)).sum::<f32>().sqrt();
            assert!(f64::from(way) <= t.max_separation + 1e-5, "{way} m in one tick");
            assert_eq!(a.position[1], b.position[1], "along the road only");
            assert_eq!(a.velocity, [0.0; 3]);
        }
        m.copy_from_slice(&next);
    }
    let cars = m.map(|motion| Car { shape: &s, motion, grounded: true });
    assert!(apart(&cars[0], &cars[1], -2.0 * t.slop), "{m:?}");
}

#[test]
fn a_fast_hit_never_goes_through() {
    let (s, t) = (shape(), Tuning::default());
    // Up to the speed limit of the game against each other: 5.6 m per tick, more than a car length.
    for (va, vb) in [(100.0f32, 0.0f32), (150.0, -150.0), (277.7, 0.0), (277.7, -277.7)] {
        for k in 0..24 {
            let gap = 0.25 * k as f32;
            let mut m = [at([0.05, 0.0, -LENGTH - gap], [0.0, 0.0, va]), at([0.0; 3], [0.0, 0.0, vb])];
            for tick in 0..60 {
                let next = hit(&s, &m, &t);
                m.copy_from_slice(&next);
                drive(&mut m);
                assert!(m[0].position[2] < m[1].position[2], "{va} against {vb}, gap {gap}, tick {tick}: {m:?}");
            }
            assert!(m[0].velocity[2] <= m[1].velocity[2] + 0.5, "{va} against {vb}, gap {gap}: {m:?}");
            assert!((m[0].velocity[2] + m[1].velocity[2] - va - vb).abs() < 0.05, "{m:?}");
        }
    }
}

#[test]
fn a_car_that_touches_nothing_keeps_every_bit() {
    let (s, t) = (shape(), Tuning::default());
    // Passing at full speed with half a metre between them.
    let m = [
        CarMotion { rotation: [0.1, 0.2, 0.3, 0.9], angular_velocity: [0.1, 1.0, 0.0], ..at([-1.7, 0.0, -3.0], [0.0, 0.0, 277.7]) },
        at([1.7, 0.0, 0.0], [0.0, 0.0, -277.7]),
    ];
    assert_eq!(hit(&s, &m, &t), m);
    let deep = [at([0.0; 3], [9.0, 0.0, 0.0]), at([0.5, 0.0, 0.0], [0.0; 3])];
    let cars = deep.map(|motion| Car { shape: &s, motion, grounded: true });
    assert_eq!(solve(&cars, &[], DT, &t), deep, "a pair that may not touch");
}

#[test]
fn cars_on_their_wheels_are_not_lifted_and_an_airborne_one_is() {
    let (s, t) = (shape(), Tuning::default());
    let m = [at([0.0, 0.25, -3.9], [0.0, 0.0, 50.0]), at([0.0; 3], [0.0; 3])];
    let out = hit(&s, &m, &t);
    assert!(out[1].velocity[2] > 5.0, "{out:?}");
    assert!(out.iter().all(|c| c.velocity[1].abs() < 1e-3), "{out:?}");

    let above = [at([0.0, 0.85, 0.0], [0.0, -10.0, 0.0]), at([0.0; 3], [0.0; 3])];
    let cars = [Car { shape: &s, motion: above[0], grounded: false }, Car { shape: &s, motion: above[1], grounded: true }];
    let out = solve(&cars, &[(0, 1)], DT, &t);
    assert!(out[0].velocity[1] > -6.0, "caught: {out:?}");
    assert!(out[1].position[1] >= 0.0, "never shifted into the road: {out:?}");
}

#[test]
fn tuning_is_read_from_a_list() {
    let t = Tuning::default().with("restitution=0.5, spin_yaw = 0").unwrap();
    assert_eq!((t.restitution, t.spin_yaw, t.friction), (0.5, 0.0, Tuning::default().friction));
    assert!(Tuning::default().with("bounce=1").is_err());
    assert!(Tuning::default().with("friction=-1").is_err());
}

/// Across the way of a car along +Z, front face at z = 100.
const GATE: Block = Block { center: [0.0, 1.0, 100.5], forward: [0.0, 0.0, 1.0], up: [0.0, 1.0, 0.0], half: [8.0, 2.0, 0.5] };

fn hit_gate(shape: &Shape, motions: &[CarMotion], gate: &Block, grounded: bool) -> Vec<CarMotion> {
    let cars: Vec<Car> = motions.iter().map(|m| Car { shape, motion: *m, grounded }).collect();
    let walls: Vec<_> = (0..cars.len()).map(|k| (k, 0)).collect();
    solve_with_blocks(&cars, &all_pairs(cars.len()), &[*gate], &walls, DT, &Tuning::default())
}

#[test]
fn no_speed_carries_a_car_through_a_block() {
    let s = shape();
    // Wide enough that a car sliding along it does not get past its end.
    let gate = Block { half: [60.0, 2.0, 0.5], ..GATE };
    for speed in [1.0f32, 20.0, 60.0, 111.0, 277.8] {
        for (turn, side) in [(0.0, 0.0), (0.3, 5.0), (-1.0, 0.0), (0.0, 7.5)] {
            for offset in [0.0, 0.13, 0.31] {
                let mut m = [yawed(at([side, 0.0, 90.0 - speed * 0.1 + offset], [0.0, 0.0, speed]), turn)];
                let mut met = false;
                for tick in 0..1500 {
                    // The engine keeps pushing.
                    m[0].velocity[2] += 30.0 * DT;
                    let next = hit_gate(&s, &m, &gate, true);
                    met |= next[0] != m[0];
                    m.copy_from_slice(&next);
                    drive(&mut m);
                    assert!(m[0].position[2] < 99.6, "{speed} m/s, turn {turn}, side {side}, tick {tick}: {:?}", m[0]);
                }
                assert!(met && m[0].position[2] > 95.0, "{speed} m/s: it reaches the block, {:?}", m[0]);
            }
        }
    }
}

#[test]
fn a_car_beside_over_or_behind_a_block_is_left_alone() {
    let s = shape();
    for m in [at([10.0, 0.0, 99.0], [0.0, 0.0, 80.0]), at([0.0, 3.2, 99.0], [0.0, 0.0, 80.0]), at([0.0, 0.0, 103.2], [0.0, 0.0, 80.0]), at([0.0, 0.0, 97.0], [0.0, 0.0, -80.0])] {
        assert_eq!(hit_gate(&s, &[m], &GATE, true), [m]);
    }
}

#[test]
fn a_block_neither_lifts_nor_turns_a_car_that_hits_it_straight() {
    let out = hit_gate(&shape(), &[at([0.0, 0.0, 97.99], [0.0, 0.0, 50.0])], &GATE, true)[0];
    assert!(out.velocity[1].abs() < 1e-3 && out.velocity[0].abs() < 1e-3 && out.angular_velocity[1].abs() < 1e-3, "{out:?}");
    assert!((-6.0..=0.1).contains(&out.velocity[2]), "a dull stop: {out:?}");
}

#[test]
fn an_airborne_car_lands_on_top_of_a_block() {
    let mut m = [at([0.0, 4.0, 100.5], [0.0, -5.0, 0.0])];
    for _ in 0..200 {
        m[0].velocity[1] -= 9.81 * DT;
        let next = hit_gate(&shape(), &m, &GATE, false);
        m.copy_from_slice(&next);
        drive(&mut m);
        assert!(m[0].position[1] > 2.7, "{m:?}");
    }
}

#[test]
fn a_car_pressed_against_a_block_by_another_stays_in_front_of_it() {
    let s = shape();
    let mut m = [at([0.2, 0.0, 97.9], [0.0; 3]), at([0.0, 0.0, 80.0], [0.0, 0.0, 90.0])];
    for tick in 0..600 {
        m[1].velocity[2] += 30.0 * DT;
        let next = hit_gate(&s, &m, &GATE, true);
        let swapped = hit_gate(&s, &[m[1], m[0]], &GATE, true);
        assert_eq!([next[0], next[1]], [swapped[1], swapped[0]], "tick {tick}: the order of the players");
        m.copy_from_slice(&next);
        drive(&mut m);
        assert!(m[0].position[2] < 99.6, "tick {tick}: {m:?}");
    }
}
