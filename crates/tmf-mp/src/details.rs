//! What a server tells about itself in the window before joining: comment, limit, names of the players and tracks, a page
//! at a time. Asked only while that window is open. The question is as long as the longest packet and the answer never
//! longer, so nothing is gained by asking in somebody else's name. Not signed, like [`crate::ask`]; servers from before
//! it exists do not answer.

use crate::ask::resolve;
use crate::invite::Invite;
use crate::msg::Packet;
use crate::name;
use crate::udp::harmless;
use crate::wait::Patient;
use crate::{MAX_PACKET, PROTOCOL, crypto};
use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

/// Names and tracks in one answer: a page of the window (`FrameDialogJoin`).
pub const PLAYERS: usize = 8;
pub const TRACKS: usize = 12;
/// Bytes of a title in an answer; twelve of them have to fit.
pub(crate) const TITLE_BYTES: usize = 88;
/// The names of the header XML; "Speed" is the desert, "Alpine" the snow. Sent as their place here.
pub const ENVIRONMENTS: [&str; 7] = ["Stadium", "Island", "Speed", "Alpine", "Rally", "Bay", "Coast"];

const ASK_AFTER: [Duration; 3] = [Duration::ZERO, Duration::from_millis(500), Duration::from_millis(1300)];
const WAIT: Duration = Duration::from_millis(2500);
const MAX_OPEN: usize = 4;

