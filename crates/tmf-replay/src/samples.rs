//! Codec for TMNF ghost samples (CSceneVehicleCar, state version 9, 61 bytes).
//!
//! Bytes 0..26 are the generic moving-object state, 26..61 the car state the game calls
//! `SVehicleSimpleState_ReplayAfter170806` (layout from its save/restore routines, values checked
//! against ForeverValidator on C15-Speed, `examples/state_probe.rs`). `q16(v, lo, hi)` / `q8` store
//! `floor((v - lo) / (hi - lo) * 65535)` / `* 255`, clamped.
//! ```text
//!  0  f32 x3  position
//! 12  u16     rotation angle a = v / 65535 * pi        (quaternion w = cos a)
//! 14  i16     axis heading  h = v / 32767 * pi
//! 16  i16     axis pitch    p = v / 32767 * pi/2       (axis = (cos p cos h, cos p sin h, sin p))
//! 18  i16     speed = exp(v / 1000), -32768 = 0
//! 20  i8      velocity heading (v / 127 * pi), 21: i8 velocity pitch (v / 127 * pi/2)
//! 22  i16 i8 i8  angular velocity, encoded like the linear velocity (rad/s)
//! 26  q16     forward speed (m/s, -1000..10000)
//! 28  q16     sideways speed (m/s, -1000..1000)
//! 30  q16     engine rpm (0..30000)
//! 32  q16 x4  wheel rotation per wheel (rad, 0..256*2pi, i.e. turns * 256 mod 65536)
//! 40  q8      steering input (-1..1), 41: gas (0..1), 42: brake (0..1)
//! 43  u8 x2   event flags collected since the previous sample (impacts); 0 = none
//! 45  q8 x2   feedback springs, longitudinal then lateral (-1..1, 127 at rest)
//! 47  q8      turbo effect ramp (0..1, grows during a turbo)
//! 48  q8      front wheel steer angle (rad, -pi..pi; rear wheels are 0)
//! 49  per wheel: q8 suspension (m, -2..2), u8 ground surface id (0 = none)
//! 57  u8      bits 0-2, 3-4, 5-6: car state values (2, 1, 1 at the start); bit 7 turbo active
//! 58  bit 6/7: wheel 0 flag / ground contact; 59: bits 0-5 the same for wheels 1..3, bit 6 car flag, bit 7 burnout
//! 60  q8      car state value (0..1), unknown; no slip: it also moves on a straight and in the air
//! ```
//! Sample `i` is the state at race time `100 * i - 10` ms (sample 0: start state, written as
//! [`VehicleBytes::default`]).

use std::f32::consts::{FRAC_PI_2, PI};

use crate::gbx::{Result, err};
use crate::ghost::GhostTick;

pub const SAMPLE_SIZE: usize = 61;
/// Bytes 22..61 of a sample.
pub const VEHICLE_SIZE: usize = 39;
const VEHICLE_OFFSET: usize = SAMPLE_SIZE - VEHICLE_SIZE;
/// Full range of the stored wheel rotation: 256 turns.
const WHEEL_ROTATION_RANGE: f32 = 1608.4955;

/// Vehicle state bytes of a sample (offset 22..61, see the module docs), kept raw so that game
/// samples survive a read/write round trip unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleBytes(pub [u8; VEHICLE_SIZE]);

/// What the game writes for a car at rest before the start (sample 0 of every game ghost).
const VEHICLE_AT_START: [u8; VEHICLE_SIZE] = [
    0, 128, 0, 0, 69, 23, 255, 127, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 127, 0, 0, 0, 0, 127, 127, 0, 127, 127, 0, 127, 0,
    127, 0, 127, 0, 40, 0, 0, 0,
];

impl Default for VehicleBytes {
    fn default() -> Self {
        VehicleBytes(VEHICLE_AT_START)
    }
}

/// Car state of one tick in physical units, for [`VehicleBytes::encode`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleInputs {
    pub angular_velocity: [f32; 3],
    /// Along the car's forward axis (local +Z), m/s.
    pub forward_speed: f32,
    /// Along the car's local X axis, m/s.
    pub side_speed: f32,
    pub rpm: f32,
    /// Cumulative wheel revolutions since the start.
    pub wheel_turns: [f64; 4],
    /// Steering input -1..1 (as FV's `steering`), gas and brake 0..1.
    pub steer: f32,
    pub gas: f32,
    pub brake: f32,
    /// Front wheel steer angle in radians (as `tmf_scene::WheelState::steer`).
    pub wheel_steer: f32,
    /// Suspension value per wheel in metres (0 on the ground at rest; about 0.2 in the air).
    pub suspension: [f32; 4],
    /// Ground surface id per wheel (as FV's `wheel_surface`); ignored without contact.
    pub surface: [u16; 4],
    pub contact: [bool; 4],
    pub sliding: [bool; 4],
    pub burnout: bool,
    pub turbo: bool,
}

