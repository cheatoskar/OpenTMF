//! What is played and who decides about it: the plan of tracks, the lobby and the requests of [`crate::admin`].

use super::{HOME_BITS, Server, ServerEvent, Slot, psk_of};
use crate::admin::{MAX_PEOPLE, MAX_TRACKS, MAX_TRACKS_BYTES, PlayerRow, Refusal, Reply, Request, Role, Settings, Status, TrackRow};
use crate::crypto::{self, Hash};
use crate::flow::{AutoStart, FlowSettings, Phase};
use crate::game::{self, Choice, Frame, Game, Lobby, MAX_PROPOSALS, Modes, Pick, Proposal, obstacle};
use crate::limit::Source;
use crate::msg::{Reason, ToClient};
use crate::pairing::LIFE_US;
use crate::people::People;
use crate::secure::Id;
use crate::track::{self, Track};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::channel;

/// Nobody is there to press start, and nothing else was set.
const START_BY_ITSELF_MS: u32 = 30_000;
/// Files of the folder that are left out and named in the log.
const MAX_NOTES: usize = 5;

pub(super) fn flow_settings(base: &FlowSettings, s: &Settings, g: &Game) -> FlowSettings {
    let mut f = *base;
    (f.mode, f.races, f.points, f.laps, f.grid) = (g.session, g.races, g.point_table(), g.laps, g.start_order);
    f.rules.time_attack_limit_ms = g.time_limit_minutes * 60_000;
    f.rules.rounds_points_limit = g.points_limit;
    f.by_host = s.choice != Choice::Rotation;
    f.longest_ms = u32::from(s.longest_race_minutes) * 60_000;
    f.auto_start = AutoStart { ready: s.start_when_ready, after_ms: s.start_after_seconds * 1000, players: s.start_min_players.min(s.max_players as u8) };
    if s.choice != Choice::Host && f.auto_start.ready == 0 && f.auto_start.after_ms == 0 {
        f.auto_start.after_ms = START_BY_ITSELF_MS;
    }
    f
}

/// The game that is on or comes next, and its tracks.
pub(super) struct Play {
    pub tracks: Vec<Arc<Track>>,
    pub game: Game,
    plan: Vec<Arc<Track>>,
    at: usize,
    /// Where the list goes on.
    cursor: usize,
    /// Drawn before; again only when all others were.
    drawn: Vec<Hash>,
    /// Chosen while a game is on.
    next: Option<Game>,
    proposals: Vec<Proposal>,
    vote_ends_ms: Option<u64>,
}

impl Play {
    /// The text says why nothing can be played yet: the server then waits in the lobby for tracks or another game.
    pub fn new(tracks: Vec<Track>, s: &Settings) -> (Play, Option<String>) {
        let mut own: Vec<Arc<Track>> = Vec::new();
        for t in tracks {
            if own.iter().all(|o| o.sha256 != t.sha256) {
                own.push(Arc::new(t));
            }
        }
        let mut p = Play { tracks: own, game: s.game.clone(), plan: Vec::new(), at: 0, cursor: 0, drawn: Vec::new(), next: None, proposals: Vec::new(), vote_ends_ms: None };
        let why = p.set(s.game.clone(), &s.frame()).err();
        (p, why)
    }

    /// Nothing to play: no track, or none that fits the game.
    pub fn is_empty(&self) -> bool {
        self.plan.is_empty()
    }

    pub fn current(&self) -> Arc<Track> {
        self.plan.get(self.at).or(self.plan.last()).cloned().unwrap_or_else(|| Arc::new(Track::none()))
    }

    pub fn races(&self) -> u8 {
        self.plan.len() as u8
    }

    pub fn forget(&mut self, player: u8) {
        self.proposals.iter_mut().for_each(|p| p.votes.retain(|v| *v != player));
    }

    /// What comes after the track that is on, as far as that is settled.
    pub fn next_track(&self) -> Option<&Track> {
        self.plan.get(self.at + 1).map(Arc::as_ref)
    }

    fn find(&self, checksum: &str) -> Option<usize> {
        let wanted = track::checksum(checksum)?;
        self.tracks.iter().position(|t| t.sha256 == wanted)
    }