/// Which page: from this player or track on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Players(u16),
    Tracks(u16),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Limit {
    #[default]
    None,
    /// Time attack: minutes per track.
    Minutes(u16),
    /// Rounds: points that end the track.
    Points(u32),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackLine {
    pub title: String,
    pub gold_ms: Option<u32>,
    /// Place in [`ENVIRONMENTS`]; `None`: a track of its own, or unknown.
    pub environment: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Details {
    /// `named`: how many names there are; 0 also when the owner does not show them.
    Players { comment: String, limit: Limit, named: u8, names: Vec<String> },
    Tracks { total: u16, tracks: Vec<TrackLine> },
}

impl Details {
    fn answers(&self, page: Page) -> bool {
        matches!((self, page), (Details::Players { .. }, Page::Players(_)) | (Details::Tracks { .. }, Page::Tracks(_)))
    }

    /// Comes from a stranger and goes to the screen.
    fn cleaned(self) -> Details {
        match self {
            Details::Players { comment, limit, named, names } => {
                Details::Players { comment: name::clean_comment(&comment), limit, named, names: names.iter().map(|n| name::clean(n).unwrap_or_else(|| "?".into())).collect() }
            }
            Details::Tracks { total, tracks } => Details::Tracks { total, tracks: tracks.into_iter().map(|t| TrackLine { title: name::clean_title(&t.title), ..t }).collect() },
        }
    }
}

/// Asks one server as long as it lives.
pub struct Look {
    wants: Sender<Page>,
    got: Receiver<(Page, Details)>,
}

impl Look {
    pub fn start(to: Invite) -> std::io::Result<Look> {
        let ((wants, pages), (tx, got)) = (channel(), channel());
        std::thread::Builder::new().name("net-look".into()).spawn(move || {
            let _ = run(&to, &pages, &tx);
        })?;
        Ok(Look { wants, got })
    }

    pub fn want(&self, page: Page) {
        let _ = self.wants.send(page);
    }

    pub fn poll(&self) -> Option<(Page, Details)> {
        self.got.try_recv().ok()
    }
}

struct Open {
    page: Page,
    nonces: Vec<u64>,
    since: Instant,
}

/// `None`: the window is closed, or the server cannot be asked.
fn run(to: &Invite, pages: &Receiver<Page>, out: &Sender<(Page, Details)>) -> Option<()> {
    let addr = resolve(to)?;
    let s = if addr.is_ipv4() { UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) } else { UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)) }.ok()?;
    // Only packets from there arrive.
    s.connect(addr).ok()?;
    let s = Patient::new(s, Duration::from_millis(20)).ok()?;
    let mut open: Vec<Open> = Vec::new();
    let mut buf = [0u8; MAX_PACKET + 1];
    loop {
        open.retain(|o| o.since.elapsed() < WAIT);
        let new = if open.is_empty() {
            Some(pages.recv().ok()?)
        } else {
            match pages.try_recv() {
                Ok(p) => Some(p),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return None,
            }
        };
        if let Some(page) = new.filter(|p| open.iter().all(|o| o.page != *p)) {
            // Somebody leafing fast only wants the last one.
            open.drain(..(open.len() + 1).saturating_sub(MAX_OPEN));
            open.push(Open { page, nonces: Vec::new(), since: Instant::now() });
        }
        for o in &mut open {
            if ASK_AFTER.get(o.nonces.len()).is_some_and(|d| o.since.elapsed() >= *d) {
                let nonce = crypto::random_id();
                o.nonces.push(nonce);
                let _ = s.send(&Packet::Look { version: PROTOCOL, nonce, page: o.page }.write());
            }
        }
        match s.recv(&mut buf) {
            Ok(n) => {
                let Ok(Packet::Details { nonce, server, details, .. }) = Packet::read(&buf[..n]) else { continue };
                let Some(i) = open.iter().position(|o| o.nonces.contains(&nonce) && details.answers(o.page)) else { continue };
                if to.server.is_none_or(|k| k == server) {
                    out.send((open.swap_remove(i).page, details.cleaned())).ok()?;
                }
            }
            Err(e) if harmless(&e) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msg::MAX_COMMENT_BYTES;
    use crate::name::MAX_NAME_BYTES;
    use crate::secure::Id;

    #[test]
    fn the_longest_answer_is_no_longer_than_the_question() {
        let long = |n: usize| "x".repeat(n);
        let players = Details::Players { comment: long(MAX_COMMENT_BYTES), limit: Limit::Points(u32::MAX), named: 32, names: vec![long(MAX_NAME_BYTES); PLAYERS] };
        let tracks = Details::Tracks { total: u16::MAX, tracks: vec![TrackLine { title: long(TITLE_BYTES), gold_ms: Some(1), environment: Some(6) }; TRACKS] };
        for (details, page) in [(players, Page::Players(0)), (tracks, Page::Tracks(65_535))] {
            let question = Packet::Look { version: PROTOCOL, nonce: 1, page }.write();
            let answer = Packet::Details { version: PROTOCOL, nonce: 1, server: Id([7; 32]), details: details.clone() }.write();
            assert!(answer.len() <= question.len() && question.len() == MAX_PACKET, "{} for {}", answer.len(), question.len());
            assert_eq!(Packet::read(&answer), Ok(Packet::Details { version: PROTOCOL, nonce: 1, server: Id([7; 32]), details }));
            assert_eq!(Packet::read(&question), Ok(Packet::Look { version: PROTOCOL, nonce: 1, page }));
            assert!(Packet::read(&question[..MAX_PACKET - 1]).is_err(), "a short question would be worth repeating");
        }
    }

    #[test]
    fn only_the_server_that_was_meant_is_heard_and_an_old_one_is_silence() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let to = Invite { host: "127.0.0.1".into(), port: server.local_addr().unwrap().port(), server: Some(Id([1; 32])) };
        let look = Look::start(to).unwrap();
        look.want(Page::Players(8));
        let mut buf = [0u8; MAX_PACKET + 1];
        let (n, from) = server.recv_from(&mut buf).unwrap();
        let Ok(Packet::Look { nonce, page: Page::Players(8), .. }) = Packet::read(&buf[..n]) else { panic!("no question") };
        let answer = |nonce, id, comment: &str| {
            let details = Details::Players { comment: comment.into(), limit: Limit::Minutes(5), named: 9, names: vec!["Ada\u{202e}".into()] };
            server.send_to(&Packet::Details { version: PROTOCOL, nonce, server: Id([id; 32]), details }.write(), from).unwrap();
        };
        answer(nonce, 2, "another server");
        answer(nonce ^ 1, 1, "not asked");
        let tracks = Details::Tracks { total: 0, tracks: Vec::new() };
        server.send_to(&Packet::Details { version: PROTOCOL, nonce, server: Id([1; 32]), details: tracks }.write(), from).unwrap();
        server.send_to(&[11; 40], from).unwrap();
        answer(nonce, 1, "$f00Hello \u{202e} there");
        let end = Instant::now() + Duration::from_secs(5);
        let got = loop {
            if let Some(g) = look.poll() {
                break g;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(got, (Page::Players(8), Details::Players { comment: "$f00Hello there".into(), limit: Limit::Minutes(5), named: 9, names: vec!["Ada".into()] }));
        // A server from before this question says nothing; the next question goes out all the same.
        look.want(Page::Tracks(0));
        std::thread::sleep(WAIT + Duration::from_millis(300));
        assert!(look.poll().is_none());
        while let Ok((n, _)) = server.recv_from(&mut buf) {
            if matches!(Packet::read(&buf[..n]), Ok(Packet::Look { page: Page::Tracks(12), .. })) {
                return;
            }
            look.want(Page::Tracks(12));
        }
        panic!("asked no more");
    }
}
