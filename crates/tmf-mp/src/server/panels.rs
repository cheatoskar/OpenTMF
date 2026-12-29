//! Panels at the edge of the players' screens ([`crate::panel`]): the server's own, those of its owner, and the way back
//! of the clicks. Nothing here runs for players who have not asked, and none ask while everything is off.

use super::ops::{refuse, time};
use super::{Record, Server};
use crate::admin::{Refusal, Reply, Request};
use crate::flow::{Mode, Phase};
use crate::panel::{self, Align, Anchor, Click, Color, Icon, Item, MAX_TEXT, Panel};
use crate::stream::Kind;
use crate::talk::{self, Motion};
use crate::track::Track;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

/// Name of the server's own among the sources.
const OWN: &str = "server";
const MAX_SOURCES: usize = 4;
/// Of one source, waiting to be fetched; the oldest go first.
const MAX_CLICKS: usize = 64;
/// From one look at what has changed to the next, and bytes per second for one player.
const EVERY_US: u64 = 500_000;
const BYTES_PER_S: u64 = 8192;
/// The welcome stays so long after a player's first start.
const WELCOME_US: u64 = 30_000_000;

const VOTE_NEXT: u16 = 1;
/// Of a ranking: all of the server's own panels and one more have room beside each other.
const ROWS: usize = 6;
/// Height of a line and width of a panel in parts of the screen.
const LINE: f32 = 0.026;
const WIDE: f32 = 0.19;
/// Free space above and below, in lines.
const EDGE: f32 = 0.35;

#[derive(Default)]
struct Source {
    panels: Vec<Arc<Panel>>,
    until_us: Option<u64>,
    clicks: VecDeque<Click>,
}

#[derive(Default)]
pub(super) struct Boards {
    sources: BTreeMap<String, Source>,
    next_us: u64,
}

/// What a player sees.
#[derive(Default)]
pub(super) struct Watch {
    shown: BTreeMap<String, Arc<Panel>>,
    /// Has got everything once.
    begun: bool,
    next_us: u64,
    welcome_until_us: Option<u64>,
}

fn named(from: &str, p: &Panel) -> Arc<Panel> {
    Arc::new(Panel { id: format!("{from}:{}", p.id), ..p.clone() })
}

/// Lines of text under an optional head, as high as it takes.
fn sheet((id, order, at): (&str, i8, Anchor), head: Option<(Icon, &str)>, rows: Vec<Vec<String>>, players: Vec<u8>) -> Panel {
    let top = EDGE + if head.is_some() { 1.3 } else { 0.0 };
    let lines = top + rows.len() as f32 + EDGE;
    let y = |line: f32| line / lines;
    let mut items = Vec::new();
    if let Some((icon, text)) = head {
        items.push(Item::Icon { area: [0.03, y(EDGE), 0.1, y(1.0)], icon, color: None });
        items.push(Item::Text { area: [0.15, y(EDGE), 0.81, y(1.0)], text: text.into(), align: Align::Left, color: None });
        items.push(Item::Box { area: [0.04, y(EDGE + 1.1), 0.92, y(0.06)], color: Color([15, 15, 15, 6]) });
    }
    items.push(Item::Table { area: [0.04, y(top), 0.92, y(rows.len() as f32)], rows, players });
    Panel { id: id.into(), at, size: [WIDE, lines * LINE], order, back: true, items }
}

fn cut(text: &str) -> String {
    talk::clean(text).chars().take(MAX_TEXT).collect()
}

impl Server {
    /// `player`: a seat; the role was checked.
    pub(super) fn panels(&mut self, player: Option<u8>, r: Request, now_us: u64) -> Reply {
        match r {
            Request::SetPanels { from, panels, seconds } => self.set_panels(from, panels, seconds, now_us).map_or_else(|e| refuse(Refusal::Value, e), |()| Reply::Done),
            Request::TakeClicks { from } => match self.boards.sources.get_mut(&from) {
                Some(s) => Reply::Clicks { clicks: s.clicks.drain(..).collect() },
                None => refuse(Refusal::Unknown, "nobody has set panels under this name"),
            },
            _ => {
                let Some((id, s)) = player.and_then(|id| self.slots.get_mut(&id).map(|s| (id, s))) else { return refuse(Refusal::Request, "only for players") };
                if s.kick.is_some() {
                    return refuse(Refusal::Role, "not allowed any more");
                }
                match r {
                    Request::Press { panel, action } => {
                        let there = s.watch.as_ref().and_then(|w| w.shown.get(&panel)).is_some_and(|p| p.has_button(action));
                        self.press(id, there, &panel, action, now_us)
                    }
                    _ => {
                        // Asking again brings everything again, but no sooner and no second welcome.
                        let old = s.watch.take().unwrap_or_default();
                        s.watch = Some(Watch { next_us: old.next_us, welcome_until_us: old.welcome_until_us, ..Default::default() });
                        Reply::Done
                    }
                }
            }
        }
    }

