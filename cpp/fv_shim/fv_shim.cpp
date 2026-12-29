// fv_shim: C-ABI um ForeverValidator::experimental::PhysicsSandbox.
// See fv_shim.h for the rules. No C++ exception leaves this file.

#include "fv_shim.h"
#include "fv_shim_internal.h"
#include "fv_shim_lift.h"
#include "fv_shim_portal.h"

#include <forevervalidator/experimental/physics_sandbox.h>
#include <forevervalidator/native.h>
#include <forevervalidator/validation.h>

#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <new>
#include <optional>
#include <string>
#include <type_traits>
#include <utility>
#include <vector>

#include "platform/native/installed_pack_asset_source_internal.h"
#include "platform/native/native_system_file_operations.h"

namespace fv = forevervalidator;
namespace fvx = forevervalidator::experimental;

struct FvSavedState {
    fvx::PhysicsSandboxState state;
};

struct FvRenderScene {
    fvx::PhysicsSandboxRenderSceneHandle handle;
    std::shared_ptr<const fv_shim::MaterialOverlay> overlay;

    const std::vector<fvx::PhysicsSandboxRenderMaterial> &Materials() const {
        return overlay->applied ? overlay->materials : handle->materials;
    }
    size_t MeshCount() const { return handle->meshes.size() + overlay->extraMeshes.size(); }
    const fvx::PhysicsSandboxRenderMesh &Mesh(size_t i) const {
        const size_t n = handle->meshes.size();
        return i < n ? handle->meshes[i] : overlay->extraMeshes[i - n];
    }
    size_t InstanceCount() const { return handle->instances.size() + overlay->extraInstances.size(); }
    const fvx::PhysicsSandboxRenderInstance &Instance(size_t i) const {
        const size_t n = handle->instances.size();
        return i < n ? handle->instances[i] : overlay->extraInstances[i - n];
    }
};

// Layout guarantees for the zero-copy hand-over of the render vertices.
static_assert(std::is_standard_layout<fvx::PhysicsSandboxRenderVertex>::value, "layout");
static_assert(sizeof(fvx::PhysicsSandboxRenderVertex) == sizeof(FvRenderVertex), "vertex size");
static_assert(offsetof(fvx::PhysicsSandboxRenderVertex, normal) == offsetof(FvRenderVertex, normal), "normal");
static_assert(offsetof(fvx::PhysicsSandboxRenderVertex, tangent) == offsetof(FvRenderVertex, tangent), "tangent");
static_assert(offsetof(fvx::PhysicsSandboxRenderVertex, color) == offsetof(FvRenderVertex, color), "color");
static_assert(offsetof(fvx::PhysicsSandboxRenderVertex, uv0) == offsetof(FvRenderVertex, uv0), "uv0");
static_assert(offsetof(fvx::PhysicsSandboxRenderVertex, uv1) == offsetof(FvRenderVertex, uv1), "uv1");
static_assert(sizeof(fvx::PhysicsSandboxRenderSubset) == sizeof(FvRenderSubset), "subset size");
static_assert(offsetof(fvx::PhysicsSandboxRenderSubset, indexCount) == offsetof(FvRenderSubset, index_count), "subset");
static_assert(offsetof(fvx::PhysicsSandboxRenderSubset, materialSlot) == offsetof(FvRenderSubset, material_slot), "subset");

namespace {
thread_local std::string g_lastError;
}  // namespace

namespace fv_shim {

bool PrefetchEnabled() noexcept {
    static const bool on = std::getenv("TMF_FV_NO_PREFETCH") == nullptr;
    return on;
}

std::string LastErrorText() { return g_lastError; }

int32_t Fail(int32_t code, std::string message) noexcept {
    try {
        g_lastError = std::move(message);
    } catch (...) {
    }
    return code;
}

std::string DescribeValidationError(const fv::ValidationError &error) {
    std::string text = fv::ValidationErrorCodeName(error.code);
    text += " / ";
    text += fv::ValidationFailureReasonName(error.reason);
    if (!error.relatedAsset.empty()) {
        text += " (asset: " + error.relatedAsset + ")";
    }
    if (!error.diagnostic.empty()) {
        text += ": " + error.diagnostic;
    }
    return text;
}

const char *VehiclePackName(uint8_t vehicleModel) noexcept {
    // Same table as VehiclePackName() in FV src/validation/planning/replay_asset_route.cpp.
    switch (static_cast<fv::VehicleModel>(vehicleModel)) {
    case fv::VehicleModel::SnowCar: return "Alpine";
    case fv::VehicleModel::DesertCar: return "Speed";
    case fv::VehicleModel::RallyCar: return "Rally";
    case fv::VehicleModel::IslandCar: return "Island";
    case fv::VehicleModel::CoastCar: return "Coast";
    case fv::VehicleModel::BayCar: return "Bay";
    case fv::VehicleModel::StadiumCar: return "Stadium";
    case fv::VehicleModel::Unknown: break;
    }
    return nullptr;
}

}  // namespace fv_shim

