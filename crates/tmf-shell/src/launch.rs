//! Startup parameters of the original, plus plain arguments the way a shell passes them (a file path, a `tmtp://` link).
//!
//! Syntax of the original: `/name` or `/name=value`. The registry entries of the original run
//! the game with `/useexedir /singleinst /file="%1"` and `... /url="%1"`.

use std::path::PathBuf;

use crate::link::{self, TmtpLink};

/// What the user wants opened at startup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open {
    /// `.Challenge.Gbx` or `.Replay.Gbx` (or any `.Gbx`; the caller looks at the content).
    File(PathBuf),
    Link(TmtpLink),
    /// A `tmtp://` link this crate could not read.
    BadLink(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub open: Option<Open>,
    /// `/title=<name>`: game title to start (TMNF or TMUF); the client has one title.
    pub title: Option<String>,
    /// `/useexedir`: user data in the game folder instead of Documents. Ignored here (own data lives in the
    /// local data folder; the game folder is never written).
    pub use_exe_dir: bool,
    /// `/singleinst`: forward to a running instance instead of starting a second one.
    pub single_instance: bool,
    pub no_logs: bool,
    pub no_daemon: bool,
    pub windowless: bool,
    pub user_dir: Option<String>,
    pub ini: Option<String>,
    pub config: Option<String>,
    pub log_file_name: Option<String>,
    /// Online switches of the game's update loop (`/join=`, `/login=`, ...): parsed, not acted on.
    pub online: Vec<(String, String)>,
    /// Arguments that are neither of the above (left for the caller's own options).
    pub rest: Vec<String>,
}

/// Value switches of `ApplyCommandLineArgs`.
const VALUE: [&str; 8] = ["title", "url", "file", "logfilename", "userdir", "ini", "config", "profile"];
/// Flag switches of `ApplyCommandLineArgs`.
const FLAG: [&str; 5] = ["useexedir", "singleinst", "nologs", "nodaemon", "windowless"];
/// Switches of the game's update loop (all online or dedicated-session related).
const ONLINE: [&str; 12] = [
    "team", "silent", "lan", "serverpassword", "joinpassword", "joinasreferee", "spectate", "join", "nickname",
    "password", "login", "validation",
];

/// Name and optional value of an original-style switch (`/file=x`); `None` for anything else, so Unix paths such
/// as `/home/me/a.Gbx` are never taken for switches.
pub fn original_switch(arg: &str) -> Option<(String, Option<String>)> {
    let body = arg.strip_prefix('/')?;
    let (name, value) = match body.split_once('=') {
        Some((n, v)) => (n, Some(v.trim_matches('"').to_string())),
        None => (body, None),
    };
    let lower = name.to_ascii_lowercase();
    (VALUE.contains(&lower.as_str()) || FLAG.contains(&lower.as_str()) || ONLINE.contains(&lower.as_str()))
        .then_some((lower, value))
}

/// Whether the switch takes a value (`/file=x`, also as the next argument).
pub fn takes_value(name: &str) -> bool {
    VALUE.contains(&name)
}

pub fn is_gbx_path(s: &str) -> bool {
    s.len() > 4 && s[s.len() - 4..].eq_ignore_ascii_case(".gbx")
}

fn classify(arg: &str) -> Option<Open> {
    let a = arg.trim().trim_matches('"');
    if link::is_tmtp(a) {
        return Some(link::parse(a).map(Open::Link).unwrap_or_else(|| Open::BadLink(a.to_string())));
    }
    is_gbx_path(a).then(|| Open::File(PathBuf::from(a)))
}

