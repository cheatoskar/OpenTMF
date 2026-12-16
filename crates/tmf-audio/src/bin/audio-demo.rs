//! Audio demo: simulated 0-400 km/h run with gear shifts, checkpoints and finish.
//!
//! `audio-demo --wav out.wav` renders offline (no sound device). Without `--wav` it plays on the
//! default output device at `--volume` (default 0.25); do not use that in automated runs.
//! `--fv --replay <file>` renders the engine of a whole replay lap (feature `fv`); `--no-wheels` turns the
//! physics' per-wheel slip data off (sideways-speed estimate instead).
//! `--levels` renders every sound event and loop alone and compares its level with the volumes of the
//! description files.

use std::path::PathBuf;

#[path = "audio-demo/levels.rs"]
mod levels;

use tmf_audio::{AudioEngine, OfflineEngine, SoundBank};
use tmf_pak::PackSet;
use tmf_scene::{CarState, SimSnapshot};

const RATE: u32 = 48_000;
const TICK_S: f32 = 0.01;

struct Args {
    packs: PathBuf,
    env: String,
    wav: Option<PathBuf>,
    volume: f32,
    fv: bool,
    replay: Option<PathBuf>,
    info: bool,
    levels: bool,
    no_wheels: bool,
    flag_only: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        packs: tmf_paths::find_packs(None).unwrap_or_default(),
        env: "Stadium".into(),
        wav: None,
        volume: 0.25,
        fv: false,
        replay: None,
        info: false,
        levels: false,
        no_wheels: false,
        flag_only: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--packs" => a.packs = value("--packs")?.into(),
            "--env" => a.env = value("--env")?,
            "--wav" => a.wav = Some(value("--wav")?.into()),
            "--volume" => a.volume = value("--volume")?.parse().map_err(|e| format!("{e}"))?,
            "--replay" => a.replay = Some(value("--replay")?.into()),
            "--fv" => a.fv = true,
            "--info" => a.info = true,
            "--levels" => a.levels = true,
            "--no-wheels" => a.no_wheels = true,
            "--flag-only" => a.flag_only = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(a)
}

/// One gear: speed range in km/h and the rpm at its start and end.
const GEARS: [(f32, f32); 6] = [
    (0.0, 75.0),
    (75.0, 135.0),
    (135.0, 195.0),
    (195.0, 260.0),
    (260.0, 330.0),
    (330.0, 400.0),
];
const IDLE_RPM: f32 = 900.0;
const MAX_RPM: f32 = 10_500.0;

fn gear_for(kmh: f32) -> usize {
    GEARS.iter().position(|g| kmh < g.1).unwrap_or(GEARS.len() - 1)
}

fn rpm_for(kmh: f32) -> f32 {
    let (lo, hi) = GEARS[gear_for(kmh)];
    let start = if lo == 0.0 { IDLE_RPM } else { 5200.0 };
    start + (kmh - lo) / (hi - lo) * (MAX_RPM - start)
}

struct Run {
    snapshots: Vec<SimSnapshot>,
    countdown_ticks: usize,
}

/// 3 s countdown standing, 0-400 km/h in 24 s, finish at 27 s, then coasting.
fn simulated_run() -> Run {
    let mut snaps = Vec::new();
    let (mut z, mut kmh) = (0.0f32, 0.0f32);
    let countdown_ticks = 300;
    let total_ticks = 3500;
    let mut shift_until = 0usize;
    let mut last_gear = 0usize;
    for i in 0..total_ticks {
        let t = i as f32 * TICK_S;
        let racing = i >= countdown_ticks;
        let race_t = (t - 3.0).max(0.0);
        let finished = race_t >= 27.0;
        let throttle = racing && !finished;
        if throttle {
            let g = gear_for(kmh);
            if g != last_gear && i > countdown_ticks + 5 {
                shift_until = i + 18;
            }
            last_gear = g;
            let accel = if i < shift_until { 0.0 } else { 62.0 / (1.0 + kmh / 120.0) };
            kmh = (kmh + accel * TICK_S).min(400.0);
        } else if finished {
            kmh = (kmh - 70.0 * TICK_S).max(0.0);
        }
        let ms = kmh / 3.6;
        z += ms * TICK_S;
        let shifting = i < shift_until;
        let rpm = if !racing {
            IDLE_RPM + if i > 250 { (i - 250) as f32 * 40.0 } else { 0.0 }
        } else if shifting {
            rpm_for(kmh) - 1800.0
        } else {
            rpm_for(kmh)
        };
        snaps.push(SimSnapshot {
            tick: i as u64,
            race_time_ms: (race_t * 1000.0) as u64,
            car: CarState {
                position: [0.0, 1.0, z],
                rotation: [0.0, 0.0, 0.0, 1.0],
                linear_velocity: [0.0, 0.0, ms],
                signed_speed: ms,
                gear: gear_for(kmh) as i32 + 1,
                rpm,
                wheel_contact: [true; 4],
                ..Default::default()
            },
            checkpoints_collected: u32::from(race_t >= 9.0) + u32::from(race_t >= 18.0),
            checkpoints_total: 3,
            finish_time_ms: finished.then_some(27_000),
            race_completed: finished,
            ..Default::default()
        });
    }
    Run {
        snapshots: snaps,
        countdown_ticks,
    }
}

