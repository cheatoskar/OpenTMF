//! Large things over a connection in small steps: a track file, requests to the server and the answers. Runs beside the
//! messages of the race in a channel of its own, and only as fast as the caller's budget allows.

use crate::crypto::{self, Hash};
use crate::limit::Bucket;
use crate::msg::DataWriter;
use crate::reliable::Channel;
use crate::wire::{Reader, Wire, WireError, Writer};
use std::collections::VecDeque;
use std::sync::Arc;

/// Bytes per step; with everything around it still one packet.
pub const PART: usize = 1000;
/// Steps handed to the channel at once.
const AHEAD: usize = 32;
/// Things waiting to be sent.
const MAX_WAITING: usize = 32;
/// Of these, what nobody asked for: the rest is kept for answers.
const MAX_NEWS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// [`crate::track::Track::bytes`].
    Track = 1,
    /// [`crate::admin::Request`] as JSON.
    Request = 2,
    /// [`crate::admin::Reply`] as JSON.
    Reply = 3,
}

impl Kind {
    fn from_code(c: u8) -> Wire<Kind> {
        [Kind::Track, Kind::Request, Kind::Reply].into_iter().find(|k| *k as u8 == c).ok_or(WireError::Range)
    }
}

const BEGIN: u8 = 1;
const MORE: u8 = 2;
const CANCEL: u8 = 3;

struct Coming {
    kind: Kind,
    size: usize,
    sha256: Hash,
    /// Grows with what has arrived, not with what was announced.
    bytes: Vec<u8>,
}

pub struct Stream {
    channel: Channel,
    waiting: VecDeque<(Kind, Arc<[u8]>)>,
    /// How far the first of them is, `None` = not announced yet.
    at: Option<usize>,
    coming: Option<Coming>,
}

impl Default for Stream {
    fn default() -> Self {
        Stream { channel: Channel::new(AHEAD + 2), waiting: VecDeque::new(), at: None, coming: None }
    }
}

impl Stream {
    /// `false`: too much is waiting already, or there is nothing in it.
    #[must_use]
    pub fn send(&mut self, kind: Kind, bytes: Arc<[u8]>) -> bool {
        let ok = self.waiting.len() < MAX_WAITING && !bytes.is_empty() && u32::try_from(bytes.len()).is_ok();
        if ok {
            self.waiting.push_back((kind, bytes));
        }
        ok
    }

    /// Everything has arrived. What is sent whole with every change waits for this, so that only the newest is under way.
    pub fn is_idle(&self) -> bool {
        self.waiting.is_empty() && self.channel.is_empty()
    }

    /// Like [`Stream::send`] for what goes to everybody; `false` also means: later, enough is on the way.
    #[must_use]
    pub fn send_news(&mut self, kind: Kind, bytes: Arc<[u8]>) -> bool {
        self.waiting.len() < MAX_NEWS && self.send(kind, bytes)
    }

    /// Takes back what is still waiting or under way of this kind.
    pub fn cancel(&mut self, kind: Kind) {
        if self.at.is_some() && self.waiting.front().is_some_and(|(k, _)| *k == kind) {
            self.waiting.pop_front();
            self.at = None;
            // Finds room: `pump` leaves two places free.
            let _ = self.channel.push(vec![CANCEL]);
        }
        let under_way = usize::from(self.at.is_some());
        let mut i = 0;
        self.waiting.retain(|(k, _)| {
            i += 1;
            i <= under_way || *k != kind
        });
    }

    /// Still something of this kind to send?
    pub fn sends(&self, kind: Kind) -> bool {
        self.waiting.iter().any(|(k, _)| *k == kind)
    }

    /// What is arriving: kind, bytes so far, all bytes.
    pub fn coming(&self) -> Option<(Kind, usize, usize)> {
        self.coming.as_ref().map(|c| (c.kind, c.bytes.len(), c.size))
    }

    fn pump(&mut self) {
        while self.channel.len() < AHEAD {
            let Some((kind, bytes)) = self.waiting.front() else { return };
            let mut w = Writer::new();
            match self.at {
                None => {
                    w.u8(BEGIN).u8(*kind as u8).u32(bytes.len() as u32).bytes(&crypto::sha256(bytes));
                    self.at = Some(0);
                }
                Some(at) => {
                    let end = (at + PART).min(bytes.len());
                    w.u8(MORE).bytes(&bytes[at..end]);
                    self.at = Some(end);
                }
            }
            let done = self.at.is_some_and(|at| at >= bytes.len());
            if !self.channel.push(w.buf) {
                return;
            }
            if done {
                self.waiting.pop_front();
                self.at = None;
            }
        }
    }

    pub fn acked(&mut self, ack: u16) {
        self.channel.acked(ack);
    }

    pub fn due(&self, now_us: u64) -> bool {
        self.channel.due(now_us) || !self.waiting.is_empty() && self.channel.len() < AHEAD
    }

    /// One step into `packet` when it is due, has room and the budget allows it: at most `per_s` steps a second.
    pub fn fill(&mut self, now_us: u64, packet: &mut DataWriter, budget: &mut Bucket, per_s: f64) -> bool {
        self.pump();
        if self.channel.takes_ack() {
            packet.stream_ack(self.channel.ack());
        }
        if !self.channel.waits(now_us) || !budget.take(per_s, (per_s / 10.0).max(1.0), now_us) {
            return false;
        }
        self.channel.fill_one(now_us, |seq, data| packet.stream(seq, data))
    }

