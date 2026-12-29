//! Raw FFI declarations for `fv_shim.dll` (see `cpp/fv_shim/fv_shim.h`).
//!
//! Everything here is `unsafe` and mirrors the C headers one to one. The safe API lives in
//! `tmf-physics`. The test `struct_sizes_match_shim` checks structure sizes against the DLL.

#![allow(non_camel_case_types)]

use std::ffi::{CStr, c_char, c_void};

pub const FV_SHIM_ABI_VERSION: u32 = 18;

pub const FV_OK: i32 = 0;
pub const FV_ERR_INVALID_SANDBOX: i32 = 1;
pub const FV_ERR_INVALID_REQUEST: i32 = 2;
pub const FV_ERR_REPLAY_LOADING: i32 = 3;
pub const FV_ERR_MAP_LOADING: i32 = 4;
pub const FV_ERR_SIMULATION: i32 = 5;
pub const FV_ERR_INCOMPATIBLE_STATE: i32 = 6;
pub const FV_ERR_ALLOCATION: i32 = 7;
pub const FV_ERR_UNEXPECTED: i32 = 8;
pub const FV_ERR_INVALID_ARGUMENT: i32 = 100;
pub const FV_ERR_ASSET_SOURCE: i32 = 101;
pub const FV_ERR_BUFFER_TOO_SMALL: i32 = 102;
pub const FV_ERR_OUT_OF_RANGE: i32 = 103;

pub const FV_BACKEND_REFERENCE: u32 = 0;
pub const FV_BACKEND_OPTIMIZED_CPU: u32 = 1;

pub const FV_ACTION_UNMAPPED: u8 = 0;
pub const FV_ACTION_ACCELERATE: u8 = 1;
pub const FV_ACTION_GAS: u8 = 2;
pub const FV_ACTION_BRAKE: u8 = 3;
pub const FV_ACTION_STEER: u8 = 4;
pub const FV_ACTION_STEER_LEFT: u8 = 5;
pub const FV_ACTION_STEER_RIGHT: u8 = 6;
pub const FV_ACTION_RACE_RUNNING: u8 = 7;
pub const FV_ACTION_FINISH_LINE: u8 = 8;
pub const FV_ACTION_RESPAWN: u8 = 9;

pub const FV_VALUE_NONE: u8 = 0;
pub const FV_VALUE_SWITCH: u8 = 1;
pub const FV_VALUE_ANALOG: u8 = 2;
pub const FV_SWITCH_RELEASED: u8 = 0;
pub const FV_SWITCH_PRESSED: u8 = 1;
pub const FV_SWITCH_NONCANONICAL: u8 = 2;

pub const FV_ANALOG_SCALE: i32 = 65536;

pub const FV_STRUCT_OPEN_OPTIONS: u32 = 0;
pub const FV_STRUCT_INPUT_EVENT: u32 = 1;
pub const FV_STRUCT_CAR_STATE: u32 = 2;
pub const FV_STRUCT_STATE_VIEW: u32 = 3;
pub const FV_STRUCT_ELLIPSOID: u32 = 4;
pub const FV_STRUCT_RENDER_VERTEX: u32 = 5;
pub const FV_STRUCT_RENDER_SUBSET: u32 = 6;
pub const FV_STRUCT_RENDER_SCENE_COUNTS: u32 = 7;
pub const FV_STRUCT_RENDER_MESH_VIEW: u32 = 8;
pub const FV_STRUCT_RENDER_MATERIAL_VIEW: u32 = 9;
pub const FV_STRUCT_MATERIAL_BITMAP_VIEW: u32 = 10;
pub const FV_STRUCT_RENDER_INSTANCE_VIEW: u32 = 11;
pub const FV_STRUCT_VEHICLE_MODEL_COUNTS: u32 = 12;
pub const FV_STRUCT_VEHICLE_PART_VIEW: u32 = 13;
pub const FV_STRUCT_VEHICLE_WHEEL_VIEW: u32 = 14;
pub const FV_STRUCT_VEHICLE_VISUAL_TUNING: u32 = 15;
pub const FV_STRUCT_CAMERA_POSE: u32 = 16;
pub const FV_STRUCT_LIGHTMAP_CORPUS_VIEW: u32 = 17;
pub const FV_STRUCT_SPRITE_VERTEX: u32 = 18;
pub const FV_STRUCT_SPRITE_BATCH_VIEW: u32 = 19;
pub const FV_STRUCT_TRIGGER_VIEW: u32 = 20;

