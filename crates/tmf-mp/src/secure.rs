//! Who is who, and everything between them encrypted: Noise (`snow`), pattern XX with a pre-shared key in the third
//! message, X25519, ChaCha20-Poly1305, SHA-256. Both sides prove their long-term key, each connection has fresh keys, and
//! what one server learns is of no use at another. Nothing of the cryptography is written here.

use crate::PROTOCOL;
use crate::crypto::Hash;
use crate::wire::{Reader, Writer};
use curve25519_dalek::MontgomeryPoint;
use snow::{Builder, HandshakeState, StatelessTransportState};
use zeroize::Zeroizing;

const PATTERN: &str = "Noise_XXpsk3_25519_ChaChaPoly_SHA256";
/// First message: a public key and the authentication tag of its empty payload. With a pre-shared key Noise mixes every
/// public key into the cipher key (section 9.2), so even the first payload is sealed.
pub const OPEN_BYTES: usize = 32 + 16;
/// Counter and authentication tag of a sealed packet.
pub const SEAL_BYTES: usize = 8 + 16;
/// The longest handshake message and the longest payload inside.
const MAX_HANDSHAKE: usize = 1024;

/// Public key: the player's or server's identity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub [u8; 32]);

/// Without 0, 1, l and o, which look like others.
pub(crate) const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

impl Id {
    /// 52 letters and digits.
    pub fn text(&self) -> String {
        let bit = |i: usize| self.0.get(i / 8).map_or(0, |b| b >> (7 - i % 8) & 1);
        (0..52).map(|c| LETTERS[(0..5).fold(0, |n, b| n << 1 | usize::from(bit(c * 5 + b)))] as char).collect()
    }

    pub fn parse(text: &str) -> Option<Id> {
        let text = text.trim();
        if text.len() != 52 {
            return None;
        }
        let mut id = [0u8; 32];
        for (c, letter) in text.bytes().enumerate() {
            let n = LETTERS.iter().position(|l| *l == letter.to_ascii_lowercase())?;
            for b in 0..5 {
                let (i, on) = (c * 5 + b, n >> (4 - b) & 1 == 1);
                match id.get_mut(i / 8) {
                    Some(byte) if on => *byte |= 1 << (7 - i % 8),
                    None if on => return None,
                    _ => {}
                }
            }
        }
        Some(Id(id))
    }

    /// For people to compare; two keys can share it, so nothing is decided by it.
    pub fn short(&self) -> String {
        let t = self.text();
        format!("{}-{}", &t[..4], &t[4..8])
    }
}

/// A key pair. The secret half is never shown, logged or sent.
#[derive(Clone)]
pub struct Identity {
    secret: Zeroizing<[u8; 32]>,
    id: Id,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Identity({})", self.id.short())
    }
}

impl Identity {
    pub fn new() -> Identity {
        Identity::from_secret(Zeroizing::new(crate::crypto::random()))
    }

    pub fn from_secret(secret: Zeroizing<[u8; 32]>) -> Identity {
        let id = Id(MontgomeryPoint::mul_base_clamped(*secret).to_bytes());
        Identity { secret, id }
    }

    pub fn id(&self) -> Id {
        self.id
    }

    /// To store it, nothing else.
    pub fn secret(&self) -> &[u8; 32] {
        &self.secret
    }
}

impl Default for Identity {
    fn default() -> Self {
        Identity::new()
    }
}

/// Binds the handshake to this protocol version and to the address check before it.
fn prologue(nonce: u64, stamp: u64) -> Vec<u8> {
    let mut w = Writer::new();
    w.bytes(b"OpenTMF").u16(PROTOCOL).u64(nonce).u64(stamp);
    w.buf
}

fn builder<'a>(me: &'a Identity, psk: &'a Hash, prologue: &'a [u8]) -> Option<Builder<'a>> {
    Builder::new(PATTERN.parse().ok()?).local_private_key(&me.secret[..]).ok()?.psk(3, psk).ok()?.prologue(prologue).ok()
}

fn remote(h: &HandshakeState) -> Option<Id> {
    Some(Id(h.get_remote_static()?.try_into().ok()?))
}

