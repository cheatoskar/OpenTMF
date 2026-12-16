//! Pure mixing rules: no I/O, no audio device, unit-testable.

use crate::desc::Component;

/// Trapezoid gain: 0 below `f[0]`, ramps to 1 at `f[1]`, holds until `f[2]`, ramps to 0 at `f[3]`.
/// Required ascending order; `f[0] == f[1]` gives a step (full gain right at `f[0]`).
pub fn trapezoid(f: [f32; 4], x: f32) -> f32 {
    if x < f[0] || x >= f[3] && f[3] > f[2] {
        return 0.0;
    }
    if x < f[1] {
        return (x - f[0]) / (f[1] - f[0]);
    }
    if x <= f[2] {
        return 1.0;
    }
    if f[3] > f[2] {
        (f[3] - x) / (f[3] - f[2])
    } else {
        1.0
    }
}

pub fn lerp_clamped(values: [f32; 2], range: [f32; 2], x: f32) -> f32 {
    let span = range[1] - range[0];
    let t = if span.abs() < 1e-6 {
        0.0
    } else {
        ((x - range[0]) / span).clamp(0.0, 1.0)
    };
    values[0] + (values[1] - values[0]) * t
}

pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Gain and playback-rate factor of one engine component at the signed `rpm` with throttle `load` in 0..1.
/// The Rev and Rev2 layers have fade and pitch ranges on negative rpm (Stadium: -335..-17000) and only sound
/// while the engine runs at negative rpm, which is the reverse gear (`Inputs::rpm`). The simulation's engine
/// input is clamped to >= 0 (`ClampEngineInput`, FV source), so lifting the throttle never reaches them.
pub fn engine_component(c: &Component, rpm: f32, load: f32) -> (f32, f32) {
    let weight = if c.fade[0] == 0.0 && c.fade[1] == 0.0 { 1.0 } else { 0.35 + 0.65 * load };
    // Negative ranges run downwards (-335 fades in, -600 full, -17000 out): mirror them onto the rising trapezoid.
    let shape = if c.fade[3] < c.fade[0] {
        trapezoid(c.fade.map(|v| -v), -rpm)
    } else {
        trapezoid(c.fade, rpm)
    };
    (shape * c.volume * weight, lerp_clamped(c.pitch, c.pitch_range, rpm))
}

/// Tyre rolling loop: speed in km/h; slots with tiny fade ranges (water) use speed / 100.
pub fn texture_component(c: &Component, speed_kmh: f32, contact: f32) -> (f32, f32) {
    let x = if c.fade[3] <= 10.0 {
        speed_kmh / 100.0
    } else {
        speed_kmh
    };
    (
        trapezoid(c.fade, x) * c.volume * contact,
        lerp_clamped(c.pitch, c.pitch_range, x),
    )
}

/// Skid loop: the fade-out tail is ignored so hard drifts stay loud.
pub fn skid_component(c: &Component, slip: f32, contact: f32) -> f32 {
    let f = [c.fade[0], c.fade[1], f32::MAX, f32::MAX];
    trapezoid(f, slip) * c.volume * contact
}

/// Slip ratio (requested / maximum static side force) range over which a sliding wheel fades in: just
/// past the grip limit it is nearly silent, from the upper edge on it squeals fully.
pub const SKID_ONSET: [f32; 2] = [1.0, 1.6];
const SKID_ATTACK_S: f32 = 0.04;
const SKID_RELEASE_S: f32 = 0.15;

/// Sideways speed (m/s) that corresponds to 1.0 on the axis of the description's skid fade. The data
/// does not say what the axis is; 10 m/s puts the fade-in (0.3..0.9) at 3..9 m/s.
pub const SKID_SPEED_UNIT: f32 = 10.0;

/// Loudness of one wheel's skid from the sideways speed of its contact patch in m/s: the description's
/// fade-in (`fade[0]..fade[1]`); the fade-out tail is ignored like in `skid_component`.
pub fn skid_loudness(fade: [f32; 4], speed: f32) -> f32 {
    trapezoid([fade[0], fade[1], f32::MAX, f32::MAX], speed / SKID_SPEED_UNIT)
}

/// Per-wheel skid envelope. The ratio gates it (soft onset, so a wheel that only brushes the grip limit
/// stays quiet and short flag flicker does not chirp), the sideways speed sets the loudness.
#[derive(Clone, Copy, Debug, Default)]
pub struct WheelSkid {
    env: f32,
}

impl WheelSkid {
    /// `dt` seconds since the last call; returns the wheel's skid level 0..1.
    pub fn step(&mut self, dt: f32, touching: bool, ratio: f32, speed: f32, fade: [f32; 4]) -> f32 {
        let target = if touching { smoothstep(SKID_ONSET[0], SKID_ONSET[1], ratio) } else { 0.0 };
        let tau = if target > self.env { SKID_ATTACK_S } else { SKID_RELEASE_S };
        self.env += (target - self.env) * (1.0 - (-dt / tau).exp());
        self.env * skid_loudness(fade, speed)
    }

    pub fn reset(&mut self) {
        self.env = 0.0;
    }
}

