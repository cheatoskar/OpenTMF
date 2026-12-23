// Moving the car body between two ticks for game modes (portals, car-to-car collisions, items).
//
// FV has no such entry point: the body state is changed in a runtime clone (the same clone CaptureState and
// RestoreState use) and the clone goes back into the session. PhysicsSandboxSessionAccess comes from the patch
// zcar-motion-access.
#include "fv_shim.h"
#include "fv_shim_internal.h"

#include <cmath>
#include <cstring>

#include "engine/core/gm_types.h"
#include "engine/physics/dynamics/hms_dyna.h"
#include "engine/scene/scene_vehicle_car.h"
#include "simulation/runtime/replay_deterministic_execution.h"
#include "simulation/runtime/replay_simulation_session.h"
#include "validation/api/physics_sandbox_session_access.h"

using forevervalidator::experimental::PhysicsSandboxSessionAccess;
using fv_shim::Fail;

// Mirrored in crates/tmf-physics-sys.
static_assert(sizeof(FvBodyMotion) == 52 && sizeof(FvBodyParams) == 32);

namespace {

bool AllFinite(const float *values, std::size_t count) {
    for (std::size_t i = 0; i < count; i++) {
        if (!std::isfinite(values[i])) return false;
    }
    return true;
}

GmVec3 Vec(const float (&v)[3]) { return GmVec3{v[0], v[1], v[2]}; }

// Bitwise, so that writing back an unchanged pose never renormalises the rotation.
template <typename T>
bool SameBits(const T &a, const T &b) {
    return std::memcmp(&a, &b, sizeof(T)) == 0;
}

// `value` moves along when a body turns from `from` to `to`.
GmVec3 CarryDirection(GmVec3 value, const GmMat3 &from, const GmMat3 &to) {
    value.MultTranspose(from);
    value.Mult(to);
    return value;
}

}  // namespace

FV_API int32_t fv_sandbox_set_motion(FvSandbox *sandbox, const FvBodyMotion *motion) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || motion == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL argument");
    if (!AllFinite(motion->position, 3) || !AllFinite(motion->rotation, 4) || !AllFinite(motion->linear_speed, 3) ||
        !AllFinite(motion->angular_speed, 3)) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "motion is not finite");
    }
    const float *q = motion->rotation;
    const float norm = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    if (!(norm > 1.0e-6f && norm < 1.0e6f)) return Fail(FV_ERR_INVALID_ARGUMENT, "rotation is not a quaternion");

    ReplaySimulationSession *session = PhysicsSandboxSessionAccess::Session(sandbox->sandbox);
    if (session == nullptr) return Fail(FV_ERR_INVALID_SANDBOX, "sandbox has no loaded scenario");
    tmnf::simulation::DeterministicExecutionScope deterministicScope;
    if (!deterministicScope.Established()) return Fail(FV_ERR_SIMULATION, "deterministic execution is unavailable");

    const std::shared_ptr<const ReplaySimulationInstanceClone> captured = session->CaptureRuntimeClone();
    if (!captured) return Fail(FV_ERR_SIMULATION, "simulation is not between two ticks");
    ReplaySimulationInstanceClone clone = *captured;
    CHmsDyna::RuntimeClone &body = clone.runtime.body;
    CHmsDyna::CHmsStateDyna &state = body.currentState;

    // linearSpeed is the speed of the centre of mass, as fv_sandbox_read_state reports it.
    state.linearSpeed = Vec(motion->linear_speed);
    state.angularSpeed = Vec(motion->angular_speed);

    const GmVec3 position = Vec(motion->position);
    const GmQuat rotation{q[3], q[0], q[1], q[2]};
    const bool turned = !SameBits(rotation, state.rotationQuat);
    if (turned || !SameBits(position, state.position)) {
        const GmMat3 oldRotation = state.rotation;
        const GmVec3 oldPosition = state.position;
        state.position = position;
        if (turned) {
            // Same order of operations as the end of CHmsDyna::IntegrateStep.
            state.rotationQuat = rotation;
            state.rotationQuat.Normalize();
            state.rotation.Set(state.rotationQuat);
            state.inverseInertiaWorld.SetTranspose(state.rotation);
            state.inverseInertiaWorld.Mult(body.dynaParams.bodyInertiaLike);
            state.inverseInertiaWorld.Mult(state.rotation);
        }
        // CHmsCorpus::GetLocation reads this copy; the force pass refreshes it, everything before that must not see
        // the old place (as CHmsDyna::SetLocation).
        body.writeState.position = state.position;
        body.writeState.rotationQuat = state.rotationQuat;
        body.writeState.rotation = state.rotation;
        body.writeState.inverseInertiaWorld = state.inverseInertiaWorld;
        body.pendingCollisionReplacements.clear();

        // A circular burnout turns around a world point: it moves with the car.
        auto &drive = clone.runtime.vehicle.car.gearedDrive;
        if (drive.burnoutPhase == CSceneVehicleCarBurnoutPhase_CircularDrift) {
            const GmVec3 arm = CarryDirection(drive.burnoutCenter - oldPosition, oldRotation, state.rotation);
            drive.burnoutCenter =
                    GmVec3{state.position.x + arm.x, state.position.y + arm.y, state.position.z + arm.z};
            drive.burnoutContactNormal =
                    CarryDirection(drive.burnoutContactNormal, oldRotation, state.rotation);
        }
    }

    if (!session->PrepareRuntimeCloneRestore(clone)) {
        return Fail(FV_ERR_SIMULATION, "moved state could not be restored");
    }
    session->RestoreRuntimeClone(std::move(clone));
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_body_params(const FvSandbox *sandbox, FvBodyParams *out) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL argument");
    // Session() has no const form; the capture below only reads.
    const ReplaySimulationSession *session =
            PhysicsSandboxSessionAccess::Session(const_cast<FvSandbox *>(sandbox)->sandbox);
    if (session == nullptr) return Fail(FV_ERR_INVALID_SANDBOX, "sandbox has no loaded scenario");
    const std::shared_ptr<const ReplaySimulationInstanceClone> captured = session->CaptureRuntimeClone();
    if (!captured) return Fail(FV_ERR_SIMULATION, "simulation is not between two ticks");
    const CHmsDyna::RuntimeClone &body = captured->runtime.body;
    const CHmsDynaParams &params = body.dynaParams;
    out->mass = params.mass;
    // bodyInertiaLike is the inverse inertia in car space; FV fills only the diagonal (box inertia).
    out->inverse_inertia[0] = params.bodyInertiaLike.basisX.x;
    out->inverse_inertia[1] = params.bodyInertiaLike.basisY.y;
    out->inverse_inertia[2] = params.bodyInertiaLike.basisZ.z;
    out->center_of_mass[0] = params.localCenterOfMass.x;
    out->center_of_mass[1] = params.localCenterOfMass.y;
    out->center_of_mass[2] = params.localCenterOfMass.z;
    out->max_angular_speed = body.maxAngularSpeed.value_or(0.0f);
    return FV_OK;
    FV_GUARD_END
}
