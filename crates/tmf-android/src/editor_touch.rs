//! Touch gestures of the track editor (a phone adaptation, the original is played with a
//! mouse): one finger is the left mouse button, two fingers move the camera (the midpoint drags the ground, a twist
//! turns the view, pinching zooms, both fingers sliding up or down side by side tilt it). Plain Rust, tested on the
//! host.
//!
//! A first finger is held back for a moment: if a second one follows, the touch was a camera gesture and must not
//! place a block.

/// What the editor gets (pixels of the window).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Out {
    /// Pointer moved here (hover: the editor's cursor follows).
    Pointer([f32; 2]),
    /// Left button down / up at the pointer.
    Press,
    Release,
    /// No finger any more: the pointer leaves the window.
    Leave,
    /// The ground under the first point follows to the second (free look with the left button).
    Pan([f32; 2], [f32; 2]),
    /// View turn in radians: yaw, pitch (pitch up = seen more from above).
    Turn(f32, f32),
    /// Camera distance factor (below 1 = closer).
    Zoom(f32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Down,
    Move,
    Up,
}

/// A first finger becomes the mouse button after this time or once it moved by [`SLOP`] (fraction of the screen
/// height), unless a second finger came first.
pub const HOLD_S: f64 = 0.12;
pub const SLOP: f32 = 0.02;
/// Tilt per screen height of a two-finger slide.
pub const TILT_PER_HEIGHT: f32 = std::f32::consts::FRAC_PI_2;

#[derive(Clone, Copy, Debug, PartialEq)]
enum TwoMode {
    /// Not decided yet: pan/turn/zoom or tilt.
    Open,
    Free,
    Tilt,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Idle,
    Pending { id: u64, start: [f32; 2], since: f64, frames: u32 },
    /// A tap that ended before the editor drew a frame with the pointer over it: the click waits for that frame (the
    /// editor's UI decides from the previous frame whether it owns the pointer).
    Tap { frames: u32 },
    Mouse { id: u64 },
    Camera { a: u64, b: u64, start: [[f32; 2]; 2], mode: TwoMode },
    /// After a camera gesture: remaining fingers do nothing until all are up.
    Spent,
}

pub struct Gestures {
    fingers: Vec<(u64, [f32; 2])>,
    state: State,
    height: f32,
}

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn len(v: [f32; 2]) -> f32 {
    (v[0] * v[0] + v[1] * v[1]).sqrt()
}

fn mid(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}

impl Gestures {
    pub fn new() -> Gestures {
        Gestures { fingers: Vec::new(), state: State::Idle, height: 1000.0 }
    }

    pub fn set_height(&mut self, h: f32) {
        self.height = h.max(1.0);
    }

    fn pos(&self, id: u64) -> Option<[f32; 2]> {
        self.fingers.iter().find(|(f, _)| *f == id).map(|(_, p)| *p)
    }

    /// Forgets all fingers (mode change); a held button is released.
    pub fn reset(&mut self) -> Vec<Out> {
        let out = match self.state {
            State::Mouse { .. } => vec![Out::Release, Out::Leave],
            State::Idle => Vec::new(),
            _ => vec![Out::Leave],
        };
        self.fingers.clear();
        self.state = State::Idle;
        out
    }

