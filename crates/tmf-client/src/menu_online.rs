//! What the page of the servers (`FrameInternetLeague`) knows: favourites, games of the own network, the public list,
//! and how they are doing. The page itself is `screens::network_online`, its clicks are in `menu_net`.

use std::collections::HashMap;

use tmf_menu::screens::{Light, ONLINE_PAGE, OnlineRow, OnlineTab, OnlineValues};
use tmf_mp::PROTOCOL;
use tmf_mp::ask::{self, Answer, Asked};
use tmf_mp::favourites::{self, Favourite};
use tmf_mp::flow::Mode;
use tmf_mp::game::Modes;
use tmf_mp::invite::Invite;
use tmf_mp::lan::Found;
use tmf_mp::listing::{Ask, Row};
use tmf_mp::msg::GameInfo;
use tmf_mp::secure::Id;

use super::menu_net::mode_label;
use crate::net_play::{physics, session_title};
use crate::net_rules::RULES;

/// Up to this ping (ms) a server is near, up to the next one still good to drive on.
const NEAR_MS: u32 = 80;
const FAR_MS: u32 = 160;

/// What the servers shown have in common.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Filter {
    Kind(Mode),
    /// An addition of the game (`Modes::NAMES`).
    With(&'static str),
}

const FILTERS: [Option<Filter>; 10] = [
    None,
    Some(Filter::Kind(Mode::TimeAttack)),
    Some(Filter::Kind(Mode::Rounds)),
    Some(Filter::Kind(Mode::Cup)),
    Some(Filter::Kind(Mode::Coop)),
    Some(Filter::With("items")),
    Some(Filter::With("collision")),
    Some(Filter::With("portal")),
    Some(Filter::With("football")),
    Some(Filter::With("machines")),
];

impl Filter {
    fn title(self) -> &'static str {
        match self {
            Filter::Kind(m) => session_title(m),
            Filter::With(n) => mode_label(n),
        }
    }

    /// Whether this program can join such servers at all.
    fn is_ours(self) -> bool {
        match self {
            Filter::Kind(m) => RULES.session(m),
            Filter::With(_) => RULES.mods,
        }
    }

    fn fits(self, s: &Server) -> bool {
        match self {
            Filter::Kind(m) => s.info().is_some_and(|i| i.mode == m),
            Filter::With(n) => s.modes.is_some_and(|m| m.has(n)),
        }
    }
}

/// What a server said, itself or through the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    /// `None`: another version.
    pub info: Option<GameInfo>,
    /// `None`: it has not answered this computer.
    pub ping_ms: Option<u32>,
}

impl Said {
    fn new(info: Option<GameInfo>, ping_ms: Option<u32>) -> Said {
        Said { info: info.filter(|i| i.fits(physics())), ping_ms }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    /// An invitation, with the key if it is known.
    pub address: String,
    pub name: String,
    pub said: Option<Said>,
    /// Additions of its game; only the public list tells them.
    pub modes: Option<Modes>,
    pub favourite: bool,
}

impl Server {
    pub fn info(&self) -> Option<&GameInfo> {
        self.said.as_ref()?.info.as_ref()
    }

    /// `false`: it plays a game this program does not have.
    pub fn is_ours(&self) -> bool {
        self.info().is_none_or(|i| RULES.server(i.mode, self.modes))
    }

    /// Answered, but plays another version.
    pub fn foreign(&self) -> bool {
        self.said.as_ref().is_some_and(|s| s.info.is_none())
    }

    fn players(&self) -> usize {
        self.info().map_or(0, |i| usize::from(i.players))
    }

    /// Worth a suggestion: somebody drives there, there is room, and it is near enough.
    fn inviting(&self) -> bool {
        self.info().is_some_and(|i| i.players > 0 && i.players < i.max_players) && self.light().is_some_and(|l| l < Light::Red)
    }

    fn light(&self) -> Option<Light> {
        self.said.as_ref()?.ping_ms.map(light)
    }

