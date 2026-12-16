//! Lock-free hand-over between the game threads and the audio callback.
//! Nothing here blocks or allocates on the consuming side.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering};

/// An `f32` in an atomic word; relaxed ordering is enough for independent parameters.
#[derive(Debug, Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn new(v: f32) -> Self {
        Self(AtomicU32::new(v.to_bits()))
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    pub fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }
}

struct Ring<T> {
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
    head: AtomicUsize,
    tail: AtomicUsize,
}

// SAFETY: `head` is written only by the consumer and `tail` only by the producer; a slot is
// touched by one side at a time, handed over through the release/acquire pair on the indices.
unsafe impl<T: Send> Sync for Ring<T> {}

pub struct Producer<T>(Arc<Ring<T>>);
pub struct Consumer<T>(Arc<Ring<T>>);

/// Bounded single-producer single-consumer queue of `Copy` values.
pub fn spsc<T: Copy + Send>(capacity: usize) -> (Producer<T>, Consumer<T>) {
    let slots = (0..capacity + 1)
        .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
        .collect();
    let ring = Arc::new(Ring {
        slots,
        head: AtomicUsize::new(0),
        tail: AtomicUsize::new(0),
    });
    (Producer(ring.clone()), Consumer(ring))
}

impl<T: Copy + Send> Producer<T> {
    /// `false` when full; the value is dropped (sound events are not worth blocking for).
    pub fn push(&mut self, v: T) -> bool {
        let r = &*self.0;
        let tail = r.tail.load(Ordering::Relaxed);
        let next = (tail + 1) % r.slots.len();
        if next == r.head.load(Ordering::Acquire) {
            return false;
        }
        // SAFETY: slot `tail` is not visible to the consumer until `tail` is published below.
        unsafe { (*r.slots[tail].get()).write(v) };
        r.tail.store(next, Ordering::Release);
        true
    }
}

impl<T: Copy + Send> Consumer<T> {
    pub fn pop(&mut self) -> Option<T> {
        let r = &*self.0;
        let head = r.head.load(Ordering::Relaxed);
        if head == r.tail.load(Ordering::Acquire) {
            return None;
        }
        // SAFETY: the producer published this slot with a release store on `tail`.
        let v = unsafe { (*r.slots[head].get()).assume_init() };
        r.head.store((head + 1) % r.slots.len(), Ordering::Release);
        Some(v)
    }
}

/// One-slot mailbox for an `Arc` (e.g. decoded music): `post` replaces, `take` empties.
pub struct Mailbox<T> {
    slot: AtomicPtr<T>,
}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Self {
            slot: AtomicPtr::new(ptr::null_mut()),
        }
    }
}

impl<T> std::fmt::Debug for Mailbox<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Mailbox")
    }
}

impl<T> Mailbox<T> {
    pub fn post(&self, v: Arc<T>) {
        let old = self.slot.swap(Arc::into_raw(v).cast_mut(), Ordering::AcqRel);
        if !old.is_null() {
            // SAFETY: the swap gave us exclusive ownership of the previous pointer.
            drop(unsafe { Arc::from_raw(old) });
        }
    }

    pub fn take(&self) -> Option<Arc<T>> {
        let p = self.slot.swap(ptr::null_mut(), Ordering::AcqRel);
        // SAFETY: as above, the pointer came from `Arc::into_raw` and is now ours.
        (!p.is_null()).then(|| unsafe { Arc::from_raw(p) })
    }
}

impl<T> Drop for Mailbox<T> {
    fn drop(&mut self) {
        drop(self.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spsc_keeps_order_and_reports_full() {
        let (mut p, mut c) = spsc::<u32>(3);
        assert!(p.push(1) && p.push(2) && p.push(3));
        assert!(!p.push(4));
        assert_eq!(c.pop(), Some(1));
        assert!(p.push(4));
        assert_eq!([c.pop(), c.pop(), c.pop(), c.pop()], [Some(2), Some(3), Some(4), None]);
    }

    #[test]
    fn spsc_across_threads() {
        let (mut p, mut c) = spsc::<u32>(64);
        let t = std::thread::spawn(move || {
            let mut next = 0;
            while next < 10_000 {
                if p.push(next) {
                    next += 1;
                }
            }
        });
        let mut expect = 0;
        while expect < 10_000 {
            if let Some(v) = c.pop() {
                assert_eq!(v, expect);
                expect += 1;
            }
        }
        t.join().unwrap();
    }

    #[test]
    fn mailbox_replaces_and_empties() {
        let m = Mailbox::default();
        let a = Arc::new(1u32);
        m.post(a.clone());
        m.post(Arc::new(2));
        assert_eq!(Arc::strong_count(&a), 1);
        assert_eq!(*m.take().unwrap(), 2);
        assert!(m.take().is_none());
    }

    #[test]
    fn atomic_f32_roundtrip() {
        let a = AtomicF32::new(0.25);
        a.set(-3.5);
        assert_eq!(a.get(), -3.5);
    }
}