fn write(h: &mut HandshakeState, payload: &[u8]) -> Option<Vec<u8>> {
    let mut buf = vec![0; MAX_HANDSHAKE];
    let n = h.write_message(payload, &mut buf).ok()?;
    buf.truncate(n);
    Some(buf)
}

fn read(h: &mut HandshakeState, message: &[u8]) -> Option<Vec<u8>> {
    let mut buf = vec![0; MAX_HANDSHAKE];
    let n = h.read_message(message, &mut buf).ok()?;
    buf.truncate(n);
    Some(buf)
}

/// The player's side of the handshake. `None` anywhere: the other side does not fit.
pub struct Caller(HandshakeState);

impl Caller {
    pub fn open(me: &Identity, psk: &Hash, nonce: u64, stamp: u64) -> Option<(Caller, Vec<u8>)> {
        let mut h = builder(me, psk, &prologue(nonce, stamp))?.build_initiator().ok()?;
        let first = write(&mut h, &[])?;
        Some((Caller(h), first))
    }

    /// The server's answer; from here on its key is proven. Nothing about the player has been sent yet.
    pub fn answered(&mut self, message: &[u8]) -> Option<Id> {
        read(&mut self.0, message)?;
        remote(&self.0)
    }

    /// Sends the own key and `payload`, both only readable for that server.
    pub fn finish(mut self, payload: &[u8]) -> Option<(Vec<u8>, Session)> {
        let last = write(&mut self.0, payload)?;
        Some((last, Session::new(self.0)?))
    }
}

/// The server's side.
pub struct Callee(HandshakeState);

impl Callee {
    pub fn answer(me: &Identity, psk: &Hash, nonce: u64, stamp: u64, first: &[u8]) -> Option<(Callee, Vec<u8>)> {
        let mut h = builder(me, psk, &prologue(nonce, stamp))?.build_responder().ok()?;
        read(&mut h, first)?;
        let second = write(&mut h, &[])?;
        Some((Callee(h), second))
    }

    /// `None`: a wrong pre-shared key (password) or a forged message; the two cannot be told apart.
    pub fn finish(mut self, last: &[u8]) -> Option<(Id, Vec<u8>, Session)> {
        let payload = read(&mut self.0, last)?;
        Some((remote(&self.0)?, payload, Session::new(self.0)?))
    }
}

const WINDOW: u64 = 1024;

/// Packets seen, by their counter (as in RFC 6479): each is taken once, in any order within the window.
#[derive(Debug, Default)]
struct Seen {
    /// One above the highest.
    next: u64,
    bits: [u64; (WINDOW / 64) as usize],
}

impl Seen {
    fn is_new(&self, n: u64) -> bool {
        n >= self.next || self.next - n <= WINDOW && self.bits[(n % WINDOW / 64) as usize] >> (n % 64) & 1 == 0
    }

    fn mark(&mut self, n: u64) {
        if n >= self.next {
            if n - self.next >= WINDOW {
                self.bits = [0; (WINDOW / 64) as usize];
            } else {
                (self.next..n).for_each(|k| self.bits[(k % WINDOW / 64) as usize] &= !(1 << (k % 64)));
            }
            self.next = n + 1;
        }
        self.bits[(n % WINDOW / 64) as usize] |= 1 << (n % 64);
    }
}

/// An encrypted connection. Packets may get lost or change places, but none counts twice.
pub struct Session {
    t: StatelessTransportState,
    sent: u64,
    seen: Seen,
}

impl Session {
    fn new(h: HandshakeState) -> Option<Session> {
        Some(Session { t: h.into_stateless_transport_mode().ok()?, sent: 0, seen: Seen::default() })
    }

    /// Counter and ciphertext, [`SEAL_BYTES`] longer than `body`.
    pub fn seal(&mut self, body: &[u8]) -> Vec<u8> {
        let mut out = vec![0; body.len() + SEAL_BYTES];
        let n = self.sent;
        self.sent += 1;
        out[..8].copy_from_slice(&n.to_le_bytes());
        // Fails for bodies above 64 KiB only; packets are far below.
        let len = self.t.write_message(n, body, &mut out[8..]).unwrap_or(0);
        out.truncate(8 + len);
        out
    }