    /// Adds what another source knows about the same server.
    fn learn(&mut self, other: Server) {
        self.modes = self.modes.or(other.modes);
        match (&mut self.said, other.said) {
            (Some(mine), Some(new)) => mine.ping_ms = mine.ping_ms.or(new.ping_ms),
            (mine, new) => *mine = mine.take().or(new),
        }
    }
}

impl From<&Found> for Server {
    fn from(f: &Found) -> Server {
        let address = Invite { host: f.address.ip().to_string(), port: f.address.port(), server: Some(f.server) };
        Server {
            name: f.info.as_ref().map_or_else(|| f.address.ip().to_string(), |i| i.server.clone()),
            address: address.to_string(),
            said: Some(Said::new(f.info.clone(), Some(f.ping_ms))),
            modes: None,
            favourite: false,
        }
    }
}

impl From<&Row> for Server {
    fn from(r: &Row) -> Server {
        let e = &r.entry;
        Server {
            address: r.invite().to_string(),
            name: e.info.server.clone(),
            said: Some(Said::new((e.version == PROTOCOL).then(|| e.info.clone()), None)),
            modes: Some(e.modes),
            favourite: false,
        }
    }
}

/// All servers, each once: by its key when it is known, else by its address, as in [`favourites::same`].
#[derive(Default)]
struct Merged {
    all: Vec<Server>,
    keys: HashMap<Id, usize>,
    /// Those without a key.
    places: HashMap<(String, u16), usize>,
}

impl Merged {
    fn add(&mut self, s: Server) {
        let Ok(at) = Invite::parse(&s.address) else { return };
        let place = (at.host.to_ascii_lowercase(), at.port);
        let known = at.server.and_then(|k| self.keys.get(&k)).or_else(|| self.places.get(&place)).copied();
        match known.and_then(|i| self.all.get_mut(i)) {
            Some(old) => old.learn(s),
            None => {
                match at.server {
                    Some(k) => self.keys.insert(k, self.all.len()),
                    None => self.places.insert(place, self.all.len()),
                };
                self.all.push(s);
            }
        }
    }
}

/// How it went with the public list.
#[derive(Default)]
enum Public {
    /// There is none, or it is not asked.
    #[default]
    Off,
    Asked(Ask),
    Here,
    Silent,
}

fn light(ping_ms: u32) -> Light {
    match ping_ms {
        0..=NEAR_MS => Light::Green,
        ..=FAR_MS => Light::Yellow,
        _ => Light::Red,
    }
}

pub fn mode_icon(m: Mode) -> &'static str {
    match m {
        Mode::TimeAttack => "RT_TimeAttack",
        Mode::Rounds => "RT_Rounds",
        Mode::Cup => "RT_Cup",
        Mode::Coop => "RT_Team",
    }
}

#[derive(Default)]
pub struct Online {
    pub tab: OnlineTab,
    pub page: usize,
    filter: Option<Filter>,
    pub search: String,
    favourites: Vec<Favourite>,
    asked: Option<Asked>,
    /// One per favourite.
    said: Vec<Option<Said>>,
    public: Public,
    /// The servers of the public list; the first ones are asked how far they are.
    listed: Vec<Server>,
    pinged: Option<Asked>,
}

impl Online {
    /// Asks the favourites anew.
    pub fn ask(&mut self, favourites: Vec<Favourite>) {
        let list: Vec<Invite> = favourites.iter().filter_map(|f| Invite::parse(&f.address).ok()).collect();
        self.set_favourites(favourites);
        self.said.fill(None);
        self.page = 0;
        self.asked = if list.is_empty() || list.len() != self.favourites.len() { None } else { Asked::start(list).inspect_err(|e| eprintln!("Network: favourites not asked ({e})")).ok() };
    }

    /// Asks the public list anew; `None`: there is none.
    pub fn ask_list(&mut self, list: Option<Invite>) {
        self.listed.clear();
        self.pinged = None;
        self.public = match list.map(Ask::start) {
            None => Public::Off,
            Some(Ok(a)) => Public::Asked(a),
            Some(Err(_)) => Public::Silent,
        };
    }

    fn poll_list(&mut self) -> bool {
        let mut news = false;
        if let Public::Asked(a) = &self.public
            && let Some(answer) = a.poll()
        {
            news = true;
            match answer {
                Ok(rows) => {
                    let near: Vec<Invite> = rows.iter().take(ask::MAX_ASKED).map(Row::invite).collect();
                    self.listed = rows.iter().map(Server::from).collect();
                    self.pinged = if near.is_empty() { None } else { Asked::start(near).ok() };
                    self.public = Public::Here;
                }
                Err(e) => {
                    eprintln!("Network: no list of servers ({e})");
                    self.public = Public::Silent;
                }
            }
        }
        if let Some(asked) = &self.pinged {
            let over = !asked.running();
            for a in std::iter::from_fn(|| asked.poll()) {
                if let Some(s) = self.listed.get_mut(a.index) {
                    s.said = Some(Said::new(a.info, Some(a.ping_ms)));
                    news = true;
                }
            }
            if over {
                self.pinged = None;
            }
        }
        news
    }