namespace {

using fv_shim::DescribeValidationError;
using fv_shim::Fail;

const char *SandboxCodeName(fvx::PhysicsSandboxErrorCode code) noexcept {
    switch (code) {
    case fvx::PhysicsSandboxErrorCode::InvalidSandbox: return "InvalidSandbox";
    case fvx::PhysicsSandboxErrorCode::InvalidRequest: return "InvalidRequest";
    case fvx::PhysicsSandboxErrorCode::ReplayLoadingFailed: return "ReplayLoadingFailed";
    case fvx::PhysicsSandboxErrorCode::MapLoadingFailed: return "MapLoadingFailed";
    case fvx::PhysicsSandboxErrorCode::SimulationFailed: return "SimulationFailed";
    case fvx::PhysicsSandboxErrorCode::IncompatibleState: return "IncompatibleState";
    case fvx::PhysicsSandboxErrorCode::AllocationFailed: return "AllocationFailed";
    case fvx::PhysicsSandboxErrorCode::UnexpectedFailure: return "UnexpectedFailure";
    }
    return "Unknown";
}

int32_t FailSandbox(const char *operation, const fvx::PhysicsSandboxError &error) noexcept {
    try {
        std::string text = std::string(operation) + ": " + SandboxCodeName(error.code);
        if (!error.diagnostic.empty()) text += ": " + error.diagnostic;
        if (error.validationError.code != fv::ValidationErrorCode::None &&
            error.validationError.code != fv::ValidationErrorCode::UnexpectedFailure) {
            text += " [" + DescribeValidationError(error.validationError) + "]";
        } else if (!error.validationError.diagnostic.empty()) {
            text += " [" + error.validationError.diagnostic + "]";
        }
        return Fail(static_cast<int32_t>(error.code) + 1, std::move(text));
    } catch (...) {
        return Fail(static_cast<int32_t>(error.code) + 1, operation);
    }
}

void Copy3(float out[3], const fv::Vector3 &v) noexcept {
    out[0] = v.x;
    out[1] = v.y;
    out[2] = v.z;
}

void FillState(const fvx::PhysicsSandboxStateView &v, FvStateView *out) noexcept {
    if (out == nullptr) return;
    std::memset(out, 0, sizeof(*out));
    out->tick = v.tick;
    out->time_ms = v.timeMs;
    out->duration_ms = v.durationMs;
    FvCarState &c = out->car;
    c.rotation[0] = v.car.rotationX;
    c.rotation[1] = v.car.rotationY;
    c.rotation[2] = v.car.rotationZ;
    c.rotation[3] = v.car.rotationW;
    Copy3(c.position, v.car.position);
    Copy3(c.linear_speed, v.car.linearSpeed);
    Copy3(c.angular_speed, v.car.angularSpeed);
    Copy3(c.force, v.car.force);
    Copy3(c.torque, v.car.torque);
    Copy3(c.local_speed, v.car.localSpeed);
    Copy3(c.camera_support_up, v.car.cameraSupportUp);
    c.signed_speed = v.car.signedSpeed;
    c.turbo = v.car.turbo;
    c.camera_flight_transition = v.car.cameraFlightTransition;
    c.rpm = v.car.rpm;
    c.turning_rate = v.car.turningRate;
    c.turbo_boost_factor = v.car.turboBoostFactor;
    c.gear = v.car.gear;
    c.turbo_type = v.car.turboType;
    for (int i = 0; i < 4; ++i) {
        c.wheel_surface[i] = v.car.wheelSurface[i];
        c.wheel_contact[i] = v.car.wheelContact[i] ? 1u : 0u;
        c.wheel_has_surface[i] = v.car.wheelHasSurface[i] ? 1u : 0u;
        c.wheel_sliding[i] = v.car.wheelSliding[i] ? 1u : 0u;
    }
    c.burning = v.car.burning ? 1u : 0u;
    c.gear_changed = v.car.gearChanged ? 1u : 0u;
    c.free_wheeling = v.car.freeWheeling ? 1u : 0u;
    c.lateral_contact = v.car.lateralContact ? 1u : 0u;
    c.sliding = v.car.sliding ? 1u : 0u;
    out->accelerate = v.accelerate;
    out->brake = v.brake;
    out->steering = v.steering;
    out->checkpoints_collected = v.checkpointsCollected;
    out->checkpoints_total = v.checkpointsTotal;
    out->completed_laps = v.completedLaps;
    out->total_laps = v.totalLaps;
    out->respawn_count = v.respawnCount;
    out->accepted_checkpoint_events = static_cast<uint32_t>(v.acceptedCheckpointEvents.size());
    out->race_completed = v.raceCompleted ? 1u : 0u;
    if (v.finishTimeMs) {
        out->has_finish_time = 1u;
        out->finish_time_ms = *v.finishTimeMs;
    }
    if (v.finishTime) {
        out->has_finish_estimate = 1u;
        out->finish_lower_ns = v.finishTime->lowerBoundNs;
        out->finish_upper_ns = v.finishTime->upperBoundNs;
        out->finish_estimated_ns = v.finishTime->estimatedNs;
    }
    if (v.stuntsScore) {
        out->has_stunts_score = 1u;
        out->stunts_score = *v.stuntsScore;
    }
    out->map_environment = static_cast<uint8_t>(v.mapEnvironment);
    out->vehicle_model = static_cast<uint8_t>(v.vehicleModel);
}

fvx::PhysicsSandboxInputEvent ToSandboxEvent(const FvInputEvent &e) noexcept {
    fvx::PhysicsSandboxInputEvent result;
    result.timeMs = e.time_ms;
    result.action = static_cast<fvx::PhysicsSandboxInputAction>(e.action);
    result.value.kind = static_cast<fvx::PhysicsSandboxInputValueKind>(e.kind);
    result.value.switchState = static_cast<fvx::PhysicsSandboxSwitchState>(e.switch_state);
    result.value.analog = e.analog;
    return result;
}

FvInputEvent FromSandboxEvent(const fvx::PhysicsSandboxInputEvent &e) noexcept {
    FvInputEvent result{};
    result.time_ms = e.timeMs;
    result.action = static_cast<uint8_t>(e.action);
    result.kind = static_cast<uint8_t>(e.value.kind);
    result.switch_state = static_cast<uint8_t>(e.value.switchState);
    result.analog = e.value.analog;
    return result;
}

bool ValidEvent(const FvInputEvent &e) noexcept {
    return e.action <= FV_ACTION_RESPAWN && e.kind <= FV_VALUE_ANALOG &&
           e.switch_state <= FV_SWITCH_NONCANONICAL &&
           e.analog >= fv::kAnalogInputMinimum && e.analog <= fv::kAnalogInputMaximum;
}

int32_t ConvertEvents(const FvInputEvent *events, size_t count,
                      std::vector<fvx::PhysicsSandboxInputEvent> *out) {
    if (count != 0u && events == nullptr) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "events == NULL bei count > 0");
    }
    out->reserve(count);
    for (size_t i = 0; i < count; ++i) {
        if (!ValidEvent(events[i])) {
            return Fail(FV_ERR_INVALID_ARGUMENT, "invalid input event no. " + std::to_string(i));
        }
        out->push_back(ToSandboxEvent(events[i]));
    }
    return FV_OK;
}

}  // namespace

