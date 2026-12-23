//! Compact state of a car, 23 bytes: position 3 x 24 bit (2 mm, +-16 km), rotation 48 bit, velocity 3 x 16 bit
//! (1.6 cm/s, +-512 m/s), steering angle and flags. For display only.

use crate::wire::{Reader, Wire, WireError, Writer};
use std::f32::consts::FRAC_1_SQRT_2;

const POSITION_STEPS: f32 = 512.0;
const VELOCITY_STEPS: f32 = 64.0;
/// Radians at the end of the scale.
const STEER_RANGE: f32 = 1.0;
const ROTATION_MAX: f32 = 32767.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarPose {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    /// Front wheels, radians, positive = left.
    pub steer: f32,
    pub wheel_contact: [bool; 4],
    /// `Simulation::turbo_type`: 0 to 3.
    pub turbo: u8,
}

impl Default for CarPose {
    fn default() -> Self {
        CarPose { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0; 3], steer: 0.0, wheel_contact: [false; 4], turbo: 0 }
    }
}

/// State of a player's car at a session time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stamped {
    pub at_ms: u64,
    /// Low byte of the run counter: no blending across a restart.
    pub run: u8,
    /// Counts respawns and jumps through a portal as well: no blending across them either.
    pub life: u8,
    /// Counters, so that nothing gets lost with a packet: presses of the item button, respawns, checkpoints in this run.
    pub presses: u8,
    pub respawns: u8,
    pub progress: u16,
    pub pose: CarPose,
}

// Float casts saturate and turn NaN into 0, so any simulation state gives valid bytes.

pub(crate) fn put_position(w: &mut Writer, p: [f32; 3]) {
    for c in p {
        w.i24((c * POSITION_STEPS).round() as i32);
    }
}

pub(crate) fn get_position(r: &mut Reader) -> Wire<[f32; 3]> {
    Ok([r.i24()?, r.i24()?, r.i24()?].map(|c| c as f32 / POSITION_STEPS))
}

pub(crate) fn put_velocity(w: &mut Writer, v: [f32; 3]) {
    for c in v {
        w.u16((c * VELOCITY_STEPS).round() as i16 as u16);
    }
}

pub(crate) fn get_velocity(r: &mut Reader) -> Wire<[f32; 3]> {
    Ok([r.u16()?, r.u16()?, r.u16()?].map(|c| f32::from(c as i16) / VELOCITY_STEPS))
}

fn put_rotation(w: &mut Writer, q: [f32; 4]) {
    let len = q.iter().map(|c| c * c).sum::<f32>().sqrt();
    let q = if len.is_finite() && len > 1e-6 { q.map(|c| c / len) } else { [0.0, 0.0, 0.0, 1.0] };
    let largest = (0..4).fold(0, |m, i| if q[i].abs() > q[m].abs() { i } else { m });
    let sign = if q[largest] < 0.0 { -1.0 } else { 1.0 };
    let mut bits = largest as u64;
    for (i, c) in q.iter().enumerate() {
        if i != largest {
            let unit = (c * sign / FRAC_1_SQRT_2).clamp(-1.0, 1.0) * 0.5 + 0.5;
            bits = bits << 15 | (unit * ROTATION_MAX).round() as u64;
        }
    }
    w.bytes(&bits.to_le_bytes()[..6]);
}

fn get_rotation(r: &mut Reader) -> Wire<[f32; 4]> {
    let b = r.array::<6>()?;
    let bits = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], 0, 0]);
    if bits >> 47 != 0 {
        return Err(WireError::Range);
    }
    let largest = (bits >> 45) as usize;
    let mut q = [0.0f32; 4];
    let mut shift = 45;
    let mut sum = 0.0;
    for (i, c) in q.iter_mut().enumerate() {
        if i != largest {
            shift -= 15;
            *c = ((bits >> shift & 0x7fff) as f32 / ROTATION_MAX * 2.0 - 1.0) * FRAC_1_SQRT_2;
            sum += *c * *c;
        }
    }
    if sum > 1.0 {
        return Err(WireError::Range);
    }
    q[largest] = (1.0 - sum).sqrt();
    Ok(q)
}

