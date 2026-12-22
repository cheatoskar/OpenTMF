//! The weather in the audio callback allocates and frees nothing.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local!(static CALLS: Cell<Option<u32>> = const { Cell::new(None) });

struct Counting;

fn count() {
    let _ = CALLS.try_with(|c| c.set(c.get().map(|n| n + 1)));
}

// SAFETY: forwards to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count();
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

#[test]
fn callback_neither_allocates_nor_frees() {
    let bank = tmf_audio::SoundBank {
        surfaces: vec![Default::default(); 31],
        impact: vec![[None, None]; 31],
        ..Default::default()
    };
    let mut e = tmf_audio::OfflineEngine::from_bank(bank, 48000);
    let mut v = tmf_shaderpack::TmvsValues::default();
    for (k, x) in [("Rain", 2.0), ("Snow", 1.0), ("Lightning", 1.0), ("WeatherSound", 1.0)] {
        v.set(k, [x, 0.0, 0.0, 0.0]);
    }
    let mut d = tmf_audio::weather::Director::default();
    e.begin_weather(&mut d, &v).unwrap();
    let mut out = Vec::with_capacity(2 * 256);
    let (mut calls, mut times) = (0, Vec::new());
    for i in 0..48000 * 120 / 256 {
        let t = i as f32 * 256.0 / 48000.0;
        d.update(&mut e, Some(&v), t, 256.0 / 48000.0, true);
        out.clear();
        CALLS.set(Some(0));
        let t0 = std::time::Instant::now();
        e.render(256, &mut out);
        let took = t0.elapsed();
        calls += CALLS.replace(None).unwrap();
        times.push(took);
    }
    assert!(out.iter().any(|s| *s != 0.0));
    times.sort();
    println!("callback of 256 frames: median {:?}, 99 % {:?}", times[times.len() / 2], times[times.len() * 99 / 100]);
    assert_eq!(calls, 0);
}