    /// Tracks this game can be played on. `Err`: why there is none, or not all of a list.
    pub(super) fn choose(&self, g: &Game, frame: &Frame) -> Result<Vec<usize>, String> {
        g.check()?;
        let fits = |i: &usize| obstacle(frame, g.session, g.modes, self.tracks[*i].needs()).map_or(Ok(()), |o| Err(format!("{}: {}", self.tracks[*i].title, o.text())));
        if let Some(o) = obstacle(frame, g.session, g.modes, game::Needs::default()) {
            return Err(o.text());
        }
        if g.pick == Pick::Listed {
            let all = g.tracks.iter().map(|t| self.find(t).ok_or("a track of the list is not on this server")).collect::<Result<Vec<_>, _>>()?;
            all.iter().try_for_each(fits)?;
            return Ok(all);
        }
        let all: Vec<usize> = (0..self.tracks.len()).filter(|i| fits(i).is_ok()).collect();
        let why = || (0..self.tracks.len()).find_map(|i| fits(&i).err()).unwrap_or_else(|| "there is no track on this server yet".into());
        if all.is_empty() { Err(why()) } else { Ok(all) }
    }

    /// Makes this the game and draws its tracks; on an error nothing changes.
    fn set(&mut self, g: Game, frame: &Frame) -> Result<(), String> {
        let all = self.choose(&g, frame)?;
        let races = usize::from(g.races);
        let plan: Vec<usize> = match g.pick {
            Pick::Listed => all.iter().copied().cycle().take(races).collect(),
            Pick::InTurn => {
                let first = all.iter().position(|i| *i >= self.cursor).unwrap_or(0);
                all.iter().copied().cycle().skip(first).take(races).collect()
            }
            Pick::Random => {
                let mut plan: Vec<usize> = Vec::new();
                for _ in 0..races {
                    // First what was not there for the longest time, then whatever is not in this plan, then anything.
                    let new = |i: &&usize| !self.drawn.contains(&self.tracks[**i].sha256) && !plan.contains(i);
                    let mut from: Vec<usize> = all.iter().filter(new).copied().collect();
                    if from.is_empty() {
                        from = all.iter().filter(|i| !plan.contains(i)).copied().collect();
                    }
                    if from.is_empty() {
                        from = all.iter().filter(|i| all.len() == 1 || plan.last() != Some(i)).copied().collect();
                    }
                    plan.push(from[(crypto::random_id() % from.len() as u64) as usize]);
                }
                plan
            }
        };
        self.plan = plan.into_iter().map(|i| self.tracks[i].clone()).collect();
        (self.game, self.at) = (g, 0);
        Ok(())
    }

    fn mark_played(&mut self) {
        let now = self.current().sha256;
        self.cursor = self.tracks.iter().position(|t| t.sha256 == now).map_or(self.cursor, |i| i + 1);
        self.drawn.retain(|h| *h != now);
        self.drawn.push(now);
        if self.drawn.len() >= self.tracks.len() {
            self.drawn.drain(..self.tracks.len() / 2 + 1);
        }
    }

    /// The tracks of a new look into the folder: known ones keep their place, new ones come last. What is being played
    /// stays even without its file. Returns how many are new and how many have gone.
    fn refresh(&mut self, found: Vec<Track>) -> (usize, usize) {
        let mut found: Vec<Option<Track>> = found.into_iter().map(Some).collect();
        let before = self.tracks.len();
        let plan = &self.plan;
        self.tracks.retain_mut(|t| {
            // The file may have moved.
            match found.iter_mut().find(|f| f.as_ref().is_some_and(|f| f.sha256 == t.sha256)).and_then(Option::take) {
                Some(f) => *t = Arc::new(f),
                None => return plan.iter().any(|p| p.sha256 == t.sha256),
            }
            true
        });
        let kept = self.tracks.len();
        for f in found.into_iter().flatten() {
            if self.tracks.len() < MAX_TRACKS && self.tracks.iter().all(|t| t.sha256 != f.sha256) {
                self.tracks.push(Arc::new(f));
            }
        }
        (self.tracks.len() - kept, before - kept)
    }

    /// The race that is on does not count: another track in its place, this one last.
    fn skip(&mut self) {
        if self.at + 1 < self.plan.len() {
            let t = self.plan.remove(self.at);
            self.plan.push(t);
        }
    }

    /// `false`: that was the last one.
    fn advance(&mut self) -> bool {
        self.at += 1;
        self.at < self.plan.len()
    }

    fn end_vote(&mut self) {
        self.proposals.clear();
        self.vote_ends_ms = None;
    }
}

pub(super) fn time(ms: u32) -> String {
    format!("{}:{:02}.{:02}", ms / 60_000, ms / 1000 % 60, ms / 10 % 100)
}

/// Enough for the result of a full server.
const LINE_BYTES: usize = 6000;

/// `text` in so many bytes, without control characters; it shows when something is missing.
fn cut(text: &str, max: usize) -> String {
    let mut out: String = text.chars().filter(|c| !c.is_control()).collect();
    if out.len() > max {
        let end = (0..=max.saturating_sub('…'.len_utf8())).rev().find(|i| out.is_char_boundary(*i)).unwrap_or(0);
        out.truncate(end);
        out.push('…');
    }
    out
}

