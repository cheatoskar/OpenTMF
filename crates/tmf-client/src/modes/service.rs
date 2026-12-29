//! The race for a tool that has no window: tracks are driven by plans and photographed exactly as in the game.
//! `tmf-client --track-service <word>` reads one request per line (JSON) and answers each with the line `<word> <JSON>`; all
//! other lines are the usual notes of the client. It opens no window and no connection, looks for no settings and writes no
//! file. Used by `opentmf-map-mcp` (crate `tmf-map-mcp`).

mod drive;
mod studio;

use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use glam::Vec3;
use serde_json::{Value, json};

use crate::camera;
use drive::Race;
use studio::{Eye, Shot, Studio, When};

const MAX_REQUEST: u64 = 2 * 1024 * 1024;
const MAX_PICTURES: usize = 8;

/// `None`: the client was started to play.
pub fn asked(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<ExitCode> {
    if args.next()? != "--track-service" {
        return None;
    }
    let word = args.next().and_then(|w| w.into_string().ok()).filter(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric()));
    let Some(word) = word else {
        eprintln!("usage: --track-service <word>");
        return Some(ExitCode::from(2));
    };
    tmf_track3d::pieces::physics::install();
    let (mut input, mut studio) = (std::io::stdin().lock(), None);
    loop {
        let mut line = Vec::new();
        match input.by_ref().take(MAX_REQUEST).read_until(b'\n', &mut line) {
            Ok(n) if n > 0 && line.last() == Some(&b'\n') => {}
            _ => return Some(ExitCode::SUCCESS),
        }
        // Damaged tracks reach code that was written for the game's own files.
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| answer(&line, &mut studio)));
        let broken = done.is_err();
        let answer = match done.unwrap_or_else(|_| Err("the game failed inside".into())) {
            Ok(v) => v,
            Err(e) => json!({"error": e}),
        };
        let mut out = std::io::stdout().lock();
        // On a line of its own, whatever stands before it.
        if writeln!(out, "\n{word} {answer}").and_then(|()| out.flush()).is_err() || broken {
            return Some(ExitCode::FAILURE);
        }
    }
}

struct Request {
    track: PathBuf,
    packs: PathBuf,
    /// Empty: only pictures.
    plan: String,
    cars: usize,
    /// How far a portal shot goes (m); 0: as far as one sees.
    reach: u16,
    /// Ticks between two lines of the course.
    every: u32,
    shots: Vec<Shot>,
    size: (u32, u32),
}

fn point(v: &Value, key: &str) -> Result<Vec3, String> {
    let list = v.get(key).and_then(Value::as_array).filter(|a| a.len() == 3);
    let v: Option<Vec<f32>> = list.and_then(|a| a.iter().map(|v| v.as_f64().map(|v| v as f32).filter(|v| v.abs() < 1.0e5)).collect());
    v.map(|v| Vec3::from_slice(&v)).ok_or_else(|| format!("`{key}` has to be three numbers in metres"))
}

fn shot(v: &Value, cars: usize) -> Result<Shot, String> {
    let of = |w| match w {
        "behind" => Some(camera::CAM1_BEHIND),
        "close" => Some(camera::CAM2_CLOSE),
        "inside" => Some(camera::CAM3_INTERNAL),
        _ => None,
    };
    let eye = match v.get("camera").and_then(Value::as_str) {
        Some(c) => {
            let car = v.get("car").map_or(Some(1), Value::as_u64).filter(|n| (1..=cars as u64).contains(n)).ok_or("there is no such car")?;
            Eye::Of(car as usize - 1, of(c).ok_or("`camera` is behind, close or inside")?)
        }
        None => {
            let (mut from, to) = (point(v, "eye")?, point(v, "target")?);
            if from.distance(to) < 0.01 {
                return Err("`eye` and `target` are the same place".into());
            }
            // Straight up or down has no upper edge of the picture; a trace beside it has.
            if (to - from).normalize().y.abs() > 0.99999 {
                from.z -= from.distance(to) * 0.005;
            }
            Eye::Free { from, to, fov: (v.get("fov").and_then(Value::as_f64).unwrap_or(60.0).clamp(10.0, 120.0) as f32).to_radians() }
        }
    };
    let when = match v.get("at") {
        None | Some(Value::Null) => When::Start,
        Some(Value::String(s)) if s == "end" => When::End,
        Some(n) => When::At((n.as_f64().filter(|s| (0.0..=600.0).contains(s)).ok_or("`at` is a time of the race in seconds or `end`")? * 1000.0) as u64),
    };
    let open = v.get("open").and_then(Value::as_f64).map(|o| o.clamp(0.0, 1.0) as f32);
    if open.is_some() && when != When::Start {
        return Err("`open` is for pictures without a time: during a drive the gates and lifts are where the rules put them".into());
    }
    Ok(Shot { eye, when, open })
}

