//! What rolls, on the tracks of the campaign: every replay of its author is driven, and from many places of it something is
//! let loose. `cargo test -p tmf-client --features fv -- --ignored --nocapture ride`; `TMF_RIDE=B13,C15` picks tracks.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use glam::{Quat, Vec3};
use tmf_audio::kart::KartSound;
use tmf_modes::items::{Item, Walls};
use tmf_modes::PlayerTick;
use tmf_scene::{Mode, Simulation};

use super::car::motion_of;
use super::items::Items;
use super::*;
use crate::sim_thread::Frame;

/// Where the track is and how its author drove it, tick by tick.
pub(super) struct Drive {
    pub name: String,
    pub scene: RenderScene,
    pub faces: Arc<Faces>,
    pub ticks: Vec<PlayerTick>,
    pub frames: Vec<Frame>,
}

pub(super) fn packs() -> PathBuf {
    tmf_paths::find_packs(None).expect("installed game")
}

/// The replays of the campaign, by the names in `TMF_RIDE` or `usual`.
pub(super) fn replays(usual: &str) -> Vec<PathBuf> {
    let wanted = std::env::var("TMF_RIDE").unwrap_or_else(|_| usual.into());
    let root = tmf_paths::game_dir_of(&packs()).join("GameData/Tracks/Campaigns/Nations");
    let mut all: Vec<PathBuf> = std::fs::read_dir(root).unwrap().flatten().filter_map(|d| std::fs::read_dir(d.path()).ok()).flatten().flatten().map(|f| f.path()).collect();
    all.retain(|p| {
        let name = p.file_name().unwrap().to_string_lossy().to_lowercase();
        name.ends_with(".replay.gbx") && (wanted == "all" || wanted.split(',').any(|w| name.starts_with(&w.to_lowercase())))
    });
    all.sort_by_key(|p| p.file_name().unwrap().to_owned());
    assert!(!all.is_empty(), "no replay for {wanted}");
    all
}

pub(super) fn drive(file: &Path) -> Drive {
    let mut sim = tmf_physics::ForeverSimulation::open(&packs(), file, Mode::Replay).unwrap();
    let scene = sim.render_scene().unwrap();
    let (mut ticks, mut frames) = (Vec::new(), Vec::new());
    for _ in 0..30_000 {
        let s = sim.step(1).unwrap();
        let surface = sim.wheel_ground();
        let ground = std::array::from_fn(|i| s.car.wheel_contact[i].then(|| surface.map_or(0, |g| g[i].0)));
        ticks.push(PlayerTick { motion: motion_of(&sim, &s.car), ground, progress: s.checkpoints_collected + s.laps_completed, respawns: s.respawn_count, finish_ms: None, button: false, burned: 0 });
        let done = s.race_completed;
        frames.push(Frame::capture(&sim, s));
        if done {
            break;
        }
    }
    let faces = Faces::of(&scene);
    Drive { name: file.file_name().unwrap().to_string_lossy().split('.').next().unwrap().into(), scene, faces, ticks, frames }
}

#[derive(Default, Debug)]
struct Sum {
    flights: u32,
    ticks: u32,
    /// Nothing under it, beside it or over it within the reach of the picture.
    air: u32,
    /// In the air although the car of the author had its wheels on the road there.
    lost: u32,
    /// Its way of one tick goes through a face.
    through: u32,
    /// Sent back by what the car drove over.
    turned: u32,
    /// Middle and largest distance of the model from the road, and the largest step aside from its way.
    off: f32,
    off_most: f32,
    hop: f32,
    /// Ended within 0.3 s.
    short: u32,
    /// Bounced off a wall, and how far the way after it was at most from the mirrored one, in degrees.
    bounced: u32,
    skew: f32,
    /// Longest time at less than a tenth of its first speed, in ticks.
    stuck: u32,
    still: u32,
}