/// A line of [`line`] as it is passed on to whoever administers.
pub(super) fn short(line: &str) -> String {
    cut(line, crate::admin::LOG_LINE_BYTES)
}

/// One line for a log, without addresses; `None`: not worth one.
pub fn line(e: &ServerEvent) -> Option<String> {
    let text = match e {
        ServerEvent::Joined { name, .. } => format!("{name} joined"),
        ServerEvent::Resumed { name, .. } => format!("{name} is back"),
        ServerEvent::Lost { name, .. } => format!("{name}: connection lost"),
        ServerEvent::Left { name, reason, .. } => format!("{name} left: {}", reason.text()),
        ServerEvent::Refused { reason, .. } => format!("somebody refused: {}", reason.text()),
        ServerEvent::Again { line, times, .. } => format!("{line} ({times} more in a minute)"),
        ServerEvent::Track { uid, title } => format!("track {title} ({uid})"),
        ServerEvent::Phase(p) if p.phase == Phase::Countdown => format!("start {}", p.round),
        ServerEvent::Listing(s) => format!("public list: {}", s.name()),
        ServerEvent::Phase(_) | ServerEvent::Stop | ServerEvent::CodeUsed => return None,
        ServerEvent::Finished { name, time_ms } => format!("{name} finished: {}", time(*time_ms)),
        ServerEvent::Rejected { name, time_ms } => format!("{name}: {} does not count", time(*time_ms)),
        ServerEvent::Result(table) => {
            let row = |(name, s): &(String, crate::msg::ScoreRow)| {
                let best = s.best_ms.or(s.last_ms).map_or("--".into(), time);
                format!("{name} {best}{}, {} points", if s.verified { " (checked)" } else { "" }, s.points)
            };
            format!("result: {}", table.iter().map(row).collect::<Vec<_>>().join(" | "))
        }
        ServerEvent::Note(n) => n.clone(),
    };
    Some(cut(&text, LINE_BYTES))
}

pub(super) fn refuse(why: Refusal, text: impl Into<String>) -> Reply {
    Reply::error(why, text)
}

impl Server {
    /// The next track of the plan, or the end of the game. `skip`: the host calls the current one off.
    pub(super) fn next_track(&mut self, skip: bool, now_ms: u64) {
        let frame = self.cfg.settings.frame();
        self.play.mark_played();
        // After a race its result stands.
        let skip = skip && !matches!(self.flow.info().phase, Phase::Results | Phase::MatchOver);
        if skip && self.flow.is_held() {
            // Still in the lobby: other tracks for the same game.
            if self.play.game.pick == Pick::Listed {
                self.play.plan.rotate_left(1);
            } else {
                let _ = self.play.set(self.play.game.clone(), &frame);
            }
        } else if skip && self.play.game.session.gathers() {
            self.play.skip();
        } else if !self.play.advance() {
            self.next_game(&frame);
        }
        self.change_track(now_ms);
    }

    fn next_game(&mut self, frame: &Frame) {
        let rotation = self.cfg.settings.choice == Choice::Rotation;
        let next = self.play.next.take().unwrap_or_else(|| if rotation { self.cfg.settings.game.clone() } else { self.play.game.clone() });
        if let Err(e) = self.play.set(next, frame) {
            self.event(ServerEvent::Note(format!("the next game is not possible: {e}")));
            // The frame was changed meanwhile; the server's own game was checked with it.
            if self.play.set(self.cfg.settings.game.clone(), frame).is_err() {
                self.play.at = 0;
            }
        }
        if !rotation {
            self.flow.hold();
        }
    }

    /// At once in the lobby, otherwise after the game that is on.
    pub(super) fn choose(&mut self, g: Game, now_ms: u64) -> Result<(), String> {
        let frame = self.cfg.settings.frame();
        if !self.flow.is_held() {
            self.play.choose(&g, &frame)?;
            self.play.next = Some(g);
            return Ok(());
        }
        self.play.set(g, &frame)?;
        self.play.end_vote();
        self.change_track(now_ms);
        Ok(())
    }

    pub(super) fn count_votes(&mut self, now_ms: u64) {
        let Some(end) = self.play.vote_ends_ms else { return };
        let voted = |id: &u8| self.play.proposals.iter().any(|p| p.votes.contains(id));
        let all = self.seated().filter(|(_, s)| s.online()).all(|(id, _)| voted(&id));
        if now_ms >= end || all {
            self.close_vote(now_ms);
        }
    }

