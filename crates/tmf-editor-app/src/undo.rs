//! Undo across blocks, objects and own blocks. Each of the three keeps its own steps; this remembers in which order they
//! came, so that undoing always takes back what was done last, whichever tool is open.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Blocks,
    Objects,
    Own,
}

const KINDS: [Kind; 3] = [Kind::Blocks, Kind::Objects, Kind::Own];

#[derive(Debug, Default)]
pub struct Order {
    /// Steps of each kind counted so far.
    seen: [u64; 3],
    /// With the number of the action: steps with the same one go together.
    done: Vec<(Kind, u64)>,
    undone: Vec<(Kind, u64)>,
    actions: u64,
}

impl Order {
    /// `steps`: what the three count now. New steps end the redo of every kind.
    pub fn note(&mut self, steps: [u64; 3]) {
        for (i, kind) in KINDS.into_iter().enumerate() {
            for _ in self.seen[i]..steps[i] {
                self.actions += 1;
                self.done.push((kind, self.actions));
                self.undone.clear();
            }
        }
        self.seen = steps;
    }

    /// The last two steps were one action: they go back and come again together.
    pub fn join(&mut self) {
        if let [.., a, b] = &mut self.done[..] {
            b.1 = a.1;
        }
    }

    pub fn actions(&self) -> u64 {
        self.actions
    }

    /// Everything after that number of actions was one.
    pub fn join_since(&mut self, actions: u64) {
        for d in self.done.iter_mut().filter(|d| d.1 > actions) {
            d.1 = actions + 1;
        }
    }

    /// Whose step goes back next (`back`) or comes again. The kinds forget their oldest steps by themselves: `can` says
    /// which still have one.
    pub fn next(&self, back: bool, can: impl Fn(Kind) -> bool) -> Option<(Kind, u64)> {
        let from = if back { &self.done } else { &self.undone };
        from.iter().rev().copied().find(|k| can(k.0))
    }

    /// The step that [`Order::next`] named was made.
    pub fn moved(&mut self, kind: Kind, back: bool) {
        let (from, to) = if back { (&mut self.done, &mut self.undone) } else { (&mut self.undone, &mut self.done) };
        if let Some(i) = from.iter().rposition(|k| k.0 == kind) {
            let step = from[i];
            from.truncate(i);
            to.push(step);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_step_goes_first_whatever_its_kind() {
        let any = |_| true;
        let mut o = Order::default();
        let next = |o: &Order, back: bool| o.next(back, any).map(|n| n.0);
        assert_eq!(next(&o, true), None);
        o.note([1, 0, 0]);
        o.note([1, 1, 0]);
        o.note([2, 1, 0]);
        for kind in [Kind::Blocks, Kind::Objects, Kind::Blocks] {
            assert_eq!(next(&o, true), Some(kind));
            o.moved(kind, true);
        }
        assert_eq!((next(&o, true), next(&o, false)), (None, Some(Kind::Blocks)));
        o.moved(Kind::Blocks, false);
        assert_eq!(next(&o, false), Some(Kind::Objects));
        o.note([2, 1, 1]);
        assert_eq!(next(&o, false), None, "a new step ends the redo of all");
        assert_eq!(o.next(true, |k| k != Kind::Own).map(|n| n.0), Some(Kind::Blocks), "a kind that forgot its steps is passed over");
        o.note([3, 1, 2]);
        o.join();
        let a = o.next(true, any).unwrap();
        o.moved(a.0, true);
        let b = o.next(true, any).unwrap();
        assert!(a.0 != b.0 && a.1 == b.1, "one action in two kinds");
        o.moved(b.0, true);
        assert_ne!(o.next(true, any).unwrap().1, a.1);
    }
}