fn q16(v: f32, lo: f32, hi: f32) -> u16 {
    ((v - lo) / (hi - lo) * 65535.0).clamp(0.0, 65535.0) as u16
}

fn q8(v: f32, lo: f32, hi: f32) -> u8 {
    ((v - lo) / (hi - lo) * 255.0).clamp(0.0, 255.0) as u8
}

fn dq16(q: u16, lo: f32, hi: f32) -> f32 {
    f32::from(q) / 65535.0 * (hi - lo) + lo
}

fn dq8(q: u8, lo: f32, hi: f32) -> f32 {
    f32::from(q) / 255.0 * (hi - lo) + lo
}

impl VehicleBytes {
    /// Bytes the simulation cannot provide (event flags, the feedback springs, turbo ramp,
    /// the car state bits, the last byte) keep their start values.
    pub fn encode(v: &VehicleInputs) -> VehicleBytes {
        let mut b = VEHICLE_AT_START;
        b[0..4].copy_from_slice(&encode_vector(v.angular_velocity));
        b[4..6].copy_from_slice(&q16(v.forward_speed, -1000.0, 10000.0).to_le_bytes());
        b[6..8].copy_from_slice(&q16(v.side_speed, -1000.0, 1000.0).to_le_bytes());
        b[8..10].copy_from_slice(&q16(v.rpm, 0.0, 30000.0).to_le_bytes());
        for (k, turns) in v.wheel_turns.iter().enumerate() {
            let q = (turns.rem_euclid(256.0) / 256.0 * 65535.0) as u16;
            b[10 + 2 * k..12 + 2 * k].copy_from_slice(&q.to_le_bytes());
        }
        b[18] = q8(v.steer, -1.0, 1.0);
        b[19] = q8(v.gas, 0.0, 1.0);
        b[20] = q8(v.brake, 0.0, 1.0);
        b[26] = q8(v.wheel_steer, -PI, PI);
        let mut flags = 0u16;
        for k in 0..4 {
            b[27 + 2 * k] = q8(v.suspension[k], -2.0, 2.0);
            b[28 + 2 * k] = if v.contact[k] { v.surface[k].min(255) as u8 } else { 0 };
            flags |= u16::from(v.sliding[k]) << (6 + 2 * k) | u16::from(v.contact[k]) << (7 + 2 * k);
        }
        b[35] = (b[35] & 0x7F) | if v.turbo { 0x80 } else { 0 };
        b[36] = flags as u8;
        b[37] = (flags >> 8) as u8 | u8::from(v.burnout) << 7;
        VehicleBytes(b)
    }

    pub fn angular_velocity(&self) -> [f32; 3] {
        decode_vector(&self.0[0..4])
    }
    pub fn forward_speed(&self) -> f32 {
        dq16(self.u16_at(4), -1000.0, 10000.0)
    }
    pub fn side_speed(&self) -> f32 {
        dq16(self.u16_at(6), -1000.0, 1000.0)
    }
    pub fn rpm(&self) -> f32 {
        dq16(self.u16_at(8), 0.0, 30000.0)
    }
    /// Wheel rotation in radians, `0..256 * 2pi` (wraps; unwrap between samples for playback).
    pub fn wheel_rotation(&self, wheel: usize) -> f32 {
        dq16(self.u16_at(10 + 2 * wheel), 0.0, WHEEL_ROTATION_RANGE)
    }
    pub fn steer(&self) -> f32 {
        dq8(self.0[18], -1.0, 1.0)
    }
    pub fn gas(&self) -> f32 {
        dq8(self.0[19], 0.0, 1.0)
    }
    pub fn brake(&self) -> f32 {
        dq8(self.0[20], 0.0, 1.0)
    }
    /// Steer angle of the front wheels in radians (the game restores the rear wheels to 0).
    pub fn wheel_steer(&self) -> f32 {
        dq8(self.0[26], -PI, PI)
    }
    pub fn suspension(&self, wheel: usize) -> f32 {
        dq8(self.0[27 + 2 * wheel], -2.0, 2.0)
    }
    pub fn surface(&self, wheel: usize) -> u8 {
        self.0[28 + 2 * wheel]
    }
    pub fn contact(&self, wheel: usize) -> bool {
        self.flags() >> (7 + 2 * wheel) & 1 != 0
    }
    pub fn sliding(&self, wheel: usize) -> bool {
        self.flags() >> (6 + 2 * wheel) & 1 != 0
    }
    pub fn burnout(&self) -> bool {
        self.flags() >> 15 != 0
    }
    /// Feedback springs of the car, longitudinal then lateral (-1..1, 0 at rest).
    pub fn springs(&self) -> [f32; 2] {
        [23, 24].map(|o| (f32::from(self.0[o]) + 0.5) / 255.0 * 2.0 - 1.0)
    }
    /// Elapsed share of the running turbo (0..1).
    pub fn turbo_progress(&self) -> f32 {
        dq8(self.0[25], 0.0, 1.0)
    }
    pub fn turbo(&self) -> bool {
        self.0[35] & 0x80 != 0
    }

