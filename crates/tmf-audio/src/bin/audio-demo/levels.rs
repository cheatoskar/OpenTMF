//! `audio-demo --levels`: every sound event and loop rendered alone through the real mixer, with its level
//! next to what the volumes of the game's description files predict.

use std::sync::Arc;

use tmf_audio::model::{engine_component, skid_level, surface_slot, trapezoid};
use tmf_audio::pcm::Pcm;
use tmf_audio::{Controls, OfflineEngine, SoundBank, Standing, Volumes};
use tmf_pak::PackSet;
use tmf_scene::{CarState, SimSnapshot};

const RATE: u32 = 48_000;
/// Data volume to output amplitude for one-shots and loops: `ENGINE_TRIM` (= `SHOT_SCALE * FX_TRIM`).
const SCALE: f32 = tmf_audio::mixer::ENGINE_TRIM;

fn peak(p: &Pcm) -> f32 {
    p.frames.iter().fold(0.0, |a, f| a.max(f[0].abs()).max(f[1].abs()))
}

fn rms(p: &Pcm) -> f32 {
    let s: f64 = p.frames.iter().map(|f| f64::from(f[0] * f[0] + f[1] * f[1])).sum();
    (s / (2.0 * p.frames.len().max(1) as f64)).sqrt() as f32
}

fn out_stats(out: &[f32]) -> (f32, f32) {
    let pk = out.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    let r = (out.iter().map(|&s| f64::from(s * s)).sum::<f64>() / out.len().max(1) as f64).sqrt() as f32;
    (pk, r)
}

fn engine(bank: SoundBank) -> OfflineEngine {
    let mut e = OfflineEngine::from_bank(bank, RATE);
    e.set_auto_events(false);
    e.set_volumes(Volumes { master: 1.0, engine: 1.0, effects: 1.0, music: 0.0 });
    e
}

fn row(name: &str, data: f32, sample_peak: f32, expected: f32, measured: f32) {
    println!(
        "{name:<34} {data:>6.3} {sample_peak:>7.3} {expected:>9.4} {measured:>9.4} {:>7.2}",
        measured / expected.max(1e-9)
    );
}

/// An event fired into a bank that only has the sound under test.
fn shot(name: &str, bank: SoundBank, data: f32, pcm: &Option<Arc<Pcm>>, standing: Standing, fire: impl Fn(&mut OfflineEngine)) {
    let Some(p) = pcm else {
        println!("{name:<34} (no sample)");
        return;
    };
    let mut e = engine(bank);
    e.set_checkpoint_standing(standing);
    fire(&mut e);
    let mut out = Vec::new();
    e.render(RATE as usize * 3, &mut out);
    let (pk, _) = out_stats(&out);
    row(name, data, peak(p), (peak(p) * data * SCALE).tanh(), pk);
}

fn steady(kmh: f32, ticks: u64) -> impl Iterator<Item = SimSnapshot> {
    let ms = kmh / 3.6;
    (0..ticks).map(move |i| SimSnapshot {
        tick: i,
        car: CarState {
            position: [0.0, 1.0, ms * 0.01 * i as f32],
            rotation: [0.0, 0.0, 0.0, 1.0],
            linear_velocity: [0.0, 0.0, ms],
            signed_speed: ms,
            gear: 3,
            rpm: 4000.0,
            wheel_contact: [true; 4],
            ..Default::default()
        },
        ..Default::default()
    })
}

/// RMS of the last three seconds of a steady run (longer than the loops, which are not stationary).
fn loop_rms(bank: SoundBank, kmh: f32, controls: Option<Controls>, wheels: Option<[(u16, bool); 4]>) -> f32 {
    let mut e = engine(bank);
    let mut out = Vec::new();
    for s in steady(kmh, 450) {
        match wheels {
            Some(w) => e.set_wheels(&w, &s.car),
            None => e.clear_wheels(),
        }
        e.update_with_controls(&s, controls);
        e.render(480, &mut out);
    }
    out_stats(&out[out.len() - 3 * RATE as usize..]).1
}

fn only_loops(b: &SoundBank) -> SoundBank {
    SoundBank {
        levels: b.levels.clone(),
        volumes: b.volumes.clone(),
        surfaces: vec![Default::default(); 31],
        impact: vec![[None, None]; 31],
        ..Default::default()
    }
}