extern "C" {

FV_API uint32_t fv_abi_version(void) { return FV_SHIM_ABI_VERSION; }

FV_API int32_t fv_set_cache_dir(const char *utf8_dir) {
    FV_GUARD_BEGIN
    if (!fv_shim::SetDecodedCacheDir(utf8_dir != nullptr ? utf8_dir : "")) {
        return Fail(FV_ERR_ASSET_SOURCE, "cache folder cannot be created");
    }
    return FV_OK;
    FV_GUARD_END
}

FV_API size_t fv_struct_size(uint32_t which) {
    switch (which) {
    case FV_STRUCT_OPEN_OPTIONS: return sizeof(FvOpenOptions);
    case FV_STRUCT_INPUT_EVENT: return sizeof(FvInputEvent);
    case FV_STRUCT_CAR_STATE: return sizeof(FvCarState);
    case FV_STRUCT_STATE_VIEW: return sizeof(FvStateView);
    case FV_STRUCT_ELLIPSOID: return sizeof(FvEllipsoid);
    case FV_STRUCT_RENDER_VERTEX: return sizeof(FvRenderVertex);
    case FV_STRUCT_RENDER_SUBSET: return sizeof(FvRenderSubset);
    case FV_STRUCT_RENDER_SCENE_COUNTS: return sizeof(FvRenderSceneCounts);
    case FV_STRUCT_RENDER_MESH_VIEW: return sizeof(FvRenderMeshView);
    case FV_STRUCT_RENDER_MATERIAL_VIEW: return sizeof(FvRenderMaterialView);
    case FV_STRUCT_MATERIAL_BITMAP_VIEW: return sizeof(FvMaterialBitmapView);
    case FV_STRUCT_RENDER_INSTANCE_VIEW: return sizeof(FvRenderInstanceView);
    case FV_STRUCT_VEHICLE_MODEL_COUNTS: return sizeof(FvVehicleModelCounts);
    case FV_STRUCT_VEHICLE_PART_VIEW: return sizeof(FvVehiclePartView);
    case FV_STRUCT_VEHICLE_WHEEL_VIEW: return sizeof(FvVehicleWheelView);
    case FV_STRUCT_VEHICLE_VISUAL_TUNING: return sizeof(FvVehicleVisualTuning);
    case FV_STRUCT_CAMERA_POSE: return sizeof(FvCameraPose);
    case FV_STRUCT_LIGHTMAP_CORPUS_VIEW: return sizeof(FvLightmapCorpusView);
    case FV_STRUCT_SPRITE_VERTEX: return sizeof(FvSpriteVertex);
    case FV_STRUCT_SPRITE_BATCH_VIEW: return sizeof(FvSpriteBatchView);
    case FV_STRUCT_TRIGGER_VIEW: return sizeof(FvTriggerView);
    default: return 0u;
    }
}

FV_API const char *fv_last_error(void) { return g_lastError.c_str(); }

FV_API int32_t fv_sandbox_open(const FvOpenOptions *options, FvSandbox **out_sandbox,
                               FvStateView *out_initial) {
    FV_GUARD_BEGIN
    if (out_sandbox == nullptr || options == nullptr) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "options/out_sandbox == NULL");
    }
    *out_sandbox = nullptr;
    if (options->packs_dir_utf8 == nullptr || options->scenario_bytes == nullptr ||
        options->scenario_len == 0u) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "packs folder or scenario bytes missing");
    }
    if (options->backend > FV_BACKEND_OPTIMIZED_CPU) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "only CPU backends (Reference, OptimizedCpu) are built");
    }

    fv_shim::SampleScope sample("fv_sandbox_open");
    fv_shim::ProfileTimer timer;
    // Same source as fv::OpenInstalledPackDirectory, with the pack files cached for the process.
    tmnf::platform::InstallNativeSystemFileOperations();
    fv::Result<fv::native_detail::InstalledPackRoot> resolved =
            fv::native_detail::ResolveInstalledPackRoot(options->packs_dir_utf8);
    if (!resolved) {
        return Fail(FV_ERR_ASSET_SOURCE,
                    "packs folder not usable: " + DescribeValidationError(resolved.Error()));
    }
    fv::Result<fv::AssetSource> source = fv::CreateAssetSource(fv_shim::CachedPackProvider(resolved.Value()));
    timer.Lap("open: asset source");
    if (!source) {
        return Fail(FV_ERR_ASSET_SOURCE,
                    "packs folder not usable: " + DescribeValidationError(source.Error()));
    }

    fvx::PhysicsSandboxOptions sandboxOptions;
    sandboxOptions.backend = static_cast<fv::SimulationBackend>(options->backend);
    if (options->tick_ms != 0u) sandboxOptions.tickDurationMs = options->tick_ms;
    if (options->canonical != 0u) {
        sandboxOptions.timelineMode = fvx::PhysicsSandboxTimelineMode::Canonical;
        sandboxOptions.simulationHorizonMs = options->horizon_ms;
    }

    // The material overlay rebuilds the same track from the same packs; its first phase does not need FV's
    // result, so it runs next to FV's load.
    std::future<std::shared_ptr<fv_shim::OverlayPrep>> overlayPrep;
    if (fv_shim::PrefetchEnabled()) {
        overlayPrep = std::async(
                std::launch::async,
                [packs = std::string(options->packs_dir_utf8),
                 scenario = std::vector<std::uint8_t>(options->scenario_bytes,
                                                      options->scenario_bytes + options->scenario_len),
                 canonical = options->canonical != 0u] { return fv_shim::PrepareMaterialOverlay(packs, scenario, canonical); });
    }
    fvx::PhysicsSandboxResult<fvx::PhysicsSandbox> created =
            fvx::CreatePhysicsSandbox(std::move(source).Value(), sandboxOptions);
    if (!created) return FailSandbox("CreatePhysicsSandbox", created.Error());
    timer.Lap("open: CreatePhysicsSandbox");

    const fv::ReplayIdentity identity{options->scenario_name_utf8 != nullptr
                                              ? std::string(options->scenario_name_utf8)
                                              : std::string("scenario.Gbx")};
    const fv::ByteView bytes{reinterpret_cast<const std::byte *>(options->scenario_bytes),
                             options->scenario_len};
    fvx::PhysicsSandboxResult<fvx::PhysicsSandboxStateView> loaded =
            options->canonical != 0u ? created.Value().LoadScenario(bytes, identity)
                                     : created.Value().LoadReplay(bytes, identity);
    if (!loaded) {
        return FailSandbox(options->canonical != 0u ? "LoadScenario" : "LoadReplay", loaded.Error());
    }

    timer.Lap("open: LoadScenario/LoadReplay");
    fvx::PhysicsSandboxResult<fvx::PhysicsSandboxSceneView> scene = created.Value().ReadScene();
    if (!scene) return FailSandbox("ReadScene", scene.Error());
    timer.Lap("open: ReadScene");

    auto *handle = new FvSandbox(std::move(created).Value(), sandboxOptions.tickDurationMs,
                                 std::move(scene).Value());
    handle->packsDir = options->packs_dir_utf8;
    handle->scenarioBytes.assign(options->scenario_bytes, options->scenario_bytes + options->scenario_len);
    handle->canonical = options->canonical != 0u;
    handle->overlayPrep = std::move(overlayPrep);
    FillState(loaded.Value(), out_initial);
    *out_sandbox = handle;
    return FV_OK;
    FV_GUARD_END
}

