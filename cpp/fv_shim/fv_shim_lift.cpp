// Lifts: platforms that move and carry the car, through the hook of cpp/fv_patches/zportal-hook.patch.
//
// ForeverValidator only knows ground that stands still: tyres, dampers and impacts all take their speed against the world.
// So a tick on a lift is computed as seen from the lift: its speed is taken off the car before the tick, and speed and way
// are added again after it (fv_sandbox_advance). On it the car then is as steady as on a road. When the lift gets faster the
// springs take the push upwards. To the sides the car simply gets faster with it: its wheels turn freely, and without this a
// lift that starts would roll away under a car nobody brakes. The contacts are added in every substep: the lift is a mesh of its
// own that the static collision tree does not know.
#include "fv_shim.h"
#include "fv_shim_internal.h"
#include "fv_shim_lift.h"

#include <cmath>
#include <cstring>

#include "engine/core/gm_types.h"
#include "engine/physics/collision/hms_collision.h"
#include "engine/physics/collision/hms_collision_manager.h"
#include "engine/physics/dynamics/hms_corpus.h"
#include "engine/physics/dynamics/hms_dyna.h"
#include "engine/physics/dynamics/hms_item.h"
#include "engine/physics/geometry/gm_surface.h"
#include "engine/physics/geometry/physics_tolerances.h"
#include "engine/physics/geometry/plug_surface.h"
#include "engine/physics/geometry/plug_surface_material_library.h"
#include "engine/physics/world/hms_portal_hook.h"
#include "engine/physics/world/hms_zone.h"
#include "engine/rendering/plug_tree.h"

using fv_shim::Fail;

// Mirrored in crates/tmf-physics-sys.
static_assert(sizeof(FvLift) == 52);

namespace {

constexpr std::size_t kMaxLifts = 64u;
// No part of a car is farther from its middle.
constexpr float kReach = 5.0f;
// The rim falls off so far over so much width (`RIM` in crates/tmf-modes/src/machines.rs), so that wheels roll onto a lift that is
// level with the road as onto any seam.
constexpr float kRimWidth = 0.5f;
constexpr float kRimDrop = 0.08f;

float Dot(const GmVec3 &a, const GmVec3 &b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
float Length(const GmVec3 &a) { return std::sqrt(Dot(a, a)); }
GmVec3 Vec(const float (&v)[3]) { return {v[0], v[1], v[2]}; }

struct Platform {
    FvLift now{};
    // Its speed in the tick before.
    float before[3] = {};
    CMwNodRef<CPlugSurface> surface;
    GmIso4 iso{};
    // How far any point of it is from its middle.
    float radius = 0.0f;
};

CMwNodRef<CPlugSurface> Build(const float (&half)[3], std::uint32_t material) {
    const float x = half[0], y = half[1], z = half[2];
    const float ix = x - std::min(kRimWidth, 0.25f * x), iz = z - std::min(kRimWidth, 0.25f * z);
    const float rim = y - std::min(kRimDrop, y);
    std::vector<GmVec3> points{
            {-ix, y, -iz}, {ix, y, -iz}, {ix, y, iz}, {-ix, y, iz},          // top
            {-x, rim, -z}, {x, rim, -z}, {x, rim, z}, {-x, rim, z},          // rim
            {-x, -y, -z}, {x, -y, -z}, {x, -y, z}, {-x, -y, z}};             // bottom
    std::vector<GmSurfMeshTriangle> faces;
    const auto quad = [&](u32 a, u32 b, u32 c, u32 d, const GmVec3 &out) {
        const GmVec3 u = points[b] - points[a];
        const GmVec3 v = points[c] - points[a];
        const bool turned = Dot(u.Cross(v), out) < 0.0f;
        for (const auto &corners : {std::array<u32, 3>{a, b, c}, std::array<u32, 3>{a, c, d}}) {
            GmSurfMeshTriangle t{};
            t.vertexIndex = turned ? std::array<u32, 3>{corners[0], corners[2], corners[1]} : corners;
            t.material = GmLocalMaterialIndex::FromIndex(0u);
            faces.push_back(t);
        }
    };
    quad(0, 1, 2, 3, {0.0f, 1.0f, 0.0f});
    quad(8, 9, 10, 11, {0.0f, -1.0f, 0.0f});
    const GmVec3 sides[4] = {{0.0f, 0.0f, -1.0f}, {1.0f, 0.0f, 0.0f}, {0.0f, 0.0f, 1.0f}, {-1.0f, 0.0f, 0.0f}};
    for (u32 i = 0; i < 4u; ++i) {
        const u32 j = (i + 1u) % 4u;
        quad(i, j, 4u + j, 4u + i, {sides[i].x, 1.0f, sides[i].z});
        quad(4u + i, 4u + j, 8u + j, 8u + i, sides[i]);
    }
    auto mesh = std::make_unique<GmSurfMesh>();
    mesh->material = GmLocalMaterialIndex::FromIndex(0u);
    if (!mesh->SetGeometry(std::move(points), std::move(faces), {}, GmSurfMesh::PlaneSource::Generated)) return {};
    CMwNodRef<CPlugSurfaceGeom> geometry = MakeMwNod<CPlugSurfaceGeom>();
    geometry->SetGmSurf(std::move(mesh));
    CMwNodRef<CPlugSurface> surface = MakeMwNod<CPlugSurface>();
    surface->SetGeometry(geometry.Get());
    if (surface->SetMaterialCount(1u) == 0) return {};
    surface->SetMaterialAt(0u, PlugSurfaceMaterials().Default(material));
    return surface;
}

}  // namespace

namespace fv_shim {

struct LiftState final : CHmsPortalHook {
    std::vector<Platform> lifts;
    CHmsPortalHook *next = nullptr;
    // The lift most of the car rests on; it stays the one while the car is in the air over it.
    int32_t carrier = -1;
    SHmsSphereBufferContact touching;
    CHmsCollisionBuffer found;