pub fn run(set: &PackSet, bank: SoundBank) {
    let env = bank.environment.clone();
    println!("environment {env}; levels: {:?}", bank.levels);
    println!("volumes: {:?}", bank.volumes);
    println!("output amplitude = sample value x data volume x {SCALE} (master and effects 1)");
    println!("{:<34} {:>6} {:>7} {:>9} {:>9} {:>7}", "event", "volume", "s.peak", "expected", "measured", "ratio");

    let v = &bank.volumes;
    let none = Standing::Neutral;
    for (i, name) in ["Countdown 3", "Countdown 2", "Countdown 1"].iter().enumerate() {
        let mut b = only_loops(&bank);
        b.countdown = bank.countdown.clone();
        b.roar = None;
        b.volumes = v.clone();
        shot(name, b, v.countdown[i], &bank.countdown[i], none, |e| e.countdown(3 - i as u8));
    }
    let mut b = only_loops(&bank);
    b.countdown = bank.countdown.clone();
    shot("Countdown go (without roar)", b, v.countdown[3], &bank.countdown[3], none, |e| e.countdown(0));
    let mut b = only_loops(&bank);
    b.roar = bank.roar.clone();
    shot("Roar on go", b, v.roar, &bank.roar, none, |e| e.countdown(0));
    for (name, st, pcm) in [
        ("Checkpoint", Standing::Neutral, &bank.checkpoint),
        ("Checkpoint ahead", Standing::Ahead, &bank.checkpoint_ahead),
        ("Checkpoint late", Standing::Late, &bank.checkpoint_late),
    ] {
        let mut b = only_loops(&bank);
        b.checkpoint = bank.checkpoint.clone();
        b.checkpoint_ahead = bank.checkpoint_ahead.clone();
        b.checkpoint_late = bank.checkpoint_late.clone();
        shot(name, b, v.checkpoint, pcm, st, |e| e.checkpoint());
    }
    let mut b = only_loops(&bank);
    b.lap = bank.lap.clone();
    shot("Lap", b, v.lap, &bank.lap, none, |e| e.lap());
    let mut b = only_loops(&bank);
    b.finish = bank.finish.clone();
    b.checkpoint = bank.checkpoint.clone();
    let cp = bank.checkpoint.as_ref().map_or(0.0, |p| peak(p)) * v.checkpoint;
    let fin = bank.finish.as_ref().map_or(0.0, |p| peak(p)) * v.finish;
    {
        let mut e = engine(b.clone());
        e.finish();
        let mut out = Vec::new();
        e.render(RATE as usize * 3, &mut out);
        row("Finish (RaceFinish + checkpoint ping)", v.finish, fin / v.finish.max(1e-9), ((cp + fin) * SCALE).tanh(), out_stats(&out).0);
    }

    let mut b = only_loops(&bank);
    b.respawn = bank.respawn.clone();
    shot("Respawn", b, v.respawn, &bank.respawn, none, |e| e.respawn());
    let mut b = only_loops(&bank);
    b.turbo = bank.turbo.clone();
    shot("Turbo", b, v.turbo, &bank.turbo, none, |e| e.turbo());
    let slot = surface_slot(16, |s| bank.impact.get(s).is_some_and(|p| p[0].is_some() || p[1].is_some()));
    for (name, k, big) in [("Impact small (k 0.2)", 0.2f32, false), ("Impact big (k 1.0)", 1.0, true)] {
        let mut b = only_loops(&bank);
        b.impact = bank.impact.clone();
        let pcm = bank.impact[slot][usize::from(big)].clone().or_else(|| bank.impact[slot][0].clone());
        shot(name, b, (0.3 + 0.7 * k) * bank.levels.body, &pcm, none, |e| e.impact(k));
    }

    println!("\nloops (RMS of the last 3 s of a steady run)");
    println!("{:<34} {:>6} {:>7} {:>9} {:>9} {:>7}", "loop", "gain", "s.rms", "expected", "measured", "ratio");
    if let (Some(w), Some(c)) = (&bank.wind, &bank.wind_comp) {
        for kmh in [50.0, 100.0, 200.0, 300.0, 400.0] {
            let mut b = only_loops(&bank);
            b.wind = bank.wind.clone();
            b.wind_comp = bank.wind_comp.clone();
            let gain = trapezoid(c.fade, kmh) * c.volume * bank.levels.wind;
            let m = loop_rms(b, kmh, None, None);
            row(&format!("Wind {kmh:.0} km/h"), gain, rms(w), rms(w) * gain * SCALE, m);
        }
    }
    if let (Some(w), Some(c)) = (&bank.vibration, &bank.vibration_comp) {
        for kmh in [100.0, 300.0] {
            let mut b = only_loops(&bank);
            b.vibration = bank.vibration.clone();
            b.vibration_comp = bank.vibration_comp.clone();
            let gain = engine_component(c, kmh, 1.0).0 * bank.levels.vibration;
            let m = loop_rms(b, kmh, Some(Controls { throttle: 1.0, brake: 0.0 }), None);
            row(&format!("Vibration {kmh:.0} km/h, full throttle"), gain, rms(w), rms(w) * gain * SCALE, m);
        }
    }
    if let Some(w) = &bank.brakes {
        let mut b = only_loops(&bank);
        b.brakes = bank.brakes.clone();
        let m = loop_rms(b, 100.0, Some(Controls { throttle: 0.0, brake: 1.0 }), None);
        let gain = v.brakes;
        row("Brakes 100 km/h, full brake", gain, rms(w), rms(w) * gain * SCALE, m);
    }
    let asphalt = 16usize;
    let all = [(16u16, true); 4];
    let front = bank.skid_front.get(asphalt).and_then(Option::as_ref);
    let rear = bank.surfaces.get(asphalt).and_then(|s| s.skid.as_ref());
    if let Some(r) = rear {
        let mut b = only_loops(&bank);
        b.surfaces[asphalt].skid = Some(r.clone());
        let g = skid_level(&r.comp, 0.5).0 * bank.levels.wheels;
        let m = loop_rms(b, 100.0, None, Some([(16, false), (16, false), (16, true), (16, true)]));
        row("Skid rear axle slipping (2 wheels)", g, rms(&r.pcm), rms(&r.pcm) * g * SCALE, m);
    }
    if let Some(f) = front {
        let mut b = only_loops(&bank);
        b.skid_front = vec![None; 31];
        b.skid_front[asphalt] = Some(f.clone());
        let g = skid_level(&f.comp, 0.5).0 * bank.levels.wheels_front;
        let m = loop_rms(b, 100.0, None, Some([(16, true), (16, true), (16, false), (16, false)]));
        row("Skid front axle slipping (2 wheels)", g, rms(&f.pcm), rms(&f.pcm) * g * SCALE, m);
    }
    if let (Some(f), Some(r)) = (front, rear) {
        let mut b = only_loops(&bank);
        b.skid_front = vec![None; 31];
        b.skid_front[asphalt] = Some(f.clone());
        b.surfaces[asphalt].skid = Some(r.clone());
        let gf = skid_level(&f.comp, 0.5).0 * bank.levels.wheels_front;
        let gr = skid_level(&r.comp, 1.0).0 * bank.levels.wheels;
        let m = loop_rms(b, 100.0, None, Some(all));
        let ex = (rms(&f.pcm).powi(2) * gf * gf + rms(&r.pcm).powi(2) * gr * gr).sqrt() * SCALE;
        row("Skid all four wheels slipping", gf + gr, rms(&r.pcm), ex, m);
    }
    let none_slipping = [(16u16, false); 4];
    if let (Some(f), Some(r)) = (front, rear) {
        let mut b = only_loops(&bank);
        b.skid_front = vec![None; 31];
        b.skid_front[asphalt] = Some(f.clone());
        b.surfaces[asphalt].skid = Some(r.clone());
        let m = loop_rms(b, 100.0, None, Some(none_slipping));
        println!("{:<34} measured {m:.5} (must be silent)", "Skid, no wheel slipping");
    }

    println!("\ninterface sounds (peak of the scaled sample = sample x data volume x {SCALE})");
    println!("{:<34} {:>7}", "sound", "peak");
    let names = [
        "Selection", "Valid", "DialogShown", "DialogHidden", "StartChallenge", "ScoreIncrease", "ScoreIncreaseTotal",
        "EditorValid", "PainterSelection", "PainterValid", "Intro1 (SonIntro1)", "Intro2 (SonIntro2)", "Applause", "Finish",
        "NewRecord", "MedalBronze", "MedalSilver", "MedalGold", "MedalNadeo", "Defeat",
    ];
    for (n, p) in names.iter().zip(tmf_audio::ui::load(set)) {
        match p {
            Some(p) => println!("{n:<34} {:>7.4}  ({:.2} s)", peak(&p), p.duration_s()),
            None => println!("{n:<34} missing"),
        }
    }
}