FV_API void fv_sandbox_free(FvSandbox *sandbox) { delete sandbox; }

FV_API int32_t fv_sandbox_read_state(const FvSandbox *sandbox, FvStateView *out) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    auto view = sandbox->sandbox.ReadState();
    if (!view) return FailSandbox("ReadState", view.Error());
    FillState(view.Value(), out);
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_read_wheels(const FvSandbox *sandbox, FvWheelSuspension *out) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    auto view = sandbox->sandbox.ReadState();
    if (!view) return FailSandbox("ReadState", view.Error());
    for (int i = 0; i < 4; ++i) out->damper_absorb[i] = view.Value().car.wheelDamperAbsorb[i];
    out->rest_absorb = view.Value().car.wheelRestDamperAbsorb;
    for (int i = 0; i < 4; ++i) {
        out->slip_ratio[i] = view.Value().car.wheelSlipRatio[i];
        out->slip_speed[i] = view.Value().car.wheelSlipSpeed[i];
    }
    out->body_side_spring = view.Value().car.feedbackSideSpring;
    out->body_forward_spring = view.Value().car.feedbackForwardSpring;
    return FV_OK;
    FV_GUARD_END
}

namespace {

FvBodyMotion MotionOf(const FvStateView &s) {
    FvBodyMotion m{};
    std::memcpy(m.position, s.car.position, sizeof(m.position));
    std::memcpy(m.rotation, s.car.rotation, sizeof(m.rotation));
    std::memcpy(m.linear_speed, s.car.linear_speed, sizeof(m.linear_speed));
    std::memcpy(m.angular_speed, s.car.angular_speed, sizeof(m.angular_speed));
    return m;
}

// A tick as seen from the lift that carries the car, see fv_shim_lift.cpp.
int32_t AdvanceWithLifts(FvSandbox *sandbox, uint32_t ticks, FvStateView *out) {
    if (ticks != 1u || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "with lifts one tick at a time");
    float off[3] = {}, lift[3] = {};
    const bool carried = fv_shim::CarriedBy(*sandbox->lifts, off, lift);
    FvStateView before{};
    if (carried) {
        if (const int32_t code = fv_sandbox_read_state(sandbox, &before); code != FV_OK) return code;
        FvBodyMotion m = MotionOf(before);
        for (int i = 0; i < 3; ++i) m.linear_speed[i] -= off[i];
        if (const int32_t code = fv_sandbox_set_motion(sandbox, &m); code != FV_OK) return code;
    }
    {
        const fv_shim::PortalScope portals(sandbox->portals.get());
        const fv_shim::LiftScope lifts(sandbox->lifts.get());
        auto view = sandbox->sandbox.AdvanceTicks(1u);
        if (!view) return FailSandbox("AdvanceTicks", view.Error());
        FillState(view.Value(), out);
    }
    // A respawn has put the car somewhere else.
    if (!carried || out->respawn_count != before.respawn_count) return FV_OK;
    FvBodyMotion m = MotionOf(*out);
    for (int i = 0; i < 3; ++i) {
        m.linear_speed[i] += lift[i];
        m.position[i] += lift[i] * 0.001f * static_cast<float>(sandbox->tickMs);
    }
    std::memcpy(out->car.position, m.position, sizeof(m.position));
    std::memcpy(out->car.linear_speed, m.linear_speed, sizeof(m.linear_speed));
    return fv_sandbox_set_motion(sandbox, &m);
}

}  // namespace