    /// `None`: not from the other side, damaged, or seen before.
    pub fn open(&mut self, sealed: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(sealed);
        let n = r.u64().ok()?;
        let text = r.rest();
        if text.len() < SEAL_BYTES - 8 || n == u64::MAX || !self.seen.is_new(n) {
            return None;
        }
        let mut body = vec![0; text.len()];
        let len = self.t.read_message(n, text, &mut body).ok()?;
        // Only what is genuine moves the window.
        self.seen.mark(n);
        body.truncate(len);
        Some(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(caller_psk: &Hash, callee_psk: &Hash) -> Option<(Id, Id, Vec<u8>, Session, Session)> {
        let (player, server) = (Identity::new(), Identity::new());
        let (mut a, first) = Caller::open(&player, caller_psk, 5, 6)?;
        assert_eq!(first.len(), OPEN_BYTES);
        let (b, second) = Callee::answer(&server, callee_psk, 5, 6, &first)?;
        assert_eq!(a.answered(&second)?, server.id());
        let (last, here) = a.finish(b"hello")?;
        let (id, payload, there) = b.finish(&last)?;
        Some((id, player.id(), payload, here, there))
    }

    #[test]
    fn both_sides_prove_who_they_are() {
        let (seen, is, payload, mut a, mut b) = pair(&[1; 32], &[1; 32]).unwrap();
        assert_eq!((seen, payload.as_slice()), (is, &b"hello"[..]));
        let one = a.seal(b"one");
        assert!(!one.windows(3).any(|w| w == b"one"));
        assert_eq!(b.open(&one).as_deref(), Some(&b"one"[..]));
        assert_eq!(b.open(&one), None, "a repeated packet counts once");
        assert_eq!(a.open(&b.seal(b"back")).as_deref(), Some(&b"back"[..]));
        assert!(pair(&[1; 32], &[2; 32]).is_none(), "another password");
    }

    #[test]
    fn a_message_of_one_connection_is_worthless_in_another() {
        let (.., mut a, _) = pair(&[0; 32], &[0; 32]).unwrap();
        let (.., mut other) = pair(&[0; 32], &[0; 32]).unwrap();
        assert_eq!(other.open(&a.seal(b"x")), None);
        // The last message of a login does not open a second one.
        let (player, server) = (Identity::new(), Identity::new());
        let (mut a, first) = Caller::open(&player, &[0; 32], 1, 1).unwrap();
        let (_, second) = Callee::answer(&server, &[0; 32], 1, 1, &first).unwrap();
        a.answered(&second).unwrap();
        let (last, _) = a.finish(b"").unwrap();
        let (again, _) = Callee::answer(&server, &[0; 32], 1, 1, &first).unwrap();
        assert!(again.finish(&last).is_none());
    }

    #[test]
    fn lost_late_and_damaged_packets() {
        let (.., mut a, mut b) = pair(&[0; 32], &[0; 32]).unwrap();
        let all: Vec<Vec<u8>> = (0..3000u32).map(|n| a.seal(&n.to_le_bytes())).collect();
        assert!(b.open(&all[2000]).is_some() && b.open(&all[1500]).is_some() && b.open(&all[1999]).is_some());
        assert!(b.open(&all[1500]).is_none() && b.open(&all[2000]).is_none());
        assert!(b.open(&all[900]).is_none(), "behind the window");
        let mut bad = all[2999].clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(b.open(&bad).is_none());
        assert!(b.open(&all[2001]).is_some(), "a damaged packet does not move the window");
        assert!((0..SEAL_BYTES).all(|n| b.open(&all[2002][..n]).is_none()));
    }

    #[test]
    fn ids_survive_as_text() {
        for id in [Identity::new().id(), Id([0; 32]), Id([0xff; 32])] {
            assert_eq!(Id::parse(&id.text().to_uppercase()), Some(id));
        }
        let t = Id([0xff; 32]).text();
        assert_eq!((t.len(), Id::parse(&t[1..]), Id::parse(&"9".repeat(52))), (52, None, None));
        assert!(!format!("{:?}", Identity::new()).contains("secret"));
    }
}