impl Request {
    fn read(line: &[u8]) -> Result<Request, String> {
        let v: Value = serde_json::from_slice(line).map_err(|e| e.to_string())?;
        let path = |key: &str| v.get(key).and_then(Value::as_str).map(PathBuf::from).ok_or_else(|| format!("`{key}` is missing"));
        let list = |key: &str| v.get(key).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        let number = |key: &str| v.get(key).and_then(Value::as_u64).unwrap_or(0);
        let plan = v.get("plan").and_then(Value::as_str).unwrap_or("").to_string();
        let cars = v.get("cars").and_then(Value::as_u64).map_or_else(|| drive::cars_of(&plan), |n| n.min(99) as usize);
        if !(1..=drive::MAX_CARS).contains(&cars) {
            return Err(format!("1 to {} cars", drive::MAX_CARS));
        }
        if list("pictures").len() > MAX_PICTURES {
            return Err(format!("at most {MAX_PICTURES} pictures at once"));
        }
        let mut shots = list("pictures").iter().map(|p| shot(p, cars)).collect::<Result<Vec<_>, _>>()?;
        if !plan.trim().is_empty() && shots.iter().any(|s| s.open.is_some()) {
            return Err("`open` is for pictures without a drive".into());
        }
        // Chosen gates stay as they are for the rest of the race.
        shots.sort_by_key(|s| s.open.is_some());
        let side = |i: usize, usual: u64| v.pointer(&format!("/size/{i}")).and_then(Value::as_u64).unwrap_or(usual);
        let size = (side(0, 960).clamp(160, 1920) as u32, side(1, 540).clamp(90, 1080) as u32);
        Ok(Request { track: path("track")?, packs: path("packs")?, plan, cars, reach: number("reach").min(1000) as u16, every: number("every").min(60_000) as u32, shots, size })
    }
}

