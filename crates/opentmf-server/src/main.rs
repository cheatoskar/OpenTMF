//! `opentmf-server [server.toml]`: dedicated server for OpenTMF clients.

mod code;
mod config;
mod control;
mod load;
mod manage;
mod panels;
mod stop;
mod web;

use config::Config;
use std::net::SocketAddr;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};
use tmf_mp::server::{Server, ServerEvent, log_line};
use tmf_mp::udp;
use tmf_mp::verify::Verifier;

const USAGE: &str = "\
opentmf-server [server.toml]     run the server (default: server.toml in the current folder)
opentmf-server --stdio <server.toml>   run it for the launcher: requests on standard input, log on standard error
opentmf-server --example         print a configuration file with all settings
opentmf-server --version
opentmf-server --list <folder>   print the UIDs of the tracks in a folder
opentmf-server --tell <folder> <command>   a short command to the running server (Linux, macOS); <folder> is the one of
                                 server.toml, or /run/opentmf for the service of install.sh. Commands:";

/// UTC, "2026-12-23 18:05:09".
fn stamp(unix_s: u64) -> String {
    let (days, s) = ((unix_s / 86_400) as i64, unix_s % 86_400);
    // Days to civil date, after Howard Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn log(line: &str) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // Standard output may belong to the launcher.
    eprintln!("{}  {line}", stamp(now));
}

/// The server's own line, and what only this log knows.
fn describe(e: &ServerEvent, players: usize, addresses: bool) -> Option<String> {
    let from = |a: &SocketAddr| if addresses { format!(" from {a}") } else { String::new() };
    let line = log_line(e)?;
    Some(match e {
        ServerEvent::Joined { from: a, .. } => format!("{line}{} ({players} players)", from(a)),
        ServerEvent::Refused { from: a, .. } | ServerEvent::Again { from: Some(a), .. } => format!("{line}{}", from(a)),
        ServerEvent::Left { .. } => format!("{line} ({players} players)"),
        _ => line,
    })
}

#[cfg(feature = "fv")]
fn verifier(packs: &Path) -> Result<Option<Box<dyn Verifier>>, String> {
    if packs.as_os_str().is_empty() {
        return Ok(None);
    }
    if !packs.is_dir() {
        return Err(format!("packs: {} is no folder", packs.display()));
    }
    let packs = packs.to_path_buf();
    let open = move |track: &Path| -> tmf_scene::SimResult<Box<dyn tmf_scene::Simulation>> {
        Ok(Box::new(tmf_physics::ForeverSimulation::open(&packs, track, tmf_scene::Mode::Live)?))
    };
    Ok(Some(Box::new(tmf_mp::verify::SimVerifier::new(open).map_err(|e| e.to_string())?)))
}

/// The game data also says what a track looks like, for projectiles that bounce off its walls.
#[cfg(feature = "fv")]
fn scenes(packs: &Path) -> Option<tmf_mp::walls::Scenes> {
    use tmf_scene::Simulation;
    let packs = Some(packs.to_path_buf()).filter(|p| p.is_dir())?;
    Some(Box::new(move |track: &Path| {
        let sim = tmf_physics::ForeverSimulation::open(&packs, track, tmf_scene::Mode::Live).map_err(|e| e.to_string())?;
        sim.render_scene().map_err(|e| e.to_string())
    }))
}

#[cfg(not(feature = "fv"))]
fn scenes(_: &Path) -> Option<tmf_mp::walls::Scenes> {
    None
}

#[cfg(not(feature = "fv"))]
fn verifier(packs: &Path) -> Result<Option<Box<dyn Verifier>>, String> {
    if packs.as_os_str().is_empty() { Ok(None) } else { Err("packs: this server was built without the physics (feature fv) and cannot check times".into()) }
}