    fn set_panels(&mut self, from: String, mut panels: Vec<Panel>, seconds: Option<u32>, now_us: u64) -> Result<(), String> {
        if !panel::is_name(&from) || from == OWN {
            return Err(format!("from: 1 to {} small letters, digits, - and _, but not \"{OWN}\"", panel::MAX_NAME));
        }
        panel::check_all(&mut panels)?;
        let sources = &mut self.boards.sources;
        if panels.is_empty() {
            sources.remove(&from);
            return Ok(());
        }
        if !sources.contains_key(&from) && sources.len() >= MAX_SOURCES {
            return Err(format!("{MAX_SOURCES} sources of panels are the most"));
        }
        let new = panels.iter().map(|p| named(&from, p)).collect();
        let s = sources.entry(from).or_default();
        (s.panels, s.until_us) = (new, seconds.map(|t| now_us + u64::from(t) * 1_000_000));
        Ok(())
    }

    fn press(&mut self, id: u8, there: bool, panel: &str, action: u16, now_us: u64) -> Reply {
        let Some(key) = self.slots.get(&id).map(|s| s.key) else { return refuse(Refusal::Request, "only for players") };
        if !self.may_click(key, now_us) {
            return refuse(Refusal::Limit, talk::TOO_MANY_CLICKS);
        }
        let Some((from, name)) = panel.split_once(':').filter(|_| there) else { return refuse(Refusal::Unknown, talk::NO_BUTTON) };
        if from == OWN {
            return if action == VOTE_NEXT { self.call(id, key, Motion::Next, now_us) } else { refuse(Refusal::Unknown, talk::NO_BUTTON) };
        }
        let player = self.slots.get(&id).map(|s| s.name.clone()).unwrap_or_default();
        let Some(s) = self.boards.sources.get_mut(from) else { return refuse(Refusal::Unknown, talk::NO_BUTTON) };
        if s.clicks.len() >= MAX_CLICKS {
            s.clicks.pop_front();
        }
        s.clicks.push_back(Click { panel: name.into(), action, player: id, id: key.text(), name: player });
        Reply::Done
    }

    /// The finish was driven again and is right. Times on own blocks count nowhere, as in the client.
    pub(super) fn keep_record(&mut self, player: u8, time_ms: u32) {
        let keeps = self.cfg.settings.panels.records && !self.current.course.own_blocks;
        let Some(s) = self.slots.get(&player).filter(|_| keeps) else { return };
        self.records_due |= self.records.add(&self.current.id(), Record { id: s.key.text(), name: s.name.clone(), time_ms });
    }

    /// The best is told with the time, the others with how far they are behind; points where they count.
    fn live(&self) -> Option<Panel> {
        let mode = self.flow.settings.mode;
        let all = self.flow.standings().into_iter().filter_map(|p| Some((p, self.slots.get(&p)?, self.flow.score(p)?)));
        let mut lead = None;
        let (mut players, mut rows) = (Vec::new(), Vec::new());
        for (p, slot, s) in all {
            let score = match (mode, s.best_ms, lead) {
                (Mode::TimeAttack, Some(t), None) => {
                    lead = Some(t);
                    time(t)
                }
                (Mode::TimeAttack, Some(t), Some(l)) => format!("+{}", time(t.saturating_sub(l))),
                (Mode::Rounds | Mode::Cup, ..) if s.points > 0 => s.points.to_string(),
                _ => continue,
            };
            if rows.len() >= ROWS {
                break;
            }
            rows.push(vec![format!("{}.", rows.len() + 1), slot.name.clone(), score]);
            players.push(p);
        }
        (!rows.is_empty()).then(|| sheet(("live", -20, Anchor::LeftTop), Some((Icon::Flag, panel::LIVE)), rows, players))
    }

    fn best_times(&self) -> Option<Panel> {
        let all = self.records.of(&self.current.id());
        let all = &all[..all.len().min(ROWS)];
        let seat = |key: &str| self.seated().find(|(_, s)| s.key.text() == key).map_or(panel::NOBODY, |(id, _)| id);
        let rows = all.iter().enumerate().map(|(i, r)| vec![format!("{}.", i + 1), cut(&r.name), time(r.time_ms)]).collect();
        (!all.is_empty()).then(|| sheet(("records", -10, Anchor::RightTop), Some((Icon::Cup, panel::RECORDS)), rows, all.iter().map(|r| seat(&r.id)).collect()))
    }

