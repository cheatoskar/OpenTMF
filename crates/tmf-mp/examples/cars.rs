//! `cars <address> <count> <seconds> <x> <y> <z>`: cars that drive in circles around a place, to look at a full match against
//! a running server. They do not load the track.

use std::f32::consts::TAU;
use std::time::{Duration, Instant};
use tmf_mp::client::{ClientConfig, ClientEvent};
use tmf_mp::flow::Phase;
use tmf_mp::msg::ToServer;
use tmf_mp::secure::Identity;
use tmf_mp::state::{CarPose, Stamped};
use tmf_mp::udp::ClientHandle;

struct Car {
    link: ClientHandle,
    go: Option<u64>,
    run: u16,
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "cars <address> <count> <seconds> <x> <y> <z>";
    let address = args.first().ok_or(usage)?;
    let numbers: Vec<f32> = args[1..].iter().map(|a| a.parse().map_err(|_| usage)).collect::<Result<_, _>>()?;
    let &[count, seconds, x, y, z] = numbers.as_slice() else { return Err(usage.into()) };
    let join = |i: usize| ClientHandle::connect(address, ClientConfig { name: format!("Car {}", i + 1), password: None, me: Identity::new(), ..Default::default() });
    let mut cars = (0..count as usize).map(|i| Ok(Car { link: join(i)?, go: None, run: 0 })).collect::<Result<Vec<_>, String>>()?;
    let end = Instant::now() + Duration::from_secs_f32(seconds);
    while Instant::now() < end {
        for (i, c) in cars.iter_mut().enumerate() {
            while let Some(e) = c.link.poll() {
                match e {
                    ClientEvent::Track(t) => c.link.send(ToServer::Ready { round_of: t.round_of, digest: t.digest() }),
                    ClientEvent::Go { go_ms, .. } => {
                        c.run += 1;
                        c.go = Some(go_ms);
                        c.link.send(ToServer::RunStart { run: c.run, start_ms: go_ms });
                        println!("car {} plays", i + 1);
                    }
                    ClientEvent::Phase(p) if p.phase != Phase::Race => c.go = c.go.filter(|_| p.phase == Phase::Countdown),
                    ClientEvent::Closed(why) => return Err(format!("car {}: {why:?}", i + 1)),
                    _ => {}
                }
            }
            let (Some(go), Some(now)) = (c.go, c.link.session_ms(Instant::now())) else { continue };
            // Circles of 18 m and more, every other one the other way around.
            let (radius, speed, way) = (18.0 + 7.0 * i as f32, 24.0 + 2.0 * i as f32, if i % 2 == 0 { 1.0 } else { -1.0 });
            let t = ((now - go as f64) / 1000.0).max(0.0) as f32;
            let a = way * (t * speed / radius) + TAU * i as f32 / count;
            let heading = if way > 0.0 { a + TAU / 4.0 } else { a - TAU / 4.0 };
            let pose = CarPose {
                position: [x + radius * a.sin(), y, z + radius * a.cos()],
                rotation: [0.0, (heading * 0.5).sin(), 0.0, (heading * 0.5).cos()],
                velocity: [speed * heading.sin(), 0.0, speed * heading.cos()],
                wheel_contact: [true; 4],
                ..Default::default()
            };
            c.link.state(Stamped { at_ms: now as u64, run: c.run as u8, pose, ..Default::default() });
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Ok(())
}
