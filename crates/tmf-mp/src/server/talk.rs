//! Chat and ballots. A line is passed on and forgotten: no event, no log, no status.

use super::Server;
use super::ops::refuse;
use crate::admin::{Refusal, Reply, Request};
use crate::game::Choice;
use crate::limit::Bucket;
use crate::secure::Id;
use crate::stream::Kind;
use crate::talk::{self, Ballot, MAX_CHARS, Motion, Switches};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Lines per second and at once, per key.
const LINES: (f64, f64) = (1.0 / 3.0, 3.0);
/// From one ballot of a key to its next.
const CALL_US: u64 = 180_000_000;
const BALLOT_MS: u64 = 30_000;

/// Kept beyond the seat: coming back does not refill it.
struct Voice {
    lines: Bucket,
    called_us: Option<u64>,
    last_us: u64,
}

struct Poll {
    what: Motion,
    by: Option<u8>,
    votes: BTreeMap<u8, bool>,
    ends_ms: u64,
}

#[derive(Default)]
pub(super) struct Talk {
    voices: HashMap<Id, Voice>,
    poll: Option<Poll>,
    /// How the last one ended.
    passed: Option<bool>,
    told: Switches,
}

impl Server {
    pub(super) fn switches(&self) -> Switches {
        Switches { chat: self.cfg.settings.chat, ballots: self.cfg.settings.ballots }
    }

    /// `player`: a seat; the role was checked.
    pub(super) fn talk(&mut self, player: Option<u8>, r: Request, now_us: u64) -> Reply {
        if r == Request::CancelBallot {
            if self.talk.poll.is_none() {
                return refuse(Refusal::Value, talk::NO_BALLOT);
            }
            self.end_ballot(None);
            return Reply::Done;
        }
        let Some((id, s)) = player.and_then(|id| self.slots.get_mut(&id).map(|s| (id, s))) else { return refuse(Refusal::Request, "only for players") };
        // On the way out.
        if s.kick.is_some() {
            return refuse(Refusal::Role, "not allowed any more");
        }
        if r == Request::Listen {
            (s.listens, s.ballot_due) = (true, self.talk.poll.is_some());
            let Switches { chat, ballots } = self.switches();
            return Reply::Listening { chat, ballots };
        }
        if !s.listens {
            return refuse(Refusal::Request, "ask to listen first");
        }
        let key = s.key;
        match r {
            Request::Chat { text } => self.chat(id, key, &text, now_us),
            Request::Call { what } => self.call(id, key, what, now_us),
            Request::Ballot { yes } => match &mut self.talk.poll {
                Some(p) => {
                    p.votes.insert(id, yes);
                    self.ballot_news();
                    Reply::Done
                }
                None => refuse(Refusal::Value, talk::NO_BALLOT),
            },
            _ => refuse(Refusal::Request, "not understood"),
        }
    }

    fn voice(&mut self, key: Id, now_us: u64) -> &mut Voice {
        if self.talk.voices.len() >= 4 * crate::MAX_PLAYERS {
            self.talk.voices.retain(|_, v| now_us.saturating_sub(v.last_us) < CALL_US);
        }
        let v = self.talk.voices.entry(key).or_insert_with(|| Voice { lines: Bucket::full(LINES.1, now_us), called_us: None, last_us: now_us });
        v.last_us = now_us;
        v
    }

    fn chat(&mut self, id: u8, key: Id, text: &str, now_us: u64) -> Reply {
        if !self.cfg.settings.chat {
            return refuse(Refusal::Value, talk::NO_CHAT);
        }
        let text = talk::clean(text);
        if text.is_empty() || text.chars().count() > MAX_CHARS {
            return refuse(Refusal::Value, talk::NO_LINE);
        }
        if !self.voice(key, now_us).lines.take(LINES.0, LINES.1, now_us) {
            return refuse(Refusal::Limit, talk::TOO_FAST);
        }
        let bytes: Arc<[u8]> = Reply::Chat { player: id, text }.to_json().into();
        for s in self.slots.values_mut().filter(|s| s.listens && s.online() && s.kick.is_none()) {
            // With too much on the way the line is lost, not the player.
            let _ = s.stream.send(Kind::Reply, bytes.clone());
        }
        Reply::Done
    }

    fn call(&mut self, id: u8, key: Id, what: Motion, now_us: u64) -> Reply {
        let now_ms = now_us / 1000;
        if !self.cfg.settings.ballots {
            return refuse(Refusal::Value, talk::NO_BALLOTS);
        }
        if self.flow.is_held() {
            return refuse(Refusal::Value, talk::NOT_NOW);
        }
        if self.talk.poll.is_some() {
            return refuse(Refusal::Value, talk::BALLOT_ON);
        }
        if let Motion::Game(g) = &what {
            if self.cfg.settings.choice != Choice::Vote {
                return refuse(Refusal::Value, "the players do not choose the game on this server");
            }
            if let Err(e) = self.play.choose(g, &self.cfg.settings.frame()) {
                return refuse(Refusal::Value, e);
            }
        }
        if self.seated().filter(|(_, s)| s.online()).count() < 2 {
            return self.carry_out(what, now_ms);
        }
        let v = self.voice(key, now_us);
        if v.called_us.is_some_and(|t| now_us.saturating_sub(t) < CALL_US) {
            return refuse(Refusal::Limit, talk::TOO_SOON);
        }
        v.called_us = Some(now_us);
        self.talk.poll = Some(Poll { what, by: Some(id), votes: BTreeMap::from([(id, true)]), ends_ms: now_ms + BALLOT_MS });
        self.ballot_news();
        Reply::Done
    }

