//! Short commands on the machine a server runs on: a socket only the server's user and root can open, and the program
//! itself as the one who asks (`opentmf-server --tell`). Whoever can open it owns the server anyway.

use std::io::{BufRead, Write};
use tmf_admin::Link;
use tmf_mp::admin::{Person, PlayerRow, Reply, Request, Role, Status, TrackRow};
use tmf_mp::name::plain;

pub const COMMANDS: &str = "    status                      what is going on, and who is there
    tracks                      the tracks in their order
    read-tracks                 looks into the folder of the tracks again
    next                        the next track now
    restart                     the race that is on starts again
    end                         ends the race that is on
    code                        a new one-time code for the management page (10 minutes)
    panels <name> <file.json>   shows the panels of the file on the players' screens, in place of the last ones of that
                                name; an empty list ([]) takes them away. Needs own = true in [panels]
    clicks <name>               the clicks on their buttons since the last time, one per line as JSON
    transfer <old> <new>        a player lost the key: name and rights go from the old key to the new one; each is a
                                name or a key, the new one has to be on the server now";

fn clock(ms: u32) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

fn role(r: Role) -> &'static str {
    match r {
        Role::Banned => "banned",
        Role::Player => "player",
        Role::Admin => "admin",
        Role::Owner => "owner",
    }
}

fn status_text(s: &Status, tracks: &[TrackRow]) -> String {
    let phase = match s.phase.as_str() {
        "lobby" => "in the lobby",
        "loading" => "loading",
        "countdown" => "starting",
        "race" => "racing",
        "results" => "results",
        _ => "over",
    };
    let left = s.left_ms.map(|t| format!(", {} left", clock(t))).unwrap_or_default();
    let race = if s.races > 1 { format!(", race {} of {}", s.race, s.races) } else { String::new() };
    let track = tracks.iter().find(|t| t.sha256 == s.track).map_or("none", |t| t.title.as_str());
    let list = if s.listed.is_empty() { "not shown" } else { &s.listed };
    let online = s.players.iter().filter(|p| p.online).count();
    let mut t = format!("{}, UDP port {}, version {}, up for {} h {} min\n", s.name, s.port, s.version, s.uptime_s / 3600, s.uptime_s / 60 % 60);
    t += &format!("{phase}{left}{race}\ntrack:        {track}\npublic list:  {list}\nplayers:      {online} of {}\n", s.max_players);
    for p in &s.players {
        let ping = if p.online { format!("{} ms", p.ping_ms) } else { "away".into() };
        t += &format!("  {}  {}, {}, {ping}, {} points\n", p.short_id, p.name, role(p.role), p.points);
    }
    t
}

/// The one key a word means: the key itself, its short form or a name.
fn find<'a>(all: impl Iterator<Item = (&'a str, &'a str, &'a str)>, word: &str) -> Result<(String, String), String> {
    let hits: Vec<_> = all.filter(|(id, short, name)| word == *id || word == *short || !name.is_empty() && name.to_lowercase() == word.to_lowercase()).collect();
    match hits[..] {
        [(id, short, name)] => Ok((id.into(), format!("{name} ({short})"))),
        [] => Err(format!("nobody here is called or has the key '{word}'")),
        _ => Err(format!("'{word}' fits more than one; use the key")),
    }
}

fn ask(link: &mut dyn Link, r: Request) -> Result<Reply, String> {
    match link.call(&r)? {
        Reply::Error { text, .. } => Err(plain(&text)),
        r => Ok(r),
    }
}

fn status(link: &mut dyn Link) -> Result<Status, String> {
    if let Reply::Status(s) = ask(link, Request::Status)? { Ok(s) } else { Err("unexpected answer".into()) }
}

fn tracks(link: &mut dyn Link) -> Result<Vec<TrackRow>, String> {
    if let Reply::Tracks { tracks } = ask(link, Request::Tracks)? { Ok(tracks) } else { Err("unexpected answer".into()) }
}