fn run(path: &Path, stdio: bool) -> Result<(), String> {
    let cfg = Config::load(path)?;
    if let Some(u) = cfg.unknown() {
        log(&format!("settings this version does not know, left as they are: {u}"));
    }
    let own = &cfg.machine;
    std::fs::create_dir_all(&own.tracks_folder).map_err(|e| format!("{}: {e}", own.tracks_folder.display()))?;
    let (all, notes) = config::scan(&own.tracks_folder)?;
    notes.iter().for_each(|n| log(&format!("left out: {n}")));
    let (tracks, missing) = config::choose(all, &own.tracks);
    missing.iter().for_each(|u| log(&format!("left out: no track with the UID {u} in the tracks folder")));
    let checks = verifier(&own.packs)?;
    let checked = checks.is_some();
    let count = tracks.len();
    #[cfg_attr(not(feature = "fv"), allow(unused_mut))]
    let mut machine = cfg.server(path)?;
    #[cfg(feature = "fv")]
    if checked {
        // Times are driven again with the library that is here.
        machine.physics = tmf_physics::version() as u16;
    }
    let players = format!("players need network protocol {} and physics {}", tmf_mp::PROTOCOL, machine.physics);
    let mut server = Server::with_store(machine, tracks, checks, Box::new(config::Files::new(path, &cfg, !stdio)))?;
    if let Some(s) = scenes(&own.packs) {
        server.read_scenes(s);
    }
    let sockets = cfg.sockets()?;
    stop::listen();
    let times = if checked { "driven again where nothing else moves the cars" } else { "compared with the clock only" };
    log(&format!("{} on UDP port {}, {count} tracks, times are {times}", cfg.settings.name, own.port));
    log(&players);
    log(&format!("key of the server: {}", server.key().text()));
    let codes = code::CodeFile::new(path);
    let _gone_at_the_end = code::CodeGuard(codes.clone());
    if !server.has_owner() {
        log("nobody owns this server yet, whoever uses the one-time code will");
        codes.show(&server.first_code(), "until it is used", stdio, log);
    }
    let (desk, orders) = udp::desk();
    let desk = Arc::new(desk);
    manage::open(Some(desk.clone()), &own.web, stdio, &codes, log)?;
    panels::watch(path, desk.clone(), log);
    // Without it the server still does its work.
    #[cfg(unix)]
    let _control = (!stdio).then(|| control::open(codes.folder(), desk.clone())).transpose().unwrap_or_else(|e| {
        log(&format!("no short commands: {e}"));
        None
    });
    udp::run_server(server, sockets, &stop::STOP, &orders, |s, e| {
        match e {
            ServerEvent::Stop => stop::STOP.store(true, Ordering::Relaxed),
            ServerEvent::CodeUsed => codes.remove(),
            _ => {}
        }
        if let Some(line) = describe(&e, s.players(), own.log_addresses) {
            log(&line);
        }
    });
    log("stopped");
    Ok(())
}

fn main() -> ExitCode {
    #[cfg(feature = "fv")]
    tmf_track3d::pieces::physics::install();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--example"] => {
            print!("{}", config::EXAMPLE);
            Ok(())
        }
        ["--version"] => {
            println!("version {}, protocol {}, physics {}", env!("CARGO_PKG_VERSION"), tmf_mp::PROTOCOL, tmf_mp::PHYSICS);
            Ok(())
        }
        ["--list", dir] => config::scan(Path::new(dir)).map(|(tracks, notes)| {
            tracks.iter().for_each(|t| println!("{}  {}", t.uid, t.title));
            notes.iter().for_each(|n| eprintln!("left out: {n}"));
        }),
        ["--tell", folder, ref words @ ..] => control::send(Path::new(folder), words),
        [] => run(Path::new("server.toml"), false),
        ["--stdio", path] => run(Path::new(path), true),
        [path] if !path.starts_with('-') => run(Path::new(path), false),
        _ => {
            println!("{USAGE}\n{}", control::COMMANDS);
            Ok(())
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_times() {
        assert_eq!(stamp(0), "1970-01-01 00:00:00");
        assert_eq!(stamp(951_782_399), "2000-02-28 23:59:59");
        assert_eq!(stamp(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(stamp(1_798_048_800), "2026-12-23 18:00:00");
    }

    #[test]
    fn addresses_stay_out_of_the_log() {
        let e = ServerEvent::Joined { player: 0, name: "Ada".into(), from: "1.2.3.4:5".parse().unwrap() };
        assert_eq!(describe(&e, 1, false).unwrap(), "Ada joined (1 players)");
        assert!(describe(&e, 1, true).unwrap().contains("1.2.3.4"));
    }
}
