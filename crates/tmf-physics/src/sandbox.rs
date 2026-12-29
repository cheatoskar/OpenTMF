//! Thin safe wrapper around the handles from `fv_shim.dll`.

use std::ffi::{CStr, CString, c_char};
use std::path::Path;
use std::ptr;

use tmf_physics_sys as sys;
use tmf_scene::{SimError, SimResult};

pub use sys::{FV_ACTION_ACCELERATE, FV_ACTION_STEER, FV_ANALOG_SCALE, FV_SWITCH_PRESSED, FV_VALUE_ANALOG, FV_VALUE_SWITCH};
pub use sys::{FvCameraPose, FvEllipsoid, FvInputEvent, FvRenderVertex, FvStateView, FvVehicleVisualTuning};

/// ForeverValidator backend. Only the CPU backends are built into the shim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Authoritative reference, slow.
    Reference,
    /// Fastest deterministic CPU path (same results as Reference).
    OptimizedCpu,
}

impl Backend {
    fn raw(self) -> u32 {
        match self {
            Backend::Reference => sys::FV_BACKEND_REFERENCE,
            Backend::OptimizedCpu => sys::FV_BACKEND_OPTIMIZED_CPU,
        }
    }
}

pub(crate) fn last_error(op: &str, code: i32) -> SimError {
    // SAFETY: fv_last_error never returns NULL; the text lives until the next error on this thread.
    let text = unsafe { CStr::from_ptr(sys::fv_last_error()) }.to_string_lossy().into_owned();
    SimError(format!("{op} (Code {code}): {text}"))
}

fn check(op: &str, code: i32) -> SimResult<()> {
    if code == sys::FV_OK { Ok(()) } else { Err(last_error(op, code)) }
}

pub(crate) unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        // SAFETY: guaranteed by the caller: NUL-terminated string from the shim.
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

/// A loaded ForeverValidator `PhysicsSandbox`.
pub struct Sandbox {
    raw: *mut sys::FvSandbox,
}

// SAFETY: the sandbox has no thread affinity (FV sets the deterministic FP environment per
// call and restores it). Access only via &mut or &, so never concurrent.
unsafe impl Send for Sandbox {}

pub struct OpenParams<'a> {
    pub packs_dir: &'a Path,
    pub scenario_bytes: &'a [u8],
    pub scenario_name: &'a str,
    pub backend: Backend,
    /// `Some(horizon_ms)` = canonical mode (fresh start without recorded inputs).
    pub canonical_horizon_ms: Option<u32>,
}

/// Folder for the plaintext of the encrypted track archives (see `fv_set_cache_dir`). `None` turns the cache off.
/// Without a call, the first [`Sandbox::open`] uses `<cache dir>/fv-decoded` of `tmf_paths`.
pub fn set_decoded_cache_dir(dir: Option<&Path>) -> SimResult<()> {
    CACHE_DIR_SET.call_once(|| {});
    apply_decoded_cache_dir(dir)
}

static CACHE_DIR_SET: std::sync::Once = std::sync::Once::new();

fn apply_decoded_cache_dir(dir: Option<&Path>) -> SimResult<()> {
    let text =
        match dir {
            Some(d) => Some(
                CString::new(d.to_str().ok_or_else(|| {
                    SimError(format!("cache path is not UTF-8: {}", d.display()))
                })?)
                .map_err(|_| SimError("cache path contains NUL".into()))?,
            ),
            None => None,
        };
    // SAFETY: the pointer is NULL or a NUL-terminated string that outlives the call.
    check("set cache folder", unsafe {
        sys::fv_set_cache_dir(text.as_ref().map_or(ptr::null(), |t| t.as_ptr()))
    })
}

fn ensure_default_cache() {
    CACHE_DIR_SET.call_once(|| {
        if let Some(dir) = tmf_paths::cache_dir() {
            // A cache that cannot be created only costs load time.
            let _ = apply_decoded_cache_dir(Some(&dir.join("fv-decoded")));
        }
    });
}