    /// The list has changed; what is known of the others stays.
    pub fn set_favourites(&mut self, new: Vec<Favourite>) {
        let old = |f: &Favourite| self.favourites.iter().position(|o| favourites::same(&o.address, &f.address)).and_then(|i| self.said.get(i).cloned().flatten());
        self.said = new.iter().map(old).collect();
        self.favourites = new;
        // Its answers carry places of the old list.
        self.asked = None;
    }

    pub fn stop(&mut self) {
        (self.asked, self.pinged) = (None, None);
        if matches!(self.public, Public::Asked(_)) {
            self.public = Public::Off;
        }
    }

    pub fn busy(&self) -> bool {
        self.asked.is_some() || matches!(self.public, Public::Asked(_))
    }

    /// `true`: something has changed.
    pub fn poll(&mut self) -> bool {
        let news = self.poll_list();
        let Some(asked) = &self.asked else { return news };
        // Before the last answers are taken, else one of them could be missed.
        let over = !asked.running();
        let new: Vec<Answer> = std::iter::from_fn(|| asked.poll()).collect();
        for a in &new {
            if let Some(s) = self.said.get_mut(a.index) {
                *s = Some(Said::new(a.info.clone(), Some(a.ping_ms)));
            }
        }
        if over {
            self.asked = None;
        }
        news || over || !new.is_empty()
    }

    fn servers(&self, found: &[Found]) -> Vec<Server> {
        let mut m = Merged::default();
        for (f, s) in self.favourites.iter().zip(&self.said) {
            m.add(Server { address: f.address.clone(), name: f.name.clone(), said: s.clone(), modes: None, favourite: true });
        }
        found.iter().for_each(|f| m.add(f.into()));
        self.listed.iter().for_each(|s| m.add(s.clone()));
        m.all.retain(Server::is_ours);
        m.all
    }

    /// The servers of the open tab in the order shown.
    pub fn shown(&self, found: &[Found]) -> Vec<Server> {
        let mut all = self.servers(found);
        match self.tab {
            OnlineTab::Favourites => all.retain(|s| s.favourite),
            OnlineTab::Suggested => {
                all.retain(Server::inviting);
                all.sort_by_key(|s| (s.light(), std::cmp::Reverse(s.players())));
            }
            OnlineTab::All => {
                let words = self.search.to_lowercase();
                all.retain(|s| s.said.is_some() && self.filter.is_none_or(|f| f.fits(s)) && tmf_ui::colorcode::strip(&s.name).to_lowercase().contains(&words));
                all.sort_by_key(|s| (s.foreign(), std::cmp::Reverse(s.players())));
            }
        }
        all
    }

    /// The server of card `i`.
    pub fn at(&self, found: &[Found], i: usize) -> Option<Server> {
        self.shown(found).into_iter().nth(self.page * ONLINE_PAGE + i)
    }

    pub fn pages(&self, found: &[Found]) -> usize {
        self.shown(found).len().div_ceil(ONLINE_PAGE).max(1)
    }

    pub fn open(&mut self, tab: OnlineTab) {
        (self.tab, self.page) = (tab, 0);
    }

    pub fn next_filter(&mut self) {
        let ours: Vec<Option<Filter>> = FILTERS.into_iter().filter(|f| f.is_none_or(Filter::is_ours)).collect();
        (self.filter, self.page) = (super::menu_net::after(&ours, self.filter), 0);
    }

    /// `busy`: the own network is still being searched.
    pub fn values(&mut self, found: &[Found], busy: bool) -> OnlineValues {
        let all = self.shown(found);
        let pages = all.len().div_ceil(ONLINE_PAGE).max(1);
        self.page = self.page.min(pages - 1);
        let rows: Vec<OnlineRow> = all.iter().skip(self.page * ONLINE_PAGE).take(ONLINE_PAGE).map(row).collect();
        let narrowed = self.tab == OnlineTab::All && (self.filter.is_some() || !self.search.is_empty());
        let silent = matches!(self.public, Public::Silent);
        let notes = match self.tab {
            _ if !rows.is_empty() => vec![],
            OnlineTab::Favourites => vec!["You have no favourites yet.", "Click a server and add it to them."],
            _ if busy || self.busy() => vec!["Searching for servers..."],
            _ if narrowed => vec!["No server fits this search."],
            _ if silent => vec!["The list of servers on the internet does not answer.", "Favourites, your network and addresses work without it."],
            OnlineTab::Suggested => vec!["No server with players right now.", "Look under \"All\", or create a server."],
            OnlineTab::All => vec!["No server available...", "Create a server, or enter an address."],
        };
        OnlineValues { tab: self.tab, rows, total: all.len(), page: (self.page as u32 + 1, pages as u32), notes, filter: self.filter.map_or("All", Filter::title), search: self.search.clone(), without_list: silent }
    }
}