/// Lets `item` go at tick `from` and follows it to its end.
fn follow(d: &Drive, near: &Near, item: Item, from: usize, sum: &mut Sum, talk: bool) {
    let mut out = tmf_modes::Outcome::default();
    let seeks = matches!(item, Item::Tracer | Item::Comet);
    // Who follows needs somebody ahead whose way is known.
    const LEAD: usize = 200;
    let players = if seeks { 2 } else { 1 };
    let mut g = Game::new(players, 1).with_items(Vec::new(), Some(d.faces.clone()));
    if seeks {
        for t in from - LEAD..from {
            g.tick(&[Some(d.ticks[t - LEAD]), Some(d.ticks[t])], &mut out);
        }
    }
    g.give(0, item);
    let mut press = d.ticks[if seeks { from - LEAD } else { from }];
    press.button = true;
    g.tick(&[Some(press), Some(d.ticks[from])][..players], &mut out);
    if g.view().shots.is_empty() {
        return;
    }
    sum.flights += 1;
    let face = Items::new(Some(d.faces.clone()), 1);
    let mut old: Option<(Vec3, Vec3)> = None;
    let (mut n, mut first, mut bounce) = (0, 0.0f32, None::<(Vec3, Vec3)>);
    sum.still = 0;
    while let Some((_, a, b)) = g.view().shots.first().copied() {
        let (a, b) = (Vec3::from_array(a), Vec3::from_array(b));
        n += 1;
        sum.ticks += 1;
        let shown = face.ground(b);
        let (road, wheels, passed) = near.at(d, b);
        match shown {
            Some((p, n)) => {
                let off = (b - p).dot(n).abs();
                sum.off += off;
                sum.off_most = sum.off_most.max(off);
            }
            None => {
                sum.air += 1;
                if passed && wheels {
                    sum.lost += 1;
                    if talk {
                        println!("  {item:?} from {from}: at {n} in the air at {b:.1}, the car had its wheels down at {road:.1}");
                    }
                }
            }
        }
        if a.distance(b) > 1e-3 && d.faces.face(a.to_array(), b.to_array()).is_some_and(|(s, _)| (0.02..0.98).contains(&s)) {
            sum.through += 1;
        }
        if let Some((from_, to)) = old {
            let (was, is) = (to - from_, b - a);
            let wall = if was.length() > 0.1 { d.faces.face((a - was * 0.5).to_array(), (a + was.normalize() * 2.5).to_array()).map(|(_, n)| Vec3::from_array(n)).filter(|n| n.dot(is) > 0.0) } else { None };
            // The way of the tick of a bounce has a corner in it; the next one is straight again.
            if let Some((n, before)) = bounce.take() {
                let up = face.ground(b).map_or(Vec3::Y, |g| g.1);
                let n = n.reject_from(up).normalize_or_zero();
                let mirror = before - n * 2.0 * before.dot(n);
                let skew = mirror.reject_from(up).angle_between(is.reject_from(up)).to_degrees();
                if talk && skew > 15.0 {
                    println!("  {item:?} from {from}: at {} skewed by {skew:.0}: {before:.2} off {n:.2} -> {is:.2}, up {up:.2}, at {b:.1}", sum.still);
                }
                sum.skew = sum.skew.max(skew);
            }
            match wall.filter(|n| was.normalize().angle_between(is.normalize_or_zero()) > 0.05 && face.ground(a).is_some_and(|g| g.1.dot(*n) < 0.5)) {
                Some(n) if !seeks => {
                    sum.bounced += 1;
                    bounce = Some((n, was));
                }
                _ => sum.hop = sum.hop.max((is - was).length()),
            }
            sum.still = if is.length() < 0.1 * first { sum.still + 1 } else { 0 };
            sum.stuck = sum.stuck.max(sum.still);
            if talk && sum.still == 10 {
                println!("  {item:?} from {from}: at {n} stands still at {b:.2}, its way before {was:.3}");
            }
            if was.length() > 0.1 && is.length() > 0.1 && was.normalize().dot(is.normalize()) < -0.3 && passed && wheels && near.on_the_way(d, b, is) {
                sum.turned += 1;
                if talk {
                    println!("  {item:?} from {from}: at {n} turned back at {b:.1}: {was:.2} -> {is:.2}");
                }
            }
        }
        first = first.max(if old.is_none() { a.distance(b) } else { 0.0 });
        old = Some((a, b));
        if seeks {
            let Some(t) = d.ticks.get(from + n as usize) else { break };
            g.tick(&[None, Some(*t)], &mut out);
        } else {
            g.tick(&[None], &mut out);
        }
    }
    sum.short += u32::from(n < 30);
}

