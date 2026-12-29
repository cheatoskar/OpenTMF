//! Own collision mesh in place of the loaded track's (experiment `track3d`) or beside it (own blocks, [`crate::addition`]).

use std::cell::Cell;
use std::ptr;

use tmf_physics_sys as sys;
use tmf_scene::{SimError, SimResult};

/// Triangles for the physics. Contacts are one-sided: the face is the side from which the corners run
/// counter-clockwise. Limits: `fv_set_static_mesh` in `fv_shim.h`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StaticMesh {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// `EPlugSurfaceMaterialId` per triangle.
    pub surfaces: Vec<u8>,
    /// Ascending exclusive triangle ends, at most 1024 triangles each.
    pub chunk_ends: Vec<u32>,
    pub start_position: [f32; 3],
    /// Car axes in the world: left, up, forward.
    pub start_axes: [[f32; 3]; 3],
}

thread_local! {
    static REPLACED: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread is within [`with_static_mesh`].
pub(crate) fn replaces_track() -> bool {
    REPLACED.get()
}

struct Cleared;

impl Drop for Cleared {
    fn drop(&mut self) {
        // SAFETY: NULL is allowed and only removes the mesh of this thread.
        unsafe { sys::fv_set_static_mesh(ptr::null()) };
        REPLACED.set(false);
    }
}

/// Runs `open`; every simulation it opens on this thread collides with `mesh` instead of its track.
pub fn with_static_mesh<T>(mesh: &StaticMesh, open: impl FnOnce() -> SimResult<T>) -> SimResult<T> {
    set(mesh, sys::fv_set_static_mesh, || {
        REPLACED.set(true);
        open()
    })
}

/// Runs `open`; every simulation it opens on this thread collides with its track and with `mesh`.
pub(crate) fn with_added_mesh<T>(mesh: &StaticMesh, open: impl FnOnce() -> SimResult<T>) -> SimResult<T> {
    let api = sys::AddedMeshApi::load().ok_or_else(|| SimError("the physics library (fv_shim) is too old for the own blocks of this track".into()))?;
    set(mesh, api.set, open)
}

fn set<T>(mesh: &StaticMesh, function: unsafe extern "C" fn(*const sys::FvStaticMesh) -> i32, open: impl FnOnce() -> SimResult<T>) -> SimResult<T> {
    if mesh.surfaces.len() != mesh.triangles.len() {
        return Err(SimError("static mesh: one surface per triangle expected".into()));
    }
    let raw = sys::FvStaticMesh {
        positions: mesh.positions.as_ptr().cast(),
        vertex_count: mesh.positions.len(),
        indices: mesh.triangles.as_ptr().cast(),
        surfaces: mesh.surfaces.as_ptr(),
        triangle_count: mesh.triangles.len(),
        chunk_ends: mesh.chunk_ends.as_ptr(),
        chunk_count: mesh.chunk_ends.len(),
        spawn_basis_x: mesh.start_axes[0],
        spawn_basis_y: mesh.start_axes[1],
        spawn_basis_z: mesh.start_axes[2],
        spawn_translation: mesh.start_position,
    };
    let _cleared = Cleared;
    // SAFETY: the arrays live until the call returns, with the lengths given; the shim checks and copies them.
    let code = unsafe { function(&raw) };
    if code != sys::FV_OK {
        return Err(crate::sandbox::last_error("set static mesh", code));
    }
    open()
}
