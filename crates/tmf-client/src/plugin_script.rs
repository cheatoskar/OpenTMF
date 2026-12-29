//! Test hook `TMF_PLUGIN_SCRIPT=<file>` (automated runs only): drives the plugin UI and hotkeys with synthetic input
//! inside our own window, so a real plugin can be tested end to end without touching the desktop. One step per line:
//!
//! ```text
//! wait 2000                    # milliseconds
//! menu on | menu off           # plugin menu
//! move 120 340                 # mouse position in window pixels
//! click 120 340                # press, release on the next frame
//! key Ctrl+F9                  # plugin hotkey or menu key
//! race-key Digit7 on|off       # key of the race pressed or released
//! wait-log <text> [timeout_ms] # until the plugin log gets a new line containing <text> (default 60 s)
//! wait-phase menu|race|loading [timeout_ms]
//! shot <file.png>              # screenshot of our window
//! restart                      # as the "Give up" key
//! drop <file>|<file>...        # as files dropped on the window together
//! watch-run                    # result screen: play the run just driven again
//! photo key Shift+F12          # photo mode's input (photo.rs): key, wheel <mods> <steps>, middle <mods> <u> <v>, camera, pause, swap, look <name>, state
//! plugin <id> on|off           # as the switch in the plugin menu
//! look <id> <look> [level]     # look of a shader pack
//! improved on|off              # graphics option
//! page up|down|left|right|accept|back # our own page of the plugin menu, as with a controller
//! focus                        # plugin UI treats the window as focused (top bar on mouse at the top edge)
//! quit
//! ```

use crate::{App, Phase};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tmf_plugins::input;
use winit::event_loop::ActiveEventLoop;

#[derive(Clone, Debug)]
enum Step {
    Wait(Duration),
    Menu(bool),
    RaceKey(winit::keyboard::KeyCode, bool),
    Move(f32, f32),
    Click(f32, f32),
    Release,
    Key { ctrl: bool, shift: bool, alt: bool, key: String },
    KeyUp(String),
    WaitLog(String, Duration),
    WaitPhase(String, Duration),
    Shot(PathBuf),
    Restart,
    Drop(Vec<PathBuf>),
    WatchRun,
    Photo(String),
    Plugin(String, bool),
    Look(String, String, Option<String>),
    Improved(bool),
    Page(crate::input::PadNav),
    Focus,
    Quit,
}

pub struct PluginScript {
    steps: Vec<Step>,
    next: usize,
    since: Instant,
    /// Plugin log length when the running `wait-log` step began.
    log_from: Option<usize>,
}

fn parse(text: &str) -> Result<Vec<Step>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (cmd, rest) = line.split_once(' ').map_or((line, ""), |(a, b)| (a, b.trim()));
        let num = |s: &str| s.parse::<f32>().map_err(|_| format!("line {}: number expected: {line}", n + 1));
        let ms = |s: Option<&str>, d: u64| s.map_or(Ok(Duration::from_millis(d)), |v| num(v).map(|v| Duration::from_millis(v as u64)));
        let xy = || -> Result<(f32, f32), String> {
            let mut it = rest.split_whitespace();
            Ok((num(it.next().unwrap_or(""))?, num(it.next().unwrap_or(""))?))
        };
        out.push(match cmd {
            "wait" => Step::Wait(ms(Some(rest), 0)?),
            "menu" => Step::Menu(rest == "on"),
            "move" => xy().map(|(x, y)| Step::Move(x, y))?,
            "click" => xy().map(|(x, y)| Step::Click(x, y))?,
            "key" => {
                let parts: Vec<&str> = rest.split('+').map(str::trim).collect();
                let key = parts.last().copied().unwrap_or("").to_string();
                let has = |m: &str| parts.iter().any(|p| p.eq_ignore_ascii_case(m));
                Step::Key { ctrl: has("ctrl"), shift: has("shift"), alt: has("alt"), key }
            }
            "race-key" => {
                let (key, on) = rest.split_once(' ').unwrap_or((rest, "on"));
                let code = crate::input::parse_key(key).ok_or_else(|| format!("line {}: unknown key: {line}", n + 1))?;
                Step::RaceKey(code, on == "on")
            }
            "wait-log" => {
                let (t, timeout) = match rest.rsplit_once(' ') {
                    Some((t, v)) if v.parse::<u64>().is_ok() => (t, ms(Some(v), 0)?),
                    _ => (rest, Duration::from_secs(60)),
                };
                Step::WaitLog(t.to_string(), timeout)
            }
            "wait-phase" => {
                let mut it = rest.split_whitespace();
                let phase = it.next().unwrap_or("").to_string();
                Step::WaitPhase(phase, ms(it.next(), 60_000)?)
            }
            "shot" => Step::Shot(PathBuf::from(rest)),
            "restart" => Step::Restart,
            "drop" => Step::Drop(rest.split('|').map(PathBuf::from).collect()),
            "watch-run" => Step::WatchRun,
            "photo" => Step::Photo(rest.to_string()),
            "plugin" => {
                let (id, on) = rest.split_once(' ').unwrap_or((rest, "on"));
                Step::Plugin(id.to_string(), on == "on")
            }
            "look" => {
                let mut it = rest.split_whitespace().map(str::to_string);
                Step::Look(it.next().unwrap_or_default(), it.next().unwrap_or_default(), it.next())
            }
            "improved" => Step::Improved(rest == "on"),
            "page" => {
                use crate::input::PadNav::*;
                let all = [("up", Up), ("down", Down), ("left", Left), ("right", Right), ("accept", Accept), ("back", Back)];
                Step::Page(all.into_iter().find(|(n, _)| *n == rest).ok_or_else(|| format!("line {}: unknown direction: {line}", n + 1))?.1)
            }
            "focus" => Step::Focus,
            "quit" => Step::Quit,
            _ => return Err(format!("line {}: unknown step: {line}", n + 1)),
        });
    }
    Ok(out)
}