impl Launch {
    /// Parses an argument list (without the program name). The first file or link wins; later ones are
    /// ignored like the original, which has one `/file` and one `/url` slot (`/url` is checked first).
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Launch {
        let mut l = Launch::default();
        let mut it = args.into_iter().peekable();
        let (mut file, mut url) = (None, None);
        while let Some(arg) = it.next() {
            if let Some((name, mut value)) = original_switch(&arg) {
                let takes_value = VALUE.contains(&name.as_str()) || (ONLINE.contains(&name.as_str()) && value.is_some());
                // `/file C:\a.Gbx` (value as the next argument) is accepted too.
                if value.is_none() && VALUE.contains(&name.as_str()) && it.peek().is_some_and(|n| !n.starts_with('/')) {
                    value = it.next();
                }
                let v = value.clone().unwrap_or_default();
                match name.as_str() {
                    "title" => l.title = value,
                    "url" => url = value,
                    "file" => file = value,
                    "logfilename" => l.log_file_name = value,
                    "userdir" => l.user_dir = value,
                    "ini" => l.ini = value,
                    "config" => l.config = value,
                    "useexedir" => l.use_exe_dir = true,
                    "singleinst" => l.single_instance = true,
                    "nologs" => l.no_logs = true,
                    "nodaemon" => l.no_daemon = true,
                    "windowless" => l.windowless = true,
                    _ => {
                        if takes_value || ONLINE.contains(&name.as_str()) || name == "profile" {
                            l.online.push((name, v));
                        }
                    }
                }
                continue;
            }
            match classify(&arg) {
                Some(o) if l.open.is_none() && file.is_none() && url.is_none() => l.open = Some(o),
                Some(_) => {}
                None => l.rest.push(arg),
            }
        }
        // `/url` before `/file` (the original checks the URL switch before opening the file).
        if let Some(u) = url {
            l.open = Some(classify(&u).unwrap_or(Open::BadLink(u)));
        } else if let Some(f) = file {
            l.open = Some(Open::File(PathBuf::from(f)));
        }
        l
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Launch {
        Launch::parse(s.split_whitespace().map(String::from))
    }

    #[test]
    fn registry_command_lines_of_the_original() {
        let l = Launch::parse(["/useexedir", "/singleinst", "/file=C:\\Maps\\a.Challenge.Gbx"].map(String::from));
        assert!(l.use_exe_dir && l.single_instance);
        assert_eq!(l.open, Some(Open::File(PathBuf::from("C:\\Maps\\a.Challenge.Gbx"))));
        let l = p("/useexedir /singleinst /url=tmtp:///:tmx:download:tmnf?token=abc");
        assert_eq!(l.open, Some(Open::Link(TmtpLink::ManiaLink("tmx:download:tmnf?token=abc".into()))));
    }

    #[test]
    fn plain_arguments() {
        assert_eq!(p("x.Replay.Gbx").open, Some(Open::File("x.Replay.Gbx".into())));
        assert_eq!(p("tmtp://#join=s").open, Some(Open::Link(TmtpLink::Join {
            login: "s".into(),
            password: None,
            role: crate::JoinRole::Player
        })));
        assert_eq!(p("tmtp://#nope").open, Some(Open::BadLink("tmtp://#nope".into())));
        let l = p("--frames 5 x.gbx");
        assert_eq!(l.rest, ["--frames", "5"]);
        assert_eq!(l.open, Some(Open::File("x.gbx".into())));
    }

    #[test]
    fn value_in_next_argument_and_unix_paths() {
        assert_eq!(p("/file a.Gbx").open, Some(Open::File("a.Gbx".into())));
        assert!(original_switch("/home/me/a.Gbx").is_none());
        assert!(original_switch("/FILE=x").is_some());
        assert_eq!(p("/title=TMNF").title.as_deref(), Some("TMNF"));
    }

    #[test]
    fn online_switches_are_kept_aside() {
        let l = p("/join=srv /login=me /lan");
        assert_eq!(l.online.len(), 3);
        assert!(l.open.is_none());
    }

    #[test]
    fn url_wins_over_file() {
        let l = p("/file=a.Gbx /url=tmtp://#quit");
        assert_eq!(l.open, Some(Open::Link(TmtpLink::Quit)));
    }
}
