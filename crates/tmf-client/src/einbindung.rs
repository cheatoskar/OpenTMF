//! System integration and TMX at startup: association commands, TMX search, `--tmx`, files and links from the
//! shell. Runs before the window opens and turns everything into a local file for the existing `--replay` path.
//! Sources and gaps:.

use std::process::ExitCode;

use tmf_shell::link::{self, TmtpLink};
use tmf_shell::{Open, register};
use tmf_tmx::{Dirs, Environment, Search, Site, Tmx, TrackRef, UreqHttp};

use crate::args::Args;

type Http = tmf_tmx::http::Polite<UreqHttp>;

fn http() -> Http {
    tmf_tmx::http::Polite::new(UreqHttp::default())
}

fn dirs() -> Result<Dirs, String> {
    Dirs::system().ok_or_else(|| "no own data folder found".to_string())
}

/// `Some(code)` ends the program (command done or failed); `None` continues with `args.replay` possibly set.
pub fn run(args: &mut Args) -> Option<ExitCode> {
    let result = if args.register.is_some() || args.unregister || args.association_status {
        association(args)
    } else if let Some(q) = args.tmx_search.clone() {
        search(args, &q)
    } else if let Some(Open::Link(l)) = args.shell.open.clone() {
        open_link(args, &l)
    } else if let Some(Open::BadLink(l)) = args.shell.open.clone() {
        Err(format!("Link not understood: {l}"))
    } else if let Some(t) = args.tmx.clone() {
        open_tmx(args, &t)
    } else {
        return None;
    };
    match result {
        Ok(Next::Continue) => None,
        Ok(Next::Done) => Some(ExitCode::SUCCESS),
        Err(e) => {
            eprintln!("{e}");
            Some(ExitCode::from(2))
        }
    }
}

enum Next {
    Continue,
    Done,
}

fn site_of(args: &Args) -> Site {
    args.tmx_site.as_deref().and_then(Site::from_name).unwrap_or(Site::Tmnf)
}

fn ms(t: u32) -> String {
    format!("{}:{:02}.{:03}", t / 60000, t / 1000 % 60, t % 1000)
}

