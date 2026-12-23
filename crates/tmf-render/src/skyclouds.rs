//! Realistic clouds (`skyclouds.wgsl`) of the improved look and of the TMVS chain: noise volume and the density on the CPU.

use glam::Vec3;

pub(crate) const NOISE: u32 = 64;

/// The clouds' noise volume, computed once; `prepare` does it beside the loading.
pub(crate) fn volume() -> &'static [u8] {
    static VOLUME: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    VOLUME.get_or_init(|| crate::tmvs::noise::cloud_volume(NOISE as usize))
}

pub(crate) fn prepare() {
    std::thread::spawn(volume);
}

pub(crate) fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn noise_at(p: Vec3) -> [f32; 4] {
    let volume = volume();
    let n = NOISE as f32;
    let q = p * n - 0.5;
    let b = q.floor();
    let f = q - b;
    let wrap = |v: f32| v.rem_euclid(n) as usize % NOISE as usize;
    let mut out = [0.0; 4];
    for k in 0..8 {
        let o = Vec3::new((k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2) as f32);
        let w = (o * f + (1.0 - o) * (1.0 - f)).element_product();
        let c = b + o;
        let at = ((wrap(c.z) * NOISE as usize + wrap(c.y)) * NOISE as usize + wrap(c.x)) * 4;
        for (v, byte) in out.iter_mut().zip(&volume[at..at + 4]) {
            *v += w * f32::from(*byte) / 255.0;
        }
    }
    out
}

/// `CloudSky`'s layer: coverage, height of the base and of the layer (m), how much it thins out around the sun.
pub(crate) struct Layer {
    pub coverage: f32,
    pub base: f32,
    pub thick: f32,
    pub gap: f32,
}

impl Layer {
    /// Share of the sun's light that passes the clouds towards `cam` (the shader's march on the CPU); `t`: `CloudSky::wind`.
    pub(crate) fn sun_through(&self, cam: Vec3, sun: Vec3, t: f32) -> f32 {
        if sun.y < 0.012 || cam.y > self.base {
            return 1.0;
        }
        let t0 = (self.base - cam.y) / sun.y;
        let t1 = ((self.base + self.thick - cam.y) / sun.y).min(t0 + self.thick * 6.0);
        let steps = 40;
        let dt = (t1 - t0) / steps as f32;
        let wind = Vec3::new(12.8, 1.6, 4.8) * t;
        let drift = Vec3::new(20.0, -3.6, 7.6) * t;
        let mut od = 0.0;
        for k in 0..steps {
            let q = cam + sun * (t0 + dt * (k as f32 + 0.5));
            let hf = (q.y - self.base) / self.thick;
            let n = noise_at(Vec3::new(q.x + wind.x, 0.0, q.z + wind.z) / 19_000.0 + Vec3::new(0.0, 0.37, 0.0));
            let m = smoothstep(0.35, 0.75, n[1] * 0.6 + n[0] * 0.4);
            let h = hf / (0.35 + 0.65 * m);
            if h >= 1.0 {
                continue;
            }
            let cover = self.coverage * (0.8 + 0.42 * m) * (1.0 - self.gap);
            let n = noise_at((q + wind) / 7200.0);
            let m = noise_at((q + wind) / 2700.0 + Vec3::new(0.3, 0.1, 0.7));
            let profile = smoothstep(0.0, 0.07, h) * (1.0 - 0.5 * smoothstep(0.2, 1.0, h));
            let shape = n[0] * 0.55 + n[1] * 0.15 + m[0] * 0.2 + m[1] * 0.1;
            let s = ((shape * profile - (1.0 - cover)) / 0.42).clamp(0.0, 1.0);
            if s > 0.0 {
                let n = noise_at((q + drift) / 1100.0);
                let f = noise_at((q + drift * 1.3) / 270.0 + Vec3::new(n[1], n[2], n[3]) * 0.08);
                let part = (n[1] * 0.55 + n[2] * 0.3 + n[3] * 0.15) * 0.55 + (f[1] * 0.5 + f[2] * 0.3 + f[3] * 0.2) * 0.45;
                let up = (hf * 6.0).clamp(0.0, 1.0);
                let erode = (part * (1.0 - up) + (1.0 - part) * up) * (1.0 - 0.35 * s);
                od += ((s - erode) / (1.0 - erode) * 2.2).clamp(0.0, 1.0) * dt;
            }
        }
        let fade = (-t0 / 22_000.0).exp() * smoothstep(0.012, 0.07, sun.y);
        1.0 - (1.0 - (-0.035 * od).exp()) * fade
    }
}