    void BeforeIntegration(CHmsDyna &dyna) override {
        if (next != nullptr) next->BeforeIntegration(dyna);
    }

    // Any solid surface of the track: whose contact this is matters to nobody, but there has to be somebody.
    struct Ground {
        const CHmsCollisionManager::SColOctreeCell::StaticSurface *surface = nullptr;
        const CHmsItem::SHmsCollisionGroupPair *pair = nullptr;
    };

    static Ground Find(CHmsCollisionManager::SZone &zone, const CHmsCorpus &corpus) {
        const u32 index = corpus.Item()->CollisionGroup();
        CHmsCollisionManager::SGroup *group = index == 0u ? nullptr : zone.GroupAtOrNull(index - 1u);
        for (u32 i = 0; group != nullptr && i < group->AgainstGroupCount(); ++i) {
            const auto &against = group->AgainstGroupAt(i);
            if (!against.HasStaticTargetTrees() || !against.CollisionGroupPair()->solveImpulse) continue;
            if (const auto *surface = against.TargetGroup()->AnyStaticSurface()) return {surface, against.CollisionGroupPair()};
        }
        return {};
    }

    void Touch(const CPlugTree &tree, const GmIso4 &parent, CHmsCorpus &corpus, const Platform &lift, const GmIso4 &place,
               const Ground &ground) {
        if (!tree.HasWorldBox()) return;
        GmIso4 iso;
        tree.ComposeCollisionIso(parent, iso);
        for (u32 i = 0; i < tree.GetChildCount(); ++i) Touch(*tree.GetChild(i), iso, corpus, lift, place, ground);
        CPlugSurface *own = tree.Surface();
        if (own == nullptr) return;
        const SPlugSurfaceLocatedPair pair(*own, iso, *lift.surface.Get(), place);
        touching.Clear();
        if (!CPlugSurface::ComputeCollision(pair, touching)) return;
        for (u32 i = 0; i < touching.PhysicalCollisionCount(); ++i) {
            touching.PhysicalCollisionAtOrNull(i)->BindCollisionActors(&corpus, const_cast<CPlugTree *>(&tree),
                                                                       ground.surface->corpus, ground.surface->tree,
                                                                       ground.pair);
        }
        touching.MergeAndAddToCollisions(found);
    }

    void BeforeCollisionResponse(CHmsZoneDynamic &zone, CHmsCollisionManager::SZone &collisionZone,
                                 CHmsCollisionBuffer &buffer, CHmsCorpus &corpus) override {
        if (next != nullptr) next->BeforeCollisionResponse(zone, collisionZone, buffer, corpus);
        const CHmsDyna *dyna = corpus.Dynamics();
        if (dyna == nullptr) return;
        const GmIso4 pose = *corpus.LocationIso();
        const GmVec3 drift = carrier < 0 ? GmVec3{} : Vec(lifts[static_cast<std::size_t>(carrier)].now.velocity);
        u32 most = 0u;
        int32_t under = -1;
        Ground ground;
        const u32 before = buffer.PhysicalCollisionCount();
        for (std::size_t k = 0; k < lifts.size(); ++k) {
            const Platform &lift = lifts[k];
            // Where it is at the end of the tick, as seen from the lift that carries the car.
            GmIso4 place = lift.iso;
            place.translation = {place.translation.x - drift.x * kTick, place.translation.y - drift.y * kTick,
                                 place.translation.z - drift.z * kTick};
            if (!(Length(pose.translation - place.translation) < lift.radius + kReach)) continue;
            if (ground.surface == nullptr) ground = Find(collisionZone, corpus);
            if (ground.surface == nullptr) return;
            found.Clear();
            GmIso4 own = pose;
            Touch(*corpus.CollisionTree(), own, corpus, lift, place, ground);
            u32 resting = 0u;
            for (u32 i = 0; i < found.PhysicalCollisionCount(); ++i) {
                const SHmsPhysicalCollision &c = *found.PhysicalCollisionAtOrNull(i);
                if (c.impulseNormal.y > 0.5f || c.impulseNormal.y < -0.5f) ++resting;
                // As FV merges the contacts of one ellipsoid: of the road and a lift flush with it the deeper one counts.
                bool known = false;
                for (u32 j = 0; j < before && !known; ++j) {
                    SHmsPhysicalCollision &other = *buffer.PhysicalCollisionAtOrNull(j);
                    known = other.CorpusA() == &corpus && other.TreeA() == c.TreeA() &&
                            other.CollisionGroupPair().solveImpulse &&
                            Dot(other.impulseNormal, c.impulseNormal) > PhysicsTolerance::SphereContactNormalAlignment;
                    if (known && Length(c.separation) > Length(other.separation)) other = c;
                }
                if (!known) buffer.AddPhysicalCollision(c);
            }
            if (resting > most) {
                most = resting;
                under = static_cast<int32_t>(k);
            }
        }
        u32 elsewhere = 0u;
        for (u32 j = 0; j < before; ++j) {
            const SHmsPhysicalCollision &c = *buffer.PhysicalCollisionAtOrNull(j);
            if (c.CorpusA() == &corpus && c.CollisionGroupPair().solveImpulse && std::fabs(c.impulseNormal.y) > 0.5f) {
                ++elsewhere;
            }
        }
        if (most > elsewhere) {
            coming = under;
        } else if (elsewhere > 0u) {
            coming = -1;
        } else {
            coming = carrier;
        }
    }