fn search(args: &Args, text: &str) -> Result<Next, String> {
    let site = site_of(args);
    let tmx = Tmx::new(site, http(), dirs()?);
    let page = tmx
        .search(&Search {
            name: Some(text.to_string()),
            author: args.tmx_author.clone(),
            environment: args.tmx_env.as_deref().and_then(Environment::from_name),
            count: args.tmx_count,
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
    for t in &page.results {
        println!(
            "{}:{}  {}  von {}  Autorenzeit {}  {}",
            site.name(),
            t.track_id,
            t.track_name,
            t.author(),
            ms(t.author_time),
            t.environment().map_or("", |e| e.name())
        );
    }
    println!("{} hits{}", page.results.len(), if page.more { " (more available)" } else { "" });
    Ok(Next::Done)
}

fn open_tmx(args: &mut Args, input: &str) -> Result<Next, String> {
    let r = TrackRef::parse(input, site_of(args)).map_err(|e| e.to_string())?;
    let tmx = Tmx::new(r.site, http(), dirs()?);
    let info = tmx.info(r.id).map_err(|e| e.to_string())?;
    println!("TMX {}:{} \"{}\" von {}, Autorenzeit {}", r.site.name(), r.id, info.track_name, info.author(), ms(info.author_time));
    let track = tmx.download_track(r.id).map_err(|e| e.to_string())?;
    println!("Track: {}", track.display());
    args.replay = Some(track);
    if let Some(n) = args.tmx_replay {
        let list = tmx.replays(r.id, n).map_err(|e| e.to_string())?;
        let rep = list.get(n as usize - 1).ok_or_else(|| format!("TMX has no replay at rank {n} for this track"))?;
        let file = tmx.download_replay(rep.replay_id).map_err(|e| e.to_string())?;
        println!("Replay rank {n}: {} by {} ({})", ms(rep.replay_time), rep.user.as_ref().map_or("?", |u| u.name.as_str()), file.display());
        args.replay = Some(file);
    }
    Ok(Next::Continue)
}

fn open_link(args: &mut Args, l: &TmtpLink) -> Result<Next, String> {
    match l {
        TmtpLink::Quit => Ok(Next::Done),
        l if l.is_online_only() => Err(
            "This tmtp:// link concerns the online services (servers, friends, rankings). They are not part of this client."
                .to_string(),
        ),
        TmtpLink::ManiaLink(addr) => match link::tmx_token(addr) {
            Some((site, _)) => Err(format!(
                "This link (\"Play\" on TMX, site {site}) contains only an encrypted token. The original lets the online \
                 ManiaLink service resolve it; without that service the track cannot be determined. Instead: tmf-client --tmx <track number or link of the TMX page>."
            )),
            None => Err(format!("ManiaLink address \"{addr}\" can only be resolved by the online ManiaLink service.")),
        },
        TmtpLink::ManiaCodeUrl(url) => {
            let http = http();
            let dirs = dirs()?;
            let actions = tmf_tmx::maniacode::fetch(&http, url).map_err(|e| e.to_string())?;
            let mut opened = false;
            for a in &actions {
                use tmf_tmx::maniacode::Kind;
                match a.kind {
                    Kind::Other => println!("ManiaCode: action '{}' is skipped", a.element),
                    _ if opened => println!("ManiaCode: further action '{}' skipped (one track per start)", a.element),
                    _ => {
                        let file = tmf_tmx::maniacode::download(&http, &dirs, a).map_err(|e| e.to_string())?;
                        println!("ManiaCode {}: {}", a.element, file.display());
                        args.replay = Some(file);
                        opened = true;
                    }
                }
            }
            if opened { Ok(Next::Continue) } else { Err("The ManiaCode contains nothing this client executes.".into()) }
        }
        _ => Err("Link not supported".into()),
    }
}

fn association(args: &Args) -> Result<Next, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Programmdatei: {e}"))?;
    let backup = std::env::var_os("TMF_SHELL_BACKUP")
        .map(std::path::PathBuf::from)
        .or_else(|| tmf_paths::data_dir().map(|d| d.join("shell-backup.json")))
        .ok_or("no own data folder found")?;
    let targets = match args.register.as_deref() {
        Some("links") => register::Targets { links: true, files: false },
        Some("files") => register::Targets { links: false, files: true },
        _ => register::Targets::ALL,
    };
    #[cfg(windows)]
    {
        use tmf_shell::registry::{Registry, WinRegistry};
        // `TMF_REGISTRY_TEST_ROOT=Software\tmnf-rust-test\Classes` redirects every write into a scratch key.
        let mut reg = match std::env::var("TMF_REGISTRY_TEST_ROOT") {
            Ok(r) if r.to_ascii_lowercase().starts_with(r"software\tmnf-rust-test") => WinRegistry::with_roots(&r, r"Software\Classes"),
            _ => WinRegistry::classes(),
        };
        run_association(args, &mut reg as &mut dyn Registry, &exe, &backup, targets)
    }
    #[cfg(not(windows))]
    {
        let mut x = tmf_shell::xdg::SystemXdg;
        let lines = if args.unregister {
            tmf_shell::xdg::unregister(&mut x, &backup)?
        } else if args.register.is_some() {
            tmf_shell::xdg::register(&mut x, &exe, &backup)?
        } else {
            vec!["Association on Linux: only --register/--unregister (draft, xdg-mime)".into()]
        };
        let _ = targets;
        lines.iter().for_each(|l| println!("{l}"));
        Ok(Next::Done)
    }
}

#[cfg(windows)]
fn run_association(
    args: &Args,
    reg: &mut dyn tmf_shell::registry::Registry,
    exe: &std::path::Path,
    backup: &std::path::Path,
    targets: register::Targets,
) -> Result<Next, String> {
    let report = if args.unregister {
        register::unregister(reg, backup)?
    } else if args.register.is_some() {
        register::register(reg, exe, backup, targets)?
    } else {
        register::Report::default()
    };
    report.lines.iter().for_each(|l| println!("{l}"));
    register::status(reg, exe)?.describe().iter().for_each(|l| println!("{l}"));
    Ok(Next::Done)
}
