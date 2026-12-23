//! What the page of the servers (`FrameInternetLeague`) knows: favourites, games of the own network, and how they are
//! doing. The page itself is `screens::network_online`, its clicks are in `menu_net`.

use tmf_menu::screens::{Light, ONLINE_PAGE, OnlineRow, OnlineTab, OnlineValues};
use tmf_mp::ask::{Answer, Asked};
use tmf_mp::favourites::{self, Favourite};
use tmf_mp::flow::Mode;
use tmf_mp::invite::Invite;
use tmf_mp::lan::Found;
use tmf_mp::msg::GameInfo;

use crate::net_play::session_title;

/// Up to this ping (ms) a server is near, up to the next one still good to drive on.
const NEAR_MS: u32 = 80;
const FAR_MS: u32 = 160;
const FILTERS: [Option<Mode>; 5] = [None, Some(Mode::TimeAttack), Some(Mode::Rounds), Some(Mode::Cup), Some(Mode::Coop)];

/// What a server said.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    /// `None`: another version.
    pub info: Option<GameInfo>,
    pub ping_ms: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    /// An invitation, with the key if it is known.
    pub address: String,
    pub name: String,
    pub said: Option<Said>,
    pub favourite: bool,
}

impl Server {
    pub fn info(&self) -> Option<&GameInfo> {
        self.said.as_ref()?.info.as_ref()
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
        self.info().is_some_and(|i| i.players > 0 && i.players < i.max_players) && self.said.as_ref().is_some_and(|s| light(s.ping_ms) < Light::Red)
    }
}

impl From<&Found> for Server {
    fn from(f: &Found) -> Server {
        let address = Invite { host: f.address.ip().to_string(), port: f.address.port(), server: Some(f.server) };
        Server {
            name: f.info.as_ref().map_or_else(|| f.address.ip().to_string(), |i| i.server.clone()),
            address: address.to_string(),
            said: Some(Said { info: f.info.clone(), ping_ms: f.ping_ms }),
            favourite: false,
        }
    }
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
    filter: Option<Mode>,
    pub search: String,
    favourites: Vec<Favourite>,
    asked: Option<Asked>,
    /// One per favourite.
    said: Vec<Option<Said>>,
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

    /// The list has changed; what is known of the others stays.
    pub fn set_favourites(&mut self, new: Vec<Favourite>) {
        let old = |f: &Favourite| self.favourites.iter().position(|o| favourites::same(&o.address, &f.address)).and_then(|i| self.said.get(i).cloned().flatten());
        self.said = new.iter().map(old).collect();
        self.favourites = new;
        // Its answers carry places of the old list.
        self.asked = None;
    }

    pub fn stop(&mut self) {
        self.asked = None;
    }

    pub fn busy(&self) -> bool {
        self.asked.is_some()
    }

    /// `true`: something has changed.
    pub fn poll(&mut self) -> bool {
        let Some(asked) = &self.asked else { return false };
        // Before the last answers are taken, else one of them could be missed.
        let over = !asked.running();
        let new: Vec<Answer> = std::iter::from_fn(|| asked.poll()).collect();
        for a in &new {
            if let Some(s) = self.said.get_mut(a.index) {
                *s = Some(Said { info: a.info.clone(), ping_ms: a.ping_ms });
            }
        }
        if over {
            self.asked = None;
        }
        over || !new.is_empty()
    }

    fn servers(&self, found: &[Found]) -> Vec<Server> {
        let mut all: Vec<Server> = self.favourites.iter().zip(&self.said).map(|(f, s)| Server { address: f.address.clone(), name: f.name.clone(), said: s.clone(), favourite: true }).collect();
        for f in found {
            let new = Server::from(f);
            match all.iter_mut().find(|s| favourites::same(&s.address, &new.address)) {
                Some(s) => s.said = s.said.take().or(new.said),
                None => all.push(new),
            }
        }
        all
    }

