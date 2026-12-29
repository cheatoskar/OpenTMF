//! Short sounds of the kart items, made here in code: nothing is recorded or taken from a game.

use std::f32::consts::TAU;
use std::sync::{Arc, OnceLock};

use crate::pcm::Pcm;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KartSound {
    /// Something comes at the car: one beep, repeated faster and higher the nearer it is.
    Warn,
    /// The same for what goes for the leader.
    WarnFirst,
    Hit,
    Star,
    Boom,
    /// A gate starts to move.
    Shutter,
    /// A lift starts to move.
    Lift,
    /// Either has reached its end.
    Clank,
    /// A jump plate throws a car.
    Throw,
    /// The tank of a car is filled.
    Fill,
    /// A piece of thrust, to be played one after the other.
    Thrust,
}

const RATE: u32 = 44_100;

static ALL: OnceLock<[Arc<Pcm>; 11]> = OnceLock::new();

/// Makes the sounds; called on the game's side, never by the mixer.
pub(crate) fn prepare() {
    ALL.get_or_init(|| [warn(), warn_first(), hit(), star(), boom(), shutter(), lift(), clank(), throw(), fill(), thrust()].map(Arc::new));
}

pub(crate) fn pcm(s: KartSound) -> Option<Arc<Pcm>> {
    ALL.get().map(|a| a[s as usize].clone())
}

/// `f`: seconds to a value; fades in and out so that nothing clicks.
fn make(secs: f32, f: impl Fn(f32) -> f32) -> Pcm {
    let n = (secs * RATE as f32) as usize;
    let sample = |i: usize| {
        let t = i as f32 / RATE as f32;
        let v = (f(t) * (t / 0.004).min(1.0) * ((secs - t) / 0.012).clamp(0.0, 1.0)).clamp(-1.0, 1.0);
        [v, v]
    };
    Pcm { rate: RATE, frames: (0..n).map(sample).collect() }
}

fn warn() -> Pcm {
    make(0.09, |t| {
        let p = TAU * 760.0 * t;
        0.5 * p.sin() + 0.22 * (3.0 * p).sin() + 0.1 * (5.0 * p).sin()
    })
}

/// Two low notes that beat against each other.
fn warn_first() -> Pcm {
    make(0.2, |t| {
        let hz = if t < 0.1 { 392.0 } else { 294.0 };
        0.4 * (TAU * hz * t).sin() + 0.3 * (TAU * hz * 1.012 * t).sin() + 0.15 * (TAU * 2.0 * hz * t).sin()
    })
}

/// A falling thump under a burst of noise.
fn hit() -> Pcm {
    make(0.42, |t| {
        let phase = TAU * (55.0 * t + 130.0 / 9.0 * (1.0 - (-9.0 * t).exp()));
        let noise = ((t * RATE as f32).round() * 12.9898).sin() * 43_758.547;
        0.7 * phase.sin() * (-6.0 * t).exp() + 0.45 * ((noise - noise.floor()) * 2.0 - 1.0) * (-16.0 * t).exp()
    })
}

/// Noise that gets duller, over a deep falling tone.
fn boom() -> Pcm {
    const SECS: f32 = 0.95;
    let (mut low, mut seed) = (0.0f32, 1u32);
    let noise: Vec<f32> = (0..(SECS * RATE as f32) as usize + 1)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let t = i as f32 / RATE as f32;
            low += ((seed >> 16) as f32 / 32_768.0 - 1.0 - low) * (0.03 + 0.4 * (-9.0 * t).exp());
            low
        })
        .collect();
    make(SECS, |t| {
        let phase = TAU * (32.0 * t + 90.0 / 6.0 * (1.0 - (-6.0 * t).exp()));
        1.1 * noise[(t * RATE as f32).round() as usize] * (-3.2 * t).exp() + 0.6 * phase.sin() * (-4.0 * t).exp()
    })
}

/// Six notes upwards.
fn star() -> Pcm {
    const NOTES: [f32; 6] = [440.0, 554.4, 740.0, 830.6, 1108.7, 1480.0];
    make(0.62, |t| {
        let i = ((t / 0.085) as usize).min(NOTES.len() - 1);
        let since = t - i as f32 * 0.085;
        let p = TAU * NOTES[i] * t;
        (0.45 * p.sin() + 0.15 * (2.0 * p).sin()) * (-7.0 * since).exp()
    })
}

