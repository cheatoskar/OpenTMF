//! Mock data for demo, tests and measurements (deterministic, no random-number library).

use std::path::PathBuf;

use crate::model::*;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len() as u64) as usize]
    }
}

const PREFIX: &[&str] = &[
    "Speed", "Dirt", "Ice", "Sunset", "Night", "Loop", "Flow", "Tech", "Slide", "Jump", "Turbo", "Wallride", "Canyon",
    "Cliff", "Ocean", "Forest", "Neon", "Retro", "Mini", "Mega",
];
const SUFFIX: &[&str] = &[
    "Run", "Rush", "Mania", "Dash", "Circuit", "Sprint", "Challenge", "Express", "Trial", "Ride", "Chaos", "Flight",
];
const COLORS: &[&str] = &["$f00", "$0f0", "$09f", "$fa0", "$f0f", "$ff0", "$0ff", "$888", "$000", "$fff"];
const AUTHORS: &[&str] = &[
    "Nadeo", "Kaiser", "Sirius", "$f00Pilot$z", "Aurora", "WirtualFan", "$o$09fBlitz$z", "mr_tm", "Luna", "TurboTom",
    "ghost_77", "Zeta", "Orbit", "$fa0Funke$z",
];

/// `count` tracks with a colourful mix of names (colour codes, `$$`, `$i`, ...), environments evenly distributed.
pub fn tracks(count: usize) -> Vec<TrackEntry> {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let mut v = Vec::with_capacity(count);
    for i in 0..count {
        let env = *r.pick(&Environment::ALL);
        let p = *r.pick(PREFIX);
        let s = *r.pick(SUFFIX);
        let num = r.below(999) + 1;
        let name = match r.below(6) {
            0 => format!("{}{p} {s}$z #{num}", r.pick(COLORS)),
            1 => format!("$o{p}$z {s} {num}"),
            2 => format!("$i{}{p}{s}$z", r.pick(COLORS)),
            3 => format!("{p} {s} $$ {num}"),
            4 => format!("$w{p}$n {s}$z {num:03}"),
            _ => format!("[{}] {p} {s} {num}", env.label()),
        };
        let author_time_ms = 18_000 + r.below(110_000) as u32;
        // About 40 % driven, some of them faster than the author time.
        let best_time_ms = if r.below(100) < 40 {
            let f = 95 + r.below(110);
            Some((u64::from(author_time_ms) * f / 100) as u32)
        } else {
            None
        };
        let a = u64::from(author_time_ms);
        let at = |pct: u64| Some((a * pct / 100) as u32);
        // Synthetic thresholds for the demo only; the client reads them from the challenge header.
        let (mode, medals) = match r.below(10) {
            0 => (GameMode::Platform, MedalTargets::from_header(GameMode::Platform, [Some(10), Some(3), Some(0)], at(100), Some(0))),
            1 => (GameMode::Stunts, MedalTargets::from_header(GameMode::Stunts, [Some(80), Some(140), Some(200)], at(100), Some(235))),
            _ => (GameMode::Race, MedalTargets::from_header(GameMode::Race, [at(150), at(120), at(105)], at(100), at(100))),
        };
        let best_score = best_time_ms.map(|time_ms| match mode {
            GameMode::Platform => Score::Platform { respawns: (time_ms % 13) / 2, time_ms },
            GameMode::Stunts => Score::Stunts { points: time_ms % 260, time_ms },
            _ => Score::Time { time_ms },
        });
        v.push(TrackEntry {
            name,
            environment: env,
            author: (*r.pick(AUTHORS)).to_string(),
            author_time_ms,
            best_time_ms,
            path: PathBuf::from(format!("D:/Games/TrackMania/Tracks/Challenges/Mock/{i:05}.Challenge.Gbx")),
            mode,
            laps: if mode == GameMode::Race && r.below(4) == 0 { 3 } else { 0 },
            medals,
            best_score,
        });
    }
    // A fixed, conspicuous track at position 0 for screenshots.
    if let Some(t) = v.first_mut() {
        t.name = "$f00C$fa0-$ff015 $0f0S$0ffp$09fe$f0fe$zd $o$iRun$z".to_string();
        t.environment = Environment::Stadium;
        t.author = "Nadeo".to_string();
        t.author_time_ms = 48_690;
        t.best_time_ms = Some(49_120);
        t.mode = GameMode::Race;
        t.laps = 0;
        t.medals = MedalTargets::from_header(GameMode::Race, [Some(73_000), Some(58_000), Some(51_000)], Some(48_690), Some(48_690));
        t.best_score = Some(Score::Time { time_ms: 49_120 });
    }
    v
}

pub fn replays(track: &TrackEntry) -> Vec<ReplayEntry> {
    let a = track.author_time_ms;
    let names = ["Nadeo", "$f00Pilot$z", "Du", "Kaiser", "$o$09fBlitz$z", "TurboTom", "Luna", "Zeta"];
    let mut v = Vec::new();
    for (i, n) in names.iter().enumerate() {
        v.push(ReplayEntry {
            player: (*n).to_string(),
            time_ms: a + (i as u32) * 137 + if i == 0 { 0 } else { 210 },
            date: format!("2026-1{}-{:02} 2{}:{:02}", i % 3, 3 + i * 3, i % 4, (i * 13) % 60),
            path: PathBuf::from(format!("D:/Games/TrackMania/Tracks/Replays/{n}_{i}.Replay.Gbx")),
            own: *n == "Du",
        });
    }
    v.sort_by_key(|r| r.time_ms);
    v
}