    fn close_vote(&mut self, now_ms: u64) {
        let winner = game::count(&self.play.proposals, crypto::random_id()).map(|i| self.play.proposals[i].game.clone());
        self.play.end_vote();
        let Some(g) = winner else { return self.wait_as_set() };
        if !self.flow.is_held() {
            self.play.next = Some(g);
            return;
        }
        match self.choose(g, now_ms) {
            Ok(()) => self.flow.release(),
            Err(e) => {
                self.event(ServerEvent::Note(format!("the chosen game is not possible: {e}")));
                self.wait_as_set();
            }
        }
    }

    /// The lobby starts by itself as the settings say; not while a vote is on, its end starts the game.
    fn wait_as_set(&mut self) {
        if self.play.is_empty() {
            self.flow.settings.auto_start = AutoStart::default();
        } else if self.play.vote_ends_ms.is_none() {
            self.flow.settings.auto_start = flow_settings(&self.cfg.flow, &self.cfg.settings, &self.play.game).auto_start;
        }
    }

    fn lobby_now(&self) -> Lobby {
        let held = self.flow.is_held();
        Lobby {
            game: self.play.game.clone(),
            plan: self.play.plan.iter().map(|t| t.id()).collect(),
            played: if held { 0 } else { self.play.at as u8 },
            choice: self.cfg.settings.choice,
            proposals: self.play.proposals.clone(),
            vote_ends_ms: self.play.vote_ends_ms,
            ready: self.slots.keys().filter(|id| self.flow.is_marked(**id)).copied().collect(),
            ready_needed: self.flow.settings.auto_start.ready,
        }
    }

    pub(super) fn tell_lobby(&mut self) {
        let now = self.lobby_now();
        if now != self.lobby {
            self.lobby = now;
            self.slots.values_mut().for_each(|s| s.lobby_due = true);
        }
        if self.slots.values().any(|s| s.lobby_due && s.online() && s.stream.is_idle()) {
            let bytes: Arc<[u8]> = Reply::Lobby { lobby: self.lobby.clone() }.to_json().into();
            // Something is on the way: the newest one goes later.
            for s in self.slots.values_mut().filter(|s| s.lobby_due && s.online() && s.stream.is_idle()) {
                s.lobby_due = !s.stream.send_news(crate::stream::Kind::Reply, bytes.clone());
            }
        }
    }

    /// Changed people count only once they are stored.
    fn change_people(&mut self, change: impl FnOnce(&mut People) -> Result<(), &'static str>) -> Reply {
        let mut new = self.people.clone();
        if let Err(e) = change(&mut new) {
            return refuse(Refusal::Value, e);
        }
        if let Err(e) = self.store.save_people(&new.save()) {
            return refuse(Refusal::Store, e);
        }
        (self.people, self.people_due) = (new, false);
        Reply::Done
    }

    pub(super) fn save_people(&mut self) {
        self.people_due = false;
        if let Err(e) = self.store.save_people(&self.people.save()) {
            self.event(ServerEvent::Note(format!("the list of players could not be stored: {e}")));
        }
    }

    /// Whether somebody with `role` may act against this key.
    fn above(&self, role: Role, key: &Id) -> bool {
        self.people.role(key) < role
    }

