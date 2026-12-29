//! When the system overlay at the top right (sound, music, display, clock) is open, and where it is while it slides:
//! analysis of the original executable of the original.

use std::time::{Duration, Instant};

/// Without a movement of the pointer for this long it closes (analysis of the original executable). Its two other times, 1 s before
/// opening and 5 s before closing, never pass: both count from marks that stay at the start of the game.
const IDLE: Duration = Duration::from_secs(10);

/// `CControlEffectMoveFrame` of the bar's style (`Interface\Media\ControlStyle\InfoBox`): it comes from this far above
/// its place and leaves the same way, at an even speed.
const SLIDE: Duration = Duration::from_millis(400);
const SLIDE_LIFT: f32 = 0.3;

pub struct SystemBar {
    open: bool,
    /// Open since the start of the game, until the pointer was on it or the player went on to a page of the game
    /// (analysis of the original executable).
    from_start: bool,
    /// Pointer as part of the window, from the top left.
    pointer: [f32; 2],
    moved: Option<Instant>,
    /// Start of the slide that runs.
    slide: Option<Instant>,
}

impl Default for SystemBar {
    fn default() -> SystemBar {
        SystemBar { open: false, from_start: true, pointer: [-1.0; 2], moved: None, slide: None }
    }
}

impl SystemBar {
    pub fn pointer(&mut self, at: [f32; 2], now: Instant) {
        // The original compares in units of half a window and counts every vertical movement.
        if (at[0] - self.pointer[0]).abs() > 0.005 || at[1] != self.pointer[1] {
            self.moved = Some(now);
        }
        self.pointer = at;
    }

    /// The player went on to a page the original closes the bar for.
    pub fn leave_start(&mut self) {
        self.from_start = false;
    }

    /// Whether the bar is to be drawn now, open or on its way out. `force`: it stays open whatever the pointer does, and
    /// is there at once.
    pub fn update(&mut self, force: bool, now: Instant) -> bool {
        let [x, y] = self.pointer;
        let over = x > 0.325 && (0.0..0.05).contains(&y);
        let near = x >= 0.25 && (0.0..=0.075).contains(&y);
        let awake = self.moved.is_some_and(|t| now.duration_since(t) <= IDLE);
        if awake && over {
            self.from_start = false;
        }
        let force = force || self.from_start;
        let open = force || awake && (over || self.open && near);
        if open != self.open {
            self.open = open;
            self.slide = (!open || !force).then_some(now);
        }
        self.slide = self.slide.filter(|t| now.duration_since(*t) < SLIDE);
        self.open || self.slide.is_some()
    }

    /// How far above its place the bar is, in menu units.
    pub fn lift(&self, now: Instant) -> f32 {
        let Some(t) = self.slide else { return 0.0 };
        let done = (now.duration_since(t).as_secs_f32() / SLIDE.as_secs_f32()).min(1.0);
        SLIDE_LIFT * if self.open { 1.0 - done } else { done }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar() -> SystemBar {
        let mut b = SystemBar::default();
        b.leave_start();
        b
    }

    #[test]
    fn opens_in_the_strip_and_keeps_open_a_little_further_out() {
        let (mut b, t) = (bar(), Instant::now());
        let mut at = |x: f32, y: f32| {
            b.pointer([x, y], t);
            b.update(false, t);
            b.open
        };
        assert!(!at(0.32, 0.01) && !at(0.9, 0.051) && !at(0.3, 0.06));
        assert!(at(0.33, 0.049), "at once, without a delay");
        assert!(at(0.26, 0.074));
        assert!(!at(0.24, 0.02));
        assert!(!at(0.26, 0.07), "the wider zone only keeps it open");
        assert!(at(0.9, 0.0) && !at(0.9, 0.08));
        assert!(!at(0.9, -0.01), "outside the window");
    }

    #[test]
    fn slides_in_and_out_and_closes_when_the_pointer_rests() {
        let (mut b, t) = (bar(), Instant::now());
        let ms = |v| t + Duration::from_millis(v);
        b.pointer([0.9, 0.01], t);
        assert!(b.update(false, t));
        assert_eq!(b.lift(t), 0.3);
        assert!((b.lift(ms(200)) - 0.15).abs() < 1e-6);
        assert!(b.update(false, ms(400)));
        assert_eq!(b.lift(ms(400)), 0.0);
        assert!(b.update(false, ms(10_000)) && b.lift(ms(10_000)) == 0.0);
        assert!(b.update(false, ms(10_001)), "still drawn on its way out");
        assert!((b.lift(ms(10_201)) - 0.15).abs() < 1e-6);
        assert!(!b.update(false, ms(10_401)));
        // A movement on the spot brings it back.
        b.pointer([0.9, 0.012], ms(20_000));
        assert!(b.update(false, ms(20_000)));
    }

    #[test]
    fn open_from_the_start_until_the_pointer_was_there_or_a_page_was_opened() {
        let t = Instant::now();
        let late = t + Duration::from_secs(60);
        let mut b = SystemBar::default();
        assert!(b.update(false, t) && b.update(false, late));
        assert_eq!(b.lift(late), 0.0, "no slide without a pointer");
        b.pointer([0.9, 0.01], late);
        b.update(false, late);
        b.pointer([0.5, 0.5], late);
        b.update(false, late);
        assert!(!b.open);
        let mut b = SystemBar::default();
        b.update(false, t);
        b.leave_start();
        assert!(b.update(false, late) && !b.open);
        assert!(!b.update(false, late + SLIDE));
        assert!(b.update(true, late + SLIDE) && b.lift(late + SLIDE) == 0.0, "forced: there at once");
    }
}
