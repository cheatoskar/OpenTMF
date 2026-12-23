pub type V3 = [f32; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn scale(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// `v` from the car into the world; `q` has length 1.
pub fn rotate(q: [f32; 4], v: V3) -> V3 {
    let u = [q[0], q[1], q[2]];
    let t = scale(cross(u, v), 2.0);
    add(add(v, scale(t, q[3])), cross(u, t))
}

/// `v` from the world into the car.
pub fn rotate_back([x, y, z, w]: [f32; 4], v: V3) -> V3 {
    rotate([-x, -y, -z, w], v)
}

pub fn length(a: V3) -> f32 {
    dot(a, a).sqrt()
}

pub fn distance(a: V3, b: V3) -> f32 {
    length(sub(a, b))
}

/// The car's local +Z in the world.
pub fn forward([x, y, z, w]: [f32; 4]) -> V3 {
    [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)]
}

/// The car's local +Y in the world.
pub fn up([x, y, z, w]: [f32; 4]) -> V3 {
    [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)]
}

/// World height of the car's local +Y: 1 upright, 0 on its side.
pub fn up_y([x, _, z, _]: [f32; 4]) -> f32 {
    1.0 - 2.0 * (x * x + z * z)
}

/// Two points move in a straight line during one tick, `a0 -> a1` and `b0 -> b1`: the first moment (0..1) at which
/// they are within `radius`. Taken from the whole path, so a fast car cannot jump over a trap between two ticks.
pub fn meet(a0: V3, a1: V3, b0: V3, b1: V3, radius: f32) -> Option<f32> {
    let from = sub(a0, b0);
    let way = sub(sub(a1, b1), from);
    let c = dot(from, from) - radius * radius;
    if c <= 0.0 {
        return Some(0.0);
    }
    let a = dot(way, way);
    let b = dot(from, way);
    let d = b * b - a * c;
    if a <= 0.0 || b >= 0.0 || d < 0.0 {
        return None;
    }
    let t = (-b - d.sqrt()) / a;
    (t <= 1.0).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meet_finds_the_first_contact_between_two_ticks() {
        let trap = [0.0, 0.0, 50.0];
        // 100 m in one step: neither end is near the trap.
        let t = meet([0.0; 3], [0.0, 0.0, 100.0], trap, trap, 2.0).unwrap();
        assert!((t - 0.48).abs() < 1e-4, "{t}");
        assert_eq!(meet([3.0, 0.0, 0.0], [3.0, 0.0, 100.0], trap, trap, 2.0), None, "3 m beside it");
        assert_eq!(meet([0.0, 8.0, 0.0], [0.0, 8.0, 100.0], trap, trap, 2.0), None, "on the bridge above");
        assert_eq!(meet([0.0; 3], [0.0, 0.0, 47.0], trap, trap, 2.0), None, "not there yet");
        assert_eq!(meet([0.0, 0.0, 60.0], [0.0, 0.0, 70.0], trap, trap, 2.0), None, "already past");
        assert_eq!(meet(trap, trap, trap, trap, 2.0), Some(0.0));
        // Both fast in the same direction: only the difference counts.
        assert_eq!(meet([0.0; 3], [0.0, 0.0, 100.0], [0.0, 0.0, 10.0], [0.0, 0.0, 110.0], 2.0), None);
    }

    #[test]
    fn axes_of_a_quarter_turn() {
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let f = forward([0.0, h, 0.0, h]);
        assert!(distance(f, [1.0, 0.0, 0.0]) < 1e-6, "left turn: +Z becomes +X");
        assert!(up_y([0.0, h, 0.0, h]) > 0.999);
        let q = [0.5, -0.5, 0.1, 0.7];
        let q = q.map(|v: f32| v / (q.iter().map(|v| v * v).sum::<f32>().sqrt()));
        assert!(distance(rotate(q, [0.0, 0.0, 1.0]), forward(q)) < 1e-6 && distance(rotate(q, [0.0, 1.0, 0.0]), up(q)) < 1e-6);
        assert!(distance(rotate_back(q, rotate(q, [1.0, 2.0, 3.0])), [1.0, 2.0, 3.0]) < 1e-5);
        assert!(up_y([0.0, 0.0, 1.0, 0.0]) < -0.999, "on the roof");
    }
}