FV_API int32_t fv_sandbox_turbo_progress(const FvSandbox *sandbox, float *out) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    auto view = sandbox->sandbox.ReadState();
    if (!view) return FailSandbox("ReadState", view.Error());
    *out = view.Value().car.turboProgress;
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_advance(FvSandbox *sandbox, uint32_t ticks, FvStateView *out) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "sandbox == NULL");
    if (ticks == 0u) return fv_sandbox_read_state(sandbox, out);
    if (sandbox->lifts) return AdvanceWithLifts(sandbox, ticks, out);
    const fv_shim::PortalScope portals(sandbox->portals.get());
    auto view = sandbox->sandbox.AdvanceTicks(ticks);
    if (!view) return FailSandbox("AdvanceTicks", view.Error());
    FillState(view.Value(), out);
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_remaining_ticks(const FvSandbox *sandbox, uint64_t *out) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    auto view = sandbox->sandbox.ReadState();
    if (!view) return FailSandbox("ReadState", view.Error());
    const auto &v = view.Value();
    *out = v.durationMs > v.timeMs ? (v.durationMs - v.timeMs) / sandbox->tickMs : 0u;
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_set_horizon(FvSandbox *sandbox, uint32_t horizon_ms, FvStateView *out) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "sandbox == NULL");
    auto view = sandbox->sandbox.SetSimulationHorizonMs(horizon_ms);
    if (!view) return FailSandbox("SetSimulationHorizonMs", view.Error());
    FillState(view.Value(), out);
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_capture(const FvSandbox *sandbox, FvSavedState **out_state) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || out_state == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    *out_state = nullptr;
    auto state = sandbox->sandbox.CaptureState();
    if (!state) return FailSandbox("CaptureState", state.Error());
    *out_state = new FvSavedState{std::move(state).Value()};
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_restore(FvSandbox *sandbox, const FvSavedState *state, FvStateView *out) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || state == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    auto view = sandbox->sandbox.RestoreState(state->state);
    if (sandbox->lifts) fv_shim::LeaveLift(*sandbox->lifts);
    if (!view) return FailSandbox("RestoreState", view.Error());
    FillState(view.Value(), out);
    return FV_OK;
    FV_GUARD_END
}

FV_API void fv_saved_state_free(FvSavedState *state) { delete state; }

