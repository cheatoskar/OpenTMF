// Race cameras via FV's public camera API (include/forevervalidator/camera.h).
// The cameras query a segment against the track collision (Race3::ApplyCollision); the game uses its
// scene query, here a grid over the sandbox collision triangles stands in for it.

#include "fv_shim.h"
#include "fv_shim_internal.h"

#include <forevervalidator/camera.h>
#include <forevervalidator/native.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstring>
#include <future>
#include <limits>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#include "engine/core/gm_types.h"

namespace fv = forevervalidator;
namespace fvc = forevervalidator::camera;
namespace fvx = forevervalidator::experimental;
using fv_shim::Fail;

namespace {

struct V3 {
    float x = 0.0f, y = 0.0f, z = 0.0f;
};

V3 Sub(const V3 &a, const V3 &b) { return {a.x - b.x, a.y - b.y, a.z - b.z}; }
V3 Cross(const V3 &a, const V3 &b) { return {a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x}; }
float Dot(const V3 &a, const V3 &b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
V3 Normalized(const V3 &v) {
    const float l = std::sqrt(Dot(v, v));
    return l > 1e-12f ? V3{v.x / l, v.y / l, v.z / l} : v;
}

struct Triangle {
    V3 a, b, c;
};

// Sparse XZ grid. The collision contains a few huge triangles (environment ground, up to ±28 km);
// they go into a list tested by every query instead of filling millions of cells (~7 s build on
// C15-Speed with a dense grid).
class CollisionGrid {
public:
    void Build(const std::vector<fvx::PhysicsSandboxCollisionTriangle> &source) {
        triangles_.clear();
        cells_.clear();
        large_.clear();
        triangles_.reserve(source.size());
        for (const auto &t : source) {
            triangles_.push_back({{t.a.x, t.a.y, t.a.z}, {t.b.x, t.b.y, t.b.z}, {t.c.x, t.c.y, t.c.z}});
        }
        for (std::uint32_t i = 0; i < triangles_.size(); ++i) {
            const Triangle &t = triangles_[i];
            const long long x0 = Cell(std::min({t.a.x, t.b.x, t.c.x})), x1 = Cell(std::max({t.a.x, t.b.x, t.c.x}));
            const long long z0 = Cell(std::min({t.a.z, t.b.z, t.c.z})), z1 = Cell(std::max({t.a.z, t.b.z, t.c.z}));
            if ((x1 - x0 + 1) * (z1 - z0 + 1) > kMaxCellsPerTriangle) {
                large_.push_back(i);
                continue;
            }
            for (long long z = z0; z <= z1; ++z) {
                for (long long x = x0; x <= x1; ++x) cells_[Key(x, z)].push_back(i);
            }
        }
    }

    bool Empty() const { return triangles_.empty(); }

    // Smallest hit parameter t in [0, 1] along start->end.
    std::optional<float> Query(const V3 &start, const V3 &end) const {
        if (triangles_.empty()) return std::nullopt;
        const V3 dir = Sub(end, start);
        float best = 2.0f;
        const auto test = [&](std::uint32_t i) {
            const float t = Intersect(triangles_[i], start, dir);
            if (t < best) best = t;
        };
        for (std::uint32_t i : large_) test(i);
        const long long x0 = Cell(std::min(start.x, end.x)), x1 = Cell(std::max(start.x, end.x));
        const long long z0 = Cell(std::min(start.z, end.z)), z1 = Cell(std::max(start.z, end.z));
        if ((x1 - x0 + 1) * (z1 - z0 + 1) <= kMaxCellsPerTriangle) {
            for (long long z = z0; z <= z1; ++z) {
                for (long long x = x0; x <= x1; ++x) {
                    const auto found = cells_.find(Key(x, z));
                    if (found == cells_.end()) continue;
                    for (std::uint32_t i : found->second) test(i);
                }
            }
        } else {
            for (std::uint32_t i = 0; i < triangles_.size(); ++i) test(i);
        }
        if (best > 1.0f) return std::nullopt;
        return best;
    }

private:
    static constexpr float kCell = 16.0f;
    static constexpr long long kMaxCellsPerTriangle = 64;

    static long long Cell(float v) {
        const float c = std::floor(v / kCell);
        if (!(c > -1.0e9f)) return -1000000000LL;  // also NaN
        if (c > 1.0e9f) return 1000000000LL;
        return static_cast<long long>(c);
    }
    static std::uint64_t Key(long long x, long long z) {
        return (static_cast<std::uint64_t>(static_cast<std::uint32_t>(x)) << 32) |
               static_cast<std::uint32_t>(z);
    }

    // Möller–Trumbore, two-sided; > 1 = no hit.
    static float Intersect(const Triangle &tri, const V3 &origin, const V3 &dir) {
        const V3 e1 = Sub(tri.b, tri.a), e2 = Sub(tri.c, tri.a);
        const V3 p = Cross(dir, e2);
        const float det = Dot(e1, p);
        if (std::fabs(det) < 1e-12f) return 2.0f;
        const float inv = 1.0f / det;
        const V3 s = Sub(origin, tri.a);
        const float u = Dot(s, p) * inv;
        if (u < 0.0f || u > 1.0f) return 2.0f;
        const V3 q = Cross(s, e1);
        const float v = Dot(dir, q) * inv;
        if (v < 0.0f || u + v > 1.0f) return 2.0f;
        const float t = Dot(e2, q) * inv;
        return t >= 0.0f ? t : 2.0f;
    }

    std::vector<Triangle> triangles_;
    std::unordered_map<std::uint64_t, std::vector<std::uint32_t>> cells_;
    std::vector<std::uint32_t> large_;
};

constexpr std::array<fvc::RaceCameraProfile, FV_CAMERA_PROFILE_COUNT> kProfiles{
        {fvc::RaceCameraProfile::Race, fvc::RaceCameraProfile::Race2, fvc::RaceCameraProfile::Race3}};

fvc::RaceCameraVehicleState VehicleState(const FvStateView &s) {
    const FvCarState &c = s.car;
    fvc::RaceCameraVehicleState v;
    v.targetId = 1u;
    v.timeMs = static_cast<std::uint32_t>(s.time_ms);
    v.transform.rotation = {c.rotation[3], c.rotation[0], c.rotation[1], c.rotation[2]};
    v.transform.position = {c.position[0], c.position[1], c.position[2]};
    v.linearSpeed = {c.linear_speed[0], c.linear_speed[1], c.linear_speed[2]};
    v.signedSpeed = c.signed_speed;
    v.steering = s.steering;
    v.accelerate = s.accelerate;
    v.brake = s.brake;
    v.turbo = c.turbo;
    v.cameraFlightTransition = c.camera_flight_transition;
    v.burning = c.burning != 0;
    v.gearChanged = c.gear_changed != 0;
    v.isVehicleCar = true;
    for (std::size_t i = 0; i < 4; ++i) {
        v.wheelContact[i] = c.wheel_contact[i] != 0;
        v.wheelHasSurface[i] = c.wheel_has_surface[i] != 0;
    }
    v.cameraSupportUp = {c.camera_support_up[0], c.camera_support_up[1], c.camera_support_up[2]};
    return v;
}

// Direction and up are read like the camera controller writes them (SetDovAndUp: Row(Z) = view
// direction, Row(Y) = up). The quaternion is rebuilt from them so that, as a Hamilton [x, y, z, w]
// rotation, it maps local +Z to the view direction.
void FillPose(const fvc::RaceCameraOutput &output, FvCameraPose *out) {
    std::memset(out, 0, sizeof(*out));
    const auto &t = output.transform;
    GmQuat quat{t.rotation.w, t.rotation.x, t.rotation.y, t.rotation.z};
    GmMat3 m;
    m.Set(quat);
    const GmVec3 rz = m.Row(GmAxis::Z);
    const GmVec3 ry = m.Row(GmAxis::Y);
    const V3 f = Normalized({rz.x, rz.y, rz.z});
    V3 u = Normalized({ry.x, ry.y, ry.z});
    const V3 x = Normalized(Cross(u, f));  // right-handed: X = Y x Z
    u = Cross(f, x);
    // Matrix with columns (x, u, f) -> quaternion.
    const float m00 = x.x, m01 = u.x, m02 = f.x;
    const float m10 = x.y, m11 = u.y, m12 = f.y;
    const float m20 = x.z, m21 = u.z, m22 = f.z;
    float qw, qx, qy, qz;
    const float trace = m00 + m11 + m22;
    if (trace > 0.0f) {
        const float s = std::sqrt(trace + 1.0f) * 2.0f;
        qw = 0.25f * s;
        qx = (m21 - m12) / s;
        qy = (m02 - m20) / s;
        qz = (m10 - m01) / s;
    } else if (m00 > m11 && m00 > m22) {
        const float s = std::sqrt(1.0f + m00 - m11 - m22) * 2.0f;
        qw = (m21 - m12) / s;
        qx = 0.25f * s;
        qy = (m01 + m10) / s;
        qz = (m02 + m20) / s;
    } else if (m11 > m22) {
        const float s = std::sqrt(1.0f + m11 - m00 - m22) * 2.0f;
        qw = (m02 - m20) / s;
        qx = (m01 + m10) / s;
        qy = 0.25f * s;
        qz = (m12 + m21) / s;
    } else {
        const float s = std::sqrt(1.0f + m22 - m00 - m11) * 2.0f;
        qw = (m10 - m01) / s;
        qx = (m02 + m20) / s;
        qy = (m12 + m21) / s;
        qz = 0.25f * s;
    }
    out->position[0] = t.position.x;
    out->position[1] = t.position.y;
    out->position[2] = t.position.z;
    out->rotation[0] = qx;
    out->rotation[1] = qy;
    out->rotation[2] = qz;
    out->rotation[3] = qw;
    out->forward[0] = f.x;
    out->forward[1] = f.y;
    out->forward[2] = f.z;
    out->up[0] = u.x;
    out->up[1] = u.y;
    out->up[2] = u.z;
    out->fov_deg = output.lens.fieldOfViewDegrees;
    out->lens_param1 = output.lens.parameter1;
    out->lens_param2 = output.lens.parameter2;
    out->near_clip = output.lens.nearClipDistance;
    out->far_clip = output.lens.farClipDistance;
    out->valid = 1u;
}

}  // namespace

namespace {

// The environment is an immutable shared handle that only depends on the installed pack; loaded once per process
// (possibly ahead of time, see PrefetchVehicleAssets).
struct CameraLoad {
    std::optional<fvc::RaceCameraEnvironment> environment;
    std::string error;
};

std::mutex g_cameraMutex;
std::map<std::string, std::shared_future<CameraLoad>> g_cameraLoads;

std::shared_future<CameraLoad> CameraFuture(const std::string &packsDir, const std::string &packName,
                                            std::launch policy) {
    const std::string key = packsDir + "|" + packName;
    std::lock_guard<std::mutex> lock(g_cameraMutex);
    const auto hit = g_cameraLoads.find(key);
    if (hit != g_cameraLoads.end()) return hit->second;
    std::shared_future<CameraLoad> future =
            std::async(policy, [packsDir, packName] {
                CameraLoad out;
                fv_shim::SampleScope sample("camera environment");
                fv::Result<fvc::RaceCameraEnvironment> env = fv::LoadInstalledRaceCameraEnvironment(packsDir, packName);
                if (env) {
                    out.environment = std::move(env).Value();
                } else {
                    out.error = fv_shim::DescribeValidationError(env.Error());
                }
                return out;
            }).share();
    g_cameraLoads.emplace(key, future);
    return future;
}

}  // namespace

namespace fv_shim {

void PrefetchCameraEnvironment(const std::string &packsDir, const std::string &packName) {
    CameraFuture(packsDir, packName, std::launch::async);
}

}  // namespace fv_shim

struct FvCameraRig {
    fvc::RaceCameraEnvironment environment;
    std::array<std::unique_ptr<fvc::RaceCameraSession>, FV_CAMERA_PROFILE_COUNT> sessions;
    std::array<std::size_t, FV_CAMERA_PROFILE_COUNT> counts{};
    std::array<std::string, FV_CAMERA_PROFILE_COUNT> names;
    CollisionGrid grid;
    bool needsReset = true;
};

extern "C" {

FV_API int32_t fv_camera_rig_open(const FvSandbox *sandbox, const char *packs_dir_utf8, uint8_t vehicle_model,
                                  FvCameraRig **out_rig) {
    FV_GUARD_BEGIN
    if (packs_dir_utf8 == nullptr || out_rig == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    *out_rig = nullptr;
    const char *packName = fv_shim::VehiclePackName(vehicle_model);
    if (packName == nullptr) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "unknown vehicle model " + std::to_string(vehicle_model));
    }
    fv_shim::SampleScope sample("fv_camera_rig_open");
    fv_shim::ProfileTimer timer;
    const std::shared_future<CameraLoad> future = CameraFuture(packs_dir_utf8, packName, std::launch::deferred);
    const CameraLoad &load = future.get();
    timer.Lap("camera: environment (wait/load)");
    if (!load.environment) {
        {
            std::lock_guard<std::mutex> lock(g_cameraMutex);
            g_cameraLoads.erase(std::string(packs_dir_utf8) + "|" + packName);
        }
        return Fail(FV_ERR_ASSET_SOURCE, "Cameras not loadable: " + load.error);
    }
    auto rig = std::make_unique<FvCameraRig>();
    rig->environment = *load.environment;
    for (std::size_t i = 0; i < kProfiles.size(); ++i) {
        const fvc::RaceCameraProfile profile = kProfiles[i];
        rig->counts[i] = rig->environment.ResourceCount(profile);
        if (!rig->environment.HasProfile(profile) || rig->counts[i] == 0u) continue;
        rig->names[i] = std::string(rig->environment.ResourceName(profile, rig->counts[i] - 1u));
        rig->sessions[i] = std::make_unique<fvc::RaceCameraSession>(rig->environment, profile);
    }
    // Desert, Rally and Snow cars declare only the classic class, four times. Their collector lists the cameras
    // (chunk 0x0301c009, camera key n = entry n-1) as Normale2, Rally, Interne, Raprochee, Supercars, Normale; FV's
    // default session takes the final declaration (Normale, Fov 70, MaxDist 9), keys 1 and 2 are the first two
    // (Fov 75, MaxDist 7.5 / 6). The reference table lists them in the same order. Slot RACE takes key 1, the
    // otherwise empty slot RACE3 key 2.
    const fvc::RaceCameraProfile classic = fvc::RaceCameraProfile::Race;
    const std::size_t classicCount = rig->environment.ResourceCount(classic);
    if (classicCount > 1u && !rig->sessions[FV_CAMERA_RACE2] && !rig->sessions[FV_CAMERA_RACE3]) {
        rig->names[FV_CAMERA_RACE] = std::string(rig->environment.ResourceName(classic, 0u));
        rig->sessions[FV_CAMERA_RACE] = std::make_unique<fvc::RaceCameraSession>(rig->environment, classic, 0u);
        rig->counts[FV_CAMERA_RACE3] = classicCount;
        rig->names[FV_CAMERA_RACE3] = std::string(rig->environment.ResourceName(classic, 1u));
        rig->sessions[FV_CAMERA_RACE3] = std::make_unique<fvc::RaceCameraSession>(rig->environment, classic, 1u);
    }
    timer.Lap("camera: sessions");
    if (sandbox != nullptr) rig->grid.Build(sandbox->scene.collisionTriangles);
    timer.Lap("camera: collision grid");
    *out_rig = rig.release();
    return FV_OK;
    FV_GUARD_END
}

FV_API void fv_camera_rig_free(FvCameraRig *rig) { delete rig; }

FV_API int32_t fv_camera_rig_profile(const FvCameraRig *rig, uint32_t profile, size_t *out_count,
                                     const char **out_name) {
    if (rig == nullptr || out_count == nullptr || out_name == nullptr) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    }
    if (profile >= FV_CAMERA_PROFILE_COUNT) return Fail(FV_ERR_OUT_OF_RANGE, "camera profile out of range");
    *out_count = rig->sessions[profile] ? rig->counts[profile] : 0u;
    *out_name = rig->names[profile].c_str();
    return FV_OK;
}

