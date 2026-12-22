//! TMVS `src/weather.cpp:8-57`: lightning strikes are deterministic in time, so the flash (tmf-render), the bolt in the
//! sky and the thunder (tmf-audio) agree without sharing state.

fn hash(mut x: u32) -> u32 {
    x = x.wrapping_mul(2654435761);
    x ^= x >> 15;
    x = x.wrapping_mul(2246822519);
    x ^= x >> 13;
    x
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strike {
    /// One-second slot the strike starts in.
    pub slot: i32,
    pub start: f32,
    /// 0 = close (~1 km) .. 1 = far (~4.5 km).
    pub distance: f32,
    /// -0.5 .. 0.5: where it strikes relative to the view.
    pub side: f32,
}

/// The strike that starts in the one-second slot `slot` at this lightning amount.
pub fn lightning_strike(slot: i32, amount: f32) -> Option<Strike> {
    if amount <= 0.0 {
        return None;
    }
    let h = hash(slot as u32);
    if (h & 0xFFFF) as f32 / 65535.0 > amount * 0.07 {
        return None;
    }
    let g = hash(h ^ 0x9E3779B9);
    Some(Strike {
        slot,
        start: slot as f32 + ((h >> 16) & 0xFF) as f32 / 255.0,
        distance: (g & 0xFF) as f32 / 255.0,
        side: ((g >> 8) & 0xFF) as f32 / 255.0 - 0.5,
    })
}

/// The most recent strike still visible at `time` (up to 1.5 s after it started).
pub fn current_strike(time: f32, amount: f32) -> Option<Strike> {
    for k in 0..2 {
        let Some(s) = lightning_strike(time.floor() as i32 - k, amount) else { continue };
        let t = time - s.start;
        if (0.0..=1.5).contains(&t) {
            return Some(s);
        }
    }
    None
}

/// Brightness of the flash at `time` (0 = none, up to ~1.6).
pub fn lightning_flash(time: f32, amount: f32) -> f32 {
    if amount <= 0.0 {
        return 0.0;
    }
    let mut flash = 0.0;
    for k in 0..2 {
        let Some(s) = lightning_strike(time.floor() as i32 - k, amount) else { continue };
        let t = time - s.start;
        if !(0.0..=1.5).contains(&t) {
            continue;
        }
        let strength = 1.0 - 0.5 * s.distance;
        flash += strength * ((-t * 8.0).exp() + 0.7 * (-(t - 0.22).abs() * 30.0).exp() + 0.5 * (-(t - 0.5).abs() * 25.0).exp());
    }
    f32::min(flash, 1.6) * f32::min(amount * 1.5, 1.0)
}