FV_API int32_t fv_sandbox_map_name(const FvSandbox *sandbox, char *buf, size_t cap, size_t *out_len) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || out_len == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    auto name = sandbox->sandbox.ReadMapName();
    if (!name) return FailSandbox("ReadMapName", name.Error());
    const std::string &text = name.Value();
    *out_len = text.size();
    if (buf == nullptr || cap < text.size() + 1u) {
        return Fail(FV_ERR_BUFFER_TOO_SMALL, "buffer for map name too small");
    }
    std::memcpy(buf, text.data(), text.size());
    buf[text.size()] = '\0';
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_read_inputs(const FvSandbox *sandbox, FvInputEvent *buf, size_t cap,
                                      size_t *out_count) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || out_count == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    auto inputs = sandbox->sandbox.ReadInputs();
    if (!inputs) return FailSandbox("ReadInputs", inputs.Error());
    const auto &events = inputs.Value();
    *out_count = events.size();
    if (events.size() > cap || (buf == nullptr && !events.empty())) {
        return Fail(FV_ERR_BUFFER_TOO_SMALL, "buffer for inputs too small");
    }
    for (size_t i = 0; i < events.size(); ++i) buf[i] = FromSandboxEvent(events[i]);
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_replace_inputs(FvSandbox *sandbox, const FvInputEvent *events, size_t count) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "sandbox == NULL");
    std::vector<fvx::PhysicsSandboxInputEvent> converted;
    if (int32_t rc = ConvertEvents(events, count, &converted); rc != FV_OK) return rc;
    auto result = sandbox->sandbox.ReplaceInputs(std::move(converted));
    if (!result) return FailSandbox("ReplaceInputs", result.Error());
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_replace_input_window(FvSandbox *sandbox, int64_t min_ms, int64_t max_ms,
                                               const FvInputEvent *events, size_t count) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "sandbox == NULL");
    std::vector<fvx::PhysicsSandboxInputEvent> converted;
    if (int32_t rc = ConvertEvents(events, count, &converted); rc != FV_OK) return rc;
    auto result = sandbox->sandbox.ReplaceInputWindow(min_ms, max_ms, std::move(converted));
    if (!result) return FailSandbox("ReplaceInputWindow", result.Error());
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_car_ellipsoids(const FvSandbox *sandbox, FvEllipsoid *buf, size_t cap,
                                         size_t *out_count) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || out_count == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    const auto &ellipsoids = sandbox->scene.carEllipsoids;
    *out_count = ellipsoids.size();
    if (ellipsoids.size() > cap || (buf == nullptr && !ellipsoids.empty())) {
        return Fail(FV_ERR_BUFFER_TOO_SMALL, "buffer for ellipsoids too small");
    }
    for (size_t i = 0; i < ellipsoids.size(); ++i) {
        const auto &e = ellipsoids[i];
        FvEllipsoid &o = buf[i];
        o.rotation[0] = e.rotationX;
        o.rotation[1] = e.rotationY;
        o.rotation[2] = e.rotationZ;
        o.rotation[3] = e.rotationW;
        Copy3(o.center, e.position);
        Copy3(o.radii, e.radii);
    }
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_collision_triangle_count(const FvSandbox *sandbox, size_t *out_count) {
    if (sandbox == nullptr || out_count == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    *out_count = sandbox->scene.collisionTriangles.size();
    return FV_OK;
}

FV_API int32_t fv_sandbox_collision_triangles(const FvSandbox *sandbox, FvCollisionTriangle *buf, size_t cap,
                                              size_t *out_len) {
    if (sandbox == nullptr || out_len == nullptr || (buf == nullptr && cap != 0)) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    }
    const auto &all = sandbox->scene.collisionTriangles;
    *out_len = all.size();
    for (std::size_t i = 0; i < all.size() && i < cap; ++i) {
        Copy3(buf[i].corners, all[i].a);
        Copy3(buf[i].corners + 3, all[i].b);
        Copy3(buf[i].corners + 6, all[i].c);
        buf[i].surface = all[i].surface;
    }
    return FV_OK;
}

FV_API int32_t fv_sandbox_render_scene(const FvSandbox *sandbox, FvRenderScene **out_scene) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || out_scene == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    *out_scene = nullptr;
    fv_shim::SampleScope sample("fv_sandbox_render_scene");
    fv_shim::ProfileTimer timer;
    auto scene = sandbox->sandbox.ReadRenderScene();
    timer.Lap("render_scene: ReadRenderScene");
    if (!scene) return FailSandbox("ReadRenderScene", scene.Error());
    if (!scene.Value()) return Fail(FV_ERR_UNEXPECTED, "empty render scene");
    std::shared_ptr<const fv_shim::MaterialOverlay> overlay;
    {
        std::lock_guard<std::mutex> lock(sandbox->overlayMutex);
        if (!sandbox->overlay) {
            std::shared_ptr<fv_shim::OverlayPrep> prep =
                    sandbox->overlayPrep.valid() ? sandbox->overlayPrep.get()
                                                 : fv_shim::PrepareMaterialOverlay(sandbox->packsDir,
                                                                                   sandbox->scenarioBytes,
                                                                                   sandbox->canonical);
            sandbox->overlay = fv_shim::FinishMaterialOverlay(prep, *scene.Value());
        }
        overlay = sandbox->overlay;
    }
    timer.Lap("render_scene: overlay");
    *out_scene = new FvRenderScene{std::move(scene).Value(), std::move(overlay)};
    return FV_OK;
    FV_GUARD_END
}

FV_API void fv_render_scene_free(FvRenderScene *scene) { delete scene; }