    fn flags(&self) -> u16 {
        u16::from_le_bytes([self.0[36], self.0[37]])
    }
    fn u16_at(&self, o: usize) -> u16 {
        u16::from_le_bytes([self.0[o], self.0[o + 1]])
    }
}

/// `i16 ln(|v|) * 1000` (-32768 = zero), `i8` heading, `i8` pitch.
fn encode_vector(v: [f32; 3]) -> [u8; 4] {
    let len = v.iter().map(|c| c * c).sum::<f32>().sqrt();
    let mut out = [0u8; 4];
    let raw = if len <= 0.0 { i16::MIN } else { (len.ln() * 1000.0).clamp(-32767.0, 32767.0) as i16 };
    out[0..2].copy_from_slice(&raw.to_le_bytes());
    if len > 0.0 {
        let d = v.map(|c| c / len);
        out[2] = quant8(d[1].atan2(d[0]) / PI) as u8;
        out[3] = quant8(d[2].clamp(-1.0, 1.0).asin() / FRAC_PI_2) as u8;
    }
    out
}

fn decode_vector(b: &[u8]) -> [f32; 3] {
    let raw = i16::from_le_bytes([b[0], b[1]]);
    let len = if raw == i16::MIN { 0.0 } else { (f32::from(raw) / 1000.0).exp() };
    direction(f32::from(b[2] as i8) / 127.0 * PI, f32::from(b[3] as i8) / 127.0 * FRAC_PI_2).map(|c| c * len)
}

/// Recorded samples lag the period grid by one tick.
pub const SAMPLE_LAG_MS: u32 = 10;

pub fn decode(s: &[u8]) -> Result<GhostTick> {
    if s.len() < VEHICLE_OFFSET {
        return err("ghost sample too short");
    }
    let f = |o: usize| f32::from_le_bytes(s[o..o + 4].try_into().unwrap());
    let i16_at = |o: usize| f32::from(i16::from_le_bytes([s[o], s[o + 1]]));
    let angle = f32::from(u16::from_le_bytes([s[12], s[13]])) / 65535.0 * PI;
    let axis = direction(i16_at(14) / 32767.0 * PI, i16_at(16) / 32767.0 * FRAC_PI_2);
    let sa = angle.sin();
    let mut t = GhostTick::new(
        [f(0), f(4), f(8)],
        [axis[0] * sa, axis[1] * sa, axis[2] * sa, angle.cos()],
        decode_vector(&s[18..22]),
    );
    if s.len() >= SAMPLE_SIZE {
        t.vehicle.0.copy_from_slice(&s[VEHICLE_OFFSET..SAMPLE_SIZE]);
    }
    Ok(t)
}

/// Whether something put the car elsewhere between two samples while it drove on (a portal, in races with game modes): no
/// speed takes it there. After a respawn it stands still, and between those the game draws it on the way.
pub(crate) fn torn(a: &GhostTick, b: &GhostTick, period_ms: u32) -> bool {
    let s = period_ms as f32 / 1000.0;
    let length = |v: [f32; 3]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    let (va, vb) = (length(a.velocity), length(b.velocity));
    let way = length(std::array::from_fn(|i| b.position[i] - a.position[i]));
    va > 5.0 && vb > 5.0 && way > 5.0 + 2.0 * (va + vb) * s
}

pub fn encode(t: &GhostTick) -> [u8; SAMPLE_SIZE] {
    let mut out = [0u8; SAMPLE_SIZE];
    for (i, v) in t.position.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    let q = t.rotation();
    let angle = q[3].clamp(-1.0, 1.0).acos();
    let s = angle.sin();
    let (heading, pitch, angle) = if s.abs() < 1e-6 {
        (0.0, 0.0, 0.0)
    } else {
        let a = [q[0] / s, q[1] / s, q[2] / s];
        (a[1].atan2(a[0]), a[2].clamp(-1.0, 1.0).asin(), angle)
    };
    out[12..14].copy_from_slice(&((angle / PI * 65535.0).clamp(0.0, 65535.0) as u16).to_le_bytes());
    out[14..16].copy_from_slice(&quant16(heading / PI).to_le_bytes());
    out[16..18].copy_from_slice(&quant16(pitch / FRAC_PI_2).to_le_bytes());
    out[18..22].copy_from_slice(&encode_vector(t.velocity));
    out[VEHICLE_OFFSET..].copy_from_slice(&t.vehicle.0);
    out
}