impl Sandbox {
    pub fn open(params: &OpenParams<'_>) -> SimResult<(Sandbox, FvStateView)> {
        ensure_default_cache();
        let packs = params
            .packs_dir
            .to_str()
            .ok_or_else(|| SimError(format!("packs path is not UTF-8: {}", params.packs_dir.display())))?;
        let packs = CString::new(packs).map_err(|_| SimError("packs path contains NUL".into()))?;
        let name = CString::new(params.scenario_name.replace('\0', "")).expect("without NUL");
        let options = sys::FvOpenOptions {
            packs_dir_utf8: packs.as_ptr(),
            scenario_bytes: params.scenario_bytes.as_ptr(),
            scenario_len: params.scenario_bytes.len(),
            scenario_name_utf8: name.as_ptr(),
            backend: params.backend.raw(),
            canonical: u32::from(params.canonical_horizon_ms.is_some()),
            horizon_ms: params.canonical_horizon_ms.unwrap_or(0),
            tick_ms: tmf_scene::TICK_MS,
        };
        let mut raw = ptr::null_mut();
        let mut state = FvStateView::default();
        // SAFETY: all pointers point to live data of this stack frame.
        check("open sandbox", unsafe { sys::fv_sandbox_open(&options, &mut raw, &mut state) })?;
        Ok((Sandbox { raw }, state))
    }

    pub fn read_state(&self) -> SimResult<FvStateView> {
        let mut s = FvStateView::default();
        check("read state", unsafe { sys::fv_sandbox_read_state(self.raw, &mut s) })?;
        Ok(s)
    }

    pub fn read_wheels(&self) -> SimResult<sys::FvWheelSuspension> {
        let mut w = sys::FvWheelSuspension::default();
        check("read wheel suspension", unsafe { sys::fv_sandbox_read_wheels(self.raw, &mut w) })?;
        Ok(w)
    }

    /// Elapsed share of the running turbo; `None`: the library is older than ABI 12.
    pub fn turbo_progress(&self) -> Option<f32> {
        let mut p = 0.0;
        let api = sys::TurboApi::load()?;
        check("read turbo progress", unsafe { (api.progress)(self.raw, &mut p) }).ok()?;
        Some(p)
    }

    pub fn advance(&mut self, ticks: u32) -> SimResult<FvStateView> {
        let mut s = FvStateView::default();
        check("advance ticks", unsafe { sys::fv_sandbox_advance(self.raw, ticks, &mut s) })?;
        Ok(s)
    }

    pub fn remaining_ticks(&self) -> SimResult<u64> {
        let mut n = 0u64;
        check("read remaining ticks", unsafe { sys::fv_sandbox_remaining_ticks(self.raw, &mut n) })?;
        Ok(n)
    }

    pub fn set_horizon(&mut self, horizon_ms: u32) -> SimResult<FvStateView> {
        let mut s = FvStateView::default();
        check("set horizon", unsafe { sys::fv_sandbox_set_horizon(self.raw, horizon_ms, &mut s) })?;
        Ok(s)
    }

    pub fn capture(&self) -> SimResult<SavedState> {
        let mut raw = ptr::null_mut();
        check("capture state", unsafe { sys::fv_sandbox_capture(self.raw, &mut raw) })?;
        Ok(SavedState { raw })
    }

    pub fn restore(&mut self, state: &SavedState) -> SimResult<FvStateView> {
        let mut s = FvStateView::default();
        check("restore state", unsafe { sys::fv_sandbox_restore(self.raw, state.raw, &mut s) })?;
        Ok(s)
    }