    /// `role` was established by the caller; `player`: who asks, if it is one.
    pub fn ask(&mut self, role: Role, player: Option<u8>, r: Request, now_us: u64) -> Reply {
        if role < r.needs() {
            return refuse(Refusal::Role, "not allowed with this role");
        }
        if r.needs() >= Role::Admin {
            self.listing = None;
        }
        let now_ms = now_us / 1000;
        let voter = player.filter(|id| super::is_player(*id));
        let key = |id: &str| Id::parse(id);
        let nobody = || refuse(Refusal::Unknown, "no such player");
        match r {
            Request::Pair { code } => {
                let Some(id) = player else { return refuse(Refusal::Request, "only for players") };
                let Some(s) = self.slots.get_mut(&id) else { return nobody() };
                let who = s.key;
                if !self.pairing.check(&mut s.tries, &code, now_us) {
                    return refuse(Refusal::Code, "wrong or used up code");
                }
                self.event(ServerEvent::CodeUsed);
                let done = self.change_people(|p| p.set_role(who, Role::Owner));
                if done == Reply::Done {
                    self.tell_role(&who);
                    self.event(ServerEvent::Note("the server has an owner".into()));
                }
                done
            }
            Request::Status => Reply::Status(self.status(now_us)),
            Request::People => Reply::People { people: self.people.save() },
            Request::Kick { player } => {
                let Some(target) = self.slots.get(&player).map(|s| s.key) else { return nobody() };
                if !self.above(role, &target) {
                    return refuse(Refusal::Role, "not against somebody with the same role");
                }
                if let Some(s) = self.slots.get_mut(&player) {
                    s.kick.get_or_insert(Reason::Kicked);
                }
                Reply::Done
            }
            Request::Ban { id } => {
                let Some(who) = key(&id) else { return nobody() };
                if !self.above(role, &who) {
                    return refuse(Refusal::Role, "not against somebody with the same role");
                }
                let done = self.change_people(|p| p.set_role(who, Role::Banned));
                if done == Reply::Done {
                    self.throw_out(&who, now_us);
                }
                done
            }
            Request::Unban { id } => match key(&id) {
                Some(who) if self.people.role(&who) == Role::Banned => {
                    self.barred.lift(&who);
                    self.change_people(|p| p.set_role(who, Role::Player))
                }
                _ => nobody(),
            },
            Request::SetRole { id, role } => {
                let Some(who) = key(&id) else { return nobody() };
                let done = self.change_people(|p| p.set_role(who, role));
                if done == Reply::Done {
                    self.tell_role(&who);
                    if role == Role::Banned {
                        self.throw_out(&who, now_us);
                    } else {
                        self.barred.lift(&who);
                    }
                }
                done
            }
            Request::Transfer { from, to } => {
                let (Some(from), Some(to)) = (key(&from), key(&to)) else { return nobody() };
                if role < Role::Owner && !(self.above(role, &from) && self.above(role, &to)) {
                    return refuse(Refusal::Role, "only the owner can move the key of an admin");
                }
                // Not a wrong letter in the key: what goes there would be lost.
                if !self.people.knows(&to) && !self.slots.values().any(|s| s.key == to) {
                    return refuse(Refusal::Unknown, "the new key is not here; the player has to join with it first");
                }
                let mut name = String::new();
                let done = self.change_people(|p| p.transfer(from, to).map(|n| name = n));
                if done == Reply::Done {
                    self.tell_role(&from);
                    self.tell_role(&to);
                    self.event(ServerEvent::Note(format!("{name}: everything of the key {} now belongs to the key {}", from.short(), to.short())));
                }
                done
            }
            Request::Allow { id } => key(&id).map_or_else(nobody, |who| self.change_people(|p| p.set_friend(who, true))),
            Request::Disallow { id } => key(&id).map_or_else(nobody, |who| self.change_people(|p| p.set_friend(who, false))),
            Request::Tracks => Reply::Tracks { tracks: self.play.tracks.iter().map(|t| self.track_row(t)).collect() },
            Request::RemoveTrack { sha256 } => {
                let Some(i) = self.play.find(&sha256) else { return refuse(Refusal::Unknown, "no such track") };
                let t = self.play.tracks[i].clone();
                if self.play.plan.iter().any(|p| p.sha256 == t.sha256) {
                    return refuse(Refusal::Value, "the track belongs to the game that is on or comes next");
                }
                if let Err(e) = self.store.remove_track(&t) {
                    return refuse(Refusal::Store, e);
                }
                self.play.tracks.remove(i);
                Reply::Done
            }
            Request::OrderTracks { sha256 } => {
                let order: Option<Vec<usize>> = sha256.iter().map(|s| self.play.find(s)).collect();
                let whole = |o: &Vec<usize>| {
                    let mut s = o.clone();
                    s.sort_unstable();
                    s.iter().copied().eq(0..self.play.tracks.len())
                };
                let Some(order) = order.filter(whole) else { return refuse(Refusal::Value, "the order has to name every track once") };
                let new: Vec<Arc<Track>> = order.into_iter().map(|i| self.play.tracks[i].clone()).collect();
                if let Err(e) = self.store.save_order(&new.iter().map(|t| Track::clone(t)).collect::<Vec<_>>()) {
                    return refuse(Refusal::Store, e);
                }
                self.play.tracks = new;
                self.play.cursor = 0;
                Reply::Done
            }
            Request::ReadTracks => {
                if self.scanning.is_some() {
                    return refuse(Refusal::Value, "the folder is being read already");
                }
                let Some(scan) = self.store.scan() else { return refuse(Refusal::Value, "this server has no folder for tracks") };
                let (tx, rx) = channel();
                self.scanning = Some(rx);
                std::thread::spawn(move || drop(tx.send(scan())));
                Reply::Done
            }
            Request::Settings => Reply::Settings { settings: Settings { password: None, has_password: self.cfg.settings.password.is_some(), ..self.cfg.settings.clone() } },
            Request::ChangeSettings { settings } => self.change_settings(settings, now_ms),
            Request::Choose { game } => self.choose(game, now_ms).map_or_else(|e| refuse(Refusal::Value, e), |()| Reply::Done),
            Request::Propose { game } => self.propose(voter, game, now_ms),
            Request::Vote { proposal } => match voter {
                _ if self.cfg.settings.choice != Choice::Vote => refuse(Refusal::Value, "there is no vote on this server"),
                Some(id) if game::vote(&mut self.play.proposals, id, usize::from(proposal)) => Reply::Done,
                _ => refuse(Refusal::Unknown, "no such proposal"),
            },
            Request::Lobby => Reply::Lobby { lobby: self.lobby_now() },
            Request::Listen | Request::Chat { .. } | Request::Call { .. } | Request::Ballot { .. } | Request::CancelBallot => self.talk(voter, r, now_us),
            Request::Sit { on } => match voter {
                Some(id) => self.sit(id, on),
                None => refuse(Refusal::Request, "only for players"),
            },
            Request::Watch | Request::Press { .. } | Request::SetPanels { .. } | Request::TakeClicks { .. } => self.panels(voter, r, now_us),
            Request::Start => {
                if !self.flow.is_held() {
                    return refuse(Refusal::Value, "the game is on already");
                }
                if self.play.is_empty() && self.play.proposals.is_empty() {
                    return refuse(Refusal::Value, "there is no track for this game yet");
                }
                if !self.play.proposals.is_empty() {
                    self.close_vote(now_ms);
                }
                if self.play.is_empty() {
                    return refuse(Refusal::Value, "there is no track for this game yet");
                }
                self.flow.release();
                Reply::Done
            }
            Request::Next if self.play.is_empty() => refuse(Refusal::Value, "there is no track for this game yet"),
            Request::Next => {
                self.next_track(true, now_ms);
                Reply::Done
            }
            Request::Restart => {
                if !matches!(self.flow.info().phase, Phase::Loading | Phase::Countdown | Phase::Race) {
                    return refuse(Refusal::Value, "there is no race");
                }
                self.event(ServerEvent::Note("the race starts again".into()));
                self.change_track(now_ms);
                Reply::Done
            }
            Request::End => if self.flow.end_race(now_ms) { Reply::Done } else { refuse(Refusal::Value, "there is no race") },
            Request::NewCode => Reply::Code { code: self.pairing.issue(Some(now_us + LIFE_US)) },
            Request::Stop => {
                self.event(ServerEvent::Stop);
                Reply::Done
            }
        }
    }