    pub fn on_touch(&mut self, id: u64, phase: Phase, p: [f32; 2], now: f64) -> Vec<Out> {
        let mut out = Vec::new();
        let prev = self.fingers.clone();
        match phase {
            Phase::Down => {
                self.fingers.retain(|(f, _)| *f != id);
                self.fingers.push((id, p));
            }
            Phase::Move => {
                if let Some(f) = self.fingers.iter_mut().find(|(f, _)| *f == id) {
                    f.1 = p;
                }
            }
            Phase::Up => {
                if let Some(f) = self.fingers.iter_mut().find(|(f, _)| *f == id) {
                    f.1 = p;
                }
            }
        }
        match (self.state, phase) {
            (State::Idle | State::Tap { .. }, Phase::Down) => {
                if let State::Tap { .. } = self.state {
                    out.extend([Out::Press, Out::Release]);
                }
                out.push(Out::Pointer(p));
                self.state = State::Pending { id, start: p, since: now, frames: 0 };
            }
            (State::Pending { id: first, .. }, Phase::Down) if first != id => {
                if let Some(a) = self.pos(first) {
                    self.state = State::Camera { a: first, b: id, start: [a, p], mode: TwoMode::Open };
                }
            }
            (State::Pending { id: first, start, frames, .. }, Phase::Move) if first == id => {
                if len(sub(p, start)) > SLOP * self.height {
                    self.state = State::Mouse { id };
                    out.extend([Out::Pointer(start), Out::Press, Out::Pointer(p)]);
                    let _ = frames;
                }
            }
            (State::Pending { id: first, frames, .. }, Phase::Up) if first == id => {
                out.push(Out::Pointer(p));
                if frames >= 2 {
                    out.extend([Out::Press, Out::Release, Out::Leave]);
                    self.state = State::Idle;
                } else {
                    self.state = State::Tap { frames: 0 };
                }
            }
            (State::Mouse { id: m }, Phase::Move) if m == id => out.push(Out::Pointer(p)),
            (State::Mouse { id: m }, Phase::Up) if m == id => {
                out.extend([Out::Pointer(p), Out::Release, Out::Leave]);
                self.state = State::Idle;
            }
            // A second finger during a mouse drag: the drag ends where it is, the camera takes over.
            (State::Mouse { id: m }, Phase::Down) if m != id => {
                out.extend([Out::Release, Out::Leave]);
                if let Some(a) = self.pos(m) {
                    self.state = State::Camera { a: m, b: id, start: [a, p], mode: TwoMode::Open };
                }
            }
            (State::Camera { a, b, start, mode }, Phase::Move) if id == a || id == b => {
                let old = |f: u64| prev.iter().find(|(i, _)| *i == f).map(|(_, p)| *p);
                if let (Some(a0), Some(b0), Some(a1), Some(b1)) = (old(a), old(b), self.pos(a), self.pos(b)) {
                    let mode = if mode == TwoMode::Open { self.decide(start, [a1, b1]) } else { mode };
                    self.state = State::Camera { a, b, start, mode };
                    match mode {
                        TwoMode::Open => {}
                        TwoMode::Tilt => {
                            let dy = mid(a1, b1)[1] - mid(a0, b0)[1];
                            out.push(Out::Turn(0.0, dy / self.height * TILT_PER_HEIGHT));
                        }
                        TwoMode::Free => {
                            out.push(Out::Pan(mid(a0, b0), mid(a1, b1)));
                            let (v0, v1) = (sub(a0, b0), sub(a1, b1));
                            let twist = v1[1].atan2(v1[0]) - v0[1].atan2(v0[0]);
                            let twist = (twist + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                            if twist != 0.0 {
                                // The ground turns with the fingers.
                                out.push(Out::Turn(-twist, 0.0));
                            }
                            let (l0, l1) = (len(v0), len(v1));
                            if l0 > 1.0 && l1 > 1.0 && l0 != l1 {
                                out.push(Out::Zoom(l0 / l1));
                            }
                        }
                    }
                }
            }
            (State::Camera { a, b, .. }, Phase::Up) if id == a || id == b => {
                self.state = State::Spent;
            }
            _ => {}
        }
        if phase == Phase::Up {
            self.fingers.retain(|(f, _)| *f != id);
            if self.fingers.is_empty() && self.state == State::Spent {
                self.state = State::Idle;
                out.push(Out::Leave);
            }
        }
        out
    }

    /// Tilt if both fingers slide up or down side by side, else pan/turn/zoom; open until they moved.
    fn decide(&self, start: [[f32; 2]; 2], now: [[f32; 2]; 2]) -> TwoMode {
        let (va, vb) = (sub(now[0], start[0]), sub(now[1], start[1]));
        let s = SLOP * self.height;
        // Android reports one finger per move event: wait until both moved (or one clearly alone).
        if len(va).min(len(vb)) < s * 0.5 && len(va).max(len(vb)) < s * 3.0 {
            return TwoMode::Open;
        }
        let side_by_side = (start[0][1] - start[1][1]).abs() < (start[0][0] - start[1][0]).abs();
        let vertical = |v: [f32; 2]| v[1].abs() > 2.0 * v[0].abs();
        if side_by_side && vertical(va) && vertical(vb) && va[1].signum() == vb[1].signum() {
            TwoMode::Tilt
        } else {
            TwoMode::Free
        }
    }

    /// Once per frame (before drawing it): a held first finger becomes the mouse button after [`HOLD_S`]. A click waits
    /// for the second call, so one frame with the pointer was drawn.
    pub fn frame(&mut self, now: f64) -> Vec<Out> {
        match &mut self.state {
            State::Pending { id, since, frames, .. } => {
                *frames += 1;
                if now - *since >= HOLD_S {
                    let id = *id;
                    self.state = State::Mouse { id };
                    return vec![Out::Press];
                }
                Vec::new()
            }
            State::Tap { frames } => {
                *frames += 1;
                if *frames >= 2 {
                    self.state = State::Idle;
                    return vec![Out::Press, Out::Release, Out::Leave];
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Fingers on the screen (for the log).
    pub fn count(&self) -> usize {
        self.fingers.len()
    }
}

impl Default for Gestures {
    fn default() -> Self {
        Self::new()
    }
}