fn row(s: &Server) -> OnlineRow {
    OnlineRow {
        name: s.name.clone(),
        players: s.info().map(|i| usize::from(i.players)),
        locked: s.info().is_some_and(|i| i.password),
        mode: s.info().map(|i| mode_icon(i.mode)),
        light: s.light(),
        foreign: s.foreign(),
    }
}

#[cfg(all(test, not(feature = "mods")))]
mod original {
    use super::*;

    #[test]
    fn servers_with_additional_modes_are_not_shown() {
        let server = |name: &str, mode, modes| Server {
            address: format!("{name}.example:23600"),
            name: name.into(),
            said: Some(Said { info: Some(GameInfo { players: 1, max_players: 8, mode, password: false, server: name.into(), title: String::new(), physics: physics() }), ping_ms: Some(5) }),
            modes,
            favourite: false,
        };
        let items = Modes { items: true, ..Modes::default() };
        let listed = vec![server("plain", Mode::TimeAttack, Some(Modes::default())), server("kart", Mode::Rounds, Some(items)), server("cup", Mode::Cup, None), server("near", Mode::Rounds, None)];
        let mut o = Online { listed, public: Public::Here, ..Default::default() };
        for tab in [OnlineTab::All, OnlineTab::Suggested] {
            o.open(tab);
            assert_eq!(o.shown(&[]).into_iter().map(|s| s.name).collect::<Vec<_>>(), ["plain", "near"], "{tab:?}");
        }
        let mut offered = Vec::new();
        for _ in 0..4 {
            offered.push(o.filter.map_or("All", Filter::title));
            o.next_filter();
        }
        assert_eq!(offered, ["All", "Time Attack", "Rounds", "All"]);
    }
}

#[cfg(all(test, feature = "mods"))]
mod tests {
    use super::*;

    fn found(n: u8, players: u8, mode: Mode, ping_ms: u32) -> Found {
        let info = GameInfo { players, max_players: 8, mode, password: false, server: format!("Server {n}"), title: String::new(), physics: physics() };
        Found { address: format!("10.0.0.{n}:23600").parse().unwrap(), server: Id([n; 32]), info: Some(info), ping_ms }
    }

    fn names(o: &Online, f: &[Found]) -> Vec<String> {
        o.shown(f).into_iter().map(|s| s.name).collect()
    }

    #[test]
    fn the_tabs_show_what_they_say() {
        let mut lan = vec![found(1, 0, Mode::Cup, 5), found(2, 3, Mode::Rounds, 100), found(3, 8, Mode::Cup, 5), found(4, 2, Mode::Cup, 5), found(5, 7, Mode::Cup, 900)];
        lan.push(Found { info: None, ..found(6, 0, Mode::Cup, 5) });
        // The same protocol, but other physics: it cannot be joined either.
        let mut other = found(7, 3, Mode::Cup, 5);
        other.info.as_mut().unwrap().physics += 1;
        lan.push(other);
        assert!(Server::from(&lan[6]).foreign() && !Server::from(&lan[0]).foreign());
        let mut o = Online::default();
        assert_eq!(names(&o, &lan), ["Server 3", "Server 5", "Server 2", "Server 4", "Server 1", "10.0.0.6", "Server 7"], "many players first, other versions last");
        o.open(OnlineTab::Suggested);
        assert_eq!(names(&o, &lan), ["Server 4", "Server 2"], "neither empty nor full, far or foreign ones");
        o.open(OnlineTab::Favourites);
        assert!(o.shown(&lan).is_empty());
        let f = |name: &str, i: Invite| Favourite { name: name.into(), address: i.to_string() };
        // One of them has moved to another address, the other one is silent.
        o.set_favourites(vec![f("Mine", Invite { host: "192.0.2.1".into(), port: 5, server: Some(Id([4; 32])) }), f("Silent", Invite { host: "192.0.2.2".into(), port: 5, server: None })]);
        let l = o.shown(&lan);
        assert_eq!((l[0].name.as_str(), l[0].players(), l[1].said.is_none()), ("Mine", 2, true));
        assert_eq!(row(&l[1]), OnlineRow { name: "Silent".into(), ..Default::default() }, "nothing made up");
        o.open(OnlineTab::All);
        assert_eq!(names(&o, &lan).iter().filter(|n| *n == "Mine" || *n == "Server 4").count(), 1, "listed once");
    }