    /// Who is banned leaves at once, from the race and from the administration.
    fn throw_out(&mut self, key: &Id, now_us: u64) {
        for s in self.slots.values_mut().filter(|s| s.key == *key) {
            s.kick.get_or_insert(Reason::Banned);
            self.barred.add(Source::of(s.line.addr).net(HOME_BITS), *key, now_us);
        }
    }

    /// [`Request::Tracks`] for players: the same bytes for all of them.
    pub(super) fn tracks_for_players(&mut self, now_us: u64) -> Arc<[u8]> {
        if let Some(l) = &self.listing {
            return l.clone();
        }
        let list = super::packed(&self.ask(Role::Player, None, Request::Tracks, now_us));
        self.listing = Some(list.clone());
        list
    }

    fn tell_role(&mut self, key: &Id) {
        let id = self.seated().find(|(_, s)| s.key == *key).map(|(id, _)| id);
        if let Some(id) = id {
            let p = self.player(id);
            self.broadcast(&ToClient::Player(p));
        }
    }

    fn propose(&mut self, player: Option<u8>, g: Game, now_ms: u64) -> Reply {
        let Some(by) = player else { return refuse(Refusal::Request, "only for players") };
        if self.cfg.settings.choice != Choice::Vote {
            return refuse(Refusal::Value, "there is no vote on this server");
        }
        if let Err(e) = self.play.choose(&g, &self.cfg.settings.frame()) {
            return refuse(Refusal::Value, e);
        }
        let p = &mut self.play.proposals;
        if let Some(old) = p.iter_mut().find(|p| p.by == by) {
            // Votes were for something else.
            (old.game, old.votes) = (g, Vec::new());
        } else if p.len() >= MAX_PROPOSALS {
            return refuse(Refusal::Limit, "enough proposals; vote for one of them");
        } else {
            p.push(Proposal { by, game: g, votes: Vec::new() });
        }
        let own = p.iter().position(|p| p.by == by).unwrap_or(0);
        game::vote(p, by, own);
        self.play.vote_ends_ms.get_or_insert(now_ms + u64::from(self.cfg.settings.vote_seconds) * 1000);
        // The end of the vote starts the game now.
        self.flow.settings.auto_start = AutoStart::default();
        Reply::Done
    }