fn direction(heading: f32, pitch: f32) -> [f32; 3] {
    [pitch.cos() * heading.cos(), pitch.cos() * heading.sin(), pitch.sin()]
}

fn quant16(unit: f32) -> i16 {
    (unit * 32767.0).clamp(-32767.0, 32767.0) as i16
}

fn quant8(unit: f32) -> i8 {
    (unit * 127.0).clamp(-127.0, 127.0) as i8
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    #[test]
    fn only_a_portal_tears_a_run() {
        let tick = |x: f32, v: f32| GhostTick::new([x, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [v, 0.0, 0.0]);
        let torn = |a, b| super::torn(&a, &b, 100);
        assert!(torn(tick(0.0, 50.0), tick(300.0, 50.0)));
        // Full speed, a crash into a wall, a respawn far back.
        assert!(!torn(tick(0.0, 277.0), tick(27.7, 277.0)));
        assert!(!torn(tick(0.0, 150.0), tick(14.0, 6.0)));
        assert!(!torn(tick(0.0, 100.0), tick(-800.0, 1.0)));
    }

    #[test]
    fn vehicle_bytes_encode_and_read_back() {
        let v = VehicleInputs {
            angular_velocity: [0.5, -1.0, 2.0],
            forward_speed: 80.0,
            side_speed: -3.0,
            rpm: 9000.0,
            wheel_turns: [1.25, 300.5, -0.5, 0.0],
            steer: -0.5,
            gas: 1.0,
            brake: 0.0,
            wheel_steer: 0.3,
            suspension: [0.0, 0.2, 0.0, 0.0],
            surface: [2, 6, 0, 300],
            contact: [true, true, false, true],
            sliding: [false, true, false, false],
            burnout: true,
            turbo: true,
        };
        let b = VehicleBytes::encode(&v);
        let w = b.angular_velocity();
        assert!((0..3).all(|i| (w[i] - v.angular_velocity[i]).abs() < 0.05), "{w:?}");
        assert!((b.forward_speed() - 80.0).abs() < 0.2 && (b.side_speed() + 3.0).abs() < 0.05);
        assert!((b.rpm() - 9000.0).abs() < 1.0);
        assert!((b.wheel_rotation(0) - 1.25 * TAU).abs() < 0.03);
        assert!((b.wheel_rotation(1) - 44.5 * TAU).abs() < 0.03, "wraps every 256 turns");
        assert!((b.wheel_rotation(2) - 255.5 * TAU).abs() < 0.03);
        assert!((b.steer() + 0.5).abs() < 0.01 && b.gas() == 1.0 && b.brake() == 0.0);
        assert!((b.wheel_steer() - 0.3).abs() < 0.03);
        assert_eq!(b.0[27], 127, "rest suspension like the game");
        assert!((b.suspension(1) - 0.2).abs() < 0.02);
        assert_eq!([b.surface(0), b.surface(1), b.surface(2), b.surface(3)], [2, 6, 0, 255]);
        assert_eq!((0..4).map(|k| b.contact(k)).collect::<Vec<_>>(), [true, true, false, true]);
        assert_eq!([b.0[36], b.0[37]], [0x80, 0xA3], "wheel 0 contact; wheel 1 sliding + contact; wheel 3 contact; burnout");
        assert!(b.burnout() && !VehicleBytes::default().burnout());
        assert!(b.turbo());
        assert_eq!(b.0[35] & 0x7F, 40, "car state bits keep their start values");
    }

    #[test]
    fn encode_decode_roundtrip() {
        let h = 0.7f32;
        let q = [0.1 * h.sin(), -0.95 * h.sin(), 0.2 * h.sin(), h.cos()];
        let n = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        let t = GhostTick::new([1.5, -2.0, 300.25], q.map(|v| v / n), [-50.0, 3.0, 80.0]);
        let back = decode(&encode(&t)).unwrap();
        assert_eq!(back.position, t.position);
        let (a, b) = (t.rotation(), back.rotation());
        let dot: f32 = (0..4).map(|i| a[i] * b[i]).sum();
        assert!(dot.abs() > 0.9999, "{a:?} {b:?}");
        for i in 0..3 {
            assert!((back.velocity[i] - t.velocity[i]).abs() < 2.0, "{:?} {:?}", back.velocity, t.velocity);
        }
        let still = GhostTick::new([0.0; 3], [0.0, 0.0, 0.0, 1.0], [0.0; 3]);
        let back = decode(&encode(&still)).unwrap();
        assert_eq!(back.velocity, [0.0; 3]);
        assert_eq!(back.rotation(), [0.0, 0.0, 0.0, 1.0]);
    }
}
