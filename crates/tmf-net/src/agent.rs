//! The one place where OpenTMF makes an HTTP client.

use ureq::config::Config;
use ureq::tls::TlsProvider;

/// Use this instead of `config.into()`: on Windows the connections wait differently ([`crate::connect`]), everything
/// else is the same. Proxies of the environment count as before.
pub fn agent(config: Config) -> ureq::Agent {
    // The chain below knows no other, and without one https would go out as plain text.
    assert!(config.tls_config().provider() == TlsProvider::NativeTls, "the TLS of the system");
    #[cfg(windows)]
    {
        use ureq::unversioned::resolver::DefaultResolver;
        use ureq::unversioned::transport::{ConnectProxyConnector, Connector, NativeTlsConnector};
        let chain = ().chain(ConnectProxyConnector::default()).chain(crate::connect::PolledConnector).chain(NativeTlsConnector::default());
        ureq::Agent::with_parts(config, chain, DefaultResolver::default())
    }
    #[cfg(not(windows))]
    config.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use ureq::tls::TlsConfig;

    fn client(per_read: Option<Duration>, global: Duration) -> ureq::Agent {
        let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).build();
        agent(ureq::Agent::config_builder().tls_config(tls).proxy(None).timeout_per_read(per_read).timeout_global(Some(global)).build())
    }

    const LONG: Duration = Duration::from_secs(60);

    /// A server on this computer that does `serve` with every connection, and how many there have been.
    fn server(serve: impl Fn(TcpStream) + Send + Sync + 'static) -> (String, Arc<AtomicUsize>) {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let (url, n, serve) = (format!("http://{}/", l.local_addr().unwrap()), Arc::new(AtomicUsize::new(0)), Arc::new(serve));
        let counted = n.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                counted.fetch_add(1, SeqCst);
                let serve = serve.clone();
                std::thread::spawn(move || serve(c));
            }
        });
        (url, n)
    }

    /// The head of a request, and the body it announces.
    fn request(c: &mut TcpStream) -> Option<(String, Vec<u8>)> {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut b = [0];
            if c.read(&mut b).ok()? == 0 {
                return None;
            }
            head.push(b[0]);
        }
        let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
        let len = head.lines().find_map(|l| l.strip_prefix("content-length: ")).map_or(0, |n| n.parse().unwrap());
        let mut body = vec![0; len];
        c.read_exact(&mut body).ok()?;
        Some((head, body))
    }

    fn timed_out(e: ureq::Error) -> bool {
        matches!(e, ureq::Error::Timeout(_))
    }

    #[test]
    fn requests_share_a_connection_and_carry_large_bodies() {
        let (url, connections) = server(|mut c| {
            while let Some((_, body)) = request(&mut c) {
                // Slower than the other side at first.
                std::thread::sleep(Duration::from_millis(50));
                let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes()).and_then(|()| c.write_all(&body));
            }
        });
        let a = client(None, LONG);
        for size in [0usize, 5, 6_000_000] {
            let sent: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let got = a.post(&url).send(&sent[..]).unwrap().body_mut().with_config().limit(10_000_000).read_to_vec().unwrap();
            assert!(got == sent, "{} of {size}", got.len());
        }
        assert_eq!(connections.load(SeqCst), 1);
    }

    #[test]
    fn nobody_waits_longer_than_allowed() {
        let (slow, _) = server(|mut c| {
            request(&mut c);
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n");
            // A byte now and then is not enough.
            while c.write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(40));
            }
        });
        let start = Instant::now();
        let mut r = client(None, Duration::from_millis(400)).get(slow).call().unwrap();
        assert!(timed_out(r.body_mut().read_to_vec().unwrap_err()));
        assert!((300..10_000).contains(&start.elapsed().as_millis()), "{:?}", start.elapsed());

        let (silent, _) = server(|mut c| _ = c.read_to_end(&mut Vec::new()));
        let start = Instant::now();
        assert!(timed_out(client(Some(Duration::from_millis(80)), LONG).get(silent).call().unwrap_err()));
        assert!((60..10_000).contains(&start.elapsed().as_millis()), "{:?}", start.elapsed());
    }

    #[test]
    fn a_reader_goes_on_after_a_read_that_took_too_long() {
        let (url, _) = server(|mut c| {
            request(&mut c);
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n");
            for i in 0..20u8 {
                std::thread::sleep(Duration::from_millis(60));
                let _ = c.write_all(&[i]);
            }
        });
        let client = client(Some(Duration::from_millis(20)), LONG);
        // The head may take longer than 20 ms.
        let mut body = (0..100).find_map(|_| client.get(&url).call().ok()).unwrap().into_body().into_reader();
        let (mut got, mut late) = (Vec::new(), 0);
        while got.len() < 20 {
            let mut b = [0; 50];
            match body.read(&mut b) {
                Ok(n) => got.extend_from_slice(&b[..n]),
                Err(e) => {
                    assert!(e.to_string().contains("timeout"), "{e}");
                    late += 1;
                }
            }
        }
        assert_eq!(got, (0..20).collect::<Vec<u8>>());
        assert!(late > 5, "{late}");
    }

    #[test]
    fn a_connection_that_breaks_off_is_an_error() {
        let (url, _) = server(|mut c| {
            request(&mut c);
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nabc");
        });
        assert!(client(None, LONG).get(url).call().unwrap().body_mut().read_to_vec().is_err());
        let nobody = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap();
        let start = Instant::now();
        let e = client(None, LONG).get(format!("http://{nobody}/")).call().unwrap_err();
        assert!(matches!(&e, ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::ConnectionRefused), "{e:?}");
        assert!(start.elapsed() < Duration::from_secs(20));
    }

    /// Something that is no TLS server must not get to see the request.
    #[test]
    fn https_never_goes_out_as_plain_text() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let (url, _) = server(move |mut c| {
            let mut b = [0; 4096];
            let n = c.read(&mut b).unwrap_or(0);
            log.lock().unwrap().extend_from_slice(&b[..n]);
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        });
        assert!(client(None, LONG).get(url.replace("http:", "https:")).header("x-word", "secret").call().is_err());
        let seen = seen.lock().unwrap();
        assert!(seen.first() == Some(&0x16) && !seen.windows(6).any(|w| w == b"secret"), "the first record of a handshake");
    }

    #[test]
    #[should_panic(expected = "the TLS of the system")]
    fn another_tls_is_refused() {
        agent(ureq::Agent::config_builder().build());
    }
}
