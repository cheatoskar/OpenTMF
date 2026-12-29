//! The rules, without a picture. Those of a mode that is also played on a server stand in `crates/tmf-modes` instead, where
//! the server can use them.

use tmf_modes::race::Race;
use tmf_modes::ruleset::ModeRules;
use tmf_modes::{Effect, Outcome, View};

pub const MOST: u8 = 3;
pub const TICKS: u32 = 25;

#[derive(Clone, Debug)]
pub struct Tailwind {
    /// Gusts in store, for each player.
    gusts: Vec<u8>,
}

impl Tailwind {
    pub fn new(players: usize) -> Tailwind {
        Tailwind { gusts: vec![0; players] }
    }
}

impl ModeRules for Tailwind {
    fn tick(&mut self, race: &Race, out: &mut Outcome) {
        for (k, (seat, gusts)) in race.seats.iter().zip(&mut self.gusts).enumerate() {
            let Some(now) = seat.now.filter(|_| seat.racing()) else { continue };
            if seat.passed {
                *gusts = (*gusts + 1).min(MOST);
            }
            // With items the button is theirs. In the air there is nothing to push against.
            if now.button && !race.items && *gusts > 0 && now.steady() {
                *gusts -= 1;
                out.effects.push((k, Effect::Push { step: 0.4, ticks: TICKS, within: 2 * TICKS }));
            }
        }
    }

    fn view(&self, _: &Race, v: &mut View) {
        v.cars.iter_mut().zip(&self.gusts).for_each(|(c, g)| c.charges = *g);
    }

    fn restart(&mut self, k: usize) {
        self.gusts[k] = 0;
    }

    fn reset(&mut self, _: u64) {
        self.gusts.fill(0);
    }

    fn copy(&self) -> Box<dyn ModeRules> {
        Box::new(self.clone())
    }
}
