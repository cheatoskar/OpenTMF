//! Which calls the agent has given up (`notifications/cancelled`), known to the work that still runs for them.

use std::cell::RefCell;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::Value;

/// More than ever wait at once.
const KEPT: usize = 64;

static GIVEN_UP: Mutex<Vec<Value>> = Mutex::new(Vec::new());

thread_local! {
    /// What this thread works on.
    static RUNNING: RefCell<Option<Value>> = const { RefCell::new(None) };
}

fn lock() -> MutexGuard<'static, Vec<Value>> {
    GIVEN_UP.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A new call may have the id of an old one.
pub fn asked(id: Option<&Value>) {
    lock().retain(|g| Some(g) != id);
}

pub fn begin(id: Option<&Value>) {
    RUNNING.set(id.cloned());
}

pub fn give_up(id: Option<&Value>) {
    let Some(id) = id.filter(|i| i.is_number() || i.as_str().is_some_and(|s| s.len() <= 200)) else { return };
    let mut all = lock();
    if all.len() == KEPT {
        all.remove(0);
    }
    all.push(id.clone());
}

/// The call this thread works on is one of them.
pub fn given_up() -> bool {
    RUNNING.with_borrow(|r| r.as_ref().is_some_and(|r| lock().contains(r)))
}
