//! TCP connections of ureq on Windows without `SO_RCVTIMEO`.
//!
//! A receive whose time is up just when data comes can return error 997 ("still pending"), and Windows writes its result
//! a little later to where the stack of that call was; the program then ends with an access violation somewhere else (the
//! same as in tmf-mp's `wait.rs`). ureq's own connector sets such a time limit for every read. Here the wait is one of its
//! own, and neither a read nor a write ever waits. Everything above it, TLS and its checks included, stays ureq's.
//!
//! After `TcpConnector` and `TcpTransport` of ureq 3.6.0 (MIT or Apache-2.0). `ureq::unversioned` may change with every
//! minor version, therefore the version in Cargo.toml.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use ureq::unversioned::transport::{Buffers, ConnectionDetails, Connector, Either, LazyBuffers, NextTimeout, ShutdownHandle, Transport};
use ureq::{Error, Timeout};
use windows_sys::Win32::Networking::WinSock::{POLLRDNORM, POLLWRNORM, WSAEACCES, WSAPOLLFD, WSAPoll};

#[derive(Debug, Default)]
pub struct PolledConnector;

impl<In: Transport> Connector<In> for PolledConnector {
    type Out = Either<In, Polled>;

    fn connect(&self, details: &ConnectionDetails, chained: Option<In>) -> Result<Option<Self::Out>, Error> {
        if chained.is_some() {
            // Of a proxy.
            return Ok(chained.map(Either::A));
        }
        let stream = open(&details.addrs, details.timeout)?;
        if details.config.no_delay() {
            stream.set_nodelay(true)?;
        }
        stream.set_nonblocking(true)?;
        let stream = Arc::new(Socket(stream));
        (details.register_shutdown)(Arc::downgrade(&stream) as Weak<dyn ShutdownHandle>)?;
        let buffers = LazyBuffers::new(details.config.input_buffer_size(), details.config.output_buffer_size());
        Ok(Some(Either::B(Polled { stream, buffers })))
    }
}

/// The first address that answers. Each gets half as much of the time as the one before it.
fn open(addrs: &[SocketAddr], timeout: NextTimeout) -> Result<TcpStream, Error> {
    const LEAST: Duration = Duration::from_millis(10);
    let limit = timeout.not_zero().map(|t| *t);
    let start = Instant::now();
    let left = || match limit.map(|l| l.saturating_sub(start.elapsed())) {
        Some(Duration::ZERO) => Err(Error::Timeout(timeout.reason)),
        left => Ok(left),
    };
    let total = 2.0 * (1.0 - 0.5_f64.powi(addrs.len() as i32));
    let mut weight = 1.0;
    let mut last = None;
    for addr in addrs {
        // This one waits with `select`, not with a time limit of the socket.
        let tried = match (limit, left()?) {
            (Some(all), Some(left)) => TcpStream::connect_timeout(addr, all.mul_f64(weight / total).max(LEAST).min(left)),
            _ => TcpStream::connect(addr),
        };
        match tried {
            Ok(s) => {
                left()?;
                return Ok(s);
            }
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                last = Some(Error::Timeout(Timeout::Connect));
                weight /= 2.0;
            }
            Err(e) if concerns_only_this_address(&e) => last = Some(Error::Io(e)),
            Err(e) => return Err(e.into()),
        }
        left()?;
    }
    Err(last.unwrap_or_else(|| Error::Io(ErrorKind::ConnectionRefused.into())))
}

/// It said no, or there is no way to it (an IPv6 address without IPv6, a VPN or firewall in between).
fn concerns_only_this_address(e: &io::Error) -> bool {
    e.raw_os_error() == Some(WSAEACCES)
        || matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable | ErrorKind::NetworkDown | ErrorKind::AddrNotAvailable)
}

struct Socket(TcpStream);

impl ShutdownHandle for Socket {
    fn shutdown(&self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

/// Does `work`, and again whenever the socket is ready for `events` after it was not. `limit` `None`: as long as it takes.
fn patiently<T>(s: &TcpStream, events: i16, limit: Option<Duration>, mut work: impl FnMut(&mut &TcpStream) -> io::Result<T>) -> io::Result<T> {
    let end = limit.map(|l| Instant::now() + l);
    loop {
        match work(&mut &*s) {
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                let ms = match end.map(|e| e.saturating_duration_since(Instant::now())) {
                    None => -1,
                    Some(Duration::ZERO) => return Err(ErrorKind::TimedOut.into()),
                    // Rounded up, or the last part of a millisecond would be spent without a pause.
                    Some(left) => left.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32,
                };
                let mut fd = WSAPOLLFD { fd: s.as_raw_socket() as _, events, revents: 0 };
                // SAFETY: one entry, for a socket that lives as long as the call.
                if unsafe { WSAPoll(&mut fd, 1, ms) } < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            done => return done,
        }
    }
}

pub struct Polled {
    stream: Arc<Socket>,
    buffers: LazyBuffers,
}

/// What is left of a time limit, and its error when nothing is.
fn limit(t: NextTimeout) -> Result<Option<Duration>, Error> {
    if t.after.is_zero() { Err(Error::Timeout(t.reason)) } else { Ok(t.not_zero().map(|d| *d)) }
}

fn told(e: io::Error, t: NextTimeout) -> Error {
    if e.kind() == ErrorKind::TimedOut { Error::Timeout(t.reason) } else { e.into() }
}

impl Transport for Polled {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        let timeout = timeout.for_write();
        let limit = limit(timeout)?;
        let mut rest = &self.buffers.output()[..amount];
        while !rest.is_empty() {
            let n = patiently(&self.stream.0, POLLWRNORM, limit, |s| s.write(rest)).map_err(|e| told(e, timeout))?;
            if n == 0 {
                return Err(io::Error::from(ErrorKind::WriteZero).into());
            }
            rest = &rest[n..];
        }
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let timeout = timeout.for_read();
        let limit = limit(timeout)?;
        let input = self.buffers.input_append_buf();
        let n = patiently(&self.stream.0, POLLRDNORM, limit, |s| s.read(input)).map_err(|e| told(e, timeout))?;
        self.buffers.input_appended(n);
        Ok(n > 0)
    }

    /// Before it is used for another request: open, and nothing there nobody asked for.
    fn is_open(&mut self) -> bool {
        matches!((&self.stream.0).read(&mut [0]), Err(e) if e.kind() == ErrorKind::WouldBlock)
    }
}

impl std::fmt::Debug for Polled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Polled").field("addr", &self.stream.0.peer_addr().ok()).finish()
    }
}