    /// A step from the other side. `most(kind)`: the largest thing of this kind accepted right now, 0 = none. `Err`: the
    /// other side breaks the rules.
    pub fn receive(&mut self, seq: u16, data: &[u8], most: impl Fn(Kind) -> usize) -> Wire<Vec<(Kind, Vec<u8>)>> {
        let mut done = Vec::new();
        for step in self.channel.receive(seq, data) {
            let mut r = Reader::new(&step);
            match r.u8()? {
                BEGIN => {
                    let (kind, size, sha256) = (Kind::from_code(r.u8()?)?, r.u32()? as usize, r.array()?);
                    r.end()?;
                    if self.coming.is_some() || size == 0 || size > most(kind) {
                        return Err(WireError::Range);
                    }
                    self.coming = Some(Coming { kind, size, sha256, bytes: Vec::new() });
                }
                MORE => {
                    let part = r.rest();
                    let c = self.coming.as_mut().ok_or(WireError::Kind)?;
                    if part.is_empty() || c.bytes.len() + part.len() > c.size {
                        return Err(WireError::Range);
                    }
                    c.bytes.extend_from_slice(part);
                    if c.bytes.len() == c.size
                        && let Some(c) = self.coming.take()
                    {
                        if crypto::sha256(&c.bytes) != c.sha256 {
                            return Err(WireError::Range);
                        }
                        done.push((c.kind, c.bytes));
                    }
                }
                CANCEL => {
                    r.end()?;
                    self.coming = None;
                }
                _ => return Err(WireError::Kind),
            }
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msg::Data;

    const RATE: f64 = 1000.0;

    /// Everything `a` has to say; on average every `lose`-th step is lost. Not evenly: the waits before a repetition are
    /// multiples of the time between two packets here, and a fixed rhythm would lose the same step for ever.
    fn run(a: &mut Stream, b: &mut Stream, lose: usize, most: usize) -> Wire<Vec<(Kind, Vec<u8>)>> {
        let (mut got, mut budget, mut n) = (Vec::new(), Bucket::full(10.0, 0), 1u32);
        for step in 1..4000u64 {
            let now = step * 5000;
            let mut w = DataWriter::new(0);
            a.fill(now, &mut w, &mut budget, RATE);
            let bytes = w.finish();
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            if (n >> 16) as usize % lose != 0 {
                for (seq, m) in Data::read(&bytes)?.stream {
                    got.extend(b.receive(seq, m, |_| most)?);
                }
            }
            let mut w = DataWriter::new(0);
            b.fill(now, &mut w, &mut budget, RATE);
            let back = w.finish();
            if let Some(ack) = Data::read(&back)?.stream_ack {
                a.acked(ack);
            }
        }
        Ok(got)
    }

    #[test]
    fn a_file_arrives_whole_over_a_bad_line() {
        let file: Arc<[u8]> = (0..123_456u32).map(|i| (i * 7) as u8).collect();
        let (mut a, mut b) = (Stream::default(), Stream::default());
        assert!(a.send(Kind::Track, file.clone()) && a.send(Kind::Reply, Arc::from(&b"{}"[..])) && !a.send(Kind::Reply, Arc::from(&b""[..])));
        let got = run(&mut a, &mut b, 5, file.len()).unwrap();
        assert_eq!(got.iter().map(|(k, b)| (*k, b.len())).collect::<Vec<_>>(), [(Kind::Track, file.len()), (Kind::Reply, 2)]);
        assert_eq!(got[0].1[..], file[..]);
        assert!(!a.sends(Kind::Track) && b.coming().is_none());
    }

    #[test]
    fn what_nobody_asked_for_or_is_too_large_is_refused() {
        let (mut a, mut b) = (Stream::default(), Stream::default());
        assert!(a.send(Kind::Track, vec![1; 5000].into()));
        assert_eq!(run(&mut a, &mut b, 99, 4999), Err(WireError::Range));
        let begin = |size: u32| {
            let mut w = Writer::new();
            w.u8(BEGIN).u8(1).u32(size).bytes(&[0; 32]);
            w.buf
        };
        assert!(Stream::default().receive(0, &begin(0), |_| 100).is_err());
        for (part, why) in [(&[MORE, 1, 2, 3, 4, 5][..], "more than announced"), (&[MORE, 1, 2, 3, 4], "wrong checksum")] {
            let mut b = Stream::default();
            assert_eq!(b.receive(0, &begin(4), |_| 100), Ok(Vec::new()));
            assert!(b.receive(1, part, |_| 100).is_err(), "{why}");
        }
        assert!(Stream::default().receive(0, &[MORE, 1], |_| 100).is_err());
    }

    #[test]
    fn news_leave_room_for_answers() {
        let mut s = Stream::default();
        let one: Arc<[u8]> = Arc::from(&b"x"[..]);
        assert_eq!((0..100).filter(|_| s.send_news(Kind::Reply, one.clone())).count(), MAX_NEWS);
        assert_eq!((0..100).filter(|_| s.send(Kind::Reply, one.clone())).count(), MAX_WAITING - MAX_NEWS);
    }

    #[test]
    fn a_cancelled_file_makes_room_for_the_next() {
        let (mut a, mut b) = (Stream::default(), Stream::default());
        assert!(a.send(Kind::Track, vec![1; 500_000].into()));
        let mut w = DataWriter::new(0);
        a.fill(1, &mut w, &mut Bucket::full(10.0, 0), RATE);
        for (seq, m) in Data::read(&w.finish()).unwrap().stream {
            b.receive(seq, m, |_| 1 << 20).unwrap();
        }
        assert_eq!(b.coming(), Some((Kind::Track, 0, 500_000)));
        a.cancel(Kind::Track);
        assert!(a.send(Kind::Track, vec![2; 10].into()));
        assert_eq!(run(&mut a, &mut b, 7, 1 << 20), Ok(vec![(Kind::Track, vec![2; 10])]));
    }
}
