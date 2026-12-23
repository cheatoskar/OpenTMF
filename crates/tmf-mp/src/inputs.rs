//! Inputs of a run, by tick: with them the deterministic physics drives the same run again on any machine.

use crate::wire::{Reader, Wire, WireError, Writer};
use tmf_scene::{Input, InputAction, SimResult, Simulation, TICK_MS};

/// Ten minutes with 100 steering values a second.
pub const MAX_EVENTS: usize = 60_000;
/// Longest encoding of [`MAX_EVENTS`]: two bytes for the ticks since the last event, a code and a value.
pub const MAX_PROOF_BYTES: usize = 384 * 1024;
/// Longest run that is simulated again.
pub const MAX_RUN_MS: u32 = 30 * 60_000;

const ACTIONS: [InputAction; 5] = [InputAction::Accelerate, InputAction::Brake, InputAction::SteerLeft, InputAction::SteerRight, InputAction::Respawn];
const STEER: u8 = 10;

/// Every input with the number of ticks computed before it was given.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputLog {
    events: Vec<(u32, Input)>,
    full: bool,
}

impl InputLog {
    pub fn push(&mut self, tick: u32, input: Input) {
        if self.events.len() < MAX_EVENTS {
            self.events.push((tick, input));
        } else {
            self.full = true;
        }
    }

    pub fn clear(&mut self) {
        self.events.clear();
        self.full = false;
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// `None`: the run had more inputs than are kept.
    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.full {
            return None;
        }
        let mut w = Writer::new();
        let mut last = 0;
        for (tick, input) in &self.events {
            w.varint(tick.saturating_sub(last));
            last = last.max(*tick);
            match input {
                Input::Switch { action, pressed } => {
                    let code = ACTIONS.iter().position(|a| a == action).unwrap_or(0) as u8;
                    w.u8(code * 2 + u8::from(*pressed));
                }
                Input::Steer(v) => {
                    w.u8(STEER).u32(v.to_bits());
                }
            }
        }
        Some(w.buf).filter(|b| b.len() <= MAX_PROOF_BYTES)
    }

    pub fn decode(bytes: &[u8]) -> Wire<InputLog> {
        if bytes.len() > MAX_PROOF_BYTES {
            return Err(WireError::Range);
        }
        let mut r = Reader::new(bytes);
        let mut log = InputLog::default();
        let mut tick = 0u32;
        while !r.is_empty() {
            tick = tick.checked_add(r.varint()?).filter(|t| *t <= MAX_RUN_MS / TICK_MS).ok_or(WireError::Range)?;
            let input = match r.u8()? {
                STEER => Input::Steer(Some(f32::from_bits(r.u32()?)).filter(|v| (-1.0..=1.0).contains(v)).ok_or(WireError::Range)?),
                code => Input::Switch { action: *ACTIONS.get(usize::from(code / 2)).ok_or(WireError::Range)?, pressed: code % 2 == 1 },
            };
            if log.events.len() >= MAX_EVENTS {
                return Err(WireError::Range);
            }
            log.events.push((tick, input));
        }
        Ok(log)
    }

    /// Drives the run again from the start and returns its finish time; `None` if it does not finish within `limit_ms`.
    pub fn drive(&self, sim: &mut dyn Simulation, limit_ms: u32) -> SimResult<Option<u32>> {
        sim.restart()?;
        let mut next = self.events.iter().peekable();
        for tick in 0..=limit_ms.min(MAX_RUN_MS) / TICK_MS {
            while let Some((_, input)) = next.next_if(|(t, _)| *t <= tick) {
                sim.push_input(*input)?;
            }
            let s = sim.step(1)?;
            if s.race_completed {
                return Ok(s.finish_time_ms);
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> InputLog {
        let mut l = InputLog::default();
        l.push(0, Input::Switch { action: InputAction::Accelerate, pressed: true });
        l.push(0, Input::Steer(-0.123_456));
        l.push(700, Input::Steer(1.0));
        l.push(700, Input::Switch { action: InputAction::Respawn, pressed: true });
        l.push(701, Input::Switch { action: InputAction::Accelerate, pressed: false });
        l
    }

    #[test]
    fn inputs_round_trip_bit_exactly() {
        let l = log();
        assert_eq!(InputLog::decode(&l.encode().unwrap()), Ok(l));
        assert_eq!(InputLog::decode(&[]), Ok(InputLog::default()));
    }

    #[test]
    fn broken_inputs_are_refused() {
        let nan = [&[0, STEER][..], &f32::NAN.to_bits().to_le_bytes()].concat();
        let wide = [&[0, STEER][..], &1.5f32.to_bits().to_le_bytes()].concat();
        for b in [&nan[..], &wide[..], &[0][..], &[0, 11][..], &[0, 255][..], &[0xff, 0xff, 0xff, 0xff, 0x0f, 0][..]] {
            assert!(InputLog::decode(b).is_err(), "{b:?}");
        }
        assert!(InputLog::decode(&vec![0; MAX_PROOF_BYTES + 1]).is_err());
        assert!(InputLog::decode(&vec![0; MAX_EVENTS * 2 + 2]).is_err());
    }

    #[test]
    fn a_run_with_too_many_inputs_has_no_proof() {
        let mut l = InputLog::default();
        for t in 0..=MAX_EVENTS as u32 {
            l.push(t, Input::Steer(0.5));
        }
        assert!(l.encode().is_none());
        l.clear();
        assert_eq!(l.encode(), Some(Vec::new()));
    }
}