FV_API int32_t fv_camera_rig_reset(FvCameraRig *rig, const FvStateView *state) {
    FV_GUARD_BEGIN
    if (rig == nullptr || state == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    const fvc::RaceCameraVehicleState vehicle = VehicleState(*state);
    for (auto &session : rig->sessions) {
        if (session) session->Reset(vehicle);
    }
    rig->needsReset = false;
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_camera_rig_update(FvCameraRig *rig, const FvStateView *state, FvCameraPose *out) {
    FV_GUARD_BEGIN
    if (rig == nullptr || state == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    fvc::RaceCameraQuery query;
    query.vehicle = VehicleState(*state);
    if (rig->needsReset) {
        for (auto &session : rig->sessions) {
            if (session) session->Reset(query.vehicle);
        }
        rig->needsReset = false;
    }
    if (!rig->grid.Empty()) {
        const CollisionGrid *grid = &rig->grid;
        query.segmentCollision = [grid](const fvc::SegmentQuery &q) -> std::optional<fvc::SegmentHit> {
            const std::optional<float> t =
                    grid->Query({q.start.x, q.start.y, q.start.z}, {q.end.x, q.end.y, q.end.z});
            if (!t) return std::nullopt;
            return fvc::SegmentHit{*t};
        };
    }
    for (std::size_t i = 0; i < FV_CAMERA_PROFILE_COUNT; ++i) {
        if (!rig->sessions[i]) {
            std::memset(&out[i], 0, sizeof(out[i]));
            continue;
        }
        FillPose(rig->sessions[i]->Evaluate(query), &out[i]);
    }
    return FV_OK;
    FV_GUARD_END
}

}  // extern "C"