fn transfer(link: &mut dyn Link, old: &str, new: &str, answer: &mut dyn BufRead, out: &mut dyn Write) -> Result<(), String> {
    let Reply::People { people } = ask(link, Request::People)? else { return Err("unexpected answer".into()) };
    let here = status(link)?.players;
    let known = people.iter().map(|p: &Person| (p.id.as_str(), p.short_id.as_str(), p.name.as_str()));
    let (from, old) = find(known, old)?;
    let (to, new) = find(here.iter().map(|p: &PlayerRow| (p.id.as_str(), p.short_id.as_str(), p.name.as_str())), new)?;
    let (old, new) = (plain(&old), plain(&new));
    let fail = |e: std::io::Error| e.to_string();
    write!(out, "Name and rights of {old} go to {new}. The old key loses them. Sure? [y/N] ").and_then(|()| out.flush()).map_err(fail)?;
    let mut line = String::new();
    answer.read_line(&mut line).map_err(fail)?;
    if !line.trim().eq_ignore_ascii_case("y") {
        return Err("nothing was changed".into());
    }
    ask(link, Request::Transfer { from, to })?;
    writeln!(out, "Done. The player gets the name with the next connection.").map_err(fail)
}

fn tell(link: &mut dyn Link, words: &[&str], answer: &mut dyn BufRead, out: &mut dyn Write) -> Result<(), String> {
    let text = match words {
        ["status"] => {
            let tracks = tracks(link)?;
            status_text(&status(link)?, &tracks)
        }
        ["tracks"] => match tracks(link)?.as_slice() {
            [] => "no tracks yet\n".into(),
            all => all.iter().map(|t| format!("{} {}  {}\n", if t.current { ">" } else { " " }, &t.sha256[..12.min(t.sha256.len())], t.title)).collect(),
        },
        ["read-tracks"] => {
            ask(link, Request::ReadTracks)?;
            "The folder is being read. What was found stands in the log.\n".into()
        }
        ["next"] => ask(link, Request::Next).map(|_| "The next track is on.\n".into())?,
        ["restart"] => ask(link, Request::Restart).map(|_| "The race starts again.\n".into())?,
        ["end"] => ask(link, Request::End).map(|_| "The race is over.\n".into())?,
        ["code"] => match ask(link, Request::NewCode)? {
            Reply::Code { code } => format!("One-time code, valid for 10 minutes: {code}\n"),
            _ => return Err("unexpected answer".into()),
        },
        ["panels", name, file] => {
            let panels = crate::panels::read(std::path::Path::new(file))?.unwrap_or_default();
            let n = panels.len();
            ask(link, Request::SetPanels { from: name.to_string(), panels, seconds: None })?;
            format!("{n} panels are set.\n")
        }
        ["clicks", name] => match ask(link, Request::TakeClicks { from: name.to_string() })? {
            Reply::Clicks { clicks } => clicks.iter().filter_map(|c| serde_json::to_string(c).ok()).map(|l| l + "\n").collect(),
            _ => return Err("unexpected answer".into()),
        },
        ["transfer", old, new] => return transfer(link, old, new, answer, out),
        _ => return Err(format!("commands:\n{COMMANDS}")),
    };
    // Whoever is at the other end must not steer this console.
    text.lines().try_for_each(|l| writeln!(out, "{}", plain(l))).map_err(|e| e.to_string())
}

#[cfg(unix)]
mod socket {
    use super::tell;
    use std::io::BufReader;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tmf_admin::lines::{Lines, serve};
    use tmf_mp::admin::Admin;

    /// Beside the one-time code.
    const NAME: &str = "control";
    const MAX_GUESTS: usize = 4;
    /// For somebody who is asked whether they are sure.
    const IDLE: Duration = Duration::from_secs(120);