/// Sideways speed in m/s along the car's `right` axis. Vertical motion (jumps, landings) is not slip.
pub fn lateral_speed(velocity: [f32; 3], right: [f32; 3]) -> f32 {
    (velocity[0] * right[0] + velocity[1] * right[1] + velocity[2] * right[2]).abs()
}

/// Surface material id (`EPlugSurfaceMaterialId`) to the sound slot that is actually populated.
/// The slots of the wheel description are indexed by the same id; a car without an own slot for the
/// material falls back to the closest populated one (Stadium cars have no DirtRoad, Rally has no Dirt).
pub fn surface_slot(id: u8, available: impl Fn(usize) -> bool) -> usize {
    let order: &[usize] = match id {
        0 => &[0, 16],
        1 => &[1, 0, 16],
        2 => &[2],
        3 => &[3, 21, 16, 0],
        4 => &[4, 22],
        22 => &[22, 4],
        5 => &[5],
        6 => &[6, 8, 17, 5, 2],
        8 => &[8, 17, 6, 5, 2],
        17 => &[17, 8, 6, 5, 2],
        13 => &[13],
        14 => &[14],
        16 => &[16, 0],
        18 => &[18, 16, 0],
        19 => &[19, 1, 16, 0],
        20 => &[20, 2],
        21 => &[21, 3, 2, 16],
        _ => &[16, 0],
    };
    order
        .iter()
        .copied()
        .find(|&s| available(s))
        .unwrap_or(16)
}