fn write_wav(path: &std::path::Path, samples: &[f32]) -> std::io::Result<()> {
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|&s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect();
    let mut f = Vec::with_capacity(44 + data.len());
    f.extend_from_slice(b"RIFF");
    f.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    f.extend_from_slice(b"WAVEfmt ");
    f.extend_from_slice(&16u32.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&2u16.to_le_bytes());
    f.extend_from_slice(&RATE.to_le_bytes());
    f.extend_from_slice(&(RATE * 4).to_le_bytes());
    f.extend_from_slice(&4u16.to_le_bytes());
    f.extend_from_slice(&16u16.to_le_bytes());
    f.extend_from_slice(b"data");
    f.extend_from_slice(&(data.len() as u32).to_le_bytes());
    f.extend_from_slice(&data);
    std::fs::write(path, f)
}

fn report(samples: &[f32]) {
    let frames = samples.len() / 2;
    let peak = samples.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    let rms = (samples.iter().map(|s| f64::from(s * s)).sum::<f64>() / samples.len() as f64).sqrt();
    println!(
        "duration {:.2} s, peak {:.3} ({:.1} dBFS), rms {:.4} ({:.1} dBFS)",
        frames as f32 / RATE as f32,
        peak,
        20.0 * peak.max(1e-9).log10(),
        rms,
        20.0 * rms.max(1e-9).log10()
    );
    let per_second: Vec<String> = samples
        .chunks(2 * RATE as usize * 3)
        .map(|c| {
            let r = (c.iter().map(|s| f64::from(s * s)).sum::<f64>() / c.len() as f64).sqrt();
            format!("{:.0}", 20.0 * r.max(1e-9).log10())
        })
        .collect();
    println!("rms per 3 s window (dBFS): {}", per_second.join(" "));
}

fn print_bank(bank: &SoundBank) {
    println!("environment {}, max rpm {}", bank.environment, bank.max_rpm);
    for l in &bank.engine {
        println!(
            "  engine {:?} vol {} fade {:?} pitch {:?} over {:?}, {:.2} s @ {} Hz",
            l.comp.sample.as_deref().unwrap_or("?"),
            l.comp.volume,
            l.comp.fade,
            l.comp.pitch,
            l.comp.pitch_range,
            l.pcm.duration_s(),
            l.pcm.rate
        );
    }
    for n in &bank.notes {
        println!("  note: {n}");
    }
}

type Ground = [(u16, bool); 4];
type Slip = [tmf_scene::WheelSlip; 4];
type ReplayRun = (Vec<SimSnapshot>, Vec<Option<Ground>>, Vec<Option<Slip>>);

fn drive(
    engine: &mut OfflineEngine,
    snaps: &[SimSnapshot],
    grounds: &[Option<Ground>],
    slips: &[Option<[tmf_scene::WheelSlip; 4]>],
    countdown_ticks: usize,
    out: &mut Vec<f32>,
) {
    let per_tick = (RATE as f32 * TICK_S) as usize;
    for (i, s) in snaps.iter().enumerate() {
        match grounds.get(i).copied().flatten() {
            Some(g) => engine.set_wheels(&g, &s.car.wheel_contact),
            None => engine.clear_wheels(),
        }
        match slips.get(i).copied().flatten() {
            Some(sl) => engine.set_wheel_slip(&sl),
            None => engine.clear_wheel_slip(),
        }
        if i % 100 == 0 && i < countdown_ticks {
            engine.countdown(3 - (i / 100) as u8);
        }
        if i == countdown_ticks {
            engine.countdown(0);
        }
        engine.update(s);
        engine.render(per_tick, out);
    }
}

