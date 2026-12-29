//! Undo and redo by whole copies: what is edited is a few kilobytes.

const MOST: usize = 200;

#[derive(Clone, Debug)]
pub struct History<T> {
    now: T,
    before: Vec<T>,
    after: Vec<T>,
    recorded: u64,
}

impl<T: Clone + PartialEq> History<T> {
    pub fn new(now: T) -> History<T> {
        History { now, before: Vec::new(), after: Vec::new(), recorded: 0 }
    }

    pub fn now(&self) -> &T {
        &self.now
    }

    /// Counts the edits taken so far, whatever was undone since.
    pub fn recorded(&self) -> u64 {
        self.recorded
    }

    pub fn can_undo(&self) -> bool {
        !self.before.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.after.is_empty()
    }

    /// Takes the state after an edit; `false` if nothing changed.
    pub fn record(&mut self, state: T) -> bool {
        if state == self.now {
            return false;
        }
        if self.before.len() == MOST {
            self.before.remove(0);
        }
        self.before.push(std::mem::replace(&mut self.now, state));
        self.after.clear();
        self.recorded += 1;
        true
    }

    pub fn undo(&mut self) -> Option<&T> {
        let old = self.before.pop()?;
        self.after.push(std::mem::replace(&mut self.now, old));
        Some(&self.now)
    }

    pub fn redo(&mut self) -> Option<&T> {
        let new = self.after.pop()?;
        self.before.push(std::mem::replace(&mut self.now, new));
        Some(&self.now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forth() {
        let mut h = History::new(0);
        assert!(h.undo().is_none() && h.redo().is_none() && !h.can_undo() && !h.can_redo());
        assert!(h.record(1) && h.record(2) && !h.record(2));
        assert_eq!([h.undo().copied(), h.undo().copied(), h.undo().copied()], [Some(1), Some(0), None]);
        assert_eq!(h.redo(), Some(&1));
        h.record(5);
        assert_eq!((h.redo().copied(), *h.now()), (None, 5), "a new edit ends the redo");
        (6..1000).for_each(|n| assert!(h.record(n)));
        assert_eq!(std::iter::from_fn(|| h.undo().copied()).count(), MOST);
    }
}
