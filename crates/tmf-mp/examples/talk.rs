//! `talk <address> <seconds> <steps...>`: a player without a car, to try chat and votes against a running server. Steps,
//! two seconds apart: `say:<line>`, `next` (calls a vote), `yes`, `no`, `wait`.

use std::time::{Duration, Instant};
use tmf_mp::admin::Request;
use tmf_mp::client::{ClientConfig, ClientEvent};
use tmf_mp::secure::Identity;
use tmf_mp::talk::{Motion, Switches};
use tmf_mp::udp::ClientHandle;

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let address = args.next().ok_or("talk <address> <seconds> <steps...>")?;
    let seconds = args.next().and_then(|s| s.parse().ok()).ok_or("seconds missing")?;
    let mut steps = args;
    let me = ClientHandle::connect(&address, ClientConfig { name: "Talker".into(), password: None, me: Identity::new(), server: None, desk: false })?;
    let (end, mut next) = (Instant::now() + Duration::from_secs(seconds), None);
    while Instant::now() < end {
        while let Some(e) = me.poll() {
            match e {
                ClientEvent::Connected(j) => {
                    println!("connected, {:?}", Switches::of(&j.modes));
                    me.request(Request::Listen);
                    next = Some(Instant::now());
                }
                ClientEvent::Reply(r) => println!("{r:?}"),
                ClientEvent::Closed(why) => return Err(format!("closed: {why:?}")),
                _ => {}
            }
        }
        if next.is_some_and(|t| Instant::now() >= t) {
            next = Some(Instant::now() + Duration::from_secs(2));
            match steps.next().as_deref() {
                Some("next") => me.request(Request::Call { what: Motion::Next }),
                Some("yes") => me.request(Request::Ballot { yes: true }),
                Some("no") => me.request(Request::Ballot { yes: false }),
                Some(s) if s.starts_with("say:") => me.request(Request::Chat { text: s[4..].into() }),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}
