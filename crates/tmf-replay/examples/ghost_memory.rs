//! Memory and time of many imported ghosts: `ghost_memory <replay> [counts...]` reads the same replay several times.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use tmf_replay::imported;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let now = LIVE.fetch_add(l.size(), Relaxed) + l.size();
        PEAK.fetch_max(now, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let replay = std::path::PathBuf::from(args.first().expect("replay"));
    let counts: Vec<usize> = args[1..].iter().map(|a| a.parse().expect("count")).collect();
    for n in if counts.is_empty() { vec![1, 10, 100] } else { counts } {
        let files = vec![replay.clone(); n];
        let before = LIVE.load(Relaxed);
        PEAK.store(before, Relaxed);
        let t = Instant::now();
        let (ghosts, bad) = imported::read_all(&files, &AtomicUsize::new(0));
        let read = t.elapsed();
        let live = LIVE.load(Relaxed) - before;
        let (path, raw) = ghosts.iter().fold((0, 0), |s, g| (s.0 + g.path.bytes(), s.1 + g.raw.len()));
        let t = Instant::now();
        let cars = (0..600).map(|f| ghosts.iter().filter_map(|g| g.path.pose_at(f as f64 * 50.0)).count()).max();
        let pose = t.elapsed() / 600;
        println!(
            "{n} runs ({bad} bad): {:.1} KB each (path {:.1}, for saving {:.1}), {:.2} MB in all, peak {:.1} MB, read in {read:.0?}, {} poses in {pose:.1?}",
            live as f64 / n as f64 / 1e3,
            path as f64 / n as f64 / 1e3,
            raw as f64 / n as f64 / 1e3,
            live as f64 / 1e6,
            (PEAK.load(Relaxed) - before) as f64 / 1e6,
            cars.unwrap_or(0),
        );
    }
}