impl PluginScript {
    pub fn from_env(automated: bool) -> Option<PluginScript> {
        let path = std::env::var_os("TMF_PLUGIN_SCRIPT").filter(|_| automated)?;
        match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| parse(&t)) {
            Ok(steps) => Some(PluginScript { steps, next: 0, since: Instant::now(), log_from: None }),
            Err(e) => {
                eprintln!("TMF_PLUGIN_SCRIPT: {e}");
                None
            }
        }
    }
}

fn log_text() -> String {
    tmf_plugins::log_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default()
}

impl App {
    /// One script step per frame at most; a waiting step holds the rest.
    pub(crate) fn run_plugin_script(&mut self, el: &ActiveEventLoop) {
        let Some(s) = self.plugin_script.as_mut() else { return };
        let Some(step) = s.steps.get(s.next).cloned() else { return };
        let elapsed = s.since.elapsed();
        let done = match &step {
            Step::Wait(d) => elapsed >= *d,
            Step::Menu(on) => {
                if *on {
                    self.plugins.open_menu();
                } else {
                    input::set_menu(false);
                }
                true
            }
            Step::Move(x, y) => {
                input::mouse_pos(*x, *y);
                true
            }
            Step::Click(x, y) => {
                input::mouse_pos(*x, *y);
                input::mouse_button(0, true);
                s.steps.insert(s.next + 1, Step::Release);
                true
            }
            Step::Release => {
                input::mouse_button(0, false);
                true
            }
            Step::Key { ctrl, shift, alt, key } => {
                input::modifiers(*ctrl, *shift, *alt, false);
                input::key(key, true, *ctrl, *shift, *alt, false);
                s.steps.insert(s.next + 1, Step::KeyUp(key.clone()));
                true
            }
            Step::KeyUp(key) => {
                input::key(key, false, false, false, false, false);
                input::modifiers(false, false, false, false);
                true
            }
            Step::WaitLog(text, timeout) => {
                let log = log_text();
                let from = *s.log_from.get_or_insert(log.len());
                if log.get(from..).is_some_and(|t| t.contains(text.as_str())) {
                    true
                } else if elapsed >= *timeout {
                    eprintln!("TMF_PLUGIN_SCRIPT: timed out waiting for log text \"{text}\"");
                    true
                } else {
                    false
                }
            }
            Step::WaitPhase(want, timeout) => {
                let now = match self.phase {
                    Phase::Menu => "menu",
                    Phase::Race(_) => "race",
                    Phase::Loading { .. } => "loading",
                    _ => "other",
                };
                if now == want {
                    true
                } else if elapsed >= *timeout {
                    eprintln!("TMF_PLUGIN_SCRIPT: timed out waiting for phase {want} (now {now})");
                    true
                } else {
                    false
                }
            }
            Step::Shot(p) => {
                self.shot_request = Some(p.clone());
                true
            }
            Step::RaceKey(code, pressed) => {
                // As the window does it with a real one.
                if let Some(n) = self.net.as_mut().filter(|_| *pressed) {
                    n.touched();
                }
                self.on_race_key(*code, *pressed, false);
                true
            }
            Step::Restart => {
                self.restart_race();
                true
            }
            Step::Drop(files) => {
                self.dropped.extend(files.iter().cloned());
                true
            }
            Step::WatchRun => {
                self.play_run_again();
                true
            }
            Step::Photo(what) => {
                self.photo_script(what);
                true
            }
            Step::Plugin(id, on) => {
                tmf_plugins::set_plugin_enabled(id, *on);
                true
            }
            Step::Look(id, look, level) => {
                if !tmf_plugins::shader::choose_look(id, look, level.as_deref()) {
                    eprintln!("TMF_PLUGIN_SCRIPT: no look {look} in {id}");
                }
                true
            }
            Step::Improved(on) => {
                if let Some(g) = self.gfx.as_mut() {
                    g.set_improved(*on);
                }
                true
            }
            Step::Page(nav) => {
                self.modes_page_nav(&[*nav]);
                true
            }
            Step::Focus => {
                self.plugins.script_focus = true;
                true
            }
            Step::Quit => {
                println!("TMF_PLUGIN_SCRIPT: quit");
                self.finish(el);
                true
            }
        };
        let Some(s) = self.plugin_script.as_mut() else { return };
        if done {
            println!("TMF_PLUGIN_SCRIPT: {step:?} done after {} ms", elapsed.as_millis());
            s.next += 1;
            s.since = Instant::now();
            s.log_from = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steps() {
        let s = parse("menu on\nclick 10 20 # start\nwait-log Loading map 30000\nkey Ctrl+F9\nwait-phase race\nquit\n").unwrap();
        assert!(matches!(s[1], Step::Click(10.0, 20.0)));
        assert!(matches!(&s[2], Step::WaitLog(t, d) if t == "Loading map" && d.as_secs() == 30));
        assert!(matches!(&s[3], Step::Key { ctrl: true, key, .. } if key == "F9"));
        assert!(matches!(&s[4], Step::WaitPhase(p, d) if p == "race" && d.as_secs() == 60));
        assert!(matches!(parse("watch-run").unwrap()[0], Step::WatchRun));
        assert!(parse("jump 1").is_err());
    }
}