pub const FV_ROLE_START: u32 = 0;
pub const FV_ROLE_FINISH: u32 = 1;
pub const FV_ROLE_CHECKPOINT: u32 = 2;
pub const FV_ROLE_NONE: u32 = 3;
pub const FV_ROLE_START_FINISH: u32 = 4;

/// Body part (not attached to a wheel).
pub const FV_WHEEL_NONE: i32 = -1;

pub const FV_CAMERA_RACE: u32 = 0;
pub const FV_CAMERA_RACE2: u32 = 1;
pub const FV_CAMERA_RACE3: u32 = 2;
pub const FV_CAMERA_PROFILE_COUNT: usize = 3;

#[repr(C)]
pub struct FvSandbox {
    _private: [u8; 0],
}
#[repr(C)]
pub struct FvSavedState {
    _private: [u8; 0],
}
#[repr(C)]
pub struct FvRenderScene {
    _private: [u8; 0],
}
#[repr(C)]
pub struct FvVehicleModel {
    _private: [u8; 0],
}
#[repr(C)]
pub struct FvCameraRig {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvOpenOptions {
    pub packs_dir_utf8: *const c_char,
    pub scenario_bytes: *const u8,
    pub scenario_len: usize,
    pub scenario_name_utf8: *const c_char,
    pub backend: u32,
    pub canonical: u32,
    pub horizon_ms: u32,
    pub tick_ms: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FvInputEvent {
    pub time_ms: i32,
    pub action: u8,
    pub kind: u8,
    pub switch_state: u8,
    pub reserved: u8,
    pub analog: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FvCarState {
    pub rotation: [f32; 4],
    pub position: [f32; 3],
    pub linear_speed: [f32; 3],
    pub angular_speed: [f32; 3],
    pub force: [f32; 3],
    pub torque: [f32; 3],
    pub local_speed: [f32; 3],
    pub camera_support_up: [f32; 3],
    pub signed_speed: f32,
    pub turbo: f32,
    pub camera_flight_transition: f32,
    pub rpm: f32,
    pub turning_rate: f32,
    pub turbo_boost_factor: f32,
    pub gear: i32,
    pub turbo_type: u32,
    pub wheel_surface: [u16; 4],
    pub wheel_contact: [u8; 4],
    pub wheel_has_surface: [u8; 4],
    pub wheel_sliding: [u8; 4],
    pub burning: u8,
    pub gear_changed: u8,
    pub free_wheeling: u8,
    pub lateral_contact: u8,
    pub sliding: u8,
    pub reserved: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FvStateView {
    pub tick: u64,
    pub time_ms: u64,
    pub duration_ms: u64,
    pub car: FvCarState,
    pub accelerate: f32,
    pub brake: f32,
    pub steering: f32,
    pub checkpoints_collected: u32,
    pub checkpoints_total: u32,
    pub completed_laps: u32,
    pub total_laps: u32,
    pub respawn_count: u32,
    pub finish_time_ms: u32,
    pub stunts_score: u32,
    pub accepted_checkpoint_events: u32,
    pub race_completed: u8,
    pub has_finish_time: u8,
    pub has_finish_estimate: u8,
    pub has_stunts_score: u8,
    pub map_environment: u8,
    pub vehicle_model: u8,
    pub reserved: [u8; 2],
    pub finish_lower_ns: u64,
    pub finish_upper_ns: u64,
    pub finish_estimated_ns: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FvEllipsoid {
    pub rotation: [f32; 4],
    pub center: [f32; 3],
    pub radii: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FvRenderVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub tangent: [f32; 4],
    pub color: [f32; 4],
    pub uv0: [f32; 2],
    pub uv1: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FvRenderSubset {
    pub index_offset: u32,
    pub index_count: u32,
    pub material_slot: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FvRenderSceneCounts {
    pub meshes: usize,
    pub materials: usize,
    pub instances: usize,
    pub diagnostics: usize,
    pub total_vertices: usize,
    pub total_indices: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvRenderMeshView {
    pub id: u64,
    pub vertices: *const FvRenderVertex,
    pub vertex_count: usize,
    pub indices: *const u32,
    pub index_count: usize,
    pub subsets: *const FvRenderSubset,
    pub subset_count: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub has_normals: u8,
    pub has_tangents: u8,
    pub has_vertex_colors: u8,
    pub has_uv0: u8,
    pub has_uv1: u8,
    pub reserved: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvRenderMaterialView {
    pub id: u64,
    pub source_path: *const c_char,
    pub model_path: *const c_char,
    pub shader_path: *const c_char,
    pub bitmap_count: usize,
    pub shader_flags: u32,
    pub surface_material_id: u8,
    pub water: u8,
    pub cube_map: u8,
    pub render_target: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvMaterialBitmapView {
    pub sampler_name: *const c_char,
    pub source_path: *const c_char,
    pub bitmap_class_id: u32,
    pub render_class_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvRenderInstanceView {
    pub id: u64,
    pub mesh_index: u32,
    pub material_index: u32,
    pub basis_x: [f32; 3],
    pub basis_y: [f32; 3],
    pub basis_z: [f32; 3],
    pub translation: [f32; 3],
    pub lod_level: u32,
    pub lod_far_distance: f32,
    pub purpose: u8,
    pub render_layer: u8,
    pub visible: u8,
    pub casts_shadows: u8,
    pub block_name: *const c_char,
    pub collection: *const c_char,
}

/// One billboard of a sprite batch; see `fv_shim.h` (ABI 5).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FvSpriteVertex {
    pub position: [f32; 3],
    pub size: f32,
    pub frame: u32,
    pub extra: f32,
    pub color: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvSpriteBatchView {
    pub material_index: u32,
    pub basis_x: [f32; 3],
    pub basis_y: [f32; 3],
    pub basis_z: [f32; 3],
    pub translation: [f32; 3],
    pub lod_level: u32,
    pub lod_far_distance: f32,
    pub purpose: u8,
    pub visible: u8,
    pub casts_shadows: u8,
    pub reserved: u8,
    pub atlas_columns: u32,
    pub atlas_rows: u32,
    pub flags: u32,
    pub scale: f32,
    pub vertex_count: usize,
    pub vertices: *const FvSpriteVertex,
    pub block_name: *const c_char,
}

/// One linked mobil (ABI 8); see `fv_shim.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvLinkedSolidView {
    pub basis_x: [f32; 3],
    pub basis_y: [f32; 3],
    pub basis_z: [f32; 3],
    pub translation: [f32; 3],
    pub solid_path: *const c_char,
    pub name: *const c_char,
    pub block_name: *const c_char,
}

/// One race trigger (ABI 10); see `fv_shim.h`. Read through [`TriggerApi`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvTriggerView {
    pub positions: *const f32,
    pub triangle_count: usize,
    pub block_name: *const c_char,
    pub spawn_basis_x: [f32; 3],
    pub spawn_basis_y: [f32; 3],
    pub spawn_basis_z: [f32; 3],
    pub spawn_translation: [f32; 3],
    pub role: u32,
    pub has_spawn: u32,
}

/// One placed static solid (TM corpus); see `fv_shim.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvLightmapCorpusView {
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    pub tile_count_u: u32,
    pub tile_count_known: u8,
    pub outside: u8,
    pub has_lightmap: u8,
    pub purpose: u8,
    pub solid_path: *const c_char,
    pub scene_object_id: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FvVehicleModelCounts {
    pub meshes: usize,
    pub materials: usize,
    pub parts: usize,
    pub wheels: usize,
    pub diagnostics: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvVehiclePartView {
    pub mesh_index: u32,
    pub material_index: u32,
    /// [`FV_WHEEL_NONE`] or wheel index 0..3 (FL, FR, RR, RL).
    pub wheel: i32,
    pub basis_x: [f32; 3],
    pub basis_y: [f32; 3],
    pub basis_z: [f32; 3],
    pub translation: [f32; 3],
    pub lod_level: u32,
    pub lod_far_distance: f32,
    pub visible: u8,
    pub casts_shadows: u8,
    /// 1 = tyre/rim; 0 on wheel parts = hub/guard (steers, does not spin).
    pub spins: u8,
    /// ABI 7: part below the "<lod>Body" tree.
    pub body: u8,
    pub tree_name: *const c_char,
    pub body_pivot: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvVehicleWheelView {
    pub rest_translation: [f32; 3],
    pub surface_translation: [f32; 3],
    pub rolling_radius: f32,
    pub visual_radius: f32,
    pub front: u8,
    pub reserved: [u8; 3],
    pub tree_name: *const c_char,
    pub surface_name: *const c_char,
}

/// Damper state (ABI 4) and slip ratio (ABI 6) per wheel (FL, FR, RR, RL) after the last tick.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FvWheelSuspension {
    pub damper_absorb: [f32; 4],
    pub rest_absorb: f32,
    /// ABI 6: lateral slip per wheel, see `fv_shim.h`.
    pub slip_ratio: [f32; 4],
    pub slip_speed: [f32; 4],
    /// ABI 7: feedback springs that tilt the driver's head in the game, see `fv_shim.h`.
    pub body_side_spring: f32,
    pub body_forward_spring: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FvVehicleVisualTuning {
    pub default_max_steer_deg: f32,
    pub steer_curve_key_count: u32,
    pub steer_curve_linear: u32,
    pub steer_curve_x: [f32; 16],
    pub steer_curve_y: [f32; 16],
    pub wheel_speed_base: f32,
    pub wheel_speed_scale: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FvCameraPose {
    pub position: [f32; 3],
    /// Camera -> world, looking along local +Z with +Y up.
    pub rotation: [f32; 4],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub fov_deg: f32,
    pub lens_param1: f32,
    pub lens_param2: f32,
    pub near_clip: f32,
    pub far_clip: f32,
    pub valid: u8,
    pub reserved: [u8; 3],
}

unsafe extern "C" {
    pub fn fv_vehicle_model_load(
        packs_dir_utf8: *const c_char,
        vehicle_model: u8,
        out_model: *mut *mut FvVehicleModel,
    ) -> i32;
    pub fn fv_vehicle_model_free(model: *mut FvVehicleModel);
    pub fn fv_vehicle_model_counts(model: *const FvVehicleModel, out: *mut FvVehicleModelCounts) -> i32;
    pub fn fv_vehicle_model_mesh(model: *const FvVehicleModel, index: usize, out: *mut FvRenderMeshView) -> i32;
    pub fn fv_vehicle_model_material(model: *const FvVehicleModel, index: usize, out: *mut FvRenderMaterialView)
    -> i32;
    pub fn fv_vehicle_model_material_bitmap(
        model: *const FvVehicleModel,
        material: usize,
        bitmap: usize,
        out: *mut FvMaterialBitmapView,
    ) -> i32;
    pub fn fv_vehicle_model_part(model: *const FvVehicleModel, index: usize, out: *mut FvVehiclePartView) -> i32;
    pub fn fv_vehicle_model_wheel(model: *const FvVehicleModel, index: usize, out: *mut FvVehicleWheelView) -> i32;
    pub fn fv_vehicle_model_visual_tuning(model: *const FvVehicleModel, out: *mut FvVehicleVisualTuning) -> i32;
    pub fn fv_vehicle_model_diagnostic(
        model: *const FvVehicleModel,
        index: usize,
        out_message: *mut *const c_char,
    ) -> i32;
    pub fn fv_vehicle_model_tree_dump(model: *const FvVehicleModel) -> *const c_char;

    pub fn fv_camera_rig_open(
        sandbox: *const FvSandbox,
        packs_dir_utf8: *const c_char,
        vehicle_model: u8,
        out_rig: *mut *mut FvCameraRig,
    ) -> i32;
    pub fn fv_camera_rig_free(rig: *mut FvCameraRig);
    pub fn fv_camera_rig_profile(
        rig: *const FvCameraRig,
        profile: u32,
        out_count: *mut usize,
        out_name: *mut *const c_char,
    ) -> i32;
    pub fn fv_camera_rig_reset(rig: *mut FvCameraRig, state: *const FvStateView) -> i32;
    /// `out` must point to [`FV_CAMERA_PROFILE_COUNT`] poses.
    pub fn fv_camera_rig_update(rig: *mut FvCameraRig, state: *const FvStateView, out: *mut FvCameraPose) -> i32;
}

/// Pose and speeds of the car body; see `fv_shim.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FvBodyMotion {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub linear_speed: [f32; 3],
    pub angular_speed: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FvBodyParams {
    pub mass: f32,
    pub inverse_inertia: [f32; 3],
    pub center_of_mass: [f32; 3],
    pub max_angular_speed: f32,
}

// Checked against the same numbers in fv_shim_motion.cpp.
const _: () = assert!(size_of::<FvBodyMotion>() == 52 && size_of::<FvBodyParams>() == 32);

unsafe extern "C" {
    pub fn fv_sandbox_set_motion(sandbox: *mut FvSandbox, motion: *const FvBodyMotion) -> i32;
    pub fn fv_sandbox_body_params(sandbox: *const FvSandbox, out: *mut FvBodyParams) -> i32;
}

unsafe extern "C" {
    pub fn fv_abi_version() -> u32;
    /// NULL or empty turns the decoded-payload cache off.
    pub fn fv_set_cache_dir(utf8_dir: *const c_char) -> i32;
    pub fn fv_struct_size(which: u32) -> usize;
    pub fn fv_last_error() -> *const c_char;

    pub fn fv_sandbox_open(
        options: *const FvOpenOptions,
        out_sandbox: *mut *mut FvSandbox,
        out_initial: *mut FvStateView,
    ) -> i32;
    pub fn fv_sandbox_free(sandbox: *mut FvSandbox);

    pub fn fv_sandbox_read_state(sandbox: *const FvSandbox, out: *mut FvStateView) -> i32;
    pub fn fv_sandbox_read_wheels(sandbox: *const FvSandbox, out: *mut FvWheelSuspension) -> i32;
    pub fn fv_sandbox_advance(sandbox: *mut FvSandbox, ticks: u32, out: *mut FvStateView) -> i32;
    pub fn fv_sandbox_remaining_ticks(sandbox: *const FvSandbox, out: *mut u64) -> i32;
    pub fn fv_sandbox_set_horizon(sandbox: *mut FvSandbox, horizon_ms: u32, out: *mut FvStateView) -> i32;

    pub fn fv_sandbox_capture(sandbox: *const FvSandbox, out_state: *mut *mut FvSavedState) -> i32;
    pub fn fv_sandbox_restore(sandbox: *mut FvSandbox, state: *const FvSavedState, out: *mut FvStateView) -> i32;
    pub fn fv_saved_state_free(state: *mut FvSavedState);

    pub fn fv_sandbox_map_name(sandbox: *const FvSandbox, buf: *mut c_char, cap: usize, out_len: *mut usize) -> i32;

    pub fn fv_sandbox_read_inputs(
        sandbox: *const FvSandbox,
        buf: *mut FvInputEvent,
        cap: usize,
        out_count: *mut usize,
    ) -> i32;
    pub fn fv_sandbox_replace_inputs(sandbox: *mut FvSandbox, events: *const FvInputEvent, count: usize) -> i32;
    pub fn fv_sandbox_replace_input_window(
        sandbox: *mut FvSandbox,
        min_ms: i64,
        max_ms: i64,
        events: *const FvInputEvent,
        count: usize,
    ) -> i32;

    pub fn fv_sandbox_car_ellipsoids(
        sandbox: *const FvSandbox,
        buf: *mut FvEllipsoid,
        cap: usize,
        out_count: *mut usize,
    ) -> i32;
    pub fn fv_sandbox_collision_triangle_count(sandbox: *const FvSandbox, out_count: *mut usize) -> i32;

    pub fn fv_sandbox_render_scene(sandbox: *const FvSandbox, out_scene: *mut *mut FvRenderScene) -> i32;
    pub fn fv_render_scene_free(scene: *mut FvRenderScene);
    pub fn fv_render_scene_counts(scene: *const FvRenderScene, out: *mut FvRenderSceneCounts) -> i32;
    pub fn fv_render_scene_mesh(scene: *const FvRenderScene, index: usize, out: *mut FvRenderMeshView) -> i32;
    pub fn fv_render_scene_material(scene: *const FvRenderScene, index: usize, out: *mut FvRenderMaterialView)
    -> i32;
    pub fn fv_render_scene_material_bitmap(
        scene: *const FvRenderScene,
        material: usize,
        bitmap: usize,
        out: *mut FvMaterialBitmapView,
    ) -> i32;
    pub fn fv_render_scene_instance(scene: *const FvRenderScene, index: usize, out: *mut FvRenderInstanceView)
    -> i32;
    pub fn fv_render_scene_diagnostic(
        scene: *const FvRenderScene,
        index: usize,
        out_code: *mut u32,
        out_message: *mut *const c_char,
    ) -> i32;

    pub fn fv_render_scene_sprite_count(scene: *const FvRenderScene, out_count: *mut usize) -> i32;
    pub fn fv_render_scene_sprite(
        scene: *const FvRenderScene,
        index: usize,
        out: *mut FvSpriteBatchView,
    ) -> i32;
    pub fn fv_render_scene_linked_solid_count(scene: *const FvRenderScene, out_count: *mut usize) -> i32;
    pub fn fv_render_scene_linked_solid(scene: *const FvRenderScene, index: usize, out: *mut FvLinkedSolidView) -> i32;
    pub fn fv_render_scene_corpus_count(scene: *const FvRenderScene, out_count: *mut usize) -> i32;
    pub fn fv_render_scene_corpus(scene: *const FvRenderScene, index: usize, out: *mut FvLightmapCorpusView) -> i32;
    pub fn fv_render_scene_instance_corpus(scene: *const FvRenderScene, instance: usize, out_corpus: *mut i32) -> i32;
    pub fn fv_render_scene_mesh_uv_set_count(scene: *const FvRenderScene, mesh: usize, out_sets: *mut usize) -> i32;
    /// `out_uv`: `out_count` pairs u, v; `out_count` 0 = set missing.
    pub fn fv_render_scene_mesh_uv_set(
        scene: *const FvRenderScene,
        mesh: usize,
        set: usize,
        out_uv: *mut *const f32,
        out_count: *mut usize,
    ) -> i32;
}

/// Own collision mesh for the next `fv_sandbox_open` on this thread; field rules in `fv_shim.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FvStaticMesh {
    pub positions: *const f32,
    pub vertex_count: usize,
    pub indices: *const u32,
    pub surfaces: *const u8,
    pub triangle_count: usize,
    pub chunk_ends: *const u32,
    pub chunk_count: usize,
    pub spawn_basis_x: [f32; 3],
    pub spawn_basis_y: [f32; 3],
    pub spawn_basis_z: [f32; 3],
    pub spawn_translation: [f32; 3],
}

unsafe extern "C" {
    pub fn fv_set_static_mesh(mesh: *const FvStaticMesh) -> i32;
}

/// The functions of ABI 10. Looked up at run time: linked like the others, a program would not start with an older
/// library, which lacks nothing but these.
#[derive(Clone, Copy)]
pub struct TriggerApi {
    pub count: unsafe extern "C" fn(*const FvRenderScene, *mut usize) -> i32,
    pub get: unsafe extern "C" fn(*const FvRenderScene, usize, *mut FvTriggerView) -> i32,
}

impl TriggerApi {
    /// `None`: the loaded library is older.
    pub fn load() -> Option<TriggerApi> {
        // SAFETY: the version is read by a linked function; from 10 on the names have these signatures.
        unsafe {
            if fv_abi_version() < 10 {
                return None;
            }
            let count = symbol(c"fv_render_scene_trigger_count")?;
            let get = symbol(c"fv_render_scene_trigger")?;
            Some(TriggerApi { count: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const FvRenderScene, *mut usize) -> i32>(count), get: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const FvRenderScene, usize, *mut FvTriggerView) -> i32>(get) })
        }
    }
}

/// A portal as a hole for the car; see `fv_shim.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FvPortal {
    pub center: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub normal: [f32; 3],
    pub half: [f32; 2],
    pub open: u32,
}

// Checked against the same number in fv_shim_portal.cpp.
const _: () = assert!(size_of::<FvPortal>() == 60);

/// The functions of ABI 11, looked up like [`TriggerApi`].
#[derive(Clone, Copy)]
pub struct PortalApi {
    pub set: unsafe extern "C" fn(*mut FvSandbox, *const FvPortal, usize) -> i32,
    pub inside: unsafe extern "C" fn(*const FvSandbox, *mut i32) -> i32,
    pub hook_active: unsafe extern "C" fn() -> i32,
}

impl PortalApi {
    /// `None`: the loaded library is older.
    pub fn load() -> Option<PortalApi> {
        // SAFETY: the version is read by a linked function; from 11 on the names have these signatures.
        unsafe {
            if fv_abi_version() < 11 {
                return None;
            }
            let set = symbol(c"fv_sandbox_set_portals")?;
            let inside = symbol(c"fv_sandbox_portal_inside")?;
            let active = symbol(c"fv_portal_hook_active")?;
            Some(PortalApi {
                set: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut FvSandbox, *const FvPortal, usize) -> i32>(set),
                inside: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const FvSandbox, *mut i32) -> i32>(inside),
                hook_active: std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> i32>(active),
            })
        }
    }
}

/// The function of ABI 12, looked up like [`TriggerApi`].
#[derive(Clone, Copy)]
pub struct TurboApi {
    pub progress: unsafe extern "C" fn(*const FvSandbox, *mut f32) -> i32,
}

impl TurboApi {
    /// `None`: the loaded library is older.
    pub fn load() -> Option<TurboApi> {
        // SAFETY: the version is read by a linked function; from 12 on the name has this signature.
        unsafe {
            if fv_abi_version() < 12 {
                return None;
            }
            let progress = symbol(c"fv_sandbox_turbo_progress")?;
            Some(TurboApi { progress: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const FvSandbox, *mut f32) -> i32>(progress) })
        }
    }
}

/// A platform that carries the car; see `fv_shim.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FvLift {
    pub center: [f32; 3],
    pub forward: [f32; 3],
    pub half: [f32; 3],
    pub velocity: [f32; 3],
    pub surface: u32,
}

// Checked against the same number in fv_shim_lift.cpp.
const _: () = assert!(size_of::<FvLift>() == 52);

/// The functions of ABI 14, looked up like [`TriggerApi`].
#[derive(Clone, Copy)]
pub struct LiftApi {
    pub set: unsafe extern "C" fn(*mut FvSandbox, *const FvLift, usize) -> i32,
    pub under: unsafe extern "C" fn(*const FvSandbox, *mut i32) -> i32,
}

impl LiftApi {
    /// `None`: the loaded library is older.
    pub fn load() -> Option<LiftApi> {
        // SAFETY: the version is read by a linked function; from 14 on the names have these signatures.
        unsafe {
            if fv_abi_version() < 14 {
                return None;
            }
            let set = symbol(c"fv_sandbox_set_lifts")?;
            let under = symbol(c"fv_sandbox_lift_under")?;
            Some(LiftApi {
                set: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut FvSandbox, *const FvLift, usize) -> i32>(set),
                under: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const FvSandbox, *mut i32) -> i32>(under),
            })
        }
    }
}

/// The function of ABI 16, looked up like [`TriggerApi`].
#[derive(Clone, Copy)]
pub struct AddedMeshApi {
    pub set: unsafe extern "C" fn(*const FvStaticMesh) -> i32,
}

impl AddedMeshApi {
    /// `None`: the loaded library is older.
    pub fn load() -> Option<AddedMeshApi> {
        // SAFETY: the version is read by a linked function; from 16 on the name has this signature.
        unsafe {
            if fv_abi_version() < 16 {
                return None;
            }
            let set = symbol(c"fv_add_static_mesh")?;
            Some(AddedMeshApi { set: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const FvStaticMesh) -> i32>(set) })
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FvCollisionTriangle {
    pub corners: [[f32; 3]; 3],
    /// `EPlugSurfaceMaterialId`
    pub surface: u32,
}

/// The other function of ABI 16.
#[derive(Clone, Copy)]
pub struct TrianglesApi {
    pub read: unsafe extern "C" fn(*const FvSandbox, *mut FvCollisionTriangle, usize, *mut usize) -> i32,
}

impl TrianglesApi {
    /// `None`: the loaded library is older.
    pub fn load() -> Option<TrianglesApi> {
        // SAFETY: as in `AddedMeshApi::load`.
        unsafe {
            if fv_abi_version() < 16 {
                return None;
            }
            let read = symbol(c"fv_sandbox_collision_triangles")?;
            Some(TrianglesApi { read: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const FvSandbox, *mut FvCollisionTriangle, usize, *mut usize) -> i32>(read) })
        }
    }
}

#[cfg(windows)]
unsafe fn symbol(name: &CStr) -> Option<*mut c_void> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    let module = unsafe { GetModuleHandleA(c"fv_shim.dll".as_ptr()) };
    let found = if module.is_null() { module } else { unsafe { GetProcAddress(module, name.as_ptr()) } };
    (!found.is_null()).then_some(found)
}

#[cfg(not(windows))]
unsafe fn symbol(name: &CStr) -> Option<*mut c_void> {
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    // RTLD_DEFAULT
    let all = if cfg!(target_vendor = "apple") { -2isize as *mut c_void } else { std::ptr::null_mut() };
    let found = unsafe { dlsym(all, name.as_ptr()) };
    (!found.is_null()).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn struct_sizes_match_shim() {
        unsafe {
            assert_eq!(fv_abi_version(), FV_SHIM_ABI_VERSION);
            let cases = [
                (FV_STRUCT_OPEN_OPTIONS, size_of::<FvOpenOptions>()),
                (FV_STRUCT_INPUT_EVENT, size_of::<FvInputEvent>()),
                (FV_STRUCT_CAR_STATE, size_of::<FvCarState>()),
                (FV_STRUCT_STATE_VIEW, size_of::<FvStateView>()),
                (FV_STRUCT_ELLIPSOID, size_of::<FvEllipsoid>()),
                (FV_STRUCT_RENDER_VERTEX, size_of::<FvRenderVertex>()),
                (FV_STRUCT_RENDER_SUBSET, size_of::<FvRenderSubset>()),
                (FV_STRUCT_RENDER_SCENE_COUNTS, size_of::<FvRenderSceneCounts>()),
                (FV_STRUCT_RENDER_MESH_VIEW, size_of::<FvRenderMeshView>()),
                (FV_STRUCT_RENDER_MATERIAL_VIEW, size_of::<FvRenderMaterialView>()),
                (FV_STRUCT_MATERIAL_BITMAP_VIEW, size_of::<FvMaterialBitmapView>()),
                (FV_STRUCT_RENDER_INSTANCE_VIEW, size_of::<FvRenderInstanceView>()),
                (FV_STRUCT_VEHICLE_MODEL_COUNTS, size_of::<FvVehicleModelCounts>()),
                (FV_STRUCT_VEHICLE_PART_VIEW, size_of::<FvVehiclePartView>()),
                (FV_STRUCT_VEHICLE_WHEEL_VIEW, size_of::<FvVehicleWheelView>()),
                (FV_STRUCT_VEHICLE_VISUAL_TUNING, size_of::<FvVehicleVisualTuning>()),
                (FV_STRUCT_CAMERA_POSE, size_of::<FvCameraPose>()),
                (FV_STRUCT_LIGHTMAP_CORPUS_VIEW, size_of::<FvLightmapCorpusView>()),
                (FV_STRUCT_SPRITE_VERTEX, size_of::<FvSpriteVertex>()),
                (FV_STRUCT_SPRITE_BATCH_VIEW, size_of::<FvSpriteBatchView>()),
                (FV_STRUCT_TRIGGER_VIEW, size_of::<FvTriggerView>()),
            ];
            for (id, rust) in cases {
                assert_eq!(fv_struct_size(id), rust, "structure ID {id}");
            }
        }
        assert!(TriggerApi::load().is_some() && PortalApi::load().is_some() && LiftApi::load().is_some());
    }
}