    pub fn map_name(&self) -> SimResult<String> {
        let mut len = 0usize;
        let rc = unsafe { sys::fv_sandbox_map_name(self.raw, ptr::null_mut(), 0, &mut len) };
        if rc != sys::FV_OK && rc != sys::FV_ERR_BUFFER_TOO_SMALL {
            return Err(last_error("read map name", rc));
        }
        let mut buf = vec![0u8; len + 1];
        check("read map name", unsafe {
            sys::fv_sandbox_map_name(self.raw, buf.as_mut_ptr().cast(), buf.len(), &mut len)
        })?;
        buf.truncate(len);
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    pub fn read_inputs(&self) -> SimResult<Vec<FvInputEvent>> {
        let mut count = 0usize;
        let rc = unsafe { sys::fv_sandbox_read_inputs(self.raw, ptr::null_mut(), 0, &mut count) };
        if rc != sys::FV_OK && rc != sys::FV_ERR_BUFFER_TOO_SMALL {
            return Err(last_error("read inputs", rc));
        }
        let mut events = vec![FvInputEvent::default(); count];
        check("read inputs", unsafe {
            sys::fv_sandbox_read_inputs(self.raw, events.as_mut_ptr(), events.len(), &mut count)
        })?;
        events.truncate(count);
        Ok(events)
    }

    pub fn replace_inputs(&mut self, events: &[FvInputEvent]) -> SimResult<()> {
        check("replace inputs", unsafe {
            sys::fv_sandbox_replace_inputs(self.raw, events.as_ptr(), events.len())
        })
    }

    pub fn replace_input_window(&mut self, min_ms: i64, max_ms: i64, events: &[FvInputEvent]) -> SimResult<()> {
        check("replace input window", unsafe {
            sys::fv_sandbox_replace_input_window(self.raw, min_ms, max_ms, events.as_ptr(), events.len())
        })
    }

    pub fn car_ellipsoids(&self) -> SimResult<Vec<FvEllipsoid>> {
        let mut count = 0usize;
        let rc = unsafe { sys::fv_sandbox_car_ellipsoids(self.raw, ptr::null_mut(), 0, &mut count) };
        if rc != sys::FV_OK && rc != sys::FV_ERR_BUFFER_TOO_SMALL {
            return Err(last_error("read ellipsoids", rc));
        }
        let mut out = vec![FvEllipsoid::default(); count];
        check("read ellipsoids", unsafe {
            sys::fv_sandbox_car_ellipsoids(self.raw, out.as_mut_ptr(), out.len(), &mut count)
        })?;
        out.truncate(count);
        Ok(out)
    }

    /// Replaces pose and speeds between two ticks and returns the state afterwards.
    pub fn set_motion(&mut self, motion: &sys::FvBodyMotion) -> SimResult<FvStateView> {
        check("set car motion", unsafe { sys::fv_sandbox_set_motion(self.raw, motion) })?;
        self.read_state()
    }

    /// Portals `i` and `i ^ 1` lead to each other; none removes them. `Ok(false)`: the library is older than ABI 11.
    pub fn set_portals(&mut self, portals: &[sys::FvPortal]) -> SimResult<bool> {
        let Some(api) = sys::PortalApi::load() else { return Ok(false) };
        check("set portals", unsafe { (api.set)(self.raw, portals.as_ptr(), portals.len()) })?;
        Ok(true)
    }

    /// The portal the car reached through at the end of the last tick.
    pub fn portal_inside(&self) -> Option<usize> {
        let mut index = -1;
        let api = sys::PortalApi::load()?;
        check("read portal", unsafe { (api.inside)(self.raw, &mut index) }).ok()?;
        usize::try_from(index).ok()
    }

    /// Before every tick; none removes them. `Ok(false)`: the library is older than ABI 14.
    pub fn set_lifts(&mut self, lifts: &[sys::FvLift]) -> SimResult<bool> {
        let Some(api) = self.lift_api() else { return Ok(false) };
        check("set lifts", unsafe { (api.set)(self.raw, lifts.as_ptr(), lifts.len()) })?;
        Ok(true)
    }

    /// The lift that carries the car.
    pub fn lift_under(&self) -> Option<usize> {
        let mut index = -1;
        let api = self.lift_api()?;
        check("read lift", unsafe { (api.under)(self.raw, &mut index) }).ok()?;
        usize::try_from(index).ok()
    }

    /// Asked for every tick, so looked up once.
    fn lift_api(&self) -> Option<sys::LiftApi> {
        static API: std::sync::OnceLock<Option<sys::LiftApi>> = std::sync::OnceLock::new();
        *API.get_or_init(sys::LiftApi::load)
    }

    /// Mass, inertia and centre of mass from the vehicle tuning of the loaded pack.
    pub fn body_params(&self) -> SimResult<sys::FvBodyParams> {
        let mut p = sys::FvBodyParams::default();
        check("read body parameters", unsafe { sys::fv_sandbox_body_params(self.raw, &mut p) })?;
        Ok(p)
    }

    pub fn collision_triangle_count(&self) -> SimResult<usize> {
        let mut n = 0usize;
        check("count collision triangles", unsafe {
            sys::fv_sandbox_collision_triangle_count(self.raw, &mut n)
        })?;
        Ok(n)
    }

    pub fn collision_triangles(&self) -> SimResult<Vec<sys::FvCollisionTriangle>> {
        let api = sys::TrianglesApi::load().ok_or_else(|| SimError("this physics library cannot tell its triangles".into()))?;
        let mut all = vec![sys::FvCollisionTriangle::default(); self.collision_triangle_count()?];
        let mut n = 0usize;
        check("read collision triangles", unsafe { (api.read)(self.raw, all.as_mut_ptr(), all.len(), &mut n) })?;
        all.truncate(n);
        Ok(all)
    }

    pub fn render_scene(&self) -> SimResult<RenderSceneHandle> {
        let mut raw = ptr::null_mut();
        check("read render scene", unsafe { sys::fv_sandbox_render_scene(self.raw, &mut raw) })?;
        Ok(RenderSceneHandle { raw })
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        unsafe { sys::fv_sandbox_free(self.raw) };
    }
}

/// Opaque, complete runtime state (valid only within the same process/build).
pub struct SavedState {
    raw: *mut sys::FvSavedState,
}

// SAFETY: immutable clone (FV holds it via shared_ptr<const>), no thread affinity.
unsafe impl Send for SavedState {}

impl Drop for SavedState {
    fn drop(&mut self) {
        unsafe { sys::fv_saved_state_free(self.raw) };
    }
}

/// Immutable render scene of the track (ownership shared with the sandbox).
pub struct RenderSceneHandle {
    raw: *mut sys::FvRenderScene,
}

pub struct MeshView<'a> {
    pub vertices: &'a [FvRenderVertex],
    pub indices: &'a [u32],
    pub raw: sys::FvRenderMeshView,
}