    static constexpr float kTick = 0.01f;
    // The carrier of the next tick.
    int32_t coming = -1;
};

LiftScope::LiftScope(LiftState *state) noexcept : previous_(t_portalHook), set_(state != nullptr) {
    if (state == nullptr) return;
    state->next = previous_;
    state->coming = state->carrier;
    t_portalHook = state;
}

LiftScope::~LiftScope() {
    if (!set_) return;
    LiftState *state = static_cast<LiftState *>(t_portalHook);
    state->carrier = state->coming;
    state->next = nullptr;
    t_portalHook = previous_;
}

bool CarriedBy(const LiftState &state, float (&off)[3], float (&velocity)[3]) noexcept {
    if (state.carrier < 0) return false;
    const Platform &lift = state.lifts[static_cast<std::size_t>(state.carrier)];
    bool moves = false;
    for (int i = 0; i < 3; ++i) {
        velocity[i] = lift.now.velocity[i];
        off[i] = i == 1 ? velocity[i] : lift.before[i];
        moves = moves || velocity[i] != 0.0f || off[i] != 0.0f;
    }
    return moves;
}

void LeaveLift(LiftState &state) noexcept { state.carrier = -1; }

}  // namespace fv_shim

FV_API int32_t fv_sandbox_set_lifts(FvSandbox *sandbox, const FvLift *lifts, size_t count) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || (lifts == nullptr && count != 0u)) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL argument");
    if (count > kMaxLifts) return Fail(FV_ERR_OUT_OF_RANGE, "too many lifts");
    if (count == 0u) {
        sandbox->lifts.reset();
        return FV_OK;
    }
    if (sandbox->tickMs != 10u) return Fail(FV_ERR_INVALID_ARGUMENT, "lifts need ticks of 10 ms");
    if (!sandbox->lifts) sandbox->lifts = std::make_shared<fv_shim::LiftState>();
    fv_shim::LiftState &state = *sandbox->lifts;
    if (state.lifts.size() != count) {
        state.lifts.assign(count, Platform{});
        state.carrier = -1;
    }
    for (std::size_t i = 0; i < count; ++i) {
        const FvLift &l = lifts[i];
        const GmVec3 f = Vec(l.forward);
        const GmVec3 center = Vec(l.center);
        const auto size = [](float v) { return v >= 0.1f && v <= 200.0f; };
        if (f.y != 0.0f || !(std::fabs(Dot(f, f) - 1.0f) < 1e-3f) || !(Dot(center, center) < 1e12f) || !size(l.half[0]) ||
            !size(l.half[1]) || !size(l.half[2]) || !(Length(Vec(l.velocity)) < 100.0f) ||
            l.surface >= EPlugSurfaceMaterialId_Count) {
            return Fail(FV_ERR_INVALID_ARGUMENT, "lift: place, size, speed or surface not usable");
        }
        Platform &p = state.lifts[i];
        if (p.surface == nullptr || std::memcmp(p.now.half, l.half, sizeof(l.half)) != 0 || p.now.surface != l.surface) {
            p.surface = Build(l.half, l.surface);
            if (p.surface == nullptr) return Fail(FV_ERR_ALLOCATION, "lift not built");
        }
        std::memcpy(p.before, p.now.velocity, sizeof(p.before));
        p.now = l;
        p.iso.rotation.basisX = {f.z, 0.0f, -f.x};
        p.iso.rotation.basisY = {0.0f, 1.0f, 0.0f};
        p.iso.rotation.basisZ = f;
        p.iso.translation = center;
        p.radius = Length(Vec(l.half));
    }
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_lift_under(const FvSandbox *sandbox, int32_t *out_index) {
    if (sandbox == nullptr || out_index == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL argument");
    *out_index = sandbox->lifts ? sandbox->lifts->carrier : -1;
    return FV_OK;
}