/// A motor that runs up and down again, with the rattle of a rail.
fn shutter() -> Pcm {
    const SECS: f32 = 0.98;
    let mut low = 0.0f32;
    let mut seed = 7u32;
    let noise: Vec<f32> = (0..(SECS * RATE as f32) as usize + 1)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            low += ((seed >> 16) as f32 / 32_768.0 - 1.0 - low) * 0.16;
            low
        })
        .collect();
    make(SECS, |t| {
        // Speed of the motor: 0.2 s up, 0.2 s down.
        let run = (t / 0.2).min(1.0).min((SECS - t) / 0.2).max(0.0);
        let turned = if t < 0.2 { 2.5 * t * t } else { t - 0.1 };
        let p = TAU * 118.0 * turned;
        let rattle = 0.6 + 0.4 * (TAU * 23.0 * turned).sin();
        run * (0.20 * p.sin() + 0.14 * (2.0 * p).sin() + 0.09 * (5.02 * p).sin() + 0.9 * rattle * noise[(t * RATE as f32).round() as usize])
    })
}

/// Hydraulics: a deep hum with a hiss at the start.
fn lift() -> Pcm {
    const SECS: f32 = 0.98;
    let mut seed = 3u32;
    let mut low = 0.0f32;
    let noise: Vec<f32> = (0..(SECS * RATE as f32) as usize + 1)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = (seed >> 16) as f32 / 32_768.0 - 1.0;
            low += (v - low) * 0.25;
            v - low
        })
        .collect();
    make(SECS, |t| {
        let swell = (t / 0.15).min(1.0) * ((SECS - t) / 0.55).clamp(0.0, 1.0);
        let p = TAU * (52.0 * t + 9.0 * t * t);
        swell * (0.42 * p.sin() + 0.20 * (2.0 * p).sin() + 0.08 * (3.0 * p).sin()) + 0.16 * (-7.0 * t).exp() * noise[(t * RATE as f32).round() as usize]
    })
}

/// A spring that is let go: a thud and a tone that rises.
fn throw() -> Pcm {
    make(0.45, |t| {
        let rising = TAU * (150.0 * t + 420.0 * t * t);
        0.6 * (TAU * 68.0 * t).sin() * (-14.0 * t).exp() + 0.34 * (rising + 1.6 * (TAU * 31.0 * t).sin()).sin() * (-6.0 * t).exp()
    })
}

/// Two tones that run up into each other.
fn fill() -> Pcm {
    make(0.34, |t| {
        let up = TAU * (330.0 * t + 900.0 * t * t);
        let swell = (t / 0.05).min(1.0) * ((0.34 - t) / 0.12).clamp(0.0, 1.0);
        swell * (0.42 * up.sin() + 0.2 * (1.5 * up).sin() + 0.08 * (3.0 * up).sin())
    })
}

/// Air through a nozzle: soft at both ends, so that one runs into the next.
fn thrust() -> Pcm {
    const SECS: f32 = 0.42;
    let (mut low, mut slow, mut seed) = (0.0f32, 0.0f32, 5u32);
    let noise: Vec<f32> = (0..(SECS * RATE as f32) as usize + 1)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            low += ((seed >> 16) as f32 / 32_768.0 - 1.0 - low) * 0.22;
            slow += (low - slow) * 0.02;
            low - slow
        })
        .collect();
    make(SECS, |t| {
        let swell = (t / 0.14).min(1.0) * ((SECS - t) / 0.14).clamp(0.0, 1.0);
        swell * (1.5 * noise[(t * RATE as f32).round() as usize] + 0.12 * (TAU * 62.0 * t).sin())
    })
}

/// Steel on steel.
fn clank() -> Pcm {
    make(0.5, |t| {
        let ring = |hz: f32, fall: f32| (TAU * hz * t).sin() * (-fall * t).exp();
        0.45 * ring(74.0, 13.0) + 0.22 * ring(311.0, 16.0) + 0.17 * ring(523.0, 21.0) + 0.12 * ring(1187.0, 34.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sounds_are_short_audible_and_without_a_click() {
        prepare();
        for s in [KartSound::Warn, KartSound::WarnFirst, KartSound::Hit, KartSound::Star, KartSound::Boom, KartSound::Shutter, KartSound::Lift, KartSound::Clank, KartSound::Throw, KartSound::Fill, KartSound::Thrust] {
            let p = pcm(s).unwrap();
            let peak = p.frames.iter().map(|f| f[0].abs()).fold(0.0, f32::max);
            assert!(p.duration_s() < 1.0 && (0.3..=1.0).contains(&peak), "{s:?}: {} s, {peak}", p.duration_s());
            assert!(p.frames[0][0].abs() < 0.01 && p.frames.last().unwrap()[0].abs() < 0.01, "{s:?}");
        }
    }
}