    /// Not a mistake, but probably not what was meant.
    pub(super) fn tell_places(&mut self) {
        if let Some(n) = self.cfg.settings.few_places() {
            let most = self.cfg.settings.max_players;
            self.event(ServerEvent::Note(format!("car football: max_players = {most} is enough for {n} against {n}; 5 against 5 needs 10 or more")));
        }
    }

    fn change_settings(&mut self, mut new: Settings, now_ms: u64) -> Reply {
        new.password = match new.password {
            None => self.cfg.settings.password.clone(),
            Some(p) => Some(p).filter(|p| !p.is_empty()),
        };
        new.has_password = false;
        new.other = self.cfg.settings.other.clone();
        // Without any track everything is allowed that could be played on one.
        let fits = |new: &Settings| if self.play.tracks.is_empty() { Ok(()) } else { self.play.choose(&new.game, &new.frame()).map(|_| ()) };
        if let Err(e) = new.check().and_then(|()| fits(&new)) {
            return refuse(Refusal::Value, e);
        }
        if let Err(e) = self.store.save_settings(&new) {
            return refuse(Refusal::Store, e);
        }
        let old = std::mem::replace(&mut self.cfg.settings, new);
        if old.password != self.cfg.settings.password {
            self.psk = psk_of(&self.cfg.settings, &self.salt);
        }
        if self.cfg.settings.choice != Choice::Vote {
            self.play.end_vote();
        }
        let game = self.cfg.settings.game.clone();
        // What was chosen in the lobby stays when only something else was changed and it is still allowed.
        let keep = old.game == game && self.play.choose(&self.play.game, &self.cfg.settings.frame()).is_ok();
        if self.play.tracks.is_empty() {
            self.play.game = game;
            self.change_track(now_ms);
        } else if keep && !self.play.is_empty() {
            self.wait_as_set();
        } else if let Err(e) = self.choose(game, now_ms) {
            return refuse(Refusal::Value, e);
        }
        if old.few_places() != self.cfg.settings.few_places() {
            self.tell_places();
        }
        Reply::Done
    }

    /// A track file from an admin.
    /// `track`: [`Track::from_bytes`] of the same bytes, done by the caller because it can take a while.
    pub fn take_upload(&mut self, role: Role, track: Result<Track, String>, bytes: &[u8], now_us: u64) -> Reply {
        if role < Role::Admin {
            return refuse(Refusal::Role, "not allowed with this role");
        }
        if self.play.tracks.len() >= MAX_TRACKS {
            return refuse(Refusal::Limit, format!("{MAX_TRACKS} tracks are the most"));
        }
        let t = match track {
            Ok(t) => t,
            Err(e) => return refuse(Refusal::Track, e),
        };
        if self.play.tracks.iter().any(|o| o.sha256 == t.sha256) {
            return Reply::Done;
        }
        if self.play.tracks.iter().map(|o| o.size).sum::<u64>().saturating_add(t.size) > MAX_TRACKS_BYTES {
            return refuse(Refusal::Limit, format!("all tracks together may have {} MB", MAX_TRACKS_BYTES >> 20));
        }
        match self.store.add_track(&t, bytes) {
            Ok(t) => {
                self.listing = None;
                self.event(ServerEvent::Note(format!("new track {}", t.title)));
                self.play.tracks.push(Arc::new(t));
                if self.play.is_empty() {
                    // Perhaps this was what the game was waiting for; if not, the list of tracks says why.
                    let _ = self.choose(self.play.game.clone(), now_us / 1000);
                }
                Reply::Done
            }
            Err(e) => refuse(Refusal::Store, e),
        }
    }

    pub(super) fn take_scan(&mut self, found: Result<(Vec<Track>, Vec<String>), String>, now_ms: u64) {
        let (found, notes) = match found {
            Ok(f) => f,
            Err(e) => return self.event(ServerEvent::Note(format!("the folder of the tracks could not be read: {e}"))),
        };
        notes.iter().take(MAX_NOTES).for_each(|n| self.event(ServerEvent::Note(format!("left out: {n}"))));
        let (new, gone) = self.play.refresh(found);
        self.listing = None;
        self.event(ServerEvent::Note(format!("tracks read again: {}, {new} new, {gone} gone", self.play.tracks.len())));
        if new + gone > 0
            && let Err(e) = self.store.save_found(&self.play.tracks.iter().map(|t| Track::clone(t)).collect::<Vec<_>>())
        {
            self.event(ServerEvent::Note(format!("the list of tracks could not be stored: {e}")));
        }
        if self.play.is_empty() {
            let _ = self.choose(self.play.game.clone(), now_ms);
        }
    }

    /// Where the file of a track is.
    pub fn track_path(&self, checksum: &str) -> Option<PathBuf> {
        self.play.find(checksum).map(|i| self.play.tracks[i].path.clone())
    }