pub struct MaterialInfo {
    pub source_path: String,
    pub bitmap_paths: Vec<String>,
    /// Parallel to `bitmap_paths`.
    pub sampler_names: Vec<String>,
    pub shader_flags: u32,
    pub surface_material_id: u8,
    pub water: bool,
}

impl RenderSceneHandle {
    pub fn counts(&self) -> sys::FvRenderSceneCounts {
        let mut c = sys::FvRenderSceneCounts::default();
        // Can only fail on NULL arguments.
        unsafe { sys::fv_render_scene_counts(self.raw, &mut c) };
        c
    }

    pub fn mesh(&self, index: usize) -> SimResult<MeshView<'_>> {
        let mut m = std::mem::MaybeUninit::<sys::FvRenderMeshView>::zeroed();
        check("read mesh", unsafe { sys::fv_render_scene_mesh(self.raw, index, m.as_mut_ptr()) })?;
        let m = unsafe { m.assume_init() };
        // SAFETY: pointers point into the scene held by the handle; lifetime bound to &self.
        let vertices = unsafe { slice_or_empty(m.vertices, m.vertex_count) };
        let indices = unsafe { slice_or_empty(m.indices, m.index_count) };
        Ok(MeshView { vertices, indices, raw: m })
    }

    pub fn material(&self, index: usize) -> SimResult<MaterialInfo> {
        let mut m = std::mem::MaybeUninit::<sys::FvRenderMaterialView>::zeroed();
        check("read material", unsafe { sys::fv_render_scene_material(self.raw, index, m.as_mut_ptr()) })?;
        let m = unsafe { m.assume_init() };
        let mut bitmap_paths = Vec::with_capacity(m.bitmap_count);
        let mut sampler_names = Vec::with_capacity(m.bitmap_count);
        for b in 0..m.bitmap_count {
            let mut v = std::mem::MaybeUninit::<sys::FvMaterialBitmapView>::zeroed();
            check("read material bitmap", unsafe {
                sys::fv_render_scene_material_bitmap(self.raw, index, b, v.as_mut_ptr())
            })?;
            let v = unsafe { v.assume_init() };
            bitmap_paths.push(unsafe { cstr(v.source_path) });
            sampler_names.push(unsafe { cstr(v.sampler_name) });
        }
        Ok(MaterialInfo {
            source_path: unsafe { cstr(m.source_path) },
            bitmap_paths,
            sampler_names,
            shader_flags: m.shader_flags,
            surface_material_id: m.surface_material_id,
            water: m.water != 0,
        })
    }

    pub fn instance(&self, index: usize) -> SimResult<sys::FvRenderInstanceView> {
        let mut v = std::mem::MaybeUninit::<sys::FvRenderInstanceView>::zeroed();
        check("read instance", unsafe { sys::fv_render_scene_instance(self.raw, index, v.as_mut_ptr()) })?;
        Ok(unsafe { v.assume_init() })
    }

    /// Block name and collection the instance was placed from (empty for non-block geometry).
    pub fn instance_provenance(&self, index: usize) -> SimResult<(String, String)> {
        let v = self.instance(index)?;
        // SAFETY: the strings live in the scene held by this handle.
        Ok(unsafe { (cstr(v.block_name), cstr(v.collection)) })
    }

    pub fn sprite_count(&self) -> usize {
        let mut n = 0usize;
        unsafe { sys::fv_render_scene_sprite_count(self.raw, &mut n) };
        n
    }

    /// The batch view and its vertices (copied out of the scene).
    pub fn sprite(
        &self,
        index: usize,
    ) -> SimResult<(sys::FvSpriteBatchView, Vec<sys::FvSpriteVertex>, String)> {
        let mut v = std::mem::MaybeUninit::<sys::FvSpriteBatchView>::zeroed();
        check("read sprite", unsafe {
            sys::fv_render_scene_sprite(self.raw, index, v.as_mut_ptr())
        })?;
        let v = unsafe { v.assume_init() };
        // SAFETY: the array lives in the scene held by this handle and has `vertex_count` elements.
        let vertices = if v.vertex_count == 0 || v.vertices.is_null() {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(v.vertices, v.vertex_count) }.to_vec()
        };
        let name = unsafe { cstr(v.block_name) };
        Ok((v, vertices, name))
    }

    pub fn linked_solid_count(&self) -> usize {
        let mut n = 0usize;
        unsafe { sys::fv_render_scene_linked_solid_count(self.raw, &mut n) };
        n
    }

    /// The view with its solid path and name (copied out of the scene).
    pub fn linked_solid(&self, index: usize) -> SimResult<(sys::FvLinkedSolidView, String, String, String)> {
        let mut v = std::mem::MaybeUninit::<sys::FvLinkedSolidView>::zeroed();
        check("read link", unsafe { sys::fv_render_scene_linked_solid(self.raw, index, v.as_mut_ptr()) })?;
        let v = unsafe { v.assume_init() };
        // SAFETY: the strings live in the scene held by this handle.
        let (path, name, block) = unsafe { (cstr(v.solid_path), cstr(v.name), cstr(v.block_name)) };
        Ok((v, path, name, block))
    }

    /// Race triggers with their block names; none from a library that does not know them.
    pub fn triggers(&self) -> SimResult<Vec<(sys::FvTriggerView, Vec<[[f32; 3]; 3]>, String)>> {
        let Some(api) = sys::TriggerApi::load() else { return Ok(Vec::new()) };
        let mut n = 0usize;
        check("count triggers", unsafe { (api.count)(self.raw, &mut n) })?;
        (0..n)
            .map(|i| {
                let mut v = std::mem::MaybeUninit::<sys::FvTriggerView>::zeroed();
                check("read trigger", unsafe { (api.get)(self.raw, i, v.as_mut_ptr()) })?;
                let v = unsafe { v.assume_init() };
                // SAFETY: nine floats per triangle, like the name in the scene held by this handle; an empty array may
                // have no address.
                let triangles = if v.positions.is_null() { Vec::new() } else { unsafe { std::slice::from_raw_parts(v.positions.cast::<[[f32; 3]; 3]>(), v.triangle_count) }.to_vec() };
                Ok((v, triangles, unsafe { cstr(v.block_name) }))
            })
            .collect()
    }

    pub fn corpus_count(&self) -> usize {
        let mut n = 0usize;
        unsafe { sys::fv_render_scene_corpus_count(self.raw, &mut n) };
        n
    }

    pub fn corpus(&self, index: usize) -> SimResult<(sys::FvLightmapCorpusView, String)> {
        let mut v = std::mem::MaybeUninit::<sys::FvLightmapCorpusView>::zeroed();
        check("read corpus", unsafe { sys::fv_render_scene_corpus(self.raw, index, v.as_mut_ptr()) })?;
        let v = unsafe { v.assume_init() };
        let path = unsafe { cstr(v.solid_path) };
        Ok((v, path))
    }

    /// `None`: the instance belongs to no corpus.
    pub fn instance_corpus(&self, index: usize) -> SimResult<Option<u32>> {
        let mut c = -1i32;
        check("read instance corpus", unsafe { sys::fv_render_scene_instance_corpus(self.raw, index, &mut c) })?;
        Ok(u32::try_from(c).ok())
    }

    /// All texture coordinate sets of a mesh; a missing set is empty.
    pub fn mesh_uv_sets(&self, mesh: usize) -> SimResult<Vec<&[[f32; 2]]>> {
        let mut n = 0usize;
        check("count UV sets", unsafe { sys::fv_render_scene_mesh_uv_set_count(self.raw, mesh, &mut n) })?;
        (0..n)
            .map(|k| {
                let (mut p, mut count) = (ptr::null::<f32>(), 0usize);
                check("read UV set", unsafe {
                    sys::fv_render_scene_mesh_uv_set(self.raw, mesh, k, &mut p, &mut count)
                })?;
                // SAFETY: `count` u/v pairs owned by the scene handle, lifetime bound to &self.
                Ok(unsafe { slice_or_empty(p.cast::<[f32; 2]>(), count) })
            })
            .collect()
    }

    pub fn diagnostic(&self, index: usize) -> SimResult<(u32, String)> {
        let mut code = 0u32;
        let mut msg: *const c_char = ptr::null();
        check("read diagnostic", unsafe {
            sys::fv_render_scene_diagnostic(self.raw, index, &mut code, &mut msg)
        })?;
        Ok((code, unsafe { cstr(msg) }))
    }
}