fn answer(line: &[u8], studio: &mut Option<Studio>) -> Result<Value, String> {
    let r = Request::read(line)?;
    let portals = drive::begin(&r.track, r.cars, r.reach);
    let (sims, scene, triggers) = drive::simulations(&r.track, &r.packs, r.cars)?;
    let mut race = Race::new(&r.track, &portals, sims, &scene, &triggers, &r.plan, r.every)?;
    let seat = Race::seat(&r.track);
    let mut stage = None;
    if !r.shots.is_empty() {
        if studio.is_none() {
            *studio = Some(Studio::open(&r.packs)?);
        }
        let s = studio.as_ref().ok_or("no graphics card")?;
        let mut st = s.stage(&r.track, &scene, &mut race, r.size)?;
        st.follow(&race, seat, &r.shots);
        stage = Some(st);
    }
    let mut pictures: Vec<Option<Value>> = vec![None; r.shots.len()];
    take(&r.shots, &mut pictures, &mut stage, &mut race, |w| w == When::Start)?;
    if race.cars.iter().any(drive::Car::has_plan) {
        while !race.is_over() {
            race.step(seat)?;
            let waits = r.shots.iter().zip(&pictures).any(|(s, p)| p.is_none() && s.when != When::Start);
            if let Some(st) = stage.as_mut().filter(|_| waits) {
                st.tick(&mut race);
                let now = race.cars.iter().map(|c| c.now.race_time_ms).max().unwrap_or(0);
                take(&r.shots, &mut pictures, &mut stage, &mut race, |w| matches!(w, When::At(ms) if ms <= now))?;
            }
        }
        take(&r.shots, &mut pictures, &mut stage, &mut race, |w| w == When::End)?;
    }
    let cars: Vec<Value> = race.cars.iter().map(|c| json!({
        "finish_ms": c.now.finish_time_ms,
        "race_ms": c.now.race_time_ms,
        "failed": c.failed,
        "done": c.is_done(),
        "checkpoints": c.now.checkpoints_collected,
        "checkpoints_total": c.now.checkpoints_total,
        "respawns": c.now.respawn_count,
        "falls": c.falls,
        "tried": c.tried,
        "trace": c.trace(),
        "run": c.run(),
    })).collect();
    let pictures: Vec<Value> = pictures.into_iter().map(|p| p.unwrap_or_else(|| json!({"text": "not taken: the drive was over before this time"}))).collect();
    Ok(json!({
        "cars": cars,
        "team_ms": race.team_ms(),
        "log": race.log,
        "timeout": race.tick >= drive::MAX_TICKS,
        "items": race.used_items(),
        "start_ticks": crate::modes::portal::run::BEFORE,
        "pictures": pictures,
    }))
}

fn take(shots: &[Shot], done: &mut [Option<Value>], stage: &mut Option<studio::Stage>, race: &mut Race, now: impl Fn(When) -> bool) -> Result<(), String> {
    let Some(stage) = stage else { return Ok(()) };
    for (s, d) in shots.iter().zip(done.iter_mut()).filter(|(s, d)| d.is_none() && now(s.when)) {
        let (png, text) = stage.picture(race, s)?;
        *d = Some(json!({"png": base64(&png), "text": text}));
    }
    Ok(())
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_that_plays_is_no_service() {
        let args = |a: &[&str]| a.iter().map(std::ffi::OsString::from).collect::<Vec<_>>().into_iter();
        assert!(asked(args(&[])).is_none() && asked(args(&["--live", "--track-service", "a"])).is_none());
        assert!(asked(args(&["--track-service"])).is_some() && asked(args(&["--track-service", "a b"])).is_some());
    }

    #[test]
    fn requests_have_limits() {
        let read = |mut more: Value| {
            more["track"] = json!("a");
            more["packs"] = json!("b");
            Request::read(more.to_string().as_bytes())
        };
        let r = read(json!({"pictures": [{"eye": [0, 9, 0], "target": [0, 0, 0], "open": 0.5}, {"camera": "inside"}], "size": [99999, 1]})).unwrap();
        assert_eq!((r.size, r.shots[0].eye), ((1920, 90), Eye::Of(0, camera::CAM3_INTERNAL)), "chosen gates come last");
        let own = json!({"camera": "inside"});
        for bad in [
            json!({"cars": 0}),
            json!({"cars": 5}),
            json!({"pictures": vec![own.clone(); 9]}),
            json!({"pictures": [{"camera": "above"}]}),
            json!({"pictures": [{"camera": "close", "car": 2}]}),
            json!({"pictures": [{"eye": [0, 0], "target": [0, 0, 0]}]}),
            json!({"pictures": [{"eye": [0, 0, 0], "target": [0, 0, 0]}]}),
            json!({"pictures": [{"camera": "close", "at": 1e9}]}),
            json!({"pictures": [{"camera": "close", "at": 1, "open": 1}]}),
            json!({"plan": "gas 1", "pictures": [{"camera": "close", "open": 1}]}),
        ] {
            assert!(read(bad.clone()).is_err(), "{bad}");
        }
        assert!(Request::read(b"{}").is_err() && Request::read(b"nothing").is_err());
    }
}