impl CarPose {
    pub fn write(&self, w: &mut Writer) {
        put_position(w, self.position);
        put_rotation(w, self.rotation);
        put_velocity(w, self.velocity);
        w.u8((self.steer / STEER_RANGE * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
        let contact = self.wheel_contact.iter().enumerate().fold(0u8, |f, (i, on)| f | u8::from(*on) << i);
        w.u8(contact | (self.turbo & 3) << 4);
    }

    pub fn read(r: &mut Reader) -> Wire<CarPose> {
        let position = get_position(r)?;
        let rotation = get_rotation(r)?;
        let velocity = get_velocity(r)?;
        let steer = f32::from((r.u8()? as i8).max(-127)) / 127.0 * STEER_RANGE;
        let flags = r.u8()?;
        if flags >> 6 != 0 {
            return Err(WireError::Range);
        }
        Ok(CarPose { position, rotation, velocity, steer, wheel_contact: std::array::from_fn(|i| flags >> i & 1 == 1), turbo: flags >> 4 & 3 })
    }
}

impl Stamped {
    pub fn write(&self, w: &mut Writer) {
        w.time(self.at_ms).u8(self.run).u8(self.life).u8(self.presses).u8(self.respawns).u16(self.progress);
        self.pose.write(w);
    }

    pub fn read(r: &mut Reader) -> Wire<Stamped> {
        Ok(Stamped { at_ms: r.time()?, run: r.u8()?, life: r.u8()?, presses: r.u8()?, respawns: r.u8()?, progress: r.u16()?, pose: CarPose::read(r)? })
    }
}

/// Bytes of a written [`Stamped`].
pub const STAMPED_BYTES: usize = 5 + 6 + 23;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pose_survives_within_the_steps() {
        let s = 0.5f32.sqrt();
        for rotation in [[0.0, 0.0, 0.0, 1.0], [s, 0.0, -s, 0.0], [-0.5, 0.5, -0.5, 0.5], [0.1, -0.2, 0.3, -0.86f32.sqrt()]] {
            let p = CarPose { position: [512.123, -3.5, 1023.99], rotation, velocity: [80.25, -12.0, 0.4], steer: -0.3, wheel_contact: [true, false, true, true], turbo: 2 };
            let mut w = Writer::new();
            Stamped { at_ms: 123_456_789_012, run: 9, life: 8, presses: 7, respawns: 6, progress: 500, pose: p }.write(&mut w);
            assert_eq!(w.buf.len(), STAMPED_BYTES);
            let mut r = Reader::new(&w.buf);
            let b = Stamped::read(&mut r).unwrap();
            assert!(r.is_empty());
            assert_eq!((b.life, b.presses, b.respawns, b.progress), (8, 7, 6, 500));
            assert_eq!((b.at_ms, b.run, b.pose.wheel_contact, b.pose.turbo), (123_456_789_012, 9, p.wheel_contact, 2));
            assert!(p.position.iter().zip(b.pose.position).all(|(a, b)| (a - b).abs() <= 0.0011));
            assert!(p.velocity.iter().zip(b.pose.velocity).all(|(a, b)| (a - b).abs() <= 0.0079));
            assert!((p.steer - b.pose.steer).abs() < 0.005);
            let dot: f32 = rotation.iter().zip(b.pose.rotation).map(|(a, b)| a * b).sum();
            assert!(dot.abs() > 0.99999, "{rotation:?} {:?}", b.pose.rotation);
        }
    }

    #[test]
    fn broken_simulation_values_still_give_a_valid_pose() {
        let p = CarPose { position: [f32::NAN, f32::INFINITY, -1e9], rotation: [f32::NAN; 4], velocity: [1e9, f32::NAN, 0.0], steer: f32::NAN, wheel_contact: [false; 4], turbo: 255 };
        let mut w = Writer::new();
        p.write(&mut w);
        let b = CarPose::read(&mut Reader::new(&w.buf)).unwrap();
        assert!(b.position.iter().chain(&b.rotation).chain(&b.velocity).all(|c| c.is_finite()));
    }

    #[test]
    fn impossible_rotations_and_flags_are_refused() {
        let mut w = Writer::new();
        CarPose::default().write(&mut w);
        let with = |at: usize, v: &[u8]| {
            let mut b = w.buf.clone();
            b[at..at + v.len()].copy_from_slice(v);
            CarPose::read(&mut Reader::new(&b))
        };
        assert!(with(9, &[0xff, 0xff, 0xff, 0xff, 0xff, 0x7f]).is_err(), "components longer than 1");
        assert!(with(14, &[0x80]).is_err(), "unused bit");
        assert!(with(22, &[0x40]).is_err(), "unused flag");
    }
}
