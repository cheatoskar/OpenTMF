//! What the client's renderer gives the host: the blurred copy of the frame behind the menu (spec 5.5), pictures of
//! the 3D view (`capture_view`) and GPU times per pass (`gpu_times`).

use crate::abi::*;
use crate::{cstring, crashed, ffi, host, lock, on_main, Plugin, HOST, PERM_UI};
use std::ffi::{c_void, CString};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// `ImTextureID` of the blurred copy in the draw lists; the client owns the texture.
pub const MENU_BLUR_TEXTURE: u64 = ffi::TEX_MENU_BLUR;

fn ui() -> bool {
    HOST.get().is_some_and(|h| h.ui())
}

/// Size of the copy the client can draw this frame. Before [`crate::frame`].
pub fn set_menu_blur(w: u32, h: u32) {
    if ui() {
        // SAFETY: plain values, main thread.
        unsafe { ffi::otmf_ui_set_blur(w as f32, h as f32) };
    }
}

/// The menu is open and lies on the copy (Blur is on).
pub fn menu_blur_on() -> bool {
    // SAFETY: plain read on the main thread.
    ui() && unsafe { ffi::otmf_ui_blur_on() } != 0
}

fn may_call(p: &Plugin) -> Result<(), OtmfResult> {
    if !p.has(PERM_UI) {
        return Err(ERR_PERMISSION);
    }
    if !on_main() {
        return Err(ERR_WRONG_THREAD);
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------ 3D view --------

/// A picture a plugin asked for; answered with [`finish_view`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewRequest {
    pub id: u64,
    pub width: u32,
    pub height: u32,
}

/// Rows of RGBA8, `row_bytes` apart.
pub struct ViewPixels<'a> {
    pub row_bytes: u32,
    pub rgba: &'a [u8],
}

struct Pending {
    request: ViewRequest,
    taken: bool,
    plugin: &'static Plugin,
    cb: OtmfViewImageCallback,
    user: usize,
}

static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());
/// Requests the client has not taken yet, so a frame without one costs a single load.
static WAITING: AtomicU32 = AtomicU32::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);

pub(crate) fn request_view(p: &'static Plugin, width: u32, height: u32, cb: OtmfViewImageCallback, user: *mut c_void) -> OtmfResult {
    if let Err(e) = may_call(p) {
        return e;
    }
    let ok = 1..=VIEW_IMAGE_MAX;
    if !ok.contains(&width) || !ok.contains(&height) {
        return ERR_INVALID_ARG;
    }
    if !matches!(lock(&host().game).view.state, STATE_SOLO_RACE | STATE_END_RACE | STATE_REPLAY) {
        return ERR_WRONG_STATE;
    }
    let mut list = lock(&PENDING);
    if list.iter().any(|q| q.plugin.tag == p.tag) {
        return ERR_BUSY;
    }
    let request = ViewRequest { id: NEXT.fetch_add(1, Ordering::Relaxed), width, height };
    list.push(Pending { request, taken: false, plugin: p, cb, user: user as usize });
    WAITING.fetch_add(1, Ordering::Release);
    OK
}

/// A plugin waits for a picture of the frame about to be drawn.
pub fn view_wanted() -> bool {
    WAITING.load(Ordering::Acquire) != 0
}

/// The requests for the frame being drawn; each needs one [`finish_view`].
pub fn take_view_requests() -> Vec<ViewRequest> {
    if !view_wanted() {
        return Vec::new();
    }
    WAITING.store(0, Ordering::Release);
    lock(&PENDING)
        .iter_mut()
        .filter_map(|q| (!std::mem::replace(&mut q.taken, true)).then_some(q.request))
        .collect()
}

/// Calls the plugin back with its picture or why there is none. Main thread, end of a frame.
pub fn finish_view(id: u64, picture: Result<ViewPixels, OtmfResult>) {
    let q = {
        let mut list = lock(&PENDING);
        let Some(i) = list.iter().position(|q| q.request.id == id) else { return };
        list.remove(i)
    };
    if !q.plugin.is_running() {
        return;
    }
    let ViewRequest { width, height, .. } = q.request;
    let picture = picture.and_then(|p| {
        let need = u64::from(p.row_bytes) * u64::from(height - 1) + u64::from(width) * 4;
        if p.row_bytes >= width * 4 && p.rgba.len() as u64 >= need { Ok(p) } else { Err(ERR_FAILED) }
    });
    let (result, row_bytes, rgba) = match &picture {
        Ok(p) => (OK, p.row_bytes, p.rgba.as_ptr() as *const c_void),
        Err(e) => (*e, 0, std::ptr::null()),
    };
    let image = OtmfViewImage { size: std::mem::size_of::<OtmfViewImage>() as u32, result, width, height, row_bytes, rgba };
    // SAFETY: guarded call; `image` and the pixels live across it.
    if unsafe { ffi::otmf_call_view_image(q.plugin.id_c.as_ptr(), q.cb, q.user as *mut c_void, &image) } == 0 {
        crashed(q.plugin, "a capture_view callback");
    }
}

// ------------------------------------------------------------------------------------------------ GPU times ------

/// The measurement stays on this long after a plugin last asked.
const ASK_KEEP: Duration = Duration::from_secs(1);

struct Times {
    asked: Option<Instant>,
    /// Until the client says otherwise ([`set_gpu_times_supported`]).
    unsupported: bool,
    passes: Vec<OtmfGpuPassTime>,
    names: Vec<CString>,
    total_ms: f32,
}
// SAFETY: the raw pointers point into `names`, owned by the same value.
unsafe impl Send for Times {}

static TIMES: Mutex<Times> = Mutex::new(Times { asked: None, unsupported: false, passes: Vec::new(), names: Vec::new(), total_ms: 0.0 });

pub(crate) fn ask_gpu_times(p: &Plugin) -> Result<OtmfGpuTimes, OtmfResult> {
    may_call(p)?;
    let mut t = lock(&TIMES);
    if t.unsupported {
        return Err(ERR_NOT_SUPPORTED);
    }
    t.asked = Some(Instant::now());
    Ok(OtmfGpuTimes {
        size: std::mem::size_of::<OtmfGpuTimes>() as u32,
        count: t.passes.len() as u32,
        passes: if t.passes.is_empty() { std::ptr::null() } else { t.passes.as_ptr() },
        total_ms: t.total_ms,
    })
}

/// Said once at start: whether the GPU has timestamps.
pub fn set_gpu_times_supported(on: bool) {
    lock(&TIMES).unsupported = !on;
}

/// A plugin asks for GPU times: the renderer should measure. Old values are dropped when the asking ends.
pub fn gpu_times_wanted() -> bool {
    let mut t = lock(&TIMES);
    match t.asked {
        Some(at) if at.elapsed() < ASK_KEEP => true,
        Some(_) => {
            t.asked = None;
            t.passes.clear();
            t.names.clear();
            t.total_ms = 0.0;
            false
        }
        None => false,
    }
}

/// New averages (name, ms per frame), replacing the last ones. Between frames: plugins hold no pointers then.
pub fn set_gpu_times(passes: &[(String, f32)]) {
    let mut t = lock(&TIMES);
    t.names = passes.iter().map(|p| cstring(&p.0)).collect();
    t.passes = t.names.iter().zip(passes).map(|(n, p)| OtmfGpuPassTime { name: n.as_ptr(), ms: p.1 }).collect();
    t.total_ms = passes.iter().map(|p| p.1).sum();
}
