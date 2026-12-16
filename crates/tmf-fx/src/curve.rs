//! The two curve classes of the particle models.
//!
//! Both are four keys at 0, `pos1`, `pos2` and 1, linear in between, the input clamped to 0…1
//! (value of an envelope and of a colour gradient).

/// `CFuncEnvelope`: scalar over 0…1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Envelope {
    pub values: [f32; 4],
    pub pos1: f32,
    pub pos2: f32,
    /// Modulation added on top (`amplitude · f(t)`); zero in every installed model, not applied.
    pub frequency: f32,
    pub amplitude: f32,
    pub mod_func: u32,
}

impl Envelope {
    pub const ONE: Envelope = Envelope::constant(1.0);

    pub const fn constant(v: f32) -> Self {
        Self {
            values: [v; 4],
            pos1: 0.2,
            pos2: 0.8,
            frequency: 0.0,
            amplitude: 0.0,
            mod_func: 0,
        }
    }

    pub fn eval(&self, t: f32) -> f32 {
        let [a, b, c, d] = self.values;
        segments(t, self.pos1, self.pos2, |i, f| match i {
            0 => a + (b - a) * f,
            1 => b + (c - b) * f,
            _ => c + (d - c) * f,
        })
    }
}

impl Default for Envelope {
    fn default() -> Self {
        Self::ONE
    }
}

/// `CFuncColorGradient`: RGB over 0…1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorGradient {
    pub colors: [[f32; 3]; 4],
    pub pos1: f32,
    pub pos2: f32,
}

impl ColorGradient {
    pub const WHITE: ColorGradient = ColorGradient {
        colors: [[1.0; 3]; 4],
        pos1: 1.0,
        pos2: 1.0,
    };

    pub fn eval(&self, t: f32) -> [f32; 3] {
        let c = &self.colors;
        segments(t, self.pos1, self.pos2, |i, f| {
            let (a, b) = (c[i], c[i + 1]);
            [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * f)
        })
    }
}

impl Default for ColorGradient {
    fn default() -> Self {
        Self::WHITE
    }
}

/// Picks the segment like the game: `t < pos1` → 0, `t < pos2` → 1, else 2. A segment of zero
/// length is never entered because of the `<` tests, so no division by zero for `pos1 == 0`;
/// `pos2 == 1` makes the last segment divide by zero only at `t == 1`, which then yields the
/// last key.
fn segments<T>(t: f32, pos1: f32, pos2: f32, lerp: impl Fn(usize, f32) -> T) -> T {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    if t < pos1 {
        lerp(0, t / pos1)
    } else if t < pos2 {
        lerp(1, (t - pos1) / (pos2 - pos1))
    } else {
        let span = 1.0 - pos2;
        lerp(2, if span > 0.0 { (t - pos2) / span } else { 1.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_keys_and_clamp() {
        let e = Envelope {
            values: [0.0, 0.5, 2.0, 2.0],
            pos1: 0.0,
            pos2: 1.0,
            ..Envelope::ONE
        };
        assert_eq!(e.eval(-1.0), 0.5);
        assert_eq!(e.eval(0.0), 0.5);
        assert!((e.eval(0.5) - 1.25).abs() < 1e-6);
        assert_eq!(e.eval(1.0), 2.0);
        assert_eq!(e.eval(7.0), 2.0);
        let f = Envelope {
            values: [1.0, 1.0, 1.0, 0.0],
            pos1: 0.2,
            pos2: 0.8,
            ..Envelope::ONE
        };
        assert_eq!(f.eval(0.5), 1.0);
        assert!((f.eval(0.9) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn gradient_interpolates() {
        let g = ColorGradient {
            colors: [[0.0; 3], [0.0; 3], [0.0; 3], [1.0; 3]],
            pos1: 0.05,
            pos2: 0.6,
        };
        assert_eq!(g.eval(0.3), [0.0; 3]);
        assert!((g.eval(0.8)[1] - 0.5).abs() < 1e-6);
        assert_eq!(g.eval(1.0), [1.0; 3]);
    }
}
