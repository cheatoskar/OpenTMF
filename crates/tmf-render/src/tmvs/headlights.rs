//! TMVS CarHeadlights (src/pipeline.cpp:3928-4010): two spotlights on the player's car, the constants c64..c67 of
//! PS_Headlights.

use super::regs::CarPose;
use glam::Vec3;
use tmf_shaderpack::TmvsValues;

/// The last pose the renderer gave, held for up to 0.3 s without a car (`m_headPose`, `m_headVelocity`, `m_headTime`).
#[derive(Default)]
pub(crate) struct Headlights {
    pose: Option<CarPose>,
    velocity: Vec3,
    time: f32,
}

impl Headlights {
    /// c64..c67 for the frame; `None`: no lamps.
    pub(crate) fn constants(&mut self, s: &TmvsValues, time: f32, car: Option<CarPose>) -> Option<[[f32; 4]; 4]> {
        let strength = s.get("CarHeadlights");
        if strength <= 0.0 {
            return None;
        }
        let mut age = if self.pose.is_some() { time - self.time } else { 1e9 };
        let level = match car {
            Some(car) => {
                let mut v = Vec3::ZERO;
                if let Some(last) = self.pose.filter(|_| age > 1e-4 && age < 0.3) {
                    v = (car.position - last.position) / age;
                }
                let v2 = v.length_squared();
                self.velocity = if v2 > 0.0 && v2 < 150.0 * 150.0 { self.velocity + (v - self.velocity) * 0.5 } else { Vec3::ZERO };
                self.time = time;
                self.pose = Some(car);
                age = 0.0;
                1.0
            }
            None if (0.0..0.3).contains(&age) => f32::min((0.3 - age) * 10.0, 1.0),
            None => 0.0,
        };
        let car = self.pose.filter(|_| level > 0.0)?;
        let held = car.position + self.velocity * age.min(0.06);
        // The lamps 1.9 m ahead, 0.62 m to each side, 0.15 m up, aimed 4 degrees down.
        let pitch = 0.07f32;
        let aim = car.forward * pitch.cos() - car.up * pitch.sin();
        let base = held + car.forward * 1.9 + car.up * 0.15;
        let (left, right) = (base - car.right * 0.62, base + car.right * 0.62);
        Some([
            // Cosines of the cone: 27 degrees to its edge, 10 to its bright core.
            [strength.min(1.0) * level, 0.89, 0.985, s.get("CarHeadlightRange").clamp(20.0, 200.0)],
            left.extend(1.0).to_array(),
            right.extend(2.0 * s.get("CarHeadlightBeam").clamp(0.0, 1.0)).to_array(),
            aim.extend(0.0).to_array(),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_pose_holds_and_fades() {
        let set = |v: f32| {
            let mut s = TmvsValues::default();
            s.0[tmf_shaderpack::tmvs_index("CarHeadlights").unwrap()] = Some([v, 0.0, 0.0, 0.0]);
            s
        };
        let car = |x: f32| {
            Some(CarPose { position: Vec3::new(x, 0.0, 0.0), forward: Vec3::X, right: Vec3::Z, up: Vec3::Y, wheels: [0.0; 4] })
        };
        let mut h = Headlights::default();
        assert!(h.constants(&set(0.0), 1.0, car(0.0)).is_none(), "off");
        assert!(h.constants(&set(1.0), 1.0, None).is_none(), "no car yet");
        let c = h.constants(&set(1.0), 1.0, car(0.0)).unwrap();
        assert_eq!(c[0], [1.0, 0.89, 0.985, 90.0]);
        assert_eq!((c[1], c[2]), ([1.9, 0.15, -0.62, 1.0], [1.9, 0.15, 0.62, 1.0]));
        // 10 m/s, half of it taken in; the gap moves the lamps on for 60 ms, fades from 0.2 s and ends at 0.3 s.
        h.constants(&set(1.0), 1.1, car(1.0)).unwrap();
        let c = h.constants(&set(1.0), 1.2, None).unwrap();
        assert!((c[1][0] - (2.9 + 5.0 * 0.06)).abs() < 1e-3 && c[0][0] == 1.0, "{c:?}");
        assert!((h.constants(&set(1.0), 1.35, None).unwrap()[0][0] - 0.5).abs() < 0.01);
        assert!(h.constants(&set(1.0), 1.45, None).is_none());
    }
}
