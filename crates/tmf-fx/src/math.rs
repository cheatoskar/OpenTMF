//! Small vector helpers and the deterministic random source.

pub type V3 = [f32; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn mul(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
pub fn mul4(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
pub fn lerp(a: V3, b: V3, t: f32) -> V3 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
pub fn normalize(a: V3) -> V3 {
    let l = len(a);
    if l > 1e-10 { scale(a, 1.0 / l) } else { [0.0; 3] }
}

/// Rotation as three columns (local x, y, z axes in world space).
pub type M3 = [V3; 3];

pub const IDENTITY: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

pub fn mat_vec(m: &M3, v: V3) -> V3 {
    add(add(scale(m[0], v[0]), scale(m[1], v[1])), scale(m[2], v[2]))
}
pub fn mat_mul(a: &M3, b: &M3) -> M3 {
    [mat_vec(a, b[0]), mat_vec(a, b[1]), mat_vec(a, b[2])]
}
pub fn rot_x(rad: f32) -> M3 {
    let (s, c) = rad.sin_cos();
    [[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]]
}
pub fn rot_y(rad: f32) -> M3 {
    let (s, c) = rad.sin_cos();
    [[c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]]
}

/// Rotation matrix of a unit quaternion `[x, y, z, w]`.
pub fn quat_to_m3(q: [f32; 4]) -> M3 {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w)],
        [2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w)],
        [2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

/// SplitMix64: small, seedable and identical on every platform (the game uses the C runtime
/// `rand()`; exact sequences are not reproduced, only the distributions).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// 0 ≤ x < 1.
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// −1 ≤ x < 1.
    pub fn sym(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
    /// `base ± var`, uniform.
    pub fn vary(&mut self, base: f32, var: f32) -> f32 {
        base + var * self.sym()
    }
    pub fn below(&mut self, n: u32) -> u32 {
        if n == 0 { 0 } else { (self.next_u64() % n as u64) as u32 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quat_identity_and_yaw() {
        assert_eq!(quat_to_m3([0.0, 0.0, 0.0, 1.0]), IDENTITY);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        // 90° about +Y: local +Z → world +X.
        let m = quat_to_m3([0.0, h, 0.0, h]);
        let z = mat_vec(&m, [0.0, 0.0, 1.0]);
        assert!((z[0] - 1.0).abs() < 1e-6 && z[2].abs() < 1e-6);
        let r = rot_y(std::f32::consts::FRAC_PI_2);
        assert!((mat_vec(&r, [0.0, 0.0, 1.0])[0] - 1.0).abs() < 1e-6);
        // Negative pitch tilts +Z upwards.
        assert!(mat_vec(&rot_x(-0.3), [0.0, 0.0, 1.0])[1] > 0.0);
    }

    #[test]
    fn rng_is_deterministic() {
        let (mut a, mut b) = (Rng::new(7), Rng::new(7));
        for _ in 0..100 {
            let x = a.unit();
            assert_eq!(x, b.unit());
            assert!((0.0..1.0).contains(&x));
        }
    }
}