/// Which ticks of the drive are near a point.
struct Near(std::collections::HashMap<[i32; 3], Vec<usize>>);

const NEAR: f32 = 4.0;

impl Near {
    fn new(d: &Drive) -> Near {
        let mut map: std::collections::HashMap<[i32; 3], Vec<usize>> = Default::default();
        for (i, t) in d.ticks.iter().enumerate() {
            map.entry(t.motion.position.map(|v| (v / NEAR).floor() as i32)).or_default().push(i);
        }
        Near(map)
    }

    fn nearest(&self, d: &Drive, p: Vec3) -> Option<usize> {
        let c = p.to_array().map(|v| (v / NEAR).floor() as i32);
        let cells = (0..27).map(|k| [c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1]);
        let all = cells.filter_map(|c| self.0.get(&c)).flatten().copied();
        let far = |i: usize| Vec3::from_array(d.ticks[i].motion.position).distance(p);
        all.filter(|i| far(*i) < NEAR).min_by(|a, b| far(*a).total_cmp(&far(*b)))
    }

    /// The place of the car next to `p`, whether it had all wheels down there, and whether it came by at all.
    fn at(&self, d: &Drive, p: Vec3) -> (Vec3, bool, bool) {
        match self.nearest(d, p) {
            Some(i) => (Vec3::from_array(d.ticks[i].motion.position), d.ticks[i].wheels_down() == 4, true),
            None => (Vec3::ZERO, false, false),
        }
    }

    /// Before it came back it went the way of the car.
    fn on_the_way(&self, d: &Drive, p: Vec3, back: Vec3) -> bool {
        self.nearest(d, p).is_some_and(|i| Vec3::from_array(d.ticks[i].motion.velocity).normalize_or_zero().dot(back.normalize()) < -0.7)
    }
}

/// Loops, wall rides, jumps, slopes, tunnels.
const TRACKS: &str = "A06,A10,B04,B13,C03,C10,C15,D03,D08,E02";

#[test]
#[ignore = "needs the installed game"]
fn rides_on_the_campaign() {
    let talk = std::env::var_os("TMF_RIDE_TALK").is_some();
    println!("{:16} {:6} {:>7} {:>6} {:>6} {:>5} {:>7} {:>6} {:>5} {:>5} {:>5} {:>5} {:>7} {:>5} {:>5}", "track", "item", "flights", "ticks", "air", "lost", "through", "turned", "off", "most", "hop", "short", "bounced", "skew", "stuck");
    for file in replays(TRACKS) {
        let d = drive(&file);
        let near = Near::new(&d);
        let loops = d.ticks.iter().filter(|t| t.wheels_down() >= 3 && (Quat::from_array(t.motion.rotation) * Vec3::Y).y < 0.0).count();
        let steep = d.ticks.iter().filter(|t| t.wheels_down() >= 3 && (Quat::from_array(t.motion.rotation) * Vec3::Y).y < 0.8).count();
        let air = d.ticks.iter().filter(|t| t.wheels_down() == 0).count();
        let fall: Vec<f32> = d.ticks.windows(2).filter(|w| w.iter().all(|t| t.wheels_down() == 0)).map(|w| (w[1].motion.velocity[1] - w[0].motion.velocity[1]) * 100.0).collect();
        println!("{} m/s2 in the air", fall.iter().sum::<f32>() / fall.len().max(1) as f32);
        println!("{}: {} ticks, {loops} upside down, {steep} steeper than 37 degrees, {air} in the air", d.name, d.ticks.len());
        for item in [Item::Dart, Item::Bomb, Item::Tracer] {
            let mut sum = Sum::default();
            for from in (450..d.ticks.len() - 100).step_by(50) {
                follow(&d, &near, item, from, &mut sum, talk);
            }
            println!(
                "{:16} {:6} {:7} {:6} {:6} {:5} {:7} {:6} {:5.2} {:5.2} {:5.2} {:5} {:7} {:5.1} {:5}",
                d.name, format!("{item:?}"), sum.flights, sum.ticks, sum.air, sum.lost, sum.through, sum.turned, sum.off / (sum.ticks - sum.air).max(1) as f32, sum.off_most, sum.hop, sum.short, sum.bounced, sum.skew, sum.stuck
            );
        }
    }
}