unsafe fn slice_or_empty<'a, T>(p: *const T, n: usize) -> &'a [T] {
    if p.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p, n) } }
}

impl Drop for RenderSceneHandle {
    fn drop(&mut self) {
        unsafe { sys::fv_render_scene_free(self.raw) };
    }
}

fn packs_cstring(packs_dir: &Path) -> SimResult<CString> {
    let packs = packs_dir
        .to_str()
        .ok_or_else(|| SimError(format!("packs path is not UTF-8: {}", packs_dir.display())))?;
    CString::new(packs).map_err(|_| SimError("packs path contains NUL".into()))
}

/// Visible car model from the vehicle solid in the packs; independent of the sandbox.
pub struct VehicleModelHandle {
    raw: *mut sys::FvVehicleModel,
}

// SAFETY: immutable after loading, no thread affinity.
unsafe impl Send for VehicleModelHandle {}
unsafe impl Sync for VehicleModelHandle {}

impl VehicleModelHandle {
    /// `vehicle_model` as in `FvStateView::vehicle_model`.
    pub fn load(packs_dir: &Path, vehicle_model: u8) -> SimResult<Self> {
        let packs = packs_cstring(packs_dir)?;
        let mut raw = ptr::null_mut();
        check("load car model", unsafe { sys::fv_vehicle_model_load(packs.as_ptr(), vehicle_model, &mut raw) })?;
        Ok(VehicleModelHandle { raw })
    }