FV_API int32_t fv_render_scene_counts(const FvRenderScene *scene, FvRenderSceneCounts *out) {
    if (scene == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    out->meshes = scene->MeshCount();
    out->materials = scene->Materials().size();
    out->instances = scene->InstanceCount();
    out->diagnostics = scene->overlay->diagnostics.size();
    out->total_vertices = 0u;
    out->total_indices = 0u;
    for (size_t i = 0; i < out->meshes; ++i) {
        out->total_vertices += scene->Mesh(i).vertices.size();
        out->total_indices += scene->Mesh(i).indices.size();
    }
    return FV_OK;
}

FV_API int32_t fv_render_scene_mesh(const FvRenderScene *scene, size_t index, FvRenderMeshView *out) {
    if (scene == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    if (index >= scene->MeshCount()) return Fail(FV_ERR_OUT_OF_RANGE, "mesh index out of range");
    const auto &m = scene->Mesh(index);
    std::memset(out, 0, sizeof(*out));
    out->id = m.id;
    out->vertices = reinterpret_cast<const FvRenderVertex *>(m.vertices.data());
    out->vertex_count = m.vertices.size();
    out->indices = m.indices.data();
    out->index_count = m.indices.size();
    out->subsets = reinterpret_cast<const FvRenderSubset *>(m.subsets.data());
    out->subset_count = m.subsets.size();
    Copy3(out->bounds_min, m.boundsMin);
    Copy3(out->bounds_max, m.boundsMax);
    out->has_normals = m.hasNormals ? 1u : 0u;
    out->has_tangents = m.hasTangents ? 1u : 0u;
    out->has_vertex_colors = m.hasVertexColors ? 1u : 0u;
    out->has_uv0 = m.hasUv0 ? 1u : 0u;
    out->has_uv1 = m.hasUv1 ? 1u : 0u;
    return FV_OK;
}

FV_API int32_t fv_render_scene_material(const FvRenderScene *scene, size_t index,
                                        FvRenderMaterialView *out) {
    if (scene == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    const auto &materials = scene->Materials();
    if (index >= materials.size()) return Fail(FV_ERR_OUT_OF_RANGE, "material index out of range");
    const auto &m = materials[index];
    std::memset(out, 0, sizeof(*out));
    out->id = m.id;
    out->source_path = m.sourcePath.c_str();
    out->model_path = m.modelPath.c_str();
    out->shader_path = m.shaderPath.c_str();
    out->bitmap_count = m.bitmaps.size();
    out->shader_flags = m.shaderFlags;
    out->surface_material_id = m.surfaceMaterialId;
    out->water = m.water ? 1u : 0u;
    out->cube_map = m.cubeMap ? 1u : 0u;
    out->render_target = m.renderTarget ? 1u : 0u;
    return FV_OK;
}

FV_API int32_t fv_render_scene_material_bitmap(const FvRenderScene *scene, size_t material,
                                               size_t bitmap, FvMaterialBitmapView *out) {
    if (scene == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    const auto &materials = scene->Materials();
    if (material >= materials.size()) return Fail(FV_ERR_OUT_OF_RANGE, "material index out of range");
    const auto &bitmaps = materials[material].bitmaps;
    if (bitmap >= bitmaps.size()) return Fail(FV_ERR_OUT_OF_RANGE, "bitmap index out of range");
    const auto &b = bitmaps[bitmap];
    out->sampler_name = b.samplerName.c_str();
    out->source_path = b.sourcePath.c_str();
    out->bitmap_class_id = b.bitmapClassId;
    out->render_class_id = b.renderClassId;
    return FV_OK;
}

FV_API int32_t fv_render_scene_instance(const FvRenderScene *scene, size_t index,
                                        FvRenderInstanceView *out) {
    if (scene == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    if (index >= scene->InstanceCount()) return Fail(FV_ERR_OUT_OF_RANGE, "instance index out of range");
    const auto &i = scene->Instance(index);
    std::memset(out, 0, sizeof(*out));
    out->id = i.id;
    out->mesh_index = i.meshIndex;
    out->material_index = scene->overlay->applied ? scene->overlay->instanceMaterials[index] : i.materialIndex;
    Copy3(out->basis_x, i.worldTransform.basisX);
    Copy3(out->basis_y, i.worldTransform.basisY);
    Copy3(out->basis_z, i.worldTransform.basisZ);
    Copy3(out->translation, i.worldTransform.translation);
    out->lod_level = i.lodLevel;
    out->lod_far_distance = i.lodFarDistance;
    if (scene->overlay->applied && index < scene->handle->instances.size() && index < scene->overlay->instanceLod.size()) {
        out->lod_level = scene->overlay->instanceLod[index];
        out->lod_far_distance = scene->overlay->instanceLodFar[index];
    }
    out->purpose = static_cast<uint8_t>(i.purpose);
    out->render_layer = static_cast<uint8_t>(i.renderLayer);
    out->visible = i.visible ? 1u : 0u;
    out->casts_shadows = i.castsShadows ? 1u : 0u;
    out->block_name = i.provenance.blockName.c_str();
    out->collection = i.provenance.collection.c_str();
    return FV_OK;
}

FV_API int32_t fv_render_scene_diagnostic(const FvRenderScene *scene, size_t index, uint32_t *out_code,
                                          const char **out_message) {
    if (scene == nullptr || out_code == nullptr || out_message == nullptr) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    }
    const auto &diagnostics = scene->overlay->diagnostics;
    if (index >= diagnostics.size()) return Fail(FV_ERR_OUT_OF_RANGE, "diagnostic index out of range");
    *out_code = diagnostics[index].code;
    *out_message = diagnostics[index].message.c_str();
    return FV_OK;
}

FV_API int32_t fv_render_scene_sprite_count(const FvRenderScene *scene, size_t *out_count) {
    if (scene == nullptr || out_count == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    *out_count = scene->overlay->applied ? scene->overlay->sprites.size() : 0u;
    return FV_OK;
}

FV_API int32_t fv_render_scene_sprite(const FvRenderScene *scene, size_t index, FvSpriteBatchView *out) {
    if (scene == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    if (!scene->overlay->applied || index >= scene->overlay->sprites.size()) {
        return Fail(FV_ERR_OUT_OF_RANGE, "sprite index out of range");
    }
    const fv_shim::SpriteBatch &s = scene->overlay->sprites[index];
    std::memset(out, 0, sizeof(*out));
    out->material_index = s.material;
    Copy3(out->basis_x, s.transform.basisX);
    Copy3(out->basis_y, s.transform.basisY);
    Copy3(out->basis_z, s.transform.basisZ);
    Copy3(out->translation, s.transform.translation);
    out->lod_level = s.lodLevel;
    out->lod_far_distance = s.lodFar;
    out->purpose = s.purpose;
    out->visible = s.visible ? 1u : 0u;
    out->casts_shadows = s.castsShadows ? 1u : 0u;
    out->atlas_columns = s.atlasColumns;
    out->atlas_rows = s.atlasRows;
    out->flags = s.flags;
    out->scale = s.scale;
    out->vertex_count = s.vertices.size();
    out->vertices = reinterpret_cast<const FvSpriteVertex *>(s.vertices.data());
    out->block_name = s.blockName.c_str();
    return FV_OK;
}

FV_API int32_t fv_render_scene_linked_solid_count(const FvRenderScene *scene, size_t *out_count) {
    if (scene == nullptr || out_count == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    *out_count = scene->overlay->applied ? scene->overlay->linkedSolids.size() : 0u;
    return FV_OK;
}

FV_API int32_t fv_render_scene_linked_solid(const FvRenderScene *scene, size_t index, FvLinkedSolidView *out) {
    if (scene == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    if (!scene->overlay->applied || index >= scene->overlay->linkedSolids.size()) {
        return Fail(FV_ERR_OUT_OF_RANGE, "link index out of range");
    }
    const fv_shim::LinkedSolid &l = scene->overlay->linkedSolids[index];
    std::memset(out, 0, sizeof(*out));
    Copy3(out->basis_x, l.transform.basisX);
    Copy3(out->basis_y, l.transform.basisY);
    Copy3(out->basis_z, l.transform.basisZ);
    Copy3(out->translation, l.transform.translation);
    out->solid_path = l.solidPath.c_str();
    out->name = l.name.c_str();
    out->block_name = l.blockName.c_str();
    return FV_OK;
}

FV_API int32_t fv_render_scene_trigger_count(const FvRenderScene *scene, size_t *out_count) {
    if (scene == nullptr || out_count == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    *out_count = scene->overlay->applied ? scene->overlay->triggers.size() : 0u;
    return FV_OK;
}

FV_API int32_t fv_render_scene_trigger(const FvRenderScene *scene, size_t index, FvTriggerView *out) {
    if (scene == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    if (!scene->overlay->applied || index >= scene->overlay->triggers.size()) {
        return Fail(FV_ERR_OUT_OF_RANGE, "trigger index out of range");
    }
    const fv_shim::Trigger &t = scene->overlay->triggers[index];
    std::memset(out, 0, sizeof(*out));
    out->positions = t.positions.data();
    out->triangle_count = t.positions.size() / 9u;
    out->block_name = t.blockName.c_str();
    Copy3(out->spawn_basis_x, t.spawn.basisX);
    Copy3(out->spawn_basis_y, t.spawn.basisY);
    Copy3(out->spawn_basis_z, t.spawn.basisZ);
    Copy3(out->spawn_translation, t.spawn.translation);
    out->role = t.role;
    out->has_spawn = t.hasSpawn ? 1u : 0u;
    return FV_OK;
}

FV_API int32_t fv_render_scene_corpus_count(const FvRenderScene *scene, size_t *out_count) {
    if (scene == nullptr || out_count == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    *out_count = scene->overlay->corpora.size();
    return FV_OK;
}

FV_API int32_t fv_render_scene_corpus(const FvRenderScene *scene, size_t index, FvLightmapCorpusView *out) {
    if (scene == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    const auto &corpora = scene->overlay->corpora;
    if (index >= corpora.size()) return Fail(FV_ERR_OUT_OF_RANGE, "corpus index out of range");
    const auto &c = corpora[index];
    std::memset(out, 0, sizeof(*out));
    for (int k = 0; k < 3; ++k) {
        out->center[k] = c.center[k];
        out->half_extents[k] = c.halfExtents[k];
    }
    out->tile_count_u = c.tileCountU;
    out->tile_count_known = c.tileCountKnown ? 1u : 0u;
    out->outside = c.outside ? 1u : 0u;
    out->has_lightmap = c.hasLightmap ? 1u : 0u;
    out->purpose = c.purpose;
    out->solid_path = c.solidPath.c_str();
    out->scene_object_id = c.sceneObjectId.c_str();
    return FV_OK;
}

FV_API int32_t fv_render_scene_instance_corpus(const FvRenderScene *scene, size_t instance, int32_t *out_corpus) {
    if (scene == nullptr || out_corpus == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    if (instance >= scene->InstanceCount()) return Fail(FV_ERR_OUT_OF_RANGE, "instance index out of range");
    const auto &corpus = scene->overlay->instanceCorpus;
    *out_corpus = instance < corpus.size() ? corpus[instance] : -1;
    return FV_OK;
}

FV_API int32_t fv_render_scene_mesh_uv_set_count(const FvRenderScene *scene, size_t mesh, size_t *out_sets) {
    if (scene == nullptr || out_sets == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    if (mesh >= scene->MeshCount()) return Fail(FV_ERR_OUT_OF_RANGE, "mesh index out of range");
    const auto &sets = scene->overlay->meshUvSets;
    *out_sets = mesh < sets.size() ? sets[mesh].size() : 0u;
    return FV_OK;
}

FV_API int32_t fv_render_scene_mesh_uv_set(const FvRenderScene *scene, size_t mesh, size_t set,
                                           const float **out_uv, size_t *out_count) {
    if (scene == nullptr || out_uv == nullptr || out_count == nullptr) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    }
    const auto &sets = scene->overlay->meshUvSets;
    if (mesh >= sets.size() || set >= sets[mesh].size()) return Fail(FV_ERR_OUT_OF_RANGE, "UV set out of range");
    const auto &uv = sets[mesh][set];
    *out_uv = uv.empty() ? nullptr : uv.data();
    *out_count = uv.size() / 2u;
    return FV_OK;
}

}  // extern "C"