    /// For a login on a web page; uses the code up.
    pub fn check_code(&mut self, code: &str, now_us: u64) -> bool {
        let right = self.pairing.check(&mut self.page_tries, code, now_us);
        if right {
            self.event(ServerEvent::CodeUsed);
        }
        right
    }

    fn track_row(&self, t: &Track) -> TrackRow {
        let (g, needed) = (&self.play.game, t.needed_modes());
        TrackRow {
            sha256: t.id(),
            uid: t.uid.clone(),
            title: t.title.clone(),
            size: t.size,
            model: t.model,
            credit: t.credit.clone(),
            needs: needed.without(Modes::NEW),
            needs_new: needed.without(Modes::ALL.without(Modes::NEW)),
            obstacle: obstacle(&self.cfg.settings.frame(), g.session, g.modes, t.needs()),
            start_places: t.course.objects.grid().count() as u8,
            item_boxes: t.course.objects.item_boxes().count() as u16,
            laps: t.info.nb_laps,
            current: t.sha256 == self.current.sha256,
        }
    }

    fn status(&self, now_us: u64) -> Status {
        let info = self.flow.info();
        let row = |(id, s): (u8, &Slot)| {
            let score = self.flow.score(id).unwrap_or_default();
            PlayerRow {
                player: id,
                id: s.key.text(),
                short_id: s.key.short(),
                name: s.name.clone(),
                role: self.people.role(&s.key),
                online: s.online(),
                racing: self.flow.is_racing(id),
                ready: self.flow.is_marked(id),
                points: score.points,
                best_ms: score.best_ms,
                last_ms: score.last_ms,
                ping_ms: s.ping_ms.round() as u32,
            }
        };
        let now_ms = now_us / 1000;
        let until = |t: u64| Some(t.saturating_sub(now_ms).min(u64::from(u32::MAX)) as u32);
        let (left_ms, race_ms) = match info.phase {
            Phase::Countdown => (until(info.go_ms), None),
            Phase::Race => (info.end_ms.and_then(until), Some(now_ms.saturating_sub(info.go_ms).min(u64::from(u32::MAX)) as u32)),
            _ => (None, None),
        };
        let phase = match info.phase {
            Phase::Lobby => "lobby",
            Phase::Loading => "loading",
            Phase::Countdown => "countdown",
            Phase::Race => "race",
            Phase::Results => "results",
            Phase::MatchOver => "over",
        };
        Status {
            version: self.cfg.version.clone(),
            name: self.cfg.settings.name.clone(),
            port: self.cfg.port,
            server_id: self.key().text(),
            listed: if self.listed == crate::listing::Standing::Off { String::new() } else { self.listed.name().into() },
            uptime_s: now_us.saturating_sub(self.start_us.unwrap_or(now_us)) / 1_000_000,
            phase: phase.into(),
            left_ms,
            race_ms,
            received: self.traffic.0,
            sent: self.traffic.1,
            race: info.round,
            races: self.play.races(),
            track: if self.play.is_empty() { String::new() } else { self.current.id() },
            max_players: self.cfg.settings.max_players,
            players: self.seated().map(row).collect(),
            checks_times: self.checks_times(),
            from_outside: self.from_outside,
            log: self.log.iter().cloned().collect(),
        }
    }
}

const _: () = assert!(MAX_PEOPLE >= crate::MAX_PLAYERS);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_line_is_cut_late_and_shows_it() {
        use crate::msg::ScoreRow;
        let name = "\u{1f697}".repeat(24);
        let lost = line(&ServerEvent::Lost { player: 1, name: name.clone() }).unwrap();
        let again = line(&ServerEvent::Again { line: lost, times: 4_000_000_000, from: None }).unwrap();
        assert!(again.len() <= crate::admin::LOG_LINE_BYTES && again.ends_with("(4000000000 more in a minute)"), "{again}");
        let all: Vec<_> = (0..crate::MAX_PLAYERS).map(|i| (format!("{name}\u{7}\n{i}"), ScoreRow { best_ms: Some(48_690), points: i as u32, ..Default::default() })).collect();
        let result = line(&ServerEvent::Result(all)).unwrap();
        assert!(result.ends_with("31 points") && !result.contains(['\n', '\u{7}']), "{result}");
        assert!(short(&result).len() <= crate::admin::LOG_LINE_BYTES && short(&result).ends_with('…'));
        let long = line(&ServerEvent::Note("\u{e4}".repeat(9000))).unwrap();
        assert!(long.len() <= LINE_BYTES && long.ends_with("\u{e4}\u{2026}"));
    }
}