    pub fn counts(&self) -> sys::FvVehicleModelCounts {
        let mut c = sys::FvVehicleModelCounts::default();
        unsafe { sys::fv_vehicle_model_counts(self.raw, &mut c) };
        c
    }

    pub fn mesh(&self, index: usize) -> SimResult<MeshView<'_>> {
        let mut m = std::mem::MaybeUninit::<sys::FvRenderMeshView>::zeroed();
        check("read car mesh", unsafe { sys::fv_vehicle_model_mesh(self.raw, index, m.as_mut_ptr()) })?;
        let m = unsafe { m.assume_init() };
        // SAFETY: points into the model owned by this handle; lifetime bound to &self.
        let vertices = unsafe { slice_or_empty(m.vertices, m.vertex_count) };
        let indices = unsafe { slice_or_empty(m.indices, m.index_count) };
        Ok(MeshView { vertices, indices, raw: m })
    }

    pub fn material(&self, index: usize) -> SimResult<MaterialInfo> {
        let mut m = std::mem::MaybeUninit::<sys::FvRenderMaterialView>::zeroed();
        check("read car material", unsafe { sys::fv_vehicle_model_material(self.raw, index, m.as_mut_ptr()) })?;
        let m = unsafe { m.assume_init() };
        let mut bitmap_paths = Vec::with_capacity(m.bitmap_count);
        let mut sampler_names = Vec::with_capacity(m.bitmap_count);
        for b in 0..m.bitmap_count {
            let mut v = std::mem::MaybeUninit::<sys::FvMaterialBitmapView>::zeroed();
            check("read car material bitmap", unsafe {
                sys::fv_vehicle_model_material_bitmap(self.raw, index, b, v.as_mut_ptr())
            })?;
            let v = unsafe { v.assume_init() };
            bitmap_paths.push(unsafe { cstr(v.source_path) });
            sampler_names.push(unsafe { cstr(v.sampler_name) });
        }
        Ok(MaterialInfo {
            source_path: unsafe { cstr(m.source_path) },
            bitmap_paths,
            sampler_names,
            shader_flags: m.shader_flags,
            surface_material_id: m.surface_material_id,
            water: m.water != 0,
        })
    }

    pub fn part(&self, index: usize) -> SimResult<(sys::FvVehiclePartView, String)> {
        let mut v = std::mem::MaybeUninit::<sys::FvVehiclePartView>::zeroed();
        check("read car part", unsafe { sys::fv_vehicle_model_part(self.raw, index, v.as_mut_ptr()) })?;
        let v = unsafe { v.assume_init() };
        let name = unsafe { cstr(v.tree_name) };
        Ok((v, name))
    }

    pub fn wheel(&self, index: usize) -> SimResult<(sys::FvVehicleWheelView, String)> {
        let mut v = std::mem::MaybeUninit::<sys::FvVehicleWheelView>::zeroed();
        check("read wheel", unsafe { sys::fv_vehicle_model_wheel(self.raw, index, v.as_mut_ptr()) })?;
        let v = unsafe { v.assume_init() };
        let name = unsafe { cstr(v.tree_name) };
        Ok((v, name))
    }

    pub fn visual_tuning(&self) -> sys::FvVehicleVisualTuning {
        let mut t = sys::FvVehicleVisualTuning::default();
        unsafe { sys::fv_vehicle_model_visual_tuning(self.raw, &mut t) };
        t
    }

    pub fn diagnostics(&self) -> Vec<String> {
        (0..self.counts().diagnostics)
            .filter_map(|i| {
                let mut msg: *const c_char = ptr::null();
                (unsafe { sys::fv_vehicle_model_diagnostic(self.raw, i, &mut msg) } == sys::FV_OK)
                    .then(|| unsafe { cstr(msg) })
            })
            .collect()
    }

    /// Tree of the solid as text, for diagnostics.
    pub fn tree_dump(&self) -> String {
        unsafe { cstr(sys::fv_vehicle_model_tree_dump(self.raw)) }
    }
}