/// Skid loop slot for a wheel on surface `id`. Dirt (6, 8, 17) takes the mud scrape as the Rally descriptions do
/// (DirtRoad and WetDirtRoad skid with `SkidMud`); the sand skid is only for sand, so a Stadium-type car that has
/// no dirt skid of its own does not squeal with the narrow sand hiss on dirt.
pub fn skid_slot(id: u8, available: impl Fn(usize) -> bool) -> usize {
    match id {
        6 | 8 | 17 => {
            let order: &[usize] = match id {
                6 => &[6, 8, 17, 2, 16],
                8 => &[8, 17, 6, 2, 16],
                _ => &[17, 8, 6, 2, 16],
            };
            order.iter().copied().find(|&s| available(s)).unwrap_or(16)
        }
        _ => surface_slot(id, available),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comp(fade: [f32; 4], pitch: [f32; 2], range: [f32; 2], volume: f32) -> Component {
        Component {
            sample: None,
            flags: 0,
            volume,
            fade,
            pitch,
            pitch_range: range,
        }
    }

    #[test]
    fn wheel_skid_gates_on_ratio_and_scales_with_speed() {
        let fade = [0.3, 0.9, 2.0, 3.0];
        let run = |ratio: f32, speed: f32| {
            let mut w = WheelSkid::default();
            (0..100).map(|_| w.step(0.01, true, ratio, speed, fade)).last().unwrap()
        };
        assert_eq!(run(0.8, 30.0), 0.0);
        assert!(run(1.1, 30.0) < 0.1);
        assert!((run(1.6, 30.0) - 1.0).abs() < 1e-4);
        assert!((run(50.0, 30.0) - 1.0).abs() < 1e-4);
        assert_eq!(run(5.0, 2.0), 0.0);
        assert!((run(5.0, 6.0) - 0.5).abs() < 1e-3);
        // Onset takes a few ticks, release longer than attack, no contact releases.
        let mut w = WheelSkid::default();
        let first = w.step(0.01, true, 5.0, 30.0, fade);
        assert!(first > 0.0 && first < 0.5);
        for _ in 0..50 {
            w.step(0.01, true, 5.0, 30.0, fade);
        }
        let after = w.step(0.01, false, 5.0, 30.0, fade);
        assert!(after > 0.8 && after < 1.0);
    }

    #[test]
    fn trapezoid_form() {
        let f = [100.0, 200.0, 300.0, 500.0];
        assert_eq!(trapezoid(f, 50.0), 0.0);
        assert_eq!(trapezoid(f, 150.0), 0.5);
        assert_eq!(trapezoid(f, 250.0), 1.0);
        assert_eq!(trapezoid(f, 400.0), 0.5);
        assert_eq!(trapezoid(f, 600.0), 0.0);
    }

    #[test]
    fn trapezoid_step_at_zero() {
        let idle = [0.0, 0.0, 813.0, 3020.0];
        assert_eq!(trapezoid(idle, 0.0), 1.0);
        assert_eq!(trapezoid(idle, 813.0), 1.0);
        assert!(trapezoid(idle, 2000.0) < 1.0 && trapezoid(idle, 2000.0) > 0.0);
        assert_eq!(trapezoid(idle, 3020.0), 0.0);
    }

    #[test]
    fn trapezoid_without_fade_out_holds() {
        let f = [0.3, 0.9, f32::MAX, f32::MAX];
        assert_eq!(trapezoid(f, 100.0), 1.0);
    }

    #[test]
    fn pitch_interpolates_and_clamps() {
        assert_eq!(lerp_clamped([0.5, 1.5], [0.0, 1000.0], 500.0), 1.0);
        assert_eq!(lerp_clamped([0.5, 1.5], [0.0, 1000.0], -5.0), 0.5);
        assert_eq!(lerp_clamped([0.5, 1.5], [0.0, 1000.0], 9e9), 1.5);
        assert_eq!(lerp_clamped([2.0, 2.0], [3.0, 3.0], 1.0), 2.0);
    }

    #[test]
    fn engine_layers_crossfade_with_rpm() {
        let low = comp([300.0, 1500.0, 5000.0, 12000.0], [1.0, 1.3], [400.0, 8000.0], 0.9);
        let fast = comp([5000.0, 8000.0, 13000.0, 18000.0], [0.8, 1.5], [7000.0, 11000.0], 1.0);
        let (g_low_a, _) = engine_component(&low, 3000.0, 1.0);
        let (g_fast_a, _) = engine_component(&fast, 3000.0, 1.0);
        let (g_low_b, _) = engine_component(&low, 9000.0, 1.0);
        let (g_fast_b, _) = engine_component(&fast, 9000.0, 1.0);
        assert!(g_low_a > g_fast_a);
        assert!(g_fast_b > g_low_b);
        assert_eq!(g_fast_a, 0.0);
    }

    #[test]
    fn throttle_weights_the_forward_layers() {
        let mid = comp([2000.0, 4000.0, 11000.0, 15000.0], [0.5, 2.1], [3500.0, 10000.0], 0.8);
        let (on_full, _) = engine_component(&mid, 6000.0, 1.0);
        let (on_off, _) = engine_component(&mid, 6000.0, 0.0);
        assert!(on_full > on_off && on_off > 0.0);
    }

    #[test]
    fn reverse_layers_sound_only_at_negative_rpm() {
        let rev = comp([-335.0, -600.0, -8000.0, -17000.0], [0.5, 2.0], [-1000.0, -9000.0], 0.7);
        for load in [0.0, 1.0] {
            assert_eq!(engine_component(&rev, 6000.0, load).0, 0.0, "lifting the throttle at 6000 rpm");
        }
        let (g, pitch) = engine_component(&rev, -5000.0, 1.0);
        assert!(g > 0.5, "gain {g}");
        assert!((pitch - 1.25).abs() < 1e-3, "pitch {pitch}");
    }

    #[test]
    fn idle_stays_audible_without_throttle() {
        let idle = comp([0.0, 0.0, 813.0, 3020.0], [0.5, 1.0], [0.0, 3000.0], 0.8);
        let (g, _) = engine_component(&idle, 500.0, 0.0);
        assert!((g - 0.8).abs() < 1e-6);
    }

    #[test]
    fn lateral_speed_is_zero_when_driving_straight() {
        assert!(lateral_speed([0.0, 0.0, 30.0], [1.0, 0.0, 0.0]) < 1e-5);
        let l = lateral_speed([5.0, 0.0, 30.0], [1.0, 0.0, 0.0]);
        assert!((l - 5.0).abs() < 1e-5);
    }

    #[test]
    fn falling_or_landing_is_not_slip() {
        assert!(lateral_speed([0.0, -20.0, 30.0], [1.0, 0.0, 0.0]) < 1e-5);
    }

    #[test]
    fn surface_slot_falls_back_to_populated_slot() {
        let have = |s: usize| matches!(s, 0 | 2 | 4 | 5 | 13 | 14 | 16);
        assert_eq!(surface_slot(2, have), 2);
        assert_eq!(surface_slot(6, have), 5);
        assert_eq!(surface_slot(200, have), 16);
    }

    #[test]
    fn dirt_skid_is_mud_not_sand_without_a_dirt_slot() {
        let stadium = |s: usize| matches!(s, 0 | 2 | 5 | 16);
        assert_eq!(skid_slot(6, stadium), 2);
        assert_eq!(skid_slot(5, stadium), 5);
        let rally = |s: usize| matches!(s, 0 | 1 | 2 | 5 | 8 | 16 | 17 | 18 | 19 | 20);
        assert_eq!(skid_slot(6, rally), 8);
        assert_eq!(skid_slot(17, rally), 17);
        assert_eq!(skid_slot(16, rally), 16);
    }

    #[test]
    fn dirt_uses_the_dirt_road_loop_where_the_car_has_one() {
        // Rally/Speed/Alpine wheel descriptions: DirtRoad (8) and WetDirtRoad (17) have their own loops.
        let rally = |s: usize| matches!(s, 0 | 2 | 3 | 4 | 5 | 8 | 13 | 14 | 16 | 17 | 18 | 20 | 21 | 22);
        for id in [6, 8, 17] {
            assert!(matches!(surface_slot(id, rally), 8 | 17), "{id}");
        }
        assert_eq!(surface_slot(8, rally), 8);
        assert_eq!(surface_slot(17, rally), 17);
        assert_eq!(surface_slot(2, rally), 2);
        assert_eq!(surface_slot(16, rally), 16);
        assert_eq!(surface_slot(21, rally), 21);
    }
}
