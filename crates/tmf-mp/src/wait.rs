//! Sockets whose reads end after a while: [`Patient`] for UDP, [`Timed`] for TCP.
//!
//! On Windows not by a read timeout: a receive whose time is up just when a packet comes can return error 997 ("still
//! pending"), and Windows writes its result a little later to where the stack of that call was. That ends the program
//! with an access violation somewhere else, about once in 100,000 waits on some computers. There the wait is one of its
//! own, and no receive ever waits. Nor does a send there: `WouldBlock` means that the packet is lost, no more.

use std::borrow::Borrow;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows_sys::Win32::Networking::WinSock::{POLLRDNORM, POLLWRNORM};

/// Until there is something of `events`, an error included; `Err` when there is nothing for so long.
#[cfg(windows)]
fn ready(socket: &impl std::os::windows::io::AsRawSocket, events: i16, wait: Duration) -> std::io::Result<()> {
    use windows_sys::Win32::Networking::WinSock::{WSAPOLLFD, WSAPoll};
    let ms = wait.as_millis().clamp(1, i32::MAX as u128) as i32;
    let mut fd = WSAPOLLFD { fd: socket.as_raw_socket() as _, events, revents: 0 };
    // SAFETY: one entry, for a socket that lives as long as the call.
    match unsafe { WSAPoll(&mut fd, 1, ms) } {
        0 => Err(std::io::ErrorKind::TimedOut.into()),
        1.. => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

pub struct Patient<S = UdpSocket> {
    socket: S,
    #[cfg(windows)]
    wait: Duration,
}

impl<S: Borrow<UdpSocket>> Patient<S> {
    /// `wait` 0: only what is there already.
    pub fn new(socket: S, wait: Duration) -> std::io::Result<Patient<S>> {
        let s = socket.borrow();
        if cfg!(windows) || wait.is_zero() {
            s.set_nonblocking(true)?;
        } else {
            s.set_read_timeout(Some(wait))?;
        }
        Ok(Patient {
            socket,
            #[cfg(windows)]
            wait,
        })
    }

    /// Another wait from now on, longer than 0.
    pub fn set_wait(&mut self, wait: Duration) -> std::io::Result<()> {
        #[cfg(windows)]
        {
            self.wait = wait;
            Ok(())
        }
        #[cfg(not(windows))]
        self.socket.borrow().set_read_timeout(Some(wait))
    }

    pub fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, SocketAddr)> {
        self.wait()?;
        self.socket.borrow().recv_from(buf)
    }

    pub fn recv(&self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.wait()?;
        self.socket.borrow().recv(buf)
    }

    #[cfg(not(windows))]
    fn wait(&self) -> std::io::Result<()> {
        Ok(())
    }

    #[cfg(windows)]
    fn wait(&self) -> std::io::Result<()> {
        let s: &UdpSocket = self.socket.borrow();
        if self.wait.is_zero() { Ok(()) } else { ready(s, POLLRDNORM, self.wait) }
    }
}

impl<S: Borrow<UdpSocket>> std::ops::Deref for Patient<S> {
    type Target = UdpSocket;

    fn deref(&self) -> &UdpSocket {
        self.socket.borrow()
    }
}

/// A connection whose reads and writes all end at a set time, however slowly the other side sends.
pub struct Timed {
    tcp: TcpStream,
    until: Instant,
    /// The longest wait for a single byte.
    idle: Duration,
}

impl Timed {
    pub fn new(tcp: TcpStream, until: Instant, idle: Duration) -> std::io::Result<Timed> {
        tcp.set_nonblocking(cfg!(windows))?;
        Ok(Timed { tcp, until, idle })
    }

    pub fn set_until(&mut self, until: Instant) {
        self.until = until;
    }

    fn left(&self) -> std::io::Result<Duration> {
        let left = self.until.saturating_duration_since(Instant::now()).min(self.idle);
        if left.is_zero() { Err(std::io::ErrorKind::TimedOut.into()) } else { Ok(left) }
    }

    /// Does `work`, and again whenever the socket is ready for `events` after it was not.
    #[cfg(windows)]
    fn patiently(&mut self, events: i16, mut work: impl FnMut(&mut TcpStream) -> std::io::Result<usize>) -> std::io::Result<usize> {
        loop {
            let left = self.left()?;
            match work(&mut self.tcp) {
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => ready(&self.tcp, events, left)?,
                done => return done,
            }
        }
    }
}

#[cfg(windows)]
impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.patiently(POLLRDNORM, |s| s.read(buf))
    }
}

#[cfg(windows)]
impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.patiently(POLLWRNORM, |s| s.write(buf))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.tcp.flush()
    }
}

#[cfg(not(windows))]
impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.tcp.set_read_timeout(Some(self.left()?))?;
        self.tcp.read(buf)
    }
}