    /// Takes the socket away when the server ends.
    pub struct Gone(PathBuf);

    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    pub fn open(folder: &Path, admin: Arc<dyn Admin>) -> Result<Gone, String> {
        let path = folder.join(NAME);
        let fail = |e: std::io::Error| format!("{}: {e}", path.display());
        // Left over from a crash; somebody still listening there would answer.
        if UnixStream::connect(&path).is_ok() {
            return Err(format!("{}: another server uses this folder", path.display()));
        }
        let _ = std::fs::remove_file(&path);
        let l = UnixListener::bind(&path).map_err(fail)?;
        let gone = Gone(path.clone());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(fail)?;
        let guests = Arc::new(AtomicUsize::new(0));
        let listen = move || {
            for s in l.incoming() {
                let Ok(s) = s else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                if guests.fetch_add(1, Ordering::AcqRel) >= MAX_GUESTS {
                    guests.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let (admin, guests) = (admin.clone(), guests.clone());
                std::thread::spawn(move || {
                    let _ = s.set_read_timeout(Some(IDLE)).and_then(|()| s.set_write_timeout(Some(IDLE)));
                    if let Ok(from) = s.try_clone() {
                        serve(BufReader::new(from), &s, &*admin);
                    }
                    guests.fetch_sub(1, Ordering::AcqRel);
                });
            }
        };
        std::thread::Builder::new().name("control".into()).spawn(listen).map_err(|e| e.to_string())?;
        Ok(gone)
    }

    /// `folder`: where the socket of the running server is.
    pub fn send(folder: &Path, words: &[&str]) -> Result<(), String> {
        let s = UnixStream::connect(folder.join(NAME)).map_err(|e| format!("no running server is reached in {}: {e}", folder.display()))?;
        s.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
        let from = s.try_clone().map_err(|e| e.to_string())?;
        let mut link = Lines::new(BufReader::new(from), s);
        tell(&mut link, words, &mut std::io::stdin().lock(), &mut std::io::stdout())
    }
}

#[cfg(unix)]
pub use socket::{open, send};

#[cfg(not(unix))]
pub fn send(_: &std::path::Path, _: &[&str]) -> Result<(), String> {
    Err("short commands work on Linux and macOS; here use the launcher or the management page".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_mp::panel::Click;

    /// Knows two players: Ada with her lost key, and the same person with a new one.
    #[derive(Default)]
    struct Fake(Vec<Request>);

    impl Link for Fake {
        fn call(&mut self, r: &Request) -> Result<Reply, String> {
            self.0.push(r.clone());
            Ok(match r {
                Request::Status => Reply::Status(Status {
                    name: "Test".into(),
                    phase: "race".into(),
                    left_ms: Some(65_000),
                    track: "ab".into(),
                    players: vec![PlayerRow { id: "new-key".into(), short_id: "new".into(), name: "Ada#1234".into(), online: true, ping_ms: 20, ..Default::default() }],
                    ..Default::default()
                }),
                Request::People => Reply::People { people: vec![Person { id: "old-key".into(), short_id: "old".into(), name: "Ada".into(), ..Default::default() }] },
                Request::Tracks => Reply::Tracks { tracks: vec![TrackRow { sha256: "ab".into(), title: "First".into(), current: true, ..Default::default() }] },
                Request::TakeClicks { .. } => Reply::Clicks { clicks: vec![Click { panel: "club".into(), action: 7, player: 0, id: "new-key".into(), name: "Ada".into() }] },
                Request::End => Reply::error(tmf_mp::admin::Refusal::Value, "there is no race"),
                _ => Reply::Done,
            })
        }
        fn upload(&mut self, _: &str, _: &[u8], _: &mut dyn FnMut(usize)) -> Result<Reply, String> {
            Err("not here".into())
        }
    }

    fn run(words: &str, answer: &str) -> (Result<(), String>, String, Vec<Request>) {
        let (mut f, mut out) = (Fake::default(), Vec::new());
        let words: Vec<&str> = words.split(' ').collect();
        let r = tell(&mut f, &words, &mut answer.as_bytes(), &mut out);
        (r, String::from_utf8(out).unwrap(), f.0)
    }

    #[test]
    fn commands_say_what_happened() {
        let (r, text, _) = run("status", "");
        assert!(r.is_ok() && text.contains("1:05 left") && text.contains("First") && text.contains("Ada#1234, player, 20 ms"), "{text}");
        assert!(run("tracks", "").1.starts_with("> ab  First"));
        assert_eq!(run("next", "").2, [Request::Next]);
        assert_eq!(run("read-tracks", "").2, [Request::ReadTracks]);
        assert_eq!(run("end", "").0, Err("there is no race".into()));
        assert!(run("explode", "").0.unwrap_err().contains("read-tracks"));
    }

    #[test]
    fn nothing_from_the_socket_steers_the_console() {
        struct Taken;
        impl Link for Taken {
            fn call(&mut self, r: &Request) -> Result<Reply, String> {
                Ok(match r {
                    Request::NewCode => Reply::Code { code: "a\u{1b}[2J\u{9b}b".into() },
                    _ => Reply::error(tmf_mp::admin::Refusal::Value, "c\u{1b}]0;d\u{7}"),
                })
            }
            fn upload(&mut self, _: &str, _: &[u8], _: &mut dyn FnMut(usize)) -> Result<Reply, String> {
                Err("not here".into())
            }
        }
        let mut out = Vec::new();
        tell(&mut Taken, &["code"], &mut &b""[..], &mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "One-time code, valid for 10 minutes: a[2Jb\n");
        assert_eq!(tell(&mut Taken, &["next"], &mut &b""[..], &mut Vec::new()), Err("c]0;d".into()));
    }

    #[test]
    fn a_program_shows_panels_and_hears_of_clicks() {
        assert_eq!(run("clicks helper", "").1, "{\"panel\":\"club\",\"action\":7,\"player\":0,\"id\":\"new-key\",\"name\":\"Ada\"}\n");
        let file = std::env::temp_dir().join(format!("opentmf-tell-{}.json", std::process::id()));
        std::fs::write(&file, crate::panels::EXAMPLE).unwrap();
        let mut f = Fake::default();
        let words = ["panels", "helper", file.to_str().unwrap()];
        tell(&mut f, &words, &mut &b""[..], &mut Vec::new()).unwrap();
        assert!(matches!(&f.0[..], [Request::SetPanels { from, panels, .. }] if from == "helper" && panels.len() == 2));
        std::fs::write(&file, "[{}]").unwrap();
        assert!(tell(&mut f, &words, &mut &b""[..], &mut Vec::new()).is_err());
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_key_moves_only_after_a_yes() {
        let moved = Request::Transfer { from: "old-key".into(), to: "new-key".into() };
        let (r, text, asked) = run("transfer ada new", "y\n");
        assert!(r.is_ok() && text.contains("Ada (old)") && asked.contains(&moved), "{text}");
        for no in ["", "\n", "n\n", "yes please\n"] {
            let (r, _, asked) = run("transfer Ada ada#1234", no);
            assert!(r.is_err() && !asked.contains(&moved));
        }
        assert!(run("transfer Bob new", "y\n").0.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn over_the_real_socket() {
        use std::os::unix::fs::PermissionsExt;
        struct Quiet;
        impl tmf_mp::admin::Admin for Quiet {
            fn handle(&self, _: Role, _: Request) -> Reply {
                Reply::Done
            }
            fn upload(&self, _: Role, _: &str, _: Vec<u8>) -> Reply {
                Reply::Done
            }
            fn check_code(&self, _: &str) -> bool {
                false
            }
        }
        let dir = std::env::temp_dir().join(format!("opentmf-control-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(send(&dir, &["next"]).is_err());
        let gone = open(&dir, std::sync::Arc::new(Quiet)).unwrap();
        assert_eq!(std::fs::metadata(dir.join("control")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(send(&dir, &["next"]), Ok(()));
        assert!(open(&dir, std::sync::Arc::new(Quiet)).is_err(), "one server for each folder");
        drop(gone);
        assert!(!dir.join("control").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