impl Drop for VehicleModelHandle {
    fn drop(&mut self) {
        unsafe { sys::fv_vehicle_model_free(self.raw) };
    }
}

/// FV race camera profiles Race, Race2, Race3 with their own copy of the track collision.
pub struct CameraRig {
    raw: *mut sys::FvCameraRig,
}

// SAFETY: owns its state, no thread affinity.
unsafe impl Send for CameraRig {}

impl CameraRig {
    pub fn open(sandbox: Option<&Sandbox>, packs_dir: &Path, vehicle_model: u8) -> SimResult<Self> {
        let packs = packs_cstring(packs_dir)?;
        let sb = sandbox.map_or(ptr::null(), |s| s.raw.cast_const());
        let mut raw = ptr::null_mut();
        check("load cameras", unsafe { sys::fv_camera_rig_open(sb, packs.as_ptr(), vehicle_model, &mut raw) })?;
        Ok(CameraRig { raw })
    }

    /// (resource count, selected resource name); count 0 = profile missing.
    pub fn profile(&self, profile: u32) -> SimResult<(usize, String)> {
        let mut count = 0usize;
        let mut name: *const c_char = ptr::null();
        check("read camera profile", unsafe { sys::fv_camera_rig_profile(self.raw, profile, &mut count, &mut name) })?;
        Ok((count, unsafe { cstr(name) }))
    }

