/*
 * fv_shim: plain C ABI around ForeverValidator::experimental::PhysicsSandbox.
 *
 * Rules:
 *  - All functions are noexcept; errors come as a return code (FV_OK = 0),
 *    the error text is then in fv_last_error() (thread-local, valid until the
 *    next failing call on the same thread).
 *  - Handles are opaque. An FvSandbox may be used by exactly one thread at a time
 *    but may move between threads.
 *  - Structures are flat POD types; sizes are checked by fv_struct_size().
 *  - Pointers in the *View structures of the render scene point into the FvRenderScene
 *    handle and stay valid until fv_render_scene_free() releases it.
 */
#ifndef FV_SHIM_H
#define FV_SHIM_H

#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32)
#  if defined(FV_SHIM_BUILD)
#    define FV_API __declspec(dllexport)
#  else
#    define FV_API __declspec(dllimport)
#  endif
#else
#  define FV_API __attribute__((visibility("default")))
#endif

#ifdef __cplusplus
extern "C" {
#endif

/* 17 and 18 add no function. 17 reads `ground open <name>` in the text of a track; from 18 on an edge inside a wall does
 * not stop a car that drives into a portal there, so times through portals differ from older ones. */
#define FV_SHIM_ABI_VERSION 18u

/* Return codes. 1..8 correspond to PhysicsSandboxErrorCode + 1. */
enum {
    FV_OK = 0,
    FV_ERR_INVALID_SANDBOX = 1,
    FV_ERR_INVALID_REQUEST = 2,
    FV_ERR_REPLAY_LOADING = 3,
    FV_ERR_MAP_LOADING = 4,
    FV_ERR_SIMULATION = 5,
    FV_ERR_INCOMPATIBLE_STATE = 6,
    FV_ERR_ALLOCATION = 7,
    FV_ERR_UNEXPECTED = 8,
    FV_ERR_INVALID_ARGUMENT = 100,
    FV_ERR_ASSET_SOURCE = 101,
    FV_ERR_BUFFER_TOO_SMALL = 102,
    FV_ERR_OUT_OF_RANGE = 103
};

/* Values as in forevervalidator::SimulationBackend. */
enum {
    FV_BACKEND_REFERENCE = 0,
    FV_BACKEND_OPTIMIZED_CPU = 1
};

/* Values as in PhysicsSandboxInputAction. */
enum {
    FV_ACTION_UNMAPPED = 0,
    FV_ACTION_ACCELERATE = 1,
    FV_ACTION_GAS = 2,
    FV_ACTION_BRAKE = 3,
    FV_ACTION_STEER = 4,
    FV_ACTION_STEER_LEFT = 5,
    FV_ACTION_STEER_RIGHT = 6,
    FV_ACTION_RACE_RUNNING = 7,
    FV_ACTION_FINISH_LINE = 8,
    FV_ACTION_RESPAWN = 9
};

/* Values as in PhysicsSandboxInputValueKind / PhysicsSandboxSwitchState. */
enum { FV_VALUE_NONE = 0, FV_VALUE_SWITCH = 1, FV_VALUE_ANALOG = 2 };
enum { FV_SWITCH_RELEASED = 0, FV_SWITCH_PRESSED = 1, FV_SWITCH_NONCANONICAL = 2 };

/* Analog values: -65536 .. 65536 (FV kAnalogInputMinimum/Maximum). */
#define FV_ANALOG_SCALE 65536

typedef struct FvSandbox FvSandbox;
typedef struct FvSavedState FvSavedState;
typedef struct FvRenderScene FvRenderScene;

typedef struct FvOpenOptions {
    const char *packs_dir_utf8;     /* packs folder of a complete TMUF installation */
    const uint8_t *scenario_bytes;  /* Replay.Gbx (or Challenge.Gbx in canonical mode) */
    size_t scenario_len;
    const char *scenario_name_utf8; /* for diagnostics only, may be NULL */
    uint32_t backend;               /* FV_BACKEND_* */
    uint32_t canonical;             /* 0 = recorded replay, 1 = canonical (fresh start) */
    uint32_t horizon_ms;            /* canonical only: simulation horizon in ms (multiple of tick_ms) */
    uint32_t tick_ms;               /* 0 = default (10) */
} FvOpenOptions;

typedef struct FvInputEvent {
    int32_t time_ms;   /* race time (0 = start after the countdown) */
    uint8_t action;    /* FV_ACTION_* */
    uint8_t kind;      /* FV_VALUE_* */
    uint8_t switch_state; /* FV_SWITCH_* */
    uint8_t reserved;
    int32_t analog;    /* -65536 .. 65536 */
} FvInputEvent;

typedef struct FvCarState {
    float rotation[4];       /* Quaternion x, y, z, w (local -> world) */
    float position[3];
    float linear_speed[3];
    float angular_speed[3];
    float force[3];
    float torque[3];
    float local_speed[3];
    float camera_support_up[3];
    float signed_speed;
    float turbo;
    float camera_flight_transition;
    float rpm;
    float turning_rate;
    float turbo_boost_factor;
    int32_t gear;
    uint32_t turbo_type;
    uint16_t wheel_surface[4];
    uint8_t wheel_contact[4];
    uint8_t wheel_has_surface[4];
    uint8_t wheel_sliding[4];
    uint8_t burning;
    uint8_t gear_changed;
    uint8_t free_wheeling;
    uint8_t lateral_contact;
    uint8_t sliding;
    uint8_t reserved[3];
} FvCarState;

typedef struct FvStateView {
    uint64_t tick;            /* race tick (0 = start after the countdown) */
    uint64_t time_ms;         /* race time = tick * tick_ms */
    uint64_t duration_ms;     /* simulation horizon */
    FvCarState car;
    float accelerate;         /* control effective in the last tick */
    float brake;
    float steering;
    uint32_t checkpoints_collected;
    uint32_t checkpoints_total;
    uint32_t completed_laps;
    uint32_t total_laps;
    uint32_t respawn_count;
    uint32_t finish_time_ms;  /* valid if has_finish_time */
    uint32_t stunts_score;    /* valid if has_stunts_score */
    uint32_t accepted_checkpoint_events; /* CP/finish events accepted in the last tick */
    uint8_t race_completed;
    uint8_t has_finish_time;
    uint8_t has_finish_estimate;
    uint8_t has_stunts_score;
    uint8_t map_environment;  /* forevervalidator::MapEnvironment */
    uint8_t vehicle_model;    /* forevervalidator::VehicleModel */
    uint8_t reserved[2];
    uint64_t finish_lower_ns; /* valid if has_finish_estimate */
    uint64_t finish_upper_ns;
    uint64_t finish_estimated_ns;
} FvStateView;

typedef struct FvEllipsoid {
    float rotation[4];  /* x, y, z, w; in the vehicle coordinate system */
    float center[3];
    float radii[3];
} FvEllipsoid;

typedef struct FvRenderVertex {  /* identical to PhysicsSandboxRenderVertex */
    float position[3];
    float normal[3];
    float tangent[4];
    float color[4];
    float uv0[2];
    float uv1[2];
} FvRenderVertex;

typedef struct FvRenderSubset {
    uint32_t index_offset;
    uint32_t index_count;
    uint32_t material_slot;
} FvRenderSubset;

typedef struct FvRenderSceneCounts {
    size_t meshes;
    size_t materials;
    size_t instances;
    size_t diagnostics;
    size_t total_vertices;
    size_t total_indices;
} FvRenderSceneCounts;

typedef struct FvRenderMeshView {
    uint64_t id;
    const FvRenderVertex *vertices;
    size_t vertex_count;
    const uint32_t *indices;
    size_t index_count;
    const FvRenderSubset *subsets;
    size_t subset_count;
    float bounds_min[3];
    float bounds_max[3];
    uint8_t has_normals;
    uint8_t has_tangents;
    uint8_t has_vertex_colors;
    uint8_t has_uv0;
    uint8_t has_uv1;
    uint8_t reserved[3];
} FvRenderMeshView;

typedef struct FvRenderMaterialView {
    uint64_t id;
    const char *source_path;  /* NUL-terminated, UTF-8 */
    const char *model_path;
    const char *shader_path;
    size_t bitmap_count;
    uint32_t shader_flags;
    uint8_t surface_material_id;
    uint8_t water;
    uint8_t cube_map;
    uint8_t render_target;
} FvRenderMaterialView;

typedef struct FvMaterialBitmapView {
    const char *sampler_name;
    const char *source_path;
    uint32_t bitmap_class_id;
    uint32_t render_class_id;
} FvMaterialBitmapView;

typedef struct FvRenderInstanceView {
    uint64_t id;
    uint32_t mesh_index;
    uint32_t material_index;
    /* world = translation + basis_x * x + basis_y * y + basis_z * z */
    float basis_x[3];
    float basis_y[3];
    float basis_z[3];
    float translation[3];
    /* Visual-mip level of the tree (ABI 5): 0 = nearest/finest, 1, 2 ... coarser. A level is drawn from the
     * far distance of the previous level of the same mip (the nearest preceding instance with lod_level - 1)
     * up to its own lod_far_distance; 0 = no upper limit (last level; also a mip with a single level and
     * every tree outside a mip). The levels of one mip are consecutive instances, finest first. */
    uint32_t lod_level;
    float lod_far_distance;
    uint8_t purpose;       /* PhysicsSandboxScenePurpose */
    uint8_t render_layer;  /* 0 = World, 1 = Background */
    uint8_t visible;
    uint8_t casts_shadows;
    const char *block_name;  /* origin, NUL-terminated */
    const char *collection;
} FvRenderInstanceView;

/* ---- Car model (ABI 2) --------------------------------------------------
 * Visible model from the same pack solid FV loads the car collision from. Meshes and materials
 * use the render-scene views; coordinates are car-local like FvCarState. Transforms as in
 * FvRenderInstanceView: p' = translation + basis_x * x + basis_y * y + basis_z * z.
 */
typedef struct FvVehicleModel FvVehicleModel;

/* Wheel index order as FV and FvCarState::wheel_contact: FL, FR, RR, RL. */
#define FV_WHEEL_NONE (-1)

typedef struct FvVehicleModelCounts {
    size_t meshes;
    size_t materials;
    size_t parts;
    size_t wheels;
    size_t diagnostics;
} FvVehicleModelCounts;

typedef struct FvVehiclePartView {
    uint32_t mesh_index;
    uint32_t material_index;
    int32_t wheel;  /* FV_WHEEL_NONE or wheel index */
    /* Body part: part -> car. Wheel part: part -> wheel pivot (car axes). */
    float basis_x[3];
    float basis_y[3];
    float basis_z[3];
    float translation[3];
    uint32_t lod_level;      /* 0 = finest */
    float lod_far_distance;  /* 0 = unspecified */
    uint8_t visible;
    uint8_t casts_shadows;
    uint8_t spins;           /* tyre/rim; 0 on wheel parts = hub/guard (steers only) */
    uint8_t body;            /* ABI 7: below the "<lod>Body" tree (the game tilts that node by the feedback springs) */
    const char *tree_name;   /* nearest named tree, may be "" */
    float body_pivot[3];     /* ABI 7: origin of the "<lod>Body" node in car space (0 for parts outside it) */
} FvVehiclePartView;

typedef struct FvVehicleWheelView {
    float rest_translation[3];     /* wheel pivot -> car, centre of the spinning meshes */
    float surface_translation[3];  /* FV collision pose of the *Surf tree */
    float rolling_radius;          /* FV: half height of the wheel collision box */
    float visual_radius;
    uint8_t front;
    uint8_t reserved[3];
    const char *tree_name;
    const char *surface_name;
} FvVehicleWheelView;

/* Tuning inputs of the game's wheel visual update. Curve: x = |forward speed| km/h,
 * y = max visual steer angle in degrees; without keys default_max_steer_deg applies. */
typedef struct FvVehicleVisualTuning {
    float default_max_steer_deg;
    uint32_t steer_curve_key_count;
    uint32_t steer_curve_linear;     /* 0 = step */
    float steer_curve_x[16];
    float steer_curve_y[16];
    float wheel_speed_base;
    float wheel_speed_scale;
} FvVehicleVisualTuning;

/* vehicle_model as in FvStateView; selects the environment pack. */
FV_API int32_t fv_vehicle_model_load(const char *packs_dir_utf8, uint8_t vehicle_model,
                                     FvVehicleModel **out_model);
FV_API void fv_vehicle_model_free(FvVehicleModel *model);
FV_API int32_t fv_vehicle_model_counts(const FvVehicleModel *model, FvVehicleModelCounts *out);
FV_API int32_t fv_vehicle_model_mesh(const FvVehicleModel *model, size_t index, FvRenderMeshView *out);
FV_API int32_t fv_vehicle_model_material(const FvVehicleModel *model, size_t index,
                                         FvRenderMaterialView *out);
FV_API int32_t fv_vehicle_model_material_bitmap(const FvVehicleModel *model, size_t material,
                                                size_t bitmap, FvMaterialBitmapView *out);
FV_API int32_t fv_vehicle_model_part(const FvVehicleModel *model, size_t index, FvVehiclePartView *out);
FV_API int32_t fv_vehicle_model_wheel(const FvVehicleModel *model, size_t index, FvVehicleWheelView *out);
FV_API int32_t fv_vehicle_model_visual_tuning(const FvVehicleModel *model, FvVehicleVisualTuning *out);
FV_API int32_t fv_vehicle_model_diagnostic(const FvVehicleModel *model, size_t index,
                                           const char **out_message);
/* Diagnostic text dump of the solid tree, valid until fv_vehicle_model_free. */
FV_API const char *fv_vehicle_model_tree_dump(const FvVehicleModel *model);

/* ---- Race cameras (ABI 2) -----------------------------------------------
 * Original chase cameras via FV's public camera API. Sessions are stateful: call in time order,
 * once per physics tick. The rig keeps its own copy of the track collision for the camera's
 * segment query.
 */
typedef struct FvCameraRig FvCameraRig;

enum { FV_CAMERA_RACE = 0, FV_CAMERA_RACE2 = 1, FV_CAMERA_RACE3 = 2, FV_CAMERA_PROFILE_COUNT = 3 };

typedef struct FvCameraPose {
    float position[3];
    float rotation[4];      /* x, y, z, w; camera -> world, looking along local +Z, +Y up */
    float forward[3];
    float up[3];
    float fov_deg;          /* GmLensVal[0] */
    float lens_param1;      /* GmLensVal[1], meaning differs per profile */
    float lens_param2;      /* GmLensVal[2] */
    float near_clip;        /* < 0 = game default */
    float far_clip;         /* < 0 = game default */
    uint8_t valid;
    uint8_t reserved[3];
} FvCameraPose;

/* sandbox may be NULL (no collision query). */
FV_API int32_t fv_camera_rig_open(const FvSandbox *sandbox, const char *packs_dir_utf8,
                                  uint8_t vehicle_model, FvCameraRig **out_rig);
FV_API void fv_camera_rig_free(FvCameraRig *rig);
/* *out_count = 0: profile missing. *out_name: selected resource, valid until fv_camera_rig_free. */
FV_API int32_t fv_camera_rig_profile(const FvCameraRig *rig, uint32_t profile, size_t *out_count,
                                     const char **out_name);
/* Call on start, restart and any discontinuous jump of the car. */
FV_API int32_t fv_camera_rig_reset(FvCameraRig *rig, const FvStateView *state);
/* out[FV_CAMERA_PROFILE_COUNT]. */
FV_API int32_t fv_camera_rig_update(FvCameraRig *rig, const FvStateView *state, FvCameraPose *out);

enum {
    FV_STRUCT_OPEN_OPTIONS = 0,
    FV_STRUCT_INPUT_EVENT = 1,
    FV_STRUCT_CAR_STATE = 2,
    FV_STRUCT_STATE_VIEW = 3,
    FV_STRUCT_ELLIPSOID = 4,
    FV_STRUCT_RENDER_VERTEX = 5,
    FV_STRUCT_RENDER_SUBSET = 6,
    FV_STRUCT_RENDER_SCENE_COUNTS = 7,
    FV_STRUCT_RENDER_MESH_VIEW = 8,
    FV_STRUCT_RENDER_MATERIAL_VIEW = 9,
    FV_STRUCT_MATERIAL_BITMAP_VIEW = 10,
    FV_STRUCT_RENDER_INSTANCE_VIEW = 11,
    FV_STRUCT_VEHICLE_MODEL_COUNTS = 12,
    FV_STRUCT_VEHICLE_PART_VIEW = 13,
    FV_STRUCT_VEHICLE_WHEEL_VIEW = 14,
    FV_STRUCT_VEHICLE_VISUAL_TUNING = 15,
    FV_STRUCT_CAMERA_POSE = 16,
    FV_STRUCT_LIGHTMAP_CORPUS_VIEW = 17,
    FV_STRUCT_SPRITE_VERTEX = 18,
    FV_STRUCT_SPRITE_BATCH_VIEW = 19,
    FV_STRUCT_TRIGGER_VIEW = 20
};

FV_API uint32_t fv_abi_version(void);
/* ---- Decoded-payload cache (ABI 5) --------------------------------------
 * Directory (UTF-8) for the plaintext of FV's encrypted static-solid payloads; later track loads read it instead
 * of decrypting and inflating again. Entries are keyed by a hash of the encrypted payload and verified on read.
 * NULL or "" turns the cache off. Call before the first fv_sandbox_open; TMF_FV_NO_DECODED_CACHE disables it.
 */
FV_API int32_t fv_set_cache_dir(const char *utf8_dir);
/* sizeof of the structure FV_STRUCT_*, 0 for an unknown ID. */
FV_API size_t fv_struct_size(uint32_t which);
/* Thread-local error text of the last failed call (never NULL). */
FV_API const char *fv_last_error(void);

FV_API int32_t fv_sandbox_open(const FvOpenOptions *options, FvSandbox **out_sandbox,
                               FvStateView *out_initial /* may be NULL */);
FV_API void fv_sandbox_free(FvSandbox *sandbox);

FV_API int32_t fv_sandbox_read_state(const FvSandbox *sandbox, FvStateView *out);

/* ---- Wheel suspension (ABI 4) -------------------------------------------
 * Damper state of CSceneVehicleCar per wheel (order FL, FR, RR, RL) after the last tick: absorb in metres
 * and the tuning's rest value. Not part of FvCarState so that struct sizes stay unchanged. Needs the FV
 * patch in cpp/fv_patches (wheelDamperAbsorb in the sandbox car state); without it both read 0.
 * Lateral slip per wheel (ABI 6, patch wheel-slip-ratio; read-only observation of FV's side-force step in the
 * last tick, no influence on the simulation; 0 without ground contact and during a circular burnout):
 *   slip_ratio: requested side force / maximum static side force of the wheel. 1 = grip limit; the wheel's
 *     `slipping` flag is set exactly when it exceeds 1 (then the limit shrinks by slippingSideFrictionScale, so
 *     the ratio jumps up). The maximum includes the damper modulation, so a wheel that is hardly loaded gets a
 *     huge ratio (C15: median 0.4, p90 about 120): good for "is it sliding", bad as a loudness.
 *   slip_speed: sideways speed of the contact patch in m/s (velocity of the car along the wheel's side axis),
 *     the quantity the requested side force is proportional to. Use this for loudness.
 * Feedback springs (ABI 7, patch zbody-feedback-springs): the two springs of CSceneVehicleCar after the last tick
 * (side = spring driven by the x force, forward = spring driven by the z force; FV's feedbackSide/ForwardSpringValue,
 * clamped to +-1). The game's per-frame vehicle visual update tilts the driver's head ("<lod>PilHead"), not the body,
 * by its state[9] (the z-driven spring, Rx) and state[10] (the x-driven spring, Rz) in radians
 * (docs/befund-fahrzeug.md). */
typedef struct FvWheelSuspension {
    float damper_absorb[4];
    float rest_absorb;
    float slip_ratio[4];
    float slip_speed[4];
    float body_side_spring;
    float body_forward_spring;
} FvWheelSuspension;
FV_API int32_t fv_sandbox_read_wheels(const FvSandbox *sandbox, FvWheelSuspension *out);
FV_API int32_t fv_sandbox_advance(FvSandbox *sandbox, uint32_t ticks, FvStateView *out);
/* Ticks that can still be computed from the current state up to the horizon. */
FV_API int32_t fv_sandbox_remaining_ticks(const FvSandbox *sandbox, uint64_t *out);
FV_API int32_t fv_sandbox_set_horizon(FvSandbox *sandbox, uint32_t horizon_ms, FvStateView *out);

FV_API int32_t fv_sandbox_capture(const FvSandbox *sandbox, FvSavedState **out_state);
FV_API int32_t fv_sandbox_restore(FvSandbox *sandbox, const FvSavedState *state, FvStateView *out);
FV_API void fv_saved_state_free(FvSavedState *state);

/* Writes at most cap bytes including NUL; *out_len = length without NUL.
 * If the buffer is too small: FV_ERR_BUFFER_TOO_SMALL and *out_len set. */
FV_API int32_t fv_sandbox_map_name(const FvSandbox *sandbox, char *buf, size_t cap, size_t *out_len);

/* If the buffer is too small: FV_ERR_BUFFER_TOO_SMALL and *out_count = required count. */
FV_API int32_t fv_sandbox_read_inputs(const FvSandbox *sandbox, FvInputEvent *buf, size_t cap,
                                      size_t *out_count);
FV_API int32_t fv_sandbox_replace_inputs(FvSandbox *sandbox, const FvInputEvent *events, size_t count);
/* Replaces all inputs with min_ms <= time <= max_ms; min_ms >= current race time. */
FV_API int32_t fv_sandbox_replace_input_window(FvSandbox *sandbox, int64_t min_ms, int64_t max_ms,
                                               const FvInputEvent *events, size_t count);

/* Collision ellipsoids of the car (vehicle-local, static). */
FV_API int32_t fv_sandbox_car_ellipsoids(const FvSandbox *sandbox, FvEllipsoid *buf, size_t cap,
                                         size_t *out_count);
FV_API int32_t fv_sandbox_collision_triangle_count(const FvSandbox *sandbox, size_t *out_count);

/* Static render scene. The first call per sandbox additionally builds the material mapping
 * (material path per instance, see fv_shim_materials.cpp) and therefore takes about as long as
 * loading the map; further calls reuse the result. source_path is the plaintext path of the
 * material GBX as CPlugFilePack finds it (plaintext or hashed), e.g.
 * "Stadium\Media\Material\StadiumRoad.Material.Gbx"; without pack prefix, the file may lie in a
 * different pack. If a tree refers to a .Shader.Gbx, it is also in shader_path.
 * bitmaps stays empty except for water (FV's material decoder otherwise reads no render data).
 * With the material mapping, the shim appends behind FV's meshes and instances the blocks that FV only
 * treats as collision (purpose 6 = DedicatedInitialCollision, e.g. rally trees and fences with leaf
 * animation, drawn statically); without the material mapping they are missing as before. */
FV_API int32_t fv_sandbox_render_scene(const FvSandbox *sandbox, FvRenderScene **out_scene);
FV_API void fv_render_scene_free(FvRenderScene *scene);
FV_API int32_t fv_render_scene_counts(const FvRenderScene *scene, FvRenderSceneCounts *out);
FV_API int32_t fv_render_scene_mesh(const FvRenderScene *scene, size_t index, FvRenderMeshView *out);
FV_API int32_t fv_render_scene_material(const FvRenderScene *scene, size_t index,
                                        FvRenderMaterialView *out);
FV_API int32_t fv_render_scene_material_bitmap(const FvRenderScene *scene, size_t material,
                                               size_t bitmap, FvMaterialBitmapView *out);
FV_API int32_t fv_render_scene_instance(const FvRenderScene *scene, size_t index,
                                        FvRenderInstanceView *out);
/* Diagnostic text i of the render scene (e.g. missing UVs), NUL-terminated. Codes 0..6 as in FV's
 * PhysicsSandboxRenderDiagnosticCode (3 = instance without material path; 6 with the material mapping only
 * for collision objects without a visual, with block name and position), 100 = summary of the
 * material mapping (exactly one message, with the reason on failure). */
FV_API int32_t fv_render_scene_diagnostic(const FvRenderScene *scene, size_t index, uint32_t *out_code,
                                          const char **out_message);

/* ---- Sprite visuals (ABI 5) ---------------------------------------------
 * CPlugVisualSprite (the leaves of the Rally trees, material shader "TexPos Sprite ..."): FV drops these
 * visuals, so the shim reads them from the archive itself. One batch per tree that holds such a visual;
 * every vertex is one camera-facing square (billboard).
 *  - position: batch-local; world = translation + basis_x * x + basis_y * y + basis_z * z.
 *  - size: edge length of the square in metres (8, 9, 12, 13, 16 or 20 in the stock packs). [V]
 *  - frame: cell of the texture atlas, row-major from the top left: column = frame % atlas_columns,
 *    row = frame / atlas_rows ... frame / atlas_columns (frames 0..15 occur, atlas 4 x 4). [V]
 *  - extra: a float that is 1.0 in every stock sprite (probably an alpha or scale factor); color: BGRA, all
 *    0xFFFFFFFF in the stock packs.
 *  - atlas_columns / atlas_rows: from chunk 0x09010006 (low and high 16 bits, 4 x 4 in the stock packs).
 *  - flags / scale: the raw first and third words of chunk 0x09010005 (0x41 or 0xC1 and 1.0).
 * [V] = derived from the data, not checked against the original renderer.
 * lod_level / lod_far_distance as in FvRenderInstanceView; material_index into the scene's materials.
 * Count 0 when the material overlay failed. */
typedef struct FvSpriteVertex {
    float position[3];
    float size;
    uint32_t frame;
    float extra;
    uint32_t color;
} FvSpriteVertex;

typedef struct FvSpriteBatchView {
    uint32_t material_index;
    float basis_x[3];
    float basis_y[3];
    float basis_z[3];
    float translation[3];
    uint32_t lod_level;
    float lod_far_distance;
    uint8_t purpose; /* PhysicsSandboxScenePurpose */
    uint8_t visible;
    uint8_t casts_shadows;
    uint8_t reserved;
    uint32_t atlas_columns;
    uint32_t atlas_rows;
    uint32_t flags;
    float scale;
    size_t vertex_count;
    const FvSpriteVertex *vertices;
    const char *block_name;
} FvSpriteBatchView;

FV_API int32_t fv_render_scene_sprite_count(const FvRenderScene *scene, size_t *out_count);
FV_API int32_t fv_render_scene_sprite(const FvRenderScene *scene, size_t index, FvSpriteBatchView *out);

/* ---- Lightmap corpora (ABI 3) -------------------------------------------
 * One corpus per placed static solid (TM: CHmsCorpus), as the game's lightmap packer sees it. Empty
 * when the material overlay failed (count 0, every instance -1).
 * Box: root tree box after UpdateBoundingBox (visuals and collision surfaces), transformed
 * with the placement into world space.
 * tile_count_u: byte of chunk 0x09005012 of the placed solid's file (TM reads it as
 * PreLightGenTileCountU); tile_count_known = 0 if the payload's end could not be read.
 * has_lightmap: a material of the corpus has shader flag 0x1000.
 * outside: scene object id "Warp" (stadium shell). purpose: FV StaticScenePurpose. */
typedef struct FvLightmapCorpusView {
    float center[3];
    float half_extents[3];
    uint32_t tile_count_u;
    uint8_t tile_count_known;
    uint8_t outside;
    uint8_t has_lightmap;
    uint8_t purpose;
    const char *solid_path;      /* pack path of the solid file, may be "" */
    const char *scene_object_id; /* may be "" */
} FvLightmapCorpusView;

FV_API int32_t fv_render_scene_corpus_count(const FvRenderScene *scene, size_t *out_count);
FV_API int32_t fv_render_scene_corpus(const FvRenderScene *scene, size_t index, FvLightmapCorpusView *out);
/* *out_corpus = -1: instance belongs to no corpus. */
FV_API int32_t fv_render_scene_instance_corpus(const FvRenderScene *scene, size_t instance, int32_t *out_corpus);
/* All texture coordinate sets of a mesh (TEXCOORDn = set n). A set with *out_count = 0 is missing;
 * otherwise *out_count = vertex_count and *out_uv holds u, v per vertex. */
FV_API int32_t fv_render_scene_mesh_uv_set_count(const FvRenderScene *scene, size_t mesh, size_t *out_sets);
FV_API int32_t fv_render_scene_mesh_uv_set(const FvRenderScene *scene, size_t mesh, size_t set,
                                           const float **out_uv, size_t *out_count);

/* ---- Linked mobils (ABI 8) ----------------------------------------------
 * Mobils linked into a block's main mobil by a CSceneObjectLink (e.g. the windmill blades "Pales_moulin" of
 * Rally) that FV neither loads nor draws. One entry per link; triggers, helper and sub-mobils are left out.
 *  - solid_path: pack path of the linked mobil's solid (plain or hashed as the block info names it), may be "".
 *  - name: id of the linked scene object, may be ""; block_name: block info id of the block.
 *  - world = translation + basis_x * x + basis_y * y + basis_z * z (link location times block placement, as
 *    FV's CheckpointTriggerWorldIso).
 * FV reads the link's own iso but keeps it only for race triggers
 * (blockinfo_descriptor_mobil_parser.cpp, ApplySceneLinkIso4ToAppendedRaceTriggerModels), so for these links the
 * link location is identity and the transform is the block placement; the link offset (CSceneObjectLink in the
 * block info, e.g. the windmill blades at (32.1, 24.6, 4.7)) is still to be applied by the reader. */
typedef struct FvLinkedSolidView {
    float basis_x[3];
    float basis_y[3];
    float basis_z[3];
    float translation[3];
    const char *solid_path;
    const char *name;
    const char *block_name;
} FvLinkedSolidView;

FV_API int32_t fv_render_scene_linked_solid_count(const FvRenderScene *scene, size_t *out_count);
FV_API int32_t fv_render_scene_linked_solid(const FvRenderScene *scene, size_t index, FvLinkedSolidView *out);

/* ---- Race triggers (ABI 10) ---------------------------------------------
 * The bodies FV tests the car against for checkpoints and finishes (StaticScenePurpose::CheckpointTrigger), one entry
 * per placed block, in FV's order. Read only.
 *  - positions: three corners per triangle, x, y, z each, in the world. A body that is no mesh comes as its box.
 *  - role: BlockRaceRole of the block; FV_ROLE_START_FINISH is the multi-lap block.
 *  - spawn_*: where the block puts a car back (CGameCtnBlock::SpawnLocation): its axes left, up, forward, and origin. */
enum { FV_ROLE_START = 0, FV_ROLE_FINISH = 1, FV_ROLE_CHECKPOINT = 2, FV_ROLE_NONE = 3, FV_ROLE_START_FINISH = 4 };

typedef struct FvTriggerView {
    const float *positions;
    size_t triangle_count;
    const char *block_name;
    float spawn_basis_x[3];
    float spawn_basis_y[3];
    float spawn_basis_z[3];
    float spawn_translation[3];
    uint32_t role;
    uint32_t has_spawn;
} FvTriggerView;

FV_API int32_t fv_render_scene_trigger_count(const FvRenderScene *scene, size_t *out_count);
FV_API int32_t fv_render_scene_trigger(const FvRenderScene *scene, size_t index, FvTriggerView *out);

/* ---- Body motion for game modes (fv_shim_motion.cpp, patch zcar-motion-access) --
 * fv_sandbox_set_motion replaces pose and speeds between two ticks. linear_speed is the speed of the centre of mass,
 * position the car origin, both as in FvCarState. A pose equal to the current one bit by bit is left alone, so
 * writing back what fv_sandbox_read_state returned changes nothing. FV tests triggers by overlap at each substep, not
 * along the way: a jump collects no checkpoint in between. Kept as they are: wheels, dampers, engine, turbo, inputs;
 * the ground contacts of the last substep still act for one substep at the new place.
 * The run no longer matches the original game afterwards. */
typedef struct FvBodyMotion {
    float position[3];
    float rotation[4];        /* x, y, z, w (local -> world); normalised when it differs from the current one */
    float linear_speed[3];
    float angular_speed[3];
} FvBodyMotion;

typedef struct FvBodyParams {
    float mass;
    float inverse_inertia[3]; /* car axes, about the centre of mass */
    float center_of_mass[3];  /* car space */
    float max_angular_speed;  /* 0 = no limit */
} FvBodyParams;

FV_API int32_t fv_sandbox_set_motion(FvSandbox *sandbox, const FvBodyMotion *motion);
FV_API int32_t fv_sandbox_body_params(const FvSandbox *sandbox, FvBodyParams *out);

/* ---- Own collision mesh (fv_shim_mesh.cpp, patch track3d-static-models) -
 * The next fv_sandbox_open on the calling thread loads its track as usual but collides with this mesh instead of the
 * track's blocks, ground, decoration and triggers, and starts at the given pose. The render scene stays the track's.
 * Valid until the next call on this thread; NULL removes it (do so right after the open). The data is copied.
 *  - contacts are one-sided: the face is the side from which the corners run counter-clockwise.
 *  - chunk_ends: ascending exclusive triangle ends, at most 1024 triangles per chunk and 8192 chunks; a chunk is one
 *    static solid with its own octree, so its triangles should lie close together.
 *  - coordinates finite and within +-8192 m. surfaces: EPlugSurfaceMaterialId per triangle.
 *  - without triggers FV reports neither checkpoints nor a finish, and its respawn leads to the start pose. */
typedef struct FvStaticMesh {
    const float *positions; /* x, y, z per vertex */
    size_t vertex_count;
    const uint32_t *indices; /* three per triangle */
    const uint8_t *surfaces; /* one per triangle */
    size_t triangle_count;
    const uint32_t *chunk_ends;
    size_t chunk_count;
    float spawn_basis_x[3]; /* car axes in the world: left, up, forward */
    float spawn_basis_y[3];
    float spawn_basis_z[3];
    float spawn_translation[3];
} FvStaticMesh;

FV_API int32_t fv_set_static_mesh(const FvStaticMesh *mesh);

/* From ABI 16 (patch zworld-own-blocks): the same, but the mesh comes beside everything the track has, whose collision,
 * triggers and start stay. The start pose of the mesh is not read. One of the two at a time: each call replaces the mesh
 * of the call before. */
FV_API int32_t fv_add_static_mesh(const FvStaticMesh *mesh);

/* From ABI 16 (patch zworld-surface-ids): the triangles the track is hit by, in world space and in the order of its blocks;
 * round shapes come as triangles too. For blocks that are to stand somewhere else as a mesh. Writes at most cap. */
typedef struct FvCollisionTriangle {
    float corners[9];
    uint32_t surface; /* EPlugSurfaceMaterialId */
} FvCollisionTriangle;

FV_API int32_t fv_sandbox_collision_triangles(const FvSandbox *sandbox, FvCollisionTriangle *buf, size_t cap,
                                              size_t *out_len);

/* ---- Portals as holes, from ABI 11 (fv_shim_portal.cpp, patch zportal-hook) ----------
 * fv_sandbox_set_portals: portals i and i ^ 1 lead to each other. While an ellipsoid of the car reaches through the
 * opening of an open one, the car touches the world on both sides and is drawn by the gravity of both; otherwise the
 * physics is bit for bit that without portals. count 0 removes them. Not part of a saved state.
 * The car itself stays on the side it is on: when its centre of mass is behind the plane, the caller moves it with
 * fv_sandbox_set_motion, before it is 0.1 m behind; so advance by one tick at a time.
 * fv_sandbox_portal_inside: the portal the car reached through at the end of the last tick, or -1.
 * fv_portal_hook_active: 1 while the calling thread's physics is under portals, which is only within
 * fv_sandbox_advance (for tests). */
typedef struct FvPortal {
    float center[3];
    float right[3]; /* right, up, normal: orthonormal, right = up x normal; the normal points off the surface */
    float up[3];
    float normal[3];
    float half[2];  /* half width and half height of the opening */
    uint32_t open;  /* 0: the car does not get in here, but may come out */
} FvPortal;

FV_API int32_t fv_sandbox_set_portals(FvSandbox *sandbox, const FvPortal *portals, size_t count);
FV_API int32_t fv_sandbox_portal_inside(const FvSandbox *sandbox, int32_t *out_index);
FV_API int32_t fv_portal_hook_active(void);

/* ---- Turbo progress, from ABI 12 (patch zturbo-progress) ----------
 * Elapsed share (0..1) of the running turbo after the last tick, 0 without one. */
FV_API int32_t fv_sandbox_turbo_progress(const FvSandbox *sandbox, float *out);

/* ---- Lifts, from ABI 14 (fv_shim_lift.cpp) ----------
 * fv_sandbox_set_lifts: platforms that move and carry the car. Before each tick: where every one of them is at its end,
 * and with which speed it gets there; so advance by one tick at a time. Always the same lifts in the same order. While no
 * part of the car is near one, the physics is bit for bit that without lifts. count 0 removes them. Not part of a saved
 * state. The top falls off by 8 cm over the last half metre to each side.
 * fv_sandbox_lift_under: the lift that carries the car, or -1. In that case the car's speeds against the ground
 * (local speed, wheels) are those against the lift; its pose and linear_speed are in the world as always. */
typedef struct FvLift {
    float center[3];
    float forward[3];  /* level, length 1; the width is across it */
    float half[3];     /* half width, half height, half depth */
    float velocity[3]; /* m/s */
    uint32_t surface;  /* EPlugSurfaceMaterialId */
} FvLift;

FV_API int32_t fv_sandbox_set_lifts(FvSandbox *sandbox, const FvLift *lifts, size_t count);
FV_API int32_t fv_sandbox_lift_under(const FvSandbox *sandbox, int32_t *out_index);

#ifdef __cplusplus
}
#endif

#endif
