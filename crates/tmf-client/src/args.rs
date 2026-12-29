//! Command line, parsed by hand to avoid another dependency.

use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub struct Args {
    pub replay: Option<PathBuf>,
    pub live: bool,
    pub packs: Option<PathBuf>,
    pub frames: Option<u64>,
    pub mock: bool,
    pub autopilot: bool,
    pub vsync: bool,
    pub no_msaa: bool,
    pub bundle: bool,
    pub screenshot: Option<PathBuf>,
    pub screenshot_time: Option<f64>,
    pub camera_at: Option<[f32; 3]>,
    pub look: Option<[f32; 3]>,
    pub countdown: Option<f64>,
    pub profile: bool,
    pub present: Option<String>,
    pub latency: Option<u32>,
    pub backend: Option<String>,
    pub no_indirect: bool,
    pub menu: Option<String>,
    pub no_audio: bool,
    pub camera: Option<String>,
    pub ui: Option<String>,
    pub menu_script: Option<String>,
    /// Window client size in pixels (`--size 1665x1111`), for layout checks at other aspect ratios.
    pub size: Option<[u32; 2]>,
    /// File or link from the shell (`tmf-client x.Challenge.Gbx`, `tmtp://...`, `/file=`, `/url=`), see `einbindung`.
    pub shell: tmf_shell::Launch,
    /// `--tmx <id|link>`: download this TMX track and drive it.
    pub tmx: Option<String>,
    /// `--tmx-site tmnf|tmuf|nations|sunrise|original` (default tmnf).
    pub tmx_site: Option<String>,
    /// `--tmx-search <name>`, with `--tmx-author`, `--tmx-env`, `--tmx-count`: print matches and exit.
    pub tmx_search: Option<String>,
    pub tmx_author: Option<String>,
    pub tmx_env: Option<String>,
    pub tmx_count: Option<u32>,
    /// `--tmx-replay [n]`: also fetch the n-th best TMX replay (default 1) and watch it instead of driving.
    pub tmx_replay: Option<u32>,
    /// `--register [links|files|all]` / `--unregister` / `--association-status`.
    pub register: Option<String>,
    pub unregister: bool,
    pub association_status: bool,
    /// `--split N`: local split screen with N = 2..4 players on the given track (`--track` or a track file).
    pub split: Option<usize>,
    /// `--split-layout vertical|horizontal`: two players side by side (default) or above each other.
    pub split_layout: Option<String>,
    /// `--safe-mode`: plugins are listed but none is loaded (docs/PLUGIN-API.md 13.2).
    pub safe_mode: bool,
    /// `--shader-pack <id>[:<look>[:<level>]]`: switch this installed shader pack on for this run (profile unchanged).
    pub shader_pack: Option<String>,
    /// `--managed-by tm-horizon`: TM Horizon updates this install (install.json `updates`).
    pub managed_by: Option<String>,
    /// `--host`, `--join` and the `--net-...` options (experiment `net`).
    pub net: crate::net_play::NetArgs,
}

pub const MENU_SCREENS: [&str; 4] = ["main", "tracks", "replays", "settings"];
pub const CAMERAS: [&str; 4] = ["close", "far", "cockpit", "chase"];

/// Part of the help of the program with mods only.
#[cfg(feature = "mods")]
macro_rules! with_mods {
    ($mods:literal, $original:literal) => {
        $mods
    };
}
#[cfg(not(feature = "mods"))]
macro_rules! with_mods {
    ($mods:literal, $original:literal) => {
        $original
    };
}