    pub fn reset(&mut self, state: &FvStateView) -> SimResult<()> {
        let state = camera_input(state);
        check("reset cameras", unsafe { sys::fv_camera_rig_reset(self.raw, &state) })
    }

    pub fn update(&mut self, state: &FvStateView) -> SimResult<[sys::FvCameraPose; sys::FV_CAMERA_PROFILE_COUNT]> {
        let state = camera_input(state);
        let mut out = [sys::FvCameraPose::default(); sys::FV_CAMERA_PROFILE_COUNT];
        check("update cameras", unsafe { sys::fv_camera_rig_update(self.raw, &state, out.as_mut_ptr()) })?;
        Ok(out)
    }
}

/// The camera controllers read the car rotation as the inverse of what the simulation reports (their matrices are
/// row-vector, ours column-vector). Passed as is, the camera stands in front of a car that does not face +Z or -Z
/// (measured: car heading 90 deg gave a camera heading of -90 deg), so the rotation goes in conjugated.
fn camera_input(state: &FvStateView) -> FvStateView {
    let mut s = *state;
    let [x, y, z, w] = s.car.rotation;
    s.car.rotation = [-x, -y, -z, w];
    s
}

impl Drop for CameraRig {
    fn drop(&mut self) {
        unsafe { sys::fv_camera_rig_free(self.raw) };
    }
}

#[cfg(test)]
mod camera_input_tests {
    use super::*;

    #[test]
    fn camera_gets_the_conjugated_rotation() {
        let mut s = FvStateView::default();
        s.car.rotation = [0.1, 0.2, 0.3, 0.9];
        s.car.position = [1.0, 2.0, 3.0];
        let c = camera_input(&s);
        assert_eq!(c.car.rotation, [-0.1, -0.2, -0.3, 0.9]);
        assert_eq!(c.car.position, [1.0, 2.0, 3.0]);
    }
}
