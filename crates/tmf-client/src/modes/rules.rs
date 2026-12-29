//! Where the rules of a race are decided: here for split screen ([`Hub`]), on the server in a network race
//! (`net_sim::Online`), nowhere any more in a recorded one ([`Shown`]).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tmf_modes::football::flight::Stick;
use tmf_modes::lockstep::Lockstep;
use tmf_modes::{Effect, Event, Game, PlayerTick, View};

use crate::split::MAX_PLAYERS;

/// Longest wait for another player's simulation; the threads normally run within a millisecond of each other. Longer in
/// tests: on a busy machine a thread can stand still for more than 100 ms, and the race goes on without that car.
pub(super) const MAX_WAIT: Duration = Duration::from_millis(if cfg!(test) { 2000 } else { 100 });

/// Where the rules of a race are decided: here for split screen ([`Hub`]), on the server in a network race
/// (`net_sim::Online`).
pub trait Rules: Send + Sync {
    /// Buttons of player `k`; `None` where nobody drives.
    fn buttons(&self, _k: usize) -> Option<&Buttons> {
        None
    }
    /// Item button of player `k`.
    fn press(&self, k: usize) {
        self.buttons(k).into_iter().for_each(Buttons::press);
    }
    fn presses(&self, k: usize) -> u32 {
        self.buttons(k).map_or(0, Buttons::presses)
    }
    /// Reports the state before a tick and takes the effects on it.
    fn exchange(&self, k: usize, state: PlayerTick, out: &mut Vec<Effect>);
    fn restart(&self, k: usize);
    /// The simulation of player `k` is gone.
    fn close(&self, k: usize);
    fn set_left(&self, k: usize, left: bool);
    /// The picture and what happened since the last call.
    fn look(&self) -> (View, Vec<Event>);
    /// The picture alone, for a recording; `None` where races are not recorded.
    fn picture(&self) -> Option<View> {
        None
    }
    /// The portals of the race, for the rules that are computed here.
    fn portals(&self, _: &super::portal::sim::Shared) {}
    /// How far between their two places the shots of [`Rules::look`] are; `alpha`: that of the own simulation.
    fn shot_alpha(&self, alpha: f32) -> f32 {
        alpha
    }
}

/// What a player does beside driving, from the window to the thread of the own simulation, and what this says back.
#[derive(Debug, Default)]
pub struct Buttons {
    /// Presses of the item button and of the jump key so far.
    items: AtomicU32,
    jumps: AtomicU32,
    /// Bit 0: item button held, bit 1: jump key held, from bit 8 the stick forward and back in 127 steps.
    held: AtomicU32,
    /// Football: percent in the tank and [`tmf_modes::PlayerTick::burned`], as the simulation knows them.
    tank: AtomicU32,
    burned: AtomicU32,
}


impl Buttons {
    pub fn press(&self) {
        self.items.fetch_add(1, Ordering::AcqRel);
    }

    pub fn presses(&self) -> u32 {
        self.items.load(Ordering::Acquire)
    }

    pub fn jump(&self) {
        self.jumps.fetch_add(1, Ordering::AcqRel);
    }

    /// `tilt`: -1 nose down to 1 nose up.
    pub fn hold(&self, item: bool, jump: bool, tilt: f32) {
        let tilt = (tilt.clamp(-1.0, 1.0) * 127.0).round() as i8;
        self.held.store(u32::from(item) | u32::from(jump) << 1 | u32::from(tilt as u8) << 8, Ordering::Release);
    }

    /// Without the driving, which goes to the simulation itself.
    pub fn stick(&self) -> Stick {
        let h = self.held.load(Ordering::Acquire);
        Stick { boost: h & 1 != 0, jump: h & 2 != 0, jumps: self.jumps.load(Ordering::Acquire), tilt: f32::from((h >> 8) as u8 as i8) / 127.0, ..Stick::default() }
    }

    pub fn report(&self, tank: u8, burned: u32) {
        // One more, so that the first state is none.
        self.tank.store(u32::from(tank) + 1, Ordering::Release);
        self.burned.store(burned, Ordering::Release);
    }

    pub fn tank(&self) -> Option<u8> {
        self.tank.load(Ordering::Acquire).checked_sub(1).map(|t| t as u8)
    }

    pub fn burned(&self) -> u32 {
        self.burned.load(Ordering::Acquire)
    }
}

pub(super) struct Hub {
    rules: Mutex<Lockstep>,
    changed: Condvar,
    buttons: [Buttons; MAX_PLAYERS],
}

impl Hub {
    pub(super) fn new(game: Game) -> Arc<Hub> {
        Arc::new(Hub { rules: Mutex::new(Lockstep::new(game)), changed: Condvar::new(), buttons: Default::default() })
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Lockstep> {
        self.rules.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Rules for Hub {
    fn buttons(&self, k: usize) -> Option<&Buttons> {
        self.buttons.get(k)
    }

    fn restart(&self, k: usize) {
        self.lock().restart(k);
        self.changed.notify_all();
    }

    fn close(&self, k: usize) {
        self.lock().close(k);
        self.changed.notify_all();
    }

    fn set_left(&self, k: usize, left: bool) {
        self.lock().set_left(k, left);
    }

    fn look(&self) -> (View, Vec<Event>) {
        let mut l = self.lock();
        (l.view(), l.take_events())
    }

    fn picture(&self) -> Option<View> {
        Some(self.lock().view())
    }

    fn portals(&self, all: &super::portal::sim::Shared) {
        self.lock().set_portals(all);
    }

    /// Waits for the others.
    fn exchange(&self, k: usize, state: PlayerTick, out: &mut Vec<Effect>) {
        let mut l = self.lock();
        l.report(k, state);
        self.changed.notify_all();
        let mut until = Instant::now() + MAX_WAIT;
        while !l.ready(k) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                l.drop_missing(k);
                self.changed.notify_all();
                until = Instant::now() + MAX_WAIT;
            } else {
                l = self.changed.wait_timeout(l, left).unwrap_or_else(|e| e.into_inner()).0;
            }
        }
        l.take_effects(k, out);
    }
}

/// The picture of a recorded race: nothing is decided any more.
#[derive(Default)]
pub struct Shown(Mutex<View>);

impl Shown {
    pub fn set(&self, v: Option<&View>) {
        let mut now = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match v {
            Some(v) if *now != *v => now.clone_from(v),
            Some(_) => {}
            None => *now = View::default(),
        }
    }
}

impl Rules for Shown {
    fn exchange(&self, _: usize, _: PlayerTick, _: &mut Vec<Effect>) {}
    fn restart(&self, _: usize) {}
    fn close(&self, _: usize) {}
    fn set_left(&self, _: usize, _: bool) {}
    fn look(&self) -> (View, Vec<Event>) {
        (self.0.lock().unwrap_or_else(|e| e.into_inner()).clone(), Vec::new())
    }
}