    fn carry_out(&mut self, what: Motion, now_ms: u64) -> Reply {
        match what {
            Motion::Next if self.play.is_empty() => refuse(Refusal::Value, "there is no track for this game yet"),
            Motion::Next => {
                self.next_track(true, now_ms);
                Reply::Done
            }
            Motion::Game(g) => self.choose(g, now_ms).map_or_else(|e| refuse(Refusal::Value, e), |()| Reply::Done),
        }
    }

    /// Yes and no of those who are here.
    fn tally(&self, p: &Poll) -> (u8, u8) {
        let here = |id: &u8| self.slots.get(id).is_some_and(|s| s.online());
        let of = |what: bool| p.votes.iter().filter(|(id, yes)| **yes == what && here(id)).count() as u8;
        (of(true), of(false))
    }

    pub(super) fn count_ballot(&mut self, now_ms: u64) {
        let Some(p) = &self.talk.poll else { return };
        if self.flow.is_held() || !self.cfg.settings.ballots {
            return self.end_ballot(None);
        }
        let all = self.seated().filter(|(_, s)| s.listens && s.online()).all(|(id, _)| p.votes.contains_key(&id));
        if now_ms < p.ends_ms && !all {
            return;
        }
        let (yes, no) = self.tally(p);
        let what = p.what.clone();
        self.end_ballot(Some(yes > no));
        if yes > no && let Reply::Error { text, .. } = self.carry_out(what, now_ms) {
            self.event(super::ServerEvent::Note(format!("what the players voted for is not possible: {text}")));
        }
    }

    fn end_ballot(&mut self, passed: Option<bool>) {
        if self.talk.poll.take().is_some() {
            self.talk.passed = passed;
            self.ballot_news();
        }
    }

    /// Another track is on: who wanted that has it.
    pub(super) fn track_changed(&mut self) {
        if self.talk.poll.as_ref().is_some_and(|p| p.what == Motion::Next) {
            self.end_ballot(None);
        }
    }

    pub(super) fn vote_left(&mut self, id: u8) {
        if let Some(p) = &mut self.talk.poll {
            p.votes.remove(&id);
            p.by = p.by.filter(|by| *by != id);
            self.ballot_news();
        }
    }

    pub(super) fn ballot_news(&mut self) {
        self.slots.values_mut().for_each(|s| s.ballot_due = s.listens);
    }

    pub(super) fn tell_talk(&mut self) {
        let now = self.switches();
        if now != self.talk.told {
            self.talk.told = now;
            let r = Reply::Listening { chat: now.chat, ballots: now.ballots };
            self.slots.values_mut().filter(|s| s.listens).for_each(|s| s.reply(&r));
        }
        if self.slots.values().any(|s| s.ballot_due && s.online()) {
            let ballot = self.talk.poll.as_ref().map(|p| {
                let (yes, no) = self.tally(p);
                Ballot { what: p.what.clone(), by: p.by, yes, no, ends_ms: p.ends_ms }
            });
            let bytes: Arc<[u8]> = Reply::Ballot { ballot, passed: self.talk.passed }.to_json().into();
            for s in self.slots.values_mut().filter(|s| s.ballot_due && s.online()) {
                s.ballot_due = !s.stream.send(Kind::Reply, bytes.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientConfig, ClientEvent};
    use crate::secure::Identity;
    use crate::server::ServerConfig;

    #[test]
    fn a_program_skips_what_a_newer_server_says() {
        let addr = "10.0.0.2:4000".parse().unwrap();
        let mut now = 5_000_000;
        let mut server = Server::new(ServerConfig::default(), Vec::new(), None).unwrap();
        let mut client = Client::new(ClientConfig { name: "Ada".into(), password: None, me: Identity::new(), server: None, desk: false }, now);
        let mut news = Vec::new();
        for step in 0..600 {
            now += 5000;
            let (mut up, mut down) = (Vec::new(), Vec::new());
            client.tick(now, &mut up);
            up.iter().for_each(|b| server.receive(now, addr, b, &mut down));
            if step == 300 {
                let s = server.slots.get_mut(&0).expect("joined");
                assert!(s.stream.send(Kind::Reply, br#"{"is":"weather","rain":true}"#[..].into()));
                s.send(&[250, 1, 2]);
                s.reply(&Reply::Done);
            }
            server.tick(now, &mut down);
            down.iter().for_each(|(_, b)| client.receive(now, b));
            news.extend(client.take_events());
        }
        assert!(news.iter().any(|e| matches!(e, ClientEvent::Reply(Reply::Done))), "what comes behind it arrives");
        assert!(!news.iter().any(|e| matches!(e, ClientEvent::Closed(_))));
    }
}