/// A red hubcap follows from behind: how much of its way the one ahead is warned, how the beeps come, and whether the one who
/// let it go is left alone.
#[test]
#[ignore = "needs the installed game"]
fn warnings_on_the_campaign() {
    println!("{:16} {:>7} {:>7} {:>7} {:>6} {:>6} {:>6} {:>6}", "track", "flights", "near", "warned", "wrong", "first", "last", "gap");
    for file in replays(TRACKS) {
        let d = drive(&file);
        const LEAD: usize = 130;
        let (mut flights, mut near, mut warned, mut wrong, mut worst) = (0, 0, 0, 0, 0);
        let (mut firsts, mut lasts) = (Vec::new(), Vec::new());
        for from in (450 + LEAD..d.ticks.len() - 100).step_by(150) {
            let mut g = Game::new(2, 1).with_items(Vec::new(), Some(d.faces.clone()));
            let mut out = tmf_modes::Outcome::default();
            for t in from - LEAD..from {
                g.tick(&[Some(d.ticks[t - LEAD]), Some(d.ticks[t])], &mut out);
            }
            g.give(0, Item::Tracer);
            let hub = Arc::new(super::tests::Still(Mutex::new(View::default())));
            let mut m = Modes::new(vec![(&items::MODE, Box::new(Items::new(Some(d.faces.clone()), 2)))], hub.clone(), 0, 2, &Arc::default(), false);
            let start = Instant::now();
            let (mut beeps, mut silent, mut n) = (Vec::new(), 0, 0u64);
            loop {
                let at = [from + n as usize - LEAD, from + n as usize];
                let Some(two) = d.ticks.get(at[1]).map(|t| [d.ticks[at[0]], *t]) else { break };
                let mut two = two;
                two[0].button = n == 0;
                g.tick(&two.map(Some), &mut out);
                let v = g.view();
                let Some(shot) = v.shots.first().copied() else { break };
                *hub.0.lock().unwrap() = v;
                let cars = at.map(|i| d.frames[i].snap.car);
                m.frame(start + Duration::from_millis(10 * n), 1.0, &[&cars[0], &cars[1]], &mut [Vec::new(), Vec::new()]);
                for b in m.noises().filter(|b| b.sound == KartSound::Warn) {
                    if b.seat == Some(1) { beeps.push(n) } else { wrong += 1 }
                }
                if Vec3::from_array(shot.2).distance(Vec3::from_array(cars[1].position)) < 100.0 {
                    near += 1;
                    if m.face::<Items>().dangers[1].is_some() {
                        warned += 1;
                        silent = 0;
                    } else {
                        silent += 1;
                        worst = worst.max(silent);
                    }
                }
                n += 1;
            }
            flights += u32::from(n > 0);
            if beeps.len() > 3 {
                firsts.push(beeps[1] - beeps[0]);
                lasts.push(beeps[beeps.len() - 1] - beeps[beeps.len() - 2]);
            }
        }
        let mean = |v: &[u64]| v.iter().sum::<u64>() as f32 * 0.01 / v.len().max(1) as f32;
        println!("{:16} {flights:7} {near:7} {warned:7} {wrong:6} {:6.2} {:6.2} {:6.2}", d.name, mean(&firsts), mean(&lasts), worst as f32 * 0.01);
    }
}
