//! Ordered, repeated delivery of small messages on top of data packets.

use crate::msg::DataWriter;
use std::collections::{BTreeMap, VecDeque};

/// Messages under way at once, and the most kept out of order.
const WINDOW: u16 = 64;
const RESEND_US: u64 = 200_000;
const MAX_RESEND_US: u64 = 1_000_000;

#[derive(Debug)]
struct Pending {
    seq: u16,
    data: Vec<u8>,
    sent_us: Option<u64>,
    tries: u32,
}

impl Pending {
    fn due(&self, now_us: u64) -> bool {
        let wait = (RESEND_US << self.tries.saturating_sub(1).min(3)).min(MAX_RESEND_US);
        self.sent_us.is_none_or(|t| now_us.saturating_sub(t) >= wait)
    }
}

#[derive(Debug)]
pub struct Channel {
    next_seq: u16,
    out: VecDeque<Pending>,
    limit: usize,
    expected: u16,
    early: BTreeMap<u16, Vec<u8>>,
    /// Something arrived that the other side does not know of yet.
    ack_due: bool,
}

impl Channel {
    /// At most `limit` unacknowledged messages.
    pub fn new(limit: usize) -> Channel {
        Channel { next_seq: 0, out: VecDeque::new(), limit, expected: 0, early: BTreeMap::new(), ack_due: false }
    }

    /// `false`: the other side has not acknowledged for too long, the queue is full.
    #[must_use]
    pub fn push(&mut self, data: Vec<u8>) -> bool {
        if self.out.len() >= self.limit {
            return false;
        }
        self.out.push_back(Pending { seq: self.next_seq, data, sent_us: None, tries: 0 });
        self.next_seq = self.next_seq.wrapping_add(1);
        true
    }

    pub fn acked(&mut self, ack: u16) {
        while let Some(p) = self.out.front() {
            let ahead = ack.wrapping_sub(p.seq);
            if ahead == 0 || ahead > WINDOW || p.sent_us.is_none() {
                break;
            }
            self.out.pop_front();
        }
    }

    /// The messages that are now complete, in order.
    pub fn receive(&mut self, seq: u16, data: &[u8]) -> Vec<Vec<u8>> {
        self.ack_due = true;
        let ahead = seq.wrapping_sub(self.expected);
        if ahead >= WINDOW {
            return Vec::new();
        }
        if ahead > 0 {
            self.early.entry(seq).or_insert_with(|| data.to_vec());
            return Vec::new();
        }
        let mut ready = vec![data.to_vec()];
        self.expected = self.expected.wrapping_add(1);
        while let Some(d) = self.early.remove(&self.expected) {
            ready.push(d);
            self.expected = self.expected.wrapping_add(1);
        }
        ready
    }

    pub fn ack(&self) -> u16 {
        self.expected
    }

    /// A packet should go out now, for a message or an acknowledgement.
    pub fn due(&self, now_us: u64) -> bool {
        self.ack_due || self.out.iter().take(usize::from(WINDOW)).any(|p| p.due(now_us))
    }

    pub fn len(&self) -> usize {
        self.out.len()
    }

    pub fn is_empty(&self) -> bool {
        self.out.is_empty()
    }

    /// A message, not only an acknowledgement, is due.
    pub fn waits(&self, now_us: u64) -> bool {
        self.out.iter().take(usize::from(WINDOW)).any(|p| p.due(now_us))
    }

    /// Whether [`Channel::ack`] is news for the other side; the caller sends it then.
    pub fn takes_ack(&mut self) -> bool {
        std::mem::take(&mut self.ack_due)
    }

    /// The next due message through `put`, which says whether it had room.
    pub fn fill_one(&mut self, now_us: u64, put: impl FnOnce(u16, &[u8]) -> bool) -> bool {
        let Some(p) = self.out.iter_mut().take(usize::from(WINDOW)).find(|p| p.due(now_us)) else { return false };
        let ok = put(p.seq, &p.data);
        if ok {
            p.sent_us = Some(now_us);
            p.tries += 1;
        }
        ok
    }

    /// Puts due messages into `packet` as far as they fit; the packet must carry [`Channel::ack`].
    pub fn fill(&mut self, now_us: u64, packet: &mut DataWriter) {
        self.ack_due = false;
        for p in self.out.iter_mut().take(usize::from(WINDOW)).filter(|p| p.due(now_us)) {
            if !packet.message(p.seq, &p.data) {
                break;
            }
            p.sent_us = Some(now_us);
            p.tries += 1;
        }
    }

    #[cfg(test)]
    fn buffered(&self) -> usize {
        self.early.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msg::Data;

    /// Packets of `a` to `b`; `keep(n)` decides about the n-th.
    fn pump(a: &mut Channel, b: &mut Channel, now: u64, got: &mut Vec<Vec<u8>>, mut keep: impl FnMut() -> bool) {
        while a.due(now) {
            let mut w = DataWriter::new(a.ack());
            a.fill(now, &mut w);
            let bytes = w.finish();
            if !keep() {
                continue;
            }
            let d = Data::read(&bytes).unwrap();
            b.acked(d.ack);
            for (seq, m) in d.messages {
                got.extend(b.receive(seq, m));
            }
        }
    }

    #[test]
    fn everything_arrives_once_and_in_order_despite_loss() {
        let (mut a, mut b) = (Channel::new(500), Channel::new(500));
        // Over the wrap of the sequence numbers.
        for c in [&mut a, &mut b] {
            (c.next_seq, c.expected) = (65_500, 65_500);
        }
        let sent: Vec<Vec<u8>> = (0..300u32).map(|i| [&i.to_le_bytes()[..], &[0; 200]].concat()).collect();
        assert!(sent.iter().all(|m| a.push(m.clone())));
        let (mut got, mut nothing) = (Vec::new(), Vec::new());
        let mut n = 0u32;
        let mut keep = || {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            n >> 16 & 3 != 0
        };
        for step in 0..4000 {
            pump(&mut a, &mut b, step * 10_000, &mut got, &mut keep);
            pump(&mut b, &mut a, step * 10_000, &mut nothing, &mut keep);
            assert!(b.buffered() <= usize::from(WINDOW));
            if a.is_empty() {
                break;
            }
        }
        assert!(a.is_empty());
        assert_eq!(got, sent);
    }

    #[test]
    fn a_silent_receiver_fills_the_queue() {
        let mut a = Channel::new(3);
        assert_eq!([(); 4].map(|_| a.push(vec![1])), [true, true, true, false]);
    }

    #[test]
    fn foreign_sequence_numbers_are_ignored() {
        let mut b = Channel::new(3);
        assert!(b.receive(200, &[1]).is_empty() && b.receive(65_535, &[1]).is_empty());
        assert_eq!(b.buffered(), 0);
        assert!(b.push(vec![1]));
        b.acked(1);
        assert!(!b.is_empty(), "acknowledged before it was sent");
    }
}