#[cfg(not(windows))]
impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.tcp.set_write_timeout(Some(self.left()?))?;
        self.tcp.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.tcp.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::udp::harmless;
    use std::net::Ipv4Addr;

    fn socket() -> UdpSocket {
        UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap()
    }

    #[test]
    fn a_receive_waits_and_gives_up() {
        let (mut a, b) = (Patient::new(socket(), Duration::from_secs(20)).unwrap(), socket());
        a.set_wait(Duration::from_millis(60)).unwrap();
        let mut buf = [0; 100];
        let start = Instant::now();
        assert!(harmless(&a.recv_from(&mut buf).unwrap_err()));
        assert!((40..5000).contains(&start.elapsed().as_millis()), "{:?}", start.elapsed());

        b.send_to(b"hello", a.local_addr().unwrap()).unwrap();
        assert_eq!(a.recv_from(&mut buf).unwrap(), (5, b.local_addr().unwrap()));
        assert_eq!(&buf[..5], b"hello");

        // One that comes while it is waited for ends the wait.
        let long = Patient::new(socket(), Duration::from_secs(20)).unwrap();
        let to = long.local_addr().unwrap();
        let start = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                b.send_to(b"late", to).unwrap();
            });
            assert_eq!(long.recv(&mut buf).unwrap(), 4);
        });
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn without_a_wait_only_what_is_there() {
        let s = socket();
        let a = Patient::new(&s, Duration::ZERO).unwrap();
        let start = Instant::now();
        assert!(harmless(&a.recv_from(&mut [0; 9]).unwrap_err()));
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn nobody_there_is_no_reason_to_spin() {
        let gone = socket().local_addr().unwrap();
        let s = socket();
        s.connect(gone).unwrap();
        let a = Patient::new(s, Duration::from_millis(30)).unwrap();
        let _ = a.send(b"x");
        let start = Instant::now();
        // At most the first says that nobody is there.
        (0..5).for_each(|_| assert!(harmless(&a.recv(&mut [0; 9]).unwrap_err())));
        assert!(start.elapsed() > Duration::from_millis(80), "{:?}", start.elapsed());
    }

    fn pair() -> (TcpStream, TcpStream) {
        let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let a = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        (a, l.accept().unwrap().0)
    }

    #[test]
    fn a_connection_ends_in_time_and_carries_everything_before() {
        let (a, b) = pair();
        let end = Instant::now() + Duration::from_secs(60);
        let (mut a, mut b) = (Timed::new(a, end, Duration::from_secs(20)).unwrap(), Timed::new(b, end, Duration::from_secs(20)).unwrap());
        // More than the system keeps for a reader who takes their time.
        let all: Vec<u8> = (0..8_000_000u32).map(|i| (i % 251) as u8).collect();
        std::thread::scope(|s| {
            let all = &all;
            s.spawn(move || {
                a.write_all(all).unwrap();
                a.flush().unwrap();
            });
            std::thread::sleep(Duration::from_millis(200));
            let mut got = Vec::new();
            b.read_to_end(&mut got).unwrap();
            assert!(got == *all, "{} of {}", got.len(), all.len());
        });
    }

    #[test]
    fn nobody_holds_a_connection_up() {
        let (a, b) = pair();
        // Too long for one byte.
        let mut b = Timed::new(b, Instant::now() + Duration::from_secs(60), Duration::from_millis(50)).unwrap();
        let start = Instant::now();
        assert!(harmless(&b.read(&mut [0; 9]).unwrap_err()));
        assert!((30..5000).contains(&start.elapsed().as_millis()));
        // Byte by byte, but too long altogether; `a` says nothing at first and reads nothing.
        b = Timed::new(b.tcp, Instant::now() + Duration::from_millis(300), Duration::from_secs(20)).unwrap();
        std::thread::scope(|s| {
            s.spawn(|| (0..20).for_each(|_| (std::thread::sleep(Duration::from_millis(50)), drop((&a).write(b"x"))).1));
            assert!(harmless(&b.read_to_end(&mut Vec::new()).unwrap_err()));
        });
        b.set_until(Instant::now() + Duration::from_millis(300));
        // In pieces: Windows takes one of any size as long as there is room for a bit of it.
        let e = (0..100_000).find_map(|_| b.write(&[0; 60_000]).err());
        assert!(harmless(&e.unwrap()));
        assert!(start.elapsed() < Duration::from_secs(15), "{:?}", start.elapsed());
    }

    /// The case at the top. Takes minutes to say something, and on many computers it never happens.
    #[test]
    #[ignore = "8 minutes, on Windows"]
    fn no_receive_is_left_pending() {
        let end = Instant::now() + Duration::from_secs(480);
        std::thread::scope(|scope| {
            for i in 0..48u64 {
                let (a, b) = (socket(), socket());
                let to = a.local_addr().unwrap();
                scope.spawn(move || {
                    let a = Patient::new(a, Duration::from_millis(4)).unwrap();
                    while Instant::now() < end {
                        if let Err(e) = a.recv(&mut [0; 200]) {
                            assert!(harmless(&e), "{e:?}");
                        }
                    }
                });
                scope.spawn(move || {
                    for n in 0u64.. {
                        std::thread::sleep(Duration::from_micros(2000 + (n * 7919 + i * 104_729) % 30_000));
                        let _ = b.send_to(&[7; 90], to);
                        if Instant::now() > end {
                            break;
                        }
                    }
                });
            }
        });
    }
}
