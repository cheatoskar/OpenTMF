//! A player without a game, to try out a list and a server: reads the list, joins the first server in it and takes part in
//! its races by the clock alone. Works only where times are not driven again.
//!
//!   visitor <name#key of the list> <name> [--server <part of its name>] [--seconds <per race>] [--cups <n>] [--lacks]
//!           [--for <seconds>] [--idle <seconds>]
//!
//! Ends well after `--cups` cups (default 1), badly when that takes longer than `--for` (default 600) or the server says
//! goodbye. `--lacks`: has none of the tracks. A match of football counts as a cup; the car only stands there.
//! `--idle`: touches nothing and arrives nowhere, until so many seconds after the server has noticed.

use std::process::ExitCode;
use std::time::{Duration, Instant};
use tmf_mp::admin::{Reply, Request};
use tmf_mp::client::{ClientConfig, ClientEvent};
use tmf_mp::flow::Phase;
use tmf_mp::inputs::InputLog;
use tmf_mp::listing::{Ask, parse_list};
use tmf_mp::msg::ToServer;
use tmf_mp::secure::Identity;
use tmf_mp::state::Stamped;
use tmf_mp::udp::ClientHandle;

struct Args {
    list: String,
    name: String,
    server: String,
    race_ms: u32,
    cups: u32,
    lacks: bool,
    limit: Duration,
    idle: Option<Duration>,
}

fn args() -> Option<Args> {
    let mut it = std::env::args().skip(1);
    let mut a = Args { list: it.next()?, name: it.next()?, server: String::new(), race_ms: 5000, cups: 1, lacks: false, limit: Duration::from_secs(600), idle: None };
    while let Some(x) = it.next() {
        match x.as_str() {
            "--server" => a.server = it.next()?,
            "--seconds" => a.race_ms = it.next()?.parse::<u32>().ok()?.checked_mul(1000)?,
            "--cups" => a.cups = it.next()?.parse().ok()?,
            "--for" => a.limit = Duration::from_secs(it.next()?.parse().ok()?),
            "--lacks" => a.lacks = true,
            "--idle" => a.idle = Some(Duration::from_secs(it.next()?.parse().ok()?)),
            _ => return None,
        }
    }
    Some(a)
}

fn visit(a: &Args) -> Result<(), String> {
    let start = Instant::now();
    let say = |text: String| println!("{:6.1} {}: {text}", start.elapsed().as_secs_f32(), a.name);
    let list = parse_list(&a.list)?.ok_or("no list")?;
    let row = loop {
        let ask = Ask::start(list.clone()).map_err(|e| e.to_string())?;
        let rows = loop {
            match ask.poll() {
                Some(r) => break r?,
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        if let Some(r) = rows.into_iter().find(|r| r.entry.info.server.contains(&a.server)) {
            break r;
        }
        if start.elapsed() > a.limit {
            return Err("the list stays empty".into());
        }
        std::thread::sleep(Duration::from_secs(2));
    };
    say(format!("in the list: \"{}\", {} of {} players, track {}", row.entry.info.server, row.entry.info.players, row.entry.info.max_players, row.entry.info.title));
    let to = row.invite();
    let me = ClientConfig { name: a.name.clone(), me: Identity::new(), server: to.server, ..Default::default() };
    let host = if to.host.contains(':') { format!("[{}]:{}", to.host, to.port) } else { format!("{}:{}", to.host, to.port) };
    let link = ClientHandle::connect(&host, me)?;
    let (mut seat, mut run, mut cups, mut races) = (0, 0u16, 0, 0);
    let mut drive: Option<(u64, u16)> = None;
    let mut football = false;
    let (mut idle, mut noticed) = (a.idle.is_some(), None);
    while start.elapsed() < a.limit {
        while let Some(e) = link.poll() {
            match e {
                ClientEvent::Connected(j) => {
                    seat = j.player;
                    say(format!("joined \"{}\"", j.server));
                }
                ClientEvent::Track(t) => {
                    say(format!("track {}, {} races", t.title, t.races));
                    football = t.modes.iter().any(|m| m.name == "football");
                    link.send(if a.lacks { ToServer::NoTrack { round_of: t.round_of } } else { ToServer::Ready { round_of: t.round_of, digest: t.digest() } });
                }
                ClientEvent::Phase(p) => match p.phase {
                    Phase::Lobby => say(format!("lobby, {}", if p.end_ms.is_some() { "the clock runs" } else { "waiting" })),
                    Phase::MatchOver => {
                        cups += 1;
                        say(format!("cup {cups} is over, {races} races driven in it"));
                        races = 0;
                        if cups >= a.cups {
                            return Ok(());
                        }
                    }
                    p => say(format!("{p:?}").to_lowercase()),
                },
                ClientEvent::Go { round, go_ms, .. } => {
                    (run, races) = (run + 1, races + 1);
                    link.send(ToServer::RunStart { run, start_ms: go_ms });
                    drive = Some((go_ms, run));
                    say(format!("starts in race {round}"));
                }
                ClientEvent::Result(r) => {
                    let row = r.rows.iter().find(|(p, _)| *p == seat).map(|(_, r)| *r);
                    let own = row.map_or("not in it".into(), |r| format!("place {}, {} points", r.place.map_or("-".into(), |p| (p + 1).to_string()), r.points));
                    say(format!("result of race {} with {} players: {own}", r.round, r.rows.len()));
                }
                ClientEvent::Reply(Reply::Sits { on, idle }) => {
                    say(if on { "only watches".into() } else { "is back".to_string() });
                    noticed = idle.then(Instant::now);
                }
                ClientEvent::Rejected { time_ms, .. } => return Err(format!("the time {time_ms} was refused")),
                ClientEvent::Closed(r) => return Err(format!("the server says goodbye: {}", r.text())),
                _ => {}
            }
        }
        if noticed.is_some_and(|t: Instant| Some(t.elapsed()) > a.idle) {
            (idle, noticed) = (false, None);
            link.request(Request::Sit { on: false });
        }
        if let Some((go, run)) = drive
            && let Some(now) = link.session_ms(Instant::now()).map(|t| t as u64)
        {
            let presses = if idle { 0 } else { (now / 1000) as u8 };
            link.state(Stamped { at_ms: now, run: run as u8, presses, ..Default::default() });
            if !football && !idle && now >= go + u64::from(a.race_ms) {
                drive = None;
                let mut inputs = InputLog::default();
                inputs.push(0, tmf_scene::Input::Steer(0.0));
                link.finished(run, a.race_ms, inputs);
            }
        }
        std::thread::sleep(Duration::from_millis(33));
    }
    Err(format!("{cups} of {} cups in the time given", a.cups))
}

fn main() -> ExitCode {
    let Some(a) = args() else {
        eprintln!("visitor <name#key of the list> <name> [--server <part of its name>] [--seconds <per race>] [--cups <n>] [--lacks] [--for <seconds>] [--idle <seconds>]");
        return ExitCode::from(2);
    };
    match visit(&a) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("{}: {e}", a.name);
            ExitCode::FAILURE
        }
    }
}