#[cfg(feature = "fv")]
fn replay_snapshots(
    packs: &std::path::Path,
    replay: &std::path::Path,
) -> Result<ReplayRun, String> {
    use tmf_physics::ForeverSimulation;
    use tmf_scene::{Mode, Simulation};
    let mut sim = ForeverSimulation::open(packs, replay, Mode::Replay).map_err(|e| e.to_string())?;
    let mut out = vec![sim.snapshot().map_err(|e| e.to_string())?];
    let mut grounds = vec![sim.wheel_ground()];
    let mut slips = vec![sim.wheel_slip()];
    let (mut turbo_prev, mut turbo_starts) = (0u8, Vec::new());
    loop {
        let s = sim.step(1).map_err(|e| e.to_string())?;
        let turbo = sim.turbo_type().unwrap_or(0);
        if turbo != 0 && turbo != turbo_prev {
            turbo_starts.push((s.tick, turbo));
        }
        turbo_prev = turbo;
        let done = s.race_completed;
        out.push(s);
        grounds.push(sim.wheel_ground());
        slips.push(sim.wheel_slip());
        if done || out.len() > 60_000 {
            break;
        }
    }
    println!("turbo starts (tick, type): {turbo_starts:?}");
    if let Ok(path) = std::env::var("AUDIO_TRACE") {
        let mut t = String::from("tick,speed,rpm,gear,wheels_in_contact
");
        for s in &out {
            let c = s.car.wheel_contact.iter().filter(|&&c| c).count();
            t += &format!("{},{:.2},{:.0},{},{}
", s.tick, s.car.signed_speed, s.car.rpm, s.car.gear, c);
        }
        let _ = std::fs::write(path, t);
    }
    let last = out.last().cloned().unwrap();
    let last_ground = grounds.last().copied().flatten();
    let last_slip = slips.last().copied().flatten();
    for k in 1..=200u64 {
        let mut s = last.clone();
        s.tick += k;
        out.push(s);
        grounds.push(last_ground);
        slips.push(last_slip);
    }
    Ok((out, grounds, slips))
}

/// How the physics' slip flags behave over a run: share of ticks per wheel and in total, at which speeds.
#[cfg(feature = "fv")]
fn slip_stats(snaps: &[SimSnapshot], grounds: &[Option<Ground>]) {
    let (mut any, mut per_wheel, mut n) = (0usize, [0usize; 4], 0usize);
    let (mut slow, mut fast) = (0usize, 0usize);
    let mut runs = 0usize;
    let mut prev = false;
    for (s, g) in snaps.iter().zip(grounds) {
        let Some(g) = g else { continue };
        n += 1;
        let sl: Vec<bool> = (0..4).map(|i| g[i].1 && s.car.wheel_contact[i]).collect();
        for i in 0..4 {
            per_wheel[i] += usize::from(sl[i]);
        }
        let a = sl.iter().any(|&b| b);
        any += usize::from(a);
        runs += usize::from(a && !prev);
        prev = a;
        if a {
            if s.car.signed_speed.abs() < 1.0 {
                slow += 1;
            } else {
                fast += 1;
            }
        }
    }
    let mut lat: Vec<f32> = snaps
        .iter()
        .zip(grounds)
        .filter(|(s, g)| g.is_some_and(|g| (0..4).any(|i| g[i].1 && s.car.wheel_contact[i])))
        .map(|(s, _)| tmf_audio::model::lateral_speed(s.car.linear_velocity, tmf_audio::tracker::right(s.car.rotation)))
        .collect();
    lat.sort_by(f32::total_cmp);
    if !lat.is_empty() {
        let q = |p: f32| lat[((lat.len() - 1) as f32 * p) as usize];
        let share = |t: f32| 100.0 * lat.iter().filter(|&&l| l * 0.5 >= t).count() as f32 / lat.len() as f32;
        println!(
            "sideways speed while flagged (m/s): median {:.2}, p10 {:.2}, p90 {:.2}; slip variable (x0.5) at or above 0.3: {:.0} %, 0.9: {:.0} %",
            q(0.5), q(0.1), q(0.9), share(0.3), share(0.9)
        );
    }
    let pct = |v: usize| 100.0 * v as f32 / n.max(1) as f32;
    println!(
        "slip flags over {n} ticks: any wheel {:.1} % in {runs} runs, per wheel FL/FR/RR/RL {:.1}/{:.1}/{:.1}/{:.1} %, below 1 m/s {:.2} %, above {:.1} %",
        pct(any), pct(per_wheel[0]), pct(per_wheel[1]), pct(per_wheel[2]), pct(per_wheel[3]), pct(slow), pct(fast)
    );
}

/// Surface ids the physics reports under wheels with contact (wheel-ticks), with the sound slot each maps to.
#[cfg(feature = "fv")]
fn surface_stats(bank: &SoundBank, snaps: &[SimSnapshot], grounds: &[Option<Ground>]) {
    let mut counts: std::collections::BTreeMap<u16, (usize, usize)> = Default::default();
    for (s, g) in snaps.iter().zip(grounds) {
        let Some(g) = g else { continue };
        for w in 0..4 {
            if s.car.wheel_contact[w] && g[w].0 != u16::MAX {
                let e = counts.entry(g[w].0).or_default();
                e.0 += 1;
                e.1 += usize::from(g[w].1);
            }
        }
    }
    let on: Vec<bool> = snaps
        .iter()
        .zip(grounds)
        .map(|(s, g)| g.is_some_and(|g| (0..4).filter(|&w| s.car.wheel_contact[w] && g[w].0 == 6).count() >= 2))
        .collect();
    let (mut spans, mut start, mut last) = (Vec::new(), None, 0usize);
    for (i, &o) in on.iter().enumerate() {
        if o {
            start.get_or_insert(i);
            last = i;
        } else if let Some(a) = start.filter(|_| i - last > 30) {
            if last - a >= 100 {
                spans.push((a as f32 * TICK_S, last as f32 * TICK_S));
            }
            start = None;
        }
    }
    if let Some(a) = start.filter(|&a| last - a >= 100) {
        spans.push((a as f32 * TICK_S, last as f32 * TICK_S));
    }
    println!("dirt spans (>= 2 wheels on id 6, >= 1 s), seconds: {spans:?}");
    for (id, (n, sliding)) in counts {
        let slot = tmf_audio::model::surface_slot(id as u8, |s| bank.surfaces[s].texture.is_some());
        let skid = tmf_audio::model::skid_slot(id as u8, |s| bank.surfaces[s].skid.is_some() || bank.skid_front.get(s).is_some_and(Option::is_some));
        let file = bank.surfaces[slot].texture.as_ref().and_then(|l| l.comp.sample.clone()).unwrap_or_default();
        println!("surface id {id}: {n} wheel-ticks ({sliding} sliding) -> slot {slot} {file}, skid slot {skid}");
    }
}

/// How loud the skid would be per tick: flag only (audio3: a flagged wheel above 1 m/s car speed is fully
/// audible) against the slip envelope (ratio gate, sideways speed loudness); the latter only when slip data is on.
#[cfg(feature = "fv")]
fn skid_stats(
    snaps: &[SimSnapshot],
    grounds: &[Option<Ground>],
    slips: &[Option<[tmf_scene::WheelSlip; 4]>],
    fade: [f32; 4],
) {
    let mut env = [tmf_audio::model::WheelSkid::default(); 4];
    let mut flag_levels = Vec::new();
    let mut new_levels = Vec::new();
    let (mut ratios, mut speeds) = (Vec::new(), Vec::new());
    let mut zones = [0usize; 4];
    for ((s, g), sl) in snaps.iter().zip(grounds).zip(slips) {
        let moving = s.car.signed_speed.abs() > 1.0;
        let mut flag_sum = 0.0f32;
        let mut new_sum = 0.0f32;
        for w in 0..4 {
            let touching = moving && s.car.wheel_contact[w] && g.is_some_and(|g| g[w].0 != u16::MAX);
            let flagged = touching && g.is_some_and(|g| g[w].1);
            flag_sum += f32::from(u8::from(flagged));
            let (ratio, speed) = sl.map_or((0.0, 0.0), |sl| (sl[w].ratio, sl[w].speed));
            new_sum += env[w].step(TICK_S, touching, ratio, speed, fade);
            if flagged && sl.is_some() {
                ratios.push(ratio);
                speeds.push(speed);
                let x = speed / tmf_audio::model::SKID_SPEED_UNIT;
                zones[if x < fade[0] { 0 } else if x < fade[1] { 1 } else if x <= fade[2] { 2 } else { 3 }] += 1;
            }
        }
        flag_levels.push(flag_sum);
        new_levels.push(new_sum);
    }
    let n = snaps.len().max(1) as f32;
    let share = |v: &[f32], t: f32| 100.0 * v.iter().filter(|&&x| x > t).count() as f32 / n;
    let q = |v: &mut Vec<f32>, p: f32| {
        v.sort_by(f32::total_cmp);
        if v.is_empty() { 0.0 } else { v[((v.len() - 1) as f32 * p) as usize] }
    };
    println!("skid, ticks with total wheel level above 0.1 / 0.5 / 1.0 (of 4 wheels): flag only {:.1} / {:.1} / {:.1} %", share(&flag_levels, 0.1), share(&flag_levels, 0.5), share(&flag_levels, 1.0));
    if slips.iter().any(Option::is_some) {
        println!("skid, same with slip envelope: {:.1} / {:.1} / {:.1} %", share(&new_levels, 0.1), share(&new_levels, 0.5), share(&new_levels, 1.0));
        let mut nl: Vec<f32> = new_levels.iter().copied().filter(|&x| x > 0.1).collect();
        let mut fl: Vec<f32> = flag_levels.iter().copied().filter(|&x| x > 0.1).collect();
        println!(
            "skid level while audible (sum over wheels), p10/p50/p90: flag only {:.2}/{:.2}/{:.2}, envelope {:.2}/{:.2}/{:.2}",
            q(&mut fl, 0.1), q(&mut fl, 0.5), q(&mut fl, 0.9), q(&mut nl, 0.1), q(&mut nl, 0.5), q(&mut nl, 0.9)
        );
        let total: usize = zones.iter().sum();
        let z = |i: usize| 100.0 * zones[i] as f32 / total.max(1) as f32;
        println!(
            "flagged wheel-ticks by fade zone of speed/{} (fade {:?}): silent {:.1} %, ramp {:.1} %, full {:.1} %, fade-out range {:.1} % (not applied)",
            tmf_audio::model::SKID_SPEED_UNIT, fade, z(0), z(1), z(2), z(3)
        );
        let bucket = |v: &[f32]| {
            let edges = [0.0f32, 0.1, 0.5, 1.5, 3.0, f32::MAX];
            (0..5)
                .map(|i| format!("{:.1}", 100.0 * v.iter().filter(|&&x| x > edges[i] && x <= edges[i + 1] || i == 0 && x <= 0.0).count() as f32 / n))
                .collect::<Vec<_>>()
                .join(" / ")
        };
        println!("tick share by summed wheel level <=0.1 / 0.1-0.5 / 0.5-1.5 / 1.5-3 / >3 (%): flag only {}", bucket(&flag_levels));
        println!("  same, envelope {}", bucket(&new_levels));
        println!(
            "flagged wheel-ticks: sideways speed p10/p50/p90 {:.2}/{:.2}/{:.2} m/s, ratio p10/p50/p90 {:.2}/{:.2}/{:.2}",
            q(&mut speeds, 0.1), q(&mut speeds, 0.5), q(&mut speeds, 0.9), q(&mut ratios, 0.1), q(&mut ratios, 0.5), q(&mut ratios, 0.9)
        );
    }
}

/// Events the tracker derives from the run, with their times, and the peak the mix reaches in the 0.4 s after each.
#[cfg(feature = "fv")]
fn event_log(snaps: &[SimSnapshot], mix: &[f32]) {
    let mut tracker = tmf_audio::tracker::Tracker::new();
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for s in snaps {
        let mut ev = Vec::new();
        tracker.step(s, None, &mut ev);
        for e in ev {
            let t = s.tick as f32 * TICK_S;
            let from = ((t * RATE as f32) as usize * 2).min(mix.len());
            let to = (from + (0.4 * RATE as f32) as usize * 2).min(mix.len());
            let peak = mix[from..to].iter().fold(0.0f32, |a, &b| a.max(b.abs()));
            let key = format!("{e:?}").split('(').next().unwrap_or("").to_string();
            *counts.entry(key.clone()).or_default() += 1;
            if !matches!(e, tmf_audio::Event::Impact(_) | tmf_audio::Event::Landing(_) | tmf_audio::Event::GearChange)
                || counts[&key] <= 3
            {
                println!("  t {t:7.2} s  {e:?}  mix peak after {peak:.3}");
            }
        }
    }
    println!("event counts: {counts:?}");
}

fn main() -> Result<(), String> {
    let args = parse_args()?;
    let set = PackSet::open(&args.packs).map_err(|e| e.to_string())?;
    let t = std::time::Instant::now();
    let bank = SoundBank::load(&set, &args.env)?;
    println!("sounds loaded in {:.2} s", t.elapsed().as_secs_f32());
    if args.info {
        print_bank(&bank);
    }
    if args.levels {
        levels::run(&set, bank);
        return Ok(());
    }

    if args.fv {
        #[cfg(feature = "fv")]
        {
            let replay = args.replay.clone().ok_or("--fv needs --replay")?;
            let wav = args.wav.clone().ok_or("--fv needs --wav")?;
            let (snaps, mut grounds, mut slips) = replay_snapshots(&args.packs, &replay)?;
            if args.no_wheels {
                grounds.iter_mut().for_each(|g| *g = None);
            }
            if args.flag_only || args.no_wheels {
                slips.iter_mut().for_each(|s| *s = None);
            }
            skid_stats(&snaps, &grounds, &slips, bank.skid_fade());
            println!("{} ticks from the replay", snaps.len());
            slip_stats(&snaps, &grounds);
            surface_stats(&bank, &snaps, &grounds);
            let rpm = snaps.iter().map(|s| s.car.rpm);
            let gears: std::collections::BTreeSet<i32> = snaps.iter().map(|s| s.car.gear).collect();
            println!(
                "rpm {:.0}..{:.0}, gears {gears:?}, top speed {:.0} km/h",
                rpm.clone().fold(f32::MAX, f32::min),
                rpm.fold(0.0, f32::max),
                snaps.iter().map(|s| s.car.signed_speed.abs()).fold(0.0, f32::max) * 3.6
            );
            let mut engine = OfflineEngine::from_bank(bank, RATE);
            engine.set_auto_events(true);
            let mut out = Vec::new();
            let start_ticks = 0;
            drive(&mut engine, &snaps, &grounds, &slips, start_ticks, &mut out);
            report(&out);
            event_log(&snaps, &out);
            write_wav(&wav, &out).map_err(|e| e.to_string())?;
            println!("wrote {}", wav.display());
            return Ok(());
        }
        #[cfg(not(feature = "fv"))]
        return Err("built without feature `fv`".into());
    }

    let run = simulated_run();
    if let Some(wav) = &args.wav {
        let mut engine = OfflineEngine::from_bank(bank, RATE);
        let mut out = Vec::new();
        drive(&mut engine, &run.snapshots, &[], &[], run.countdown_ticks, &mut out);
        report(&out);
        write_wav(wav, &out).map_err(|e| e.to_string())?;
        println!("wrote {}", wav.display());
        return Ok(());
    }

    let mut engine = AudioEngine::new(&set, &args.env)?;
    engine.set_volumes(tmf_audio::Volumes {
        master: args.volume,
        engine: 1.0,
        effects: 1.0,
        music: 0.5,
    });
    println!("playing on {} @ {} Hz, master {}", engine.device, engine.sample_rate, args.volume);
    let start = std::time::Instant::now();
    for (i, s) in run.snapshots.iter().enumerate() {
        if i % 100 == 0 && i < run.countdown_ticks {
            engine.countdown(3 - (i / 100) as u8);
        }
        if i == run.countdown_ticks {
            engine.countdown(0);
        }
        engine.update(s);
        let due = std::time::Duration::from_secs_f32((i + 1) as f32 * TICK_S);
        if let Some(wait) = due.checked_sub(start.elapsed()) {
            std::thread::sleep(wait);
        }
    }
    std::thread::sleep(std::time::Duration::from_secs(2));
    Ok(())
}