pub const USAGE: &str = concat!("\
tmf-client [--replay <path>] [--live] [--packs <path>] [--frames N] [--mock] [--menu <screen>]
           [--ui original|modern] [--menu-script <steps>]
           [--autopilot] [--vsync] [--no-msaa] [--bundle] [--camera close|far|cockpit|chase]
           [--screenshot <file.png>] [--screenshot-time S] [--camera-at x,y,z --look x,y,z] [--no-audio]
           [--size WxH] [--countdown S] [--profile] [--present immediate|mailbox|fifo] [--latency 1-3] [--backend vulkan|dx12|metal] [--no-indirect]

  <file.Gbx> | tmtp://...   open a track or replay or a link (also /file=<path>, /url=<link>, /useexedir, /singleinst as in the original)
  --track <file>   drive this track (same as giving the file)
  --race-against <replay>   drive the replay's track live with the replay as ghost (= --replay <replay> --live)
", with_mods!("  --safe-mode      start without plugins (they stay listed in the plugin menu)
  --shader-pack <id>[:<look>[:<level>]]   switch an installed shader pack on for this run, with that look
", ""), "  --managed-by tm-horizon   TM Horizon updates this install (recorded in install.json)
  --split N        local split screen, N = 2..4 players on the track (input: one gamepad each, otherwise keyboard
                   WASD and arrows); with --split-layout vertical (side by side, default) or horizontal
  --host | --join <address or invitation>
                   network play: open a session on the --track, or join one
                   (host, host:port, [IPv6]:port); with --net-mode timeattack|rounds", with_mods!("|cup|coop,
                   --net-modes items,collision,portal,coop", ""), ", --net-port N (UDP, default 23600),
                   --net-password-stdin (first line of the standard input), --net-name <name>, --net-check (the host drives every finish again)
  --tmx <id|link>  load a track from TMX (cached), with --tmx-site tmnf|tmuf|nations|sunrise|original (default tmnf)
  --tmx-replay [n] with --tmx: also fetch the n-th best replay of the track (default 1) and watch it
  --tmx-search <text> [--tmx-author <name>] [--tmx-env <environment>] [--tmx-count N]   search TMX and print the hits
  --register [links|files|all] | --unregister | --association-status
                   associate tmtp:// links and/or .Gbx files with this client for the current user (with a backup),
                   undo it, show the state; never without asking
  Without --replay/--mock the main menu starts (tracks and replays from Documents/TrackMania, read-only).
  --replay <path>  play a replay (mode Replay; with --live: the replay's track, live input);
                   a .Challenge.Gbx is always driven live
  --live           drive live
  --packs <path>   folder with the game data packs (otherwise TMF_PACKS or the usual install folder)
  --menu <name>    start in a menu: main, tracks, replays, settings (for screenshots)
  --ui <kind>      original (default): original menus from the game data; modern: the former egui menus
                   (default with --menu); with --replay/--track only explicitly: original HUD and race menu
  --menu-script <steps>
                   operate the original menus by script, one step per frame, comma separated: up, down,
                   left, right, activate, back, wait, pause (also while racing), go:<card-id>, focus:<card-id>,
                   shot:<file> (image of the next frame, .png or .jpg), page:<frame>, type:<text>, confirm, backspace,
                   slash (the cursor into a list's search field)
                   (e.g. go:CardSolo,go:GridCampaigns#1,go:CardDifficultyNormal); --frames counts only afterwards
  --camera <name>  start camera: close (race camera 1), far (2), cockpit (3), chase (own chase camera)
  --no-audio       without sound (automated runs never have sound)
  --frames N       quit after N frames and print the FPS average
  --mock           built-in test track and test car (always on while feature `fv` is missing)
  --autopilot      the mock drives by itself (for automated tests)
  --vsync          start with vsync (key V toggles)
  --no-msaa        MSAA 4x off
  --bundle         render bundles instead of multi-draw-indirect (measurements)
  --screenshot <file.png>
                   save an image of the renderer (never of the desktop) as PNG: with --frames N after
                   the last frame, with --screenshot-time at that race time
  --screenshot-time S
                   race time in seconds at which the screenshot is taken (then exit)
  --camera-at x,y,z  free camera at this world position (metres, Y up), aim it with --look
  --look x,y,z     look-at target of the camera
  --size WxH       window size in pixels (layout checks at 3:2, 16:10 etc.; also for automated runs)
  --countdown S    start countdown in seconds (default 3; 0 = drive off immediately)
  --present <mode>  force the presentation mode (immediate, mailbox, fifo; measurements)
  --no-indirect    direct draws instead of multi-draw-indirect (measurements)
  --backend <api>  force the graphics API (vulkan, dx12, metal; measurements)
  --latency N      swapchain frame latency 1 to 3 (default 2)
  --profile        print per-frame phase times and a sim-thread measurement at the end

Keys (original): arrows/right Shift drive, Enter/right Ctrl respawn, Del/Backspace restart, 1 Behind,
        2 Close, 3-6/8/9/0 interior camera, 7 free camera, Esc pause menu. In addition (TMF_KEYS=original turns this off): WASD drive,
        R restart, C next camera (incl. own chase camera), F free camera (WASD+mouse, E/Q up/down,
        Shift faster; arrows keep driving), V vsync, M release/grab the mouse, F3 FPS, F10 screenshot (ScreenShotNN.bmp in the own data folder).
        Gamepad: A/RT throttle, X/LT brake, Y respawn, B restart, left stick steers, Start pause.");

impl Args {
    pub fn parse<I: IntoIterator<Item = String>>(it: I) -> Result<Args, String> {
        let mut a = Args::default();
        let mut shell_args: Vec<String> = Vec::new();
        let mut it = it.into_iter().peekable();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--replay" | "--track" => a.replay = Some(value(&mut it, "--replay")?.into()),
                "--split" => {
                    let v = value(&mut it, "--split")?;
                    match v.parse::<usize>() {
                        Ok(n) if (2..=crate::split::MAX_PLAYERS).contains(&n) => a.split = Some(n),
                        _ => return Err(format!("--split: expected 2 to 4 players, got '{v}'")),
                    }
                }
                "--split-layout" => {
                    let v = value(&mut it, "--split-layout")?;
                    if crate::split::Layout::from_name(&v).is_none() {
                        return Err(format!("--split-layout: expected vertical or horizontal, got '{v}'"));
                    }
                    a.split_layout = Some(v);
                }
                "--packs" => a.packs = Some(value(&mut it, "--packs")?.into()),
                "--frames" => {
                    let v = value(&mut it, "--frames")?;
                    a.frames = Some(v.parse().map_err(|_| format!("--frames: invalid number '{v}'"))?);
                }
                "--screenshot" => a.screenshot = Some(value(&mut it, "--screenshot")?.into()),
                "--screenshot-time" => {
                    let v = value(&mut it, "--screenshot-time")?;
                    a.screenshot_time = Some(parse_secs(&v, "--screenshot-time")?);
                }
                "--camera-at" => a.camera_at = Some(vec3(&value(&mut it, "--camera-at")?, "--camera-at")?),
                "--look" => a.look = Some(vec3(&value(&mut it, "--look")?, "--look")?),
                "--countdown" => {
                    let v = value(&mut it, "--countdown")?;
                    a.countdown = Some(parse_secs(&v, "--countdown")?);
                }
                "--profile" => a.profile = true,
                "--no-indirect" => a.no_indirect = true,
                "--no-audio" => a.no_audio = true,
                "--menu" => {
                    let v = value(&mut it, "--menu")?;
                    if !MENU_SCREENS.contains(&v.as_str()) {
                        return Err(format!("--menu: expected {}, got '{v}'", MENU_SCREENS.join(", ")));
                    }
                    a.menu = Some(v);
                }
                "--ui" => {
                    let v = value(&mut it, "--ui")?;
                    if !["original", "modern"].contains(&v.as_str()) {
                        return Err(format!("--ui: expected original or modern, got '{v}'"));
                    }
                    a.ui = Some(v);
                }
                "--menu-script" => a.menu_script = Some(value(&mut it, "--menu-script")?),
                "--camera" => {
                    let v = value(&mut it, "--camera")?;
                    if !CAMERAS.contains(&v.as_str()) {
                        return Err(format!("--camera: expected {}, got '{v}'", CAMERAS.join(", ")));
                    }
                    a.camera = Some(v);
                }
                "--present" => {
                    let v = value(&mut it, "--present")?;
                    if !["immediate", "mailbox", "fifo"].contains(&v.as_str()) {
                        return Err(format!("--present: expected immediate, mailbox or fifo, got '{v}'"));
                    }
                    a.present = Some(v);
                }
                "--backend" => {
                    let v = value(&mut it, "--backend")?;
                    if !["vulkan", "dx12", "metal"].contains(&v.as_str()) {
                        return Err(format!("--backend: expected vulkan, dx12 or metal, got '{v}'"));
                    }
                    a.backend = Some(v);
                }
                "--latency" => {
                    let v = value(&mut it, "--latency")?;
                    match v.parse::<u32>() {
                        Ok(n) if (1..=3).contains(&n) => a.latency = Some(n),
                        _ => return Err(format!("--latency: expected 1 to 3, got '{v}'")),
                    }
                }
                "--size" => a.size = Some(size(&value(&mut it, "--size")?)?),
                "--live" => a.live = true,
                "--race-against" => {
                    a.replay = Some(PathBuf::from(value(&mut it, "--race-against")?));
                    a.live = true;
                }
                "--safe-mode" => a.safe_mode = true,
                "--shader-pack" => a.shader_pack = Some(value(&mut it, "--shader-pack")?),
                "--managed-by" => a.managed_by = Some(value(&mut it, "--managed-by")?),
                "--mock" => a.mock = true,
                "--autopilot" => a.autopilot = true,
                "--vsync" => a.vsync = true,
                "--no-msaa" => a.no_msaa = true,
                "--bundle" => a.bundle = true,
                "--tmx" => a.tmx = Some(value(&mut it, "--tmx")?),
                "--tmx-site" => {
                    let v = value(&mut it, "--tmx-site")?;
                    if tmf_tmx::Site::from_name(&v).is_none() {
                        return Err(format!("--tmx-site: expected tmnf, tmuf, nations, sunrise or original, got '{v}'"));
                    }
                    a.tmx_site = Some(v);
                }
                "--tmx-search" => a.tmx_search = Some(value(&mut it, "--tmx-search")?),
                "--tmx-author" => a.tmx_author = Some(value(&mut it, "--tmx-author")?),
                "--tmx-env" => {
                    let v = value(&mut it, "--tmx-env")?;
                    if tmf_tmx::Environment::from_name(&v).is_none() {
                        return Err(format!("--tmx-env: expected Snow, Desert, Rally, Island, Coast, Bay or Stadium, got '{v}'"));
                    }
                    a.tmx_env = Some(v);
                }
                "--tmx-count" => {
                    let v = value(&mut it, "--tmx-count")?;
                    a.tmx_count = Some(v.parse().map_err(|_| format!("--tmx-count: invalid number '{v}'"))?);
                }
                "--tmx-replay" => {
                    let n = match it.peek().and_then(|v| v.parse::<u32>().ok()) {
                        Some(n) => {
                            it.next();
                            n
                        }
                        None => 1,
                    };
                    a.tmx_replay = Some(n.max(1));
                }
                "--register" => {
                    let what = match it.peek().filter(|v| ["links", "files", "all"].contains(&v.as_str())) {
                        Some(_) => it.next().unwrap_or_default(),
                        None => "all".to_string(),
                    };
                    a.register = Some(what);
                }
                "--unregister" => a.unregister = true,
                "--association-status" => a.association_status = true,
                "--host" | "--join" | "--net-mode" | "--net-modes" | "--net-port" | "--net-password-stdin" | "--net-name" | "--net-check" => {
                    a.net.option(&arg, || value(&mut it, &arg))?;
                }
                "-h" | "--help" => return Err(USAGE.to_string()),
                other => {
                    // A path or link from the shell, or one of the original's `/switch[=value]` parameters.
                    let is_switch = tmf_shell::launch::original_switch(other);
                    if is_switch.is_none() && !tmf_shell::launch::is_gbx_path(other) && !tmf_shell::link::is_tmtp(other) {
                        return Err(format!("unknown option '{other}'\n\n{USAGE}"));
                    }
                    shell_args.push(other.to_string());
                    if let Some((name, None)) = is_switch
                        && tmf_shell::launch::takes_value(&name)
                        && let Some(v) = it.next_if(|n| !n.starts_with('/') && !n.starts_with("--"))
                    {
                        shell_args.push(v);
                    }
                }
            }
        }
        a.shell = tmf_shell::Launch::parse(shell_args);
        match &a.shell.open {
            Some(tmf_shell::Open::File(p)) if a.replay.is_none() => a.replay = Some(p.clone()),
            _ => {}
        }
        if a.look.is_some() && a.camera_at.is_none() {
            return Err("--look needs --camera-at".to_string());
        }
        if a.split.is_some() && a.replay.as_deref().is_none_or(|p| !crate::sim_factory::is_challenge(p)) {
            return Err("--split needs a track (--track <file.Challenge.Gbx>)".to_string());
        }
        a.net.check(a.replay.as_deref(), a.split.is_some() || a.mock)?;
        Ok(a)
    }

    /// Runs started by scripts or agents: default settings, no saving, no sound.
    pub fn automated(&self) -> bool {
        self.frames.is_some() || self.screenshot.is_some() || self.screenshot_time.is_some()
    }

    /// Original menus (tmf-menu) as the front-end; `--menu <egui screen>` implies the egui menus.
    pub fn original_menus(&self) -> bool {
        match self.ui.as_deref() {
            Some(u) => u == "original",
            None => self.menu.is_none(),
        }
    }

    /// A track given on the command line skips the menu.
    pub fn direct(&self) -> bool {
        self.replay.is_some() || self.mock
    }

    pub fn countdown_duration(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(self.countdown.unwrap_or(DEFAULT_COUNTDOWN_S))
    }
}

/// The original's race countdown lasts 2500 ms.
pub const DEFAULT_COUNTDOWN_S: f64 = 2.5;

fn parse_secs(v: &str, name: &str) -> Result<f64, String> {
    match v.replace(',', ".").parse::<f64>() {
        Ok(x) if x.is_finite() && (0.0..=3600.0).contains(&x) => Ok(x),
        _ => Err(format!("{name}: invalid number of seconds '{v}'")),
    }
}

/// "x,y,z" with decimal points -> three finite numbers.
fn vec3(v: &str, name: &str) -> Result<[f32; 3], String> {
    let parts: Vec<&str> = v.split(',').collect();
    let bad = || format!("{name}: expected x,y,z (metres, decimal point), got '{v}'");
    if parts.len() != 3 {
        return Err(bad());
    }
    let mut out = [0.0f32; 3];
    for (o, p) in out.iter_mut().zip(parts) {
        *o = p.trim().parse::<f32>().ok().filter(|x| x.is_finite()).ok_or_else(bad)?;
    }
    Ok(out)
}

/// "1665x1111" -> window size in pixels.
fn size(v: &str) -> Result<[u32; 2], String> {
    let bad = || format!("--size: expected WIDTHxHEIGHT (e.g. 1665x1111), got '{v}'");
    let (w, h) = v.split_once(['x', 'X']).ok_or_else(bad)?;
    let (w, h) = (w.trim().parse::<u32>().map_err(|_| bad())?, h.trim().parse::<u32>().map_err(|_| bad())?);
    if !(160..=16384).contains(&w) || !(120..=16384).contains(&h) {
        return Err(bad());
    }
    Ok([w, h])
}

fn value(it: &mut impl Iterator<Item = String>, name: &str) -> Result<String, String> {
    it.next().ok_or_else(|| format!("{name} needs a value"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_flag_parses_width_and_height() {
        assert_eq!(p("--size 1665x1111").unwrap().size, Some([1665, 1111]));
        assert!(p("--size 1665").is_err() && p("--size ax1").is_err() && p("--size 10x10").is_err());
    }

    fn p(s: &str) -> Result<Args, String> {
        Args::parse(s.split_whitespace().map(String::from))
    }

    #[test]
    fn parses_flags() {
        let a = p("--mock --frames 2000 --replay a.Replay.Gbx --live --vsync").unwrap();
        assert!(a.mock && a.live && a.vsync);
        assert_eq!(a.frames, Some(2000));
        assert_eq!(a.replay.unwrap().to_str(), Some("a.Replay.Gbx"));
    }

    #[test]
    fn parses_screenshot_and_camera_options() {
        let a = p("--screenshot out.png --camera-at 1,2.5,-3 --look 0,0,0 --countdown 0 --profile --screenshot-time 4.5")
            .unwrap();
        assert_eq!(a.screenshot.unwrap().to_str(), Some("out.png"));
        assert_eq!(a.camera_at, Some([1.0, 2.5, -3.0]));
        assert_eq!(a.look, Some([0.0, 0.0, 0.0]));
        assert_eq!(a.countdown, Some(0.0));
        assert_eq!(a.screenshot_time, Some(4.5));
        assert!(a.profile);
        assert!(p("--camera-at 1,2").is_err());
        assert!(p("--camera-at 1,2,x").is_err());
        assert!(p("--look 1,2,3").is_err(), "--look without --camera-at");
        assert!(p("--countdown -1").is_err());
    }

    #[test]
    fn countdown_defaults_to_the_original_two_and_a_half_seconds() {
        assert_eq!(Args::default().countdown_duration().as_millis(), 2500);
        let a = p("--countdown 0").unwrap();
        assert!(a.countdown_duration().is_zero());
    }

    #[test]
    fn rejects_garbage() {
        assert!(p("--frames x").is_err());
        assert!(p("--frames").is_err());
        assert!(p("--nope").is_err());
        assert!(p("--menu foo").is_err());
        assert!(p("--camera top").is_err());
    }

    #[test]
    fn shell_files_links_and_original_switches() {
        let a = p("a.Challenge.Gbx --frames 3").unwrap();
        assert_eq!(a.replay.unwrap().to_str(), Some("a.Challenge.Gbx"));
        let a = p("/useexedir /singleinst /file=b.Replay.Gbx").unwrap();
        assert_eq!(a.replay.unwrap().to_str(), Some("b.Replay.Gbx"));
        assert!(a.shell.single_instance && a.shell.use_exe_dir);
        let a = p("tmtp:///:tmx:download:tmnf?token=x").unwrap();
        assert!(matches!(a.shell.open, Some(tmf_shell::Open::Link(tmf_shell::TmtpLink::ManiaLink(_)))));
        assert!(a.replay.is_none());
        assert!(p("/bogus").is_err() && p("notes.txt").is_err());
    }

    #[test]
    fn tmx_and_association_options() {
        let a = p("--tmx 13809065 --tmx-site tmnf --tmx-replay 2 --frames 5").unwrap();
        assert_eq!((a.tmx.as_deref(), a.tmx_replay, a.tmx_site.as_deref()), (Some("13809065"), Some(2), Some("tmnf")));
        assert_eq!(p("--tmx 5 --tmx-replay").unwrap().tmx_replay, Some(1));
        let a = p("--tmx-search Short --tmx-author KarjeN --tmx-env stadium --tmx-count 5").unwrap();
        assert!(a.tmx_search.as_deref() == Some("Short") && a.tmx_count == Some(5));
        assert!(p("--tmx-env moon").is_err() && p("--tmx-site foo").is_err());
        assert_eq!(p("--register").unwrap().register.as_deref(), Some("all"));
        assert_eq!(p("--register links --frames 1").unwrap().register.as_deref(), Some("links"));
        assert!(p("--unregister").unwrap().unregister);
    }

    #[test]
    fn menu_camera_and_modes() {
        let a = p("--menu tracks --camera far --no-audio --frames 10").unwrap();
        assert_eq!(a.menu.as_deref(), Some("tracks"));
        assert_eq!(a.camera.as_deref(), Some("far"));
        assert!(a.no_audio && a.automated() && !a.direct());
        assert!(p("--mock").unwrap().direct());
        assert!(!p("").unwrap().automated());
    }

    #[test]
    fn original_menus_by_default() {
        assert!(p("").unwrap().original_menus());
        assert!(!p("--ui modern").unwrap().original_menus());
        assert!(!p("--menu tracks").unwrap().original_menus());
        assert!(p("--menu tracks --ui original").unwrap().original_menus());
        assert!(p("--ui classic").is_err());
        assert_eq!(p("--menu-script go:CardSolo,down").unwrap().menu_script.as_deref(), Some("go:CardSolo,down"));
    }
}