    #[test]
    fn search_filter_and_pages() {
        let lan: Vec<Found> = (1..=20).map(|n| found(n, 0, if n % 2 == 0 { Mode::Cup } else { Mode::TimeAttack }, 5)).collect();
        let mut o = Online::default();
        assert_eq!((o.pages(&lan), o.values(&lan, false).rows.len()), (3, ONLINE_PAGE));
        o.page = 2;
        assert_eq!(o.at(&lan, 3).map(|s| s.name), Some("Server 20".into()));
        assert_eq!(o.at(&lan, 4), None);
        while o.filter != Some(Filter::Kind(Mode::Cup)) {
            o.next_filter();
        }
        assert_eq!((o.page, o.shown(&lan).len()), (0, 10));
        o.search = "SERVER 2".into();
        assert_eq!(names(&o, &lan), ["Server 2", "Server 20"]);
        o.search = "x".into();
        assert_eq!(o.values(&lan, false).notes, ["No server fits this search."]);
        assert_eq!(o.values(&lan, true).notes, ["Searching for servers..."]);
    }

    #[test]
    fn every_addition_can_be_filtered_for() {
        let with: Vec<&str> = FILTERS.iter().filter_map(|f| if let Some(Filter::With(n)) = f { Some(*n) } else { None }).collect();
        // Co-op is there as a kind of game.
        assert!(Modes::NAMES.iter().all(|n| *n == "coop" || with.contains(n)), "{with:?}");
        assert!(with.iter().all(|n| !mode_label(n).is_empty()));
    }

    fn row_of(n: u8, version: u16, items: bool) -> Row {
        let info = GameInfo { players: 1, max_players: 8, mode: Mode::Cup, password: false, server: format!("Listed {n}"), title: String::new(), physics: physics() };
        let modes = Modes { items, ..Default::default() };
        Row { addr: format!("8.8.4.{n}:23600").parse().unwrap(), server: Id([n; 32]), entry: tmf_mp::listing::Entry { version, info, modes } }
    }

    #[test]
    fn the_public_list_adds_to_the_rest() {
        let mut o = Online { listed: [row_of(1, PROTOCOL, true), row_of(2, PROTOCOL, false), row_of(3, PROTOCOL + 1, false)].iter().map(Server::from).collect(), public: Public::Here, ..Default::default() };
        let lan = [found(1, 1, Mode::Cup, 5)];
        let all = o.shown(&lan);
        assert_eq!(all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Server 1", "Listed 2", "Listed 3"], "the one next door once, by its own address");
        assert!(all[0].address.contains("10.0.0.1") && all[0].modes.is_some_and(|m| m.items) && all[2].foreign());
        assert_eq!((row(&all[1]).light, row(&all[1]).players), (None, Some(1)), "no ping yet");
        o.open(OnlineTab::Suggested);
        assert_eq!(names(&o, &lan), ["Server 1"], "the ping has to be known");
        o.open(OnlineTab::All);
        while o.filter != Some(Filter::With("items")) {
            o.next_filter();
        }
        assert_eq!(names(&o, &lan), ["Server 1"]);
    }

    #[test]
    fn a_silent_list_is_said_and_changes_nothing_else() {
        let mut o = Online { public: Public::Silent, ..Default::default() };
        assert_eq!(o.values(&[], false).notes[0], "The list of servers on the internet does not answer.");
        let v = o.values(&[found(1, 0, Mode::Cup, 5)], false);
        assert!(v.without_list && v.notes.is_empty() && v.rows.len() == 1);
    }

    #[test]
    fn many_servers_are_each_shown_once() {
        let many = |k: usize| (0..1000u32).map(|n| Row { server: Id(tmf_mp::crypto::sha256(&n.to_le_bytes())), ..row_of(1, PROTOCOL, false) }).take(k);
        let o = Online { listed: many(1000).chain(many(10)).map(|r| Server::from(&r)).collect(), ..Default::default() };
        assert_eq!(o.shown(&[]).len(), 1000);
    }
}