    /// The servers of the open tab in the order shown.
    pub fn shown(&self, found: &[Found]) -> Vec<Server> {
        let mut all = self.servers(found);
        match self.tab {
            OnlineTab::Favourites => all.retain(|s| s.favourite),
            OnlineTab::Suggested => {
                all.retain(Server::inviting);
                all.sort_by_key(|s| (s.said.as_ref().map(|x| light(x.ping_ms)), std::cmp::Reverse(s.players())));
            }
            OnlineTab::All => {
                let words = self.search.to_lowercase();
                all.retain(|s| s.said.is_some() && self.filter.is_none_or(|m| s.info().is_some_and(|i| i.mode == m)) && tmf_ui::colorcode::strip(&s.name).to_lowercase().contains(&words));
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
        (self.filter, self.page) = (super::menu_net::after(&FILTERS, self.filter), 0);
    }

    /// `busy`: the own network is still being searched.
    pub fn values(&mut self, found: &[Found], busy: bool) -> OnlineValues {
        let all = self.shown(found);
        let pages = all.len().div_ceil(ONLINE_PAGE).max(1);
        self.page = self.page.min(pages - 1);
        let rows: Vec<OnlineRow> = all.iter().skip(self.page * ONLINE_PAGE).take(ONLINE_PAGE).map(row).collect();
        let narrowed = self.tab == OnlineTab::All && (self.filter.is_some() || !self.search.is_empty());
        let notes = match self.tab {
            _ if !rows.is_empty() => vec![],
            OnlineTab::Favourites => vec!["You have no favourites yet.", "Click a server and add it to them."],
            _ if busy || self.busy() => vec!["Searching for servers..."],
            _ if narrowed => vec!["No server fits this search."],
            OnlineTab::Suggested => vec!["No server with players right now.", "Look under \"All\", or create a server."],
            OnlineTab::All => vec!["No server available...", "Create a server, or enter an address."],
        };
        OnlineValues { tab: self.tab, rows, total: all.len(), page: (self.page as u32 + 1, pages as u32), notes, filter: self.filter.map_or("All", session_title), search: self.search.clone() }
    }
}

fn row(s: &Server) -> OnlineRow {
    OnlineRow {
        name: s.name.clone(),
        players: s.info().map(|i| usize::from(i.players)),
        locked: s.info().is_some_and(|i| i.password),
        mode: s.info().map(|i| mode_icon(i.mode)),
        light: s.said.as_ref().map(|x| light(x.ping_ms)),
        foreign: s.foreign(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_mp::secure::Id;

    fn found(n: u8, players: u8, mode: Mode, ping_ms: u32) -> Found {
        let info = GameInfo { players, max_players: 8, mode, password: false, server: format!("Server {n}"), title: String::new() };
        Found { address: format!("10.0.0.{n}:23600").parse().unwrap(), server: Id([n; 32]), info: Some(info), ping_ms }
    }

    fn names(o: &Online, f: &[Found]) -> Vec<String> {
        o.shown(f).into_iter().map(|s| s.name).collect()
    }

    #[test]
    fn the_tabs_show_what_they_say() {
        let mut lan = vec![found(1, 0, Mode::Cup, 5), found(2, 3, Mode::Rounds, 100), found(3, 8, Mode::Cup, 5), found(4, 2, Mode::Cup, 5), found(5, 7, Mode::Cup, 900)];
        lan.push(Found { info: None, ..found(6, 0, Mode::Cup, 5) });
        let mut o = Online::default();
        assert_eq!(names(&o, &lan), ["Server 3", "Server 5", "Server 2", "Server 4", "Server 1", "10.0.0.6"], "many players first, other versions last");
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
        while o.filter != Some(Mode::Cup) {
            o.next_filter();
        }
        assert_eq!((o.page, o.shown(&lan).len()), (0, 10));
        o.search = "SERVER 2".into();
        assert_eq!(names(&o, &lan), ["Server 2", "Server 20"]);
        o.search = "x".into();
        assert_eq!(o.values(&lan, false).notes, ["No server fits this search."]);
        assert_eq!(o.values(&lan, true).notes, ["Searching for servers..."]);
    }
}
