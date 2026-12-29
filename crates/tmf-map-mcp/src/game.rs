//! The game itself, without a window, as a second program (`tmf-client-mods --track-service`): it drives and draws the tracks,
//! so what is proven here is what a player gets.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use serde_json::Value;

/// One answer; eight large pictures fit.
const MAX_ANSWER: u64 = 128 * 1024 * 1024;

pub struct Game {
    program: Option<PathBuf>,
    /// The work folder; the game finds its own data there and nothing of the player's.
    folder: PathBuf,
    running: Option<Running>,
}

struct Running {
    child: Child,
    input: ChildStdin,
    /// `Err`: it said too much or ended.
    answers: Receiver<Result<String, String>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Beside this program, by the name the build gives it.
fn beside() -> Option<PathBuf> {
    let name = format!("tmf-client-mods{}", std::env::consts::EXE_SUFFIX);
    Some(std::env::current_exe().ok()?.parent()?.join(name)).filter(|p| p.is_file())
}

impl Game {
    pub fn new(program: Option<PathBuf>, folder: &Path) -> Game {
        Game { program: program.or_else(beside), folder: folder.into(), running: None }
    }

    /// `limit`: a drive that takes longer is given up, and the game with it.
    pub fn ask(&mut self, request: &Value, limit: Duration) -> Result<Value, String> {
        if crate::calls::given_up() {
            return Err(GIVEN_UP.into());
        }
        let mut game = match self.running.take() {
            Some(r) => r,
            None => self.start()?,
        };
        let sent = writeln!(game.input, "{request}").and_then(|()| game.input.flush());
        let answer = sent.map_err(|_| "the game has ended".to_string()).and_then(|()| wait(&game.answers, limit));
        // Whatever went wrong, the next one starts anew.
        let answer = answer?;
        self.running = Some(game);
        let v: Value = serde_json::from_str(&answer).map_err(|e| format!("the game answers strangely: {e}"))?;
        match v.get("error").and_then(Value::as_str) {
            Some(e) => Err(e.into()),
            None => Ok(v),
        }
    }

    fn start(&self) -> Result<Running, String> {
        let program = self.program.as_deref().ok_or("the game (tmf-client-mods) is not found; start this server with --client <program>")?;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let word = format!("answer{:x}x{nanos:x}", std::process::id());
        let mut command = Command::new(program);
        command.args(["--track-service", &word]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // No setting of the person at this computer has a say in what is proven here.
        for (key, _) in std::env::vars_os() {
            if key.to_str().is_some_and(|k| k.starts_with("TMF_") && k != "TMF_FV_DIST") {
                command.env_remove(&key);
            }
        }
        let own = self.folder.join(".opentmf-map-mcp");
        command.env("TMF_NO_UPDATE", "1").env("TMF_MODPACK", "0");
        for (key, name) in [("TMF_DATA_DIR", "data"), ("TMF_CACHE_DIR", "cache"), ("TMF_USER_DIR", "user"), ("TMF_PLUGIN_DATA", "plugins"), ("TMF_SETTINGS", "settings.toml")] {
            command.env(key, own.join(name));
        }
        let mut child = command.spawn().map_err(|e| format!("the game does not start: {e}"))?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else { return Err("the game has no ears".into()) };
        let (send, answers) = sync_channel(1);
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            loop {
                let next = line(&mut output, &word);
                let last = next.is_err();
                if send.send(next).is_err() || last {
                    return;
                }
            }
        });
        Ok(Running { child, input, answers })
    }
}

const GIVEN_UP: &str = "given up as asked";

fn wait(answers: &Receiver<Result<String, String>>, limit: Duration) -> Result<String, String> {
    let clock = Clock::of(limit);
    loop {
        match answers.recv_timeout(clock.left().min(Duration::from_millis(200))) {
            Ok(a) => return a,
            Err(RecvTimeoutError::Disconnected) => return Err("the game has ended".into()),
            Err(RecvTimeoutError::Timeout) if crate::calls::given_up() => return Err(GIVEN_UP.into()),
            Err(RecvTimeoutError::Timeout) if clock.left().is_zero() => return Err(format!("given up after {} s", limit.as_secs())),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// The next answer; all other lines are notes of the game.
fn line(output: &mut impl BufRead, word: &str) -> Result<String, String> {
    loop {
        let mut line = Vec::new();
        let n = output.by_ref().take(MAX_ANSWER).read_until(b'\n', &mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("the game has ended: a mistake in it, or a track it cannot load".into());
        }
        if n as u64 == MAX_ANSWER {
            return Err("the game says too much".into());
        }
        let answer = std::str::from_utf8(&line).ok().and_then(|l| l.strip_prefix(word)?.strip_prefix(' '));
        if let Some(a) = answer {
            return Ok(a.trim_end().into());
        }
    }
}

/// A limit for several drives together.
pub struct Clock(Instant);

impl Clock {
    pub fn of(whole: Duration) -> Clock {
        Clock(Instant::now() + whole)
    }

    pub fn left(&self) -> Duration {
        self.0.saturating_duration_since(Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_marked_lines_are_answers() {
        let mut out = &b"Note: a\nword2 {}\nword {\"a\":1}\r\n\xff\xfe\nword x\n"[..];
        assert_eq!(line(&mut out, "word").as_deref(), Ok("{\"a\":1}"));
        assert_eq!(line(&mut out, "word").as_deref(), Ok("x"));
        assert!(line(&mut out, "word").is_err());
    }

    #[test]
    fn a_game_that_is_not_there_or_says_nothing_is_a_mistake() {
        let folder = std::env::temp_dir();
        let ask = |program: Option<PathBuf>| Game { program, folder: folder.clone(), running: None }.ask(&serde_json::json!({}), Duration::from_secs(20));
        assert!(ask(None).unwrap_err().contains("--client"));
        assert!(ask(Some(folder.join("no-such-game"))).unwrap_err().contains("does not start"));
        // This test program does not know the switch and ends.
        assert!(ask(std::env::current_exe().ok()).unwrap_err().contains("ended"));
    }

    #[test]
    fn a_call_the_agent_gave_up_ends_at_once() {
        use crate::calls;
        let id = serde_json::json!("given up");
        let (_say, answers) = sync_channel(1);
        calls::begin(Some(&id));
        calls::give_up(Some(&id));
        let t = Instant::now();
        assert_eq!(wait(&answers, Duration::from_secs(60)).unwrap_err(), GIVEN_UP);
        assert!(t.elapsed() < Duration::from_secs(30));
        assert!(Game::new(None, Path::new(".")).ask(&Value::Null, Duration::ZERO).unwrap_err() == GIVEN_UP);
        calls::asked(Some(&id));
        assert!(!calls::given_up(), "the id is used again");
        calls::begin(None);
    }

    #[test]
    fn who_waits_too_long_gives_up() {
        let (_send, answers) = sync_channel(1);
        assert!(wait(&answers, Duration::from_millis(5)).unwrap_err().contains("given up"));
    }
}
