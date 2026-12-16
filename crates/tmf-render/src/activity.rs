//! Counters of GPU resource work that can stall a frame (pipeline compilation, buffer and bind group creation,
//! texture uploads). The client's performance log reads and resets them once per frame; nothing is printed here.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

static PIPELINES: AtomicU32 = AtomicU32::new(0);
static BUFFERS: AtomicU32 = AtomicU32::new(0);
static BINDINGS: AtomicU32 = AtomicU32::new(0);
static TEXTURES: AtomicU32 = AtomicU32::new(0);
static TARGETS: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    pub pipelines: u32,
    pub buffers: u32,
    /// Texture bind groups rebuilt after new textures arrived.
    pub bindings: u32,
    /// Textures accepted from the loader threads.
    pub textures: u32,
    /// Render targets recreated (resize, reflection).
    pub targets: u32,
}

pub(crate) fn pipelines() {
    PIPELINES.fetch_add(1, Relaxed);
}
pub(crate) fn buffer() {
    BUFFERS.fetch_add(1, Relaxed);
}
pub(crate) fn bindings() {
    BINDINGS.fetch_add(1, Relaxed);
}
pub(crate) fn texture() {
    TEXTURES.fetch_add(1, Relaxed);
}
pub(crate) fn target() {
    TARGETS.fetch_add(1, Relaxed);
}

/// What happened since the last call.
pub fn take() -> Activity {
    Activity {
        pipelines: PIPELINES.swap(0, Relaxed),
        buffers: BUFFERS.swap(0, Relaxed),
        bindings: BINDINGS.swap(0, Relaxed),
        textures: TEXTURES.swap(0, Relaxed),
        targets: TARGETS.swap(0, Relaxed),
    }
}