    fn tracks_on(&self) -> Option<Panel> {
        let about = |word: &str, t: &Track| {
            let author = Some(t.info.author_time_ms).filter(|t| *t > 0).map(|t| vec![panel::AUTHOR.into(), time(t)]);
            [Some(vec![word.into(), cut(&t.title)]), author].into_iter().flatten().collect::<Vec<_>>()
        };
        let mut rows = about(panel::TRACK, &self.current);
        rows.extend(self.play.next_track().into_iter().flat_map(|t| about(panel::NEXT, t)));
        (!self.play.is_empty()).then(|| sheet(("track", -40, Anchor::RightTop), None, rows, Vec::new()))
    }

    fn vote_button(&self) -> Option<Panel> {
        let on = self.cfg.settings.ballots && !self.is_voting() && !self.flow.is_held() && !self.play.is_empty();
        let button = Item::Button { area: [0.0, 0.0, 1.0, 1.0], text: panel::VOTE.into(), action: VOTE_NEXT, color: None };
        on.then(|| Panel { id: "vote".into(), at: Anchor::RightTop, size: [WIDE, 1.4 * LINE], order: -30, back: false, items: vec![button] })
    }

    fn welcome_panel(&self) -> Option<Panel> {
        let rows: Vec<Vec<String>> = self.cfg.settings.panels.welcome_text.lines().map(|l| vec![cut(l)]).collect();
        (!rows.is_empty()).then(|| sheet(("welcome", -50, Anchor::LeftBottom), None, rows, Vec::new()))
    }

    /// Of everybody, and what only those see who have just come.
    fn panels_now(&self) -> (Vec<Arc<Panel>>, Option<Arc<Panel>>) {
        let s = &self.cfg.settings.panels;
        let own = |on: bool, make: fn(&Server) -> Option<Panel>| on.then(|| make(self)).flatten().map(|p| named(OWN, &p));
        let first = [own(s.track, Server::tracks_on), own(s.vote, Server::vote_button), own(s.live, Server::live), own(s.records, Server::best_times)];
        let mut all: Vec<Arc<Panel>> = first.into_iter().flatten().collect();
        if s.own {
            all.extend(self.boards.sources.values().flat_map(|s| s.panels.iter().cloned()));
        }
        (all, own(s.welcome, Server::welcome_panel))
    }

    pub(super) fn tell_panels(&mut self, now_us: u64) {
        if now_us < self.boards.next_us {
            return;
        }
        self.boards.next_us = now_us + EVERY_US;
        self.boards.sources.retain(|_, s| s.until_us.is_none_or(|t| now_us < t));
        if !self.slots.values().any(|s| s.watch.is_some()) {
            return;
        }
        let (all, welcome) = self.panels_now();
        let driving = matches!(self.flow.info().phase, Phase::Countdown | Phase::Race);
        // Most have the same to catch up on.
        let mut last: Option<(Vec<String>, Vec<String>, bool, Arc<[u8]>)> = None;
        for s in self.slots.values_mut().filter(|s| s.lost_us.is_none() && s.kick.is_none()) {
            let ready = s.stream.is_idle();
            let Some(w) = s.watch.as_mut().filter(|w| ready && now_us >= w.next_us) else { continue };
            if driving && s.loaded {
                w.welcome_until_us.get_or_insert(now_us + WELCOME_US);
            }
            let greets = w.welcome_until_us.is_none_or(|t| now_us < t);
            let mut now: Vec<&Arc<Panel>> = welcome.iter().filter(|_| greets).chain(&all).collect();
            now.sort_by_key(|p| p.order);
            now.truncate(panel::fit(now.iter().map(|p| &***p)));
            let set: Vec<&Arc<Panel>> = now.iter().copied().filter(|p| w.shown.get(&p.id) != Some(p)).collect();
            let gone: Vec<String> = w.shown.keys().filter(|id| now.iter().all(|p| p.id != **id)).cloned().collect();
            if w.begun && set.is_empty() && gone.is_empty() {
                continue;
            }
            let names: Vec<String> = set.iter().map(|p| p.id.clone()).collect();
            let bytes = match &last {
                Some((n, g, b, bytes)) if (n, g, *b) == (&names, &gone, w.begun) => bytes.clone(),
                _ => Reply::Panels { whole: !w.begun, set: set.iter().map(|p| Panel::clone(p)).collect(), gone: gone.clone() }.to_json().into(),
            };
            last = Some((names, gone, w.begun, bytes.clone()));
            let size = bytes.len() as u64;
            if s.stream.send_news(Kind::Reply, bytes) {
                w.shown = now.into_iter().map(|p| (p.id.clone(), p.clone())).collect();
                (w.begun, w.next_us) = (true, now_us + (size * 1_000_000 / BYTES_PER_S));
            }
        }
    }
}
