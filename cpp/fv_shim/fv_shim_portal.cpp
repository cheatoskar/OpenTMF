// Portals as holes: a car that reaches through one touches the world on both sides, through the hook of
// cpp/fv_patches/zportal-hook.patch.
//
// The body has one pose, on the side of its centre of mass; the caller moves it to the other side when that centre
// passes the plane. In every substep the contacts in front of the plane come from the world around the car, those
// behind it from a second query at the pose beyond the other portal, turned back. The edge of the opening acts on every
// ellipsoid like an edge of a mesh.
#include "fv_shim.h"
#include "fv_shim_internal.h"
#include "fv_shim_portal.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <optional>

#include "engine/core/gm_types.h"
#include "engine/physics/collision/hms_collision.h"
#include "engine/physics/collision/hms_collision_manager.h"
#include "engine/physics/dynamics/hms_corpus.h"
#include "engine/physics/dynamics/hms_dyna.h"
#include "engine/physics/dynamics/hms_force_field.h"
#include "engine/physics/dynamics/hms_item.h"
#include "engine/physics/geometry/gm_surface.h"
#include "engine/physics/geometry/physics_tolerances.h"
#include "engine/physics/geometry/plug_surface.h"
#include "engine/physics/world/hms_portal_hook.h"
#include "engine/physics/world/hms_zone.h"
#include "engine/rendering/plug_tree.h"

using fv_shim::Fail;

// Mirrored in crates/tmf-physics-sys.
static_assert(sizeof(FvPortal) == 60);

namespace {

constexpr std::size_t kMaxPortals = 128u;
// No part of a car is farther from its centre of mass.
constexpr float kReach = 5.0f;
// The caller leaves the centre of mass up to 0.05 m behind the plane; farther back the car stands behind the wall.
constexpr float kFrontSlack = 0.1f;
// Contacts this close to the plane go by the side of their ellipsoid's centre.
constexpr float kSeam = 0.02f;
// A surface may stick out of the plane this far (`STICKS_OUT` in crates/tmf-client/src/portal.rs).
constexpr float kSticksOut = 0.12f;
// Drag (1/s) on a car that hangs between two gravities that pull against each other, as between two floors. Nothing
// else would ever stop it there.
constexpr float kHung = 3.0f;

GmVec3 operator+(const GmVec3 &a, const GmVec3 &b) { return {a.x + b.x, a.y + b.y, a.z + b.z}; }
GmVec3 operator*(const GmVec3 &a, float s) { return {a.x * s, a.y * s, a.z * s}; }
float Dot(const GmVec3 &a, const GmVec3 &b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
GmVec3 Vec(const float (&v)[3]) { return {v[0], v[1], v[2]}; }
float Pow4(float v) { return v * v * v * v; }

// The opening in units of its half size: rounded above, below all but a rectangle, so that no sill rises in front of
// wheels that roll in on the ground.
bool InOpening(float x, float y) {
    const float ax = std::fabs(x);
    const float ay = std::fabs(y);
    if (ax >= 1.0f || ay >= 1.0f) return false;
    const float p = Pow4(ax) + Pow4(ay);
    if (y >= 0.0f) return p < 1.0f;
    return Pow4(ax) * Pow4(ax) * Pow4(ax) + Pow4(ay) * Pow4(ay) * Pow4(ay) < 1.0f;
}

constexpr std::size_t kRim = 64u;

const std::array<std::array<float, 2>, kRim> &Rim() {
    static const auto points = [] {
        std::array<std::array<float, 2>, kRim> out{};
        for (std::size_t i = 0; i < kRim; ++i) {
            const double a = 6.283185307179586 * static_cast<double>(i) / static_cast<double>(kRim);
            const double c = std::cos(a);
            const double s = std::sin(a);
            const double e = s >= 0.0 ? 0.5 : 1.0 / 6.0;
            // Rounded, so that every C library gives the same edge.
            const auto coordinate = [e](double v) {
                const double p = std::fabs(v) < 1e-9 ? 0.0 : std::pow(std::fabs(v), e);
                return static_cast<float>(std::copysign(std::round(p * 65536.0) / 65536.0, v));
            };
            out[i] = {coordinate(c), coordinate(s)};
        }
        return out;
    }();
    return points;
}

struct Door {
    GmVec3 center{};
    GmVec3 right{};
    GmVec3 up{};
    GmVec3 normal{};
    float half[2] = {1.0f, 1.0f};
    bool open = false;

    float Height(const GmVec3 &p) const { return Dot(p - center, normal); }
    bool Contains(const GmVec3 &p) const {
        const GmVec3 d = p - center;
        return InOpening(Dot(d, right) / half[0], Dot(d, up) / half[1]);
    }
};

// Direction `v` before `a` as it is behind `b`, looking out of it.
GmVec3 Turn(const Door &a, const Door &b, const GmVec3 &v) {
    return b.right * -Dot(v, a.right) + b.up * Dot(v, a.up) + b.normal * -Dot(v, a.normal);
}
GmVec3 Carry(const Door &a, const Door &b, const GmVec3 &p) { return b.center + Turn(a, b, p - a.center); }

struct Ball {
    CPlugTree *tree = nullptr;
    GmIso4 iso{};
    GmVec3 radii{};
    float height = 0.0f;
    // Half extent along the normal, and the centre of the cut with the plane (or the point nearest to it).
    float extent = 0.0f;
    GmVec3 cut{};
    // From the centre to the point farthest along the normal.
    GmVec3 tip{};

    // World point in the space where the ellipsoid is the unit sphere.
    GmVec3 ToUnit(const GmVec3 &p) const {
        const GmVec3 d = p - iso.translation;
        return {Dot(d, iso.rotation.basisX) / radii.x, Dot(d, iso.rotation.basisY) / radii.y,
                Dot(d, iso.rotation.basisZ) / radii.z};
    }
    GmVec3 ToWorld(const GmVec3 &v) const {
        return iso.rotation.basisX * v.x + iso.rotation.basisY * v.y + iso.rotation.basisZ * v.z;
    }
};

struct Balls {
    std::array<Ball, 16> all;
    std::size_t count = 0u;
};

void Collect(const CPlugTree &tree, const GmIso4 &parent, Balls &out) {
    if (!tree.HasWorldBox()) return;
    GmIso4 iso;
    tree.ComposeCollisionIso(parent, iso);
    for (u32 i = 0; i < tree.GetChildCount(); ++i) Collect(*tree.GetChild(i), iso, out);
    const CPlugSurface *surface = tree.Surface();
    const auto *e = surface == nullptr ? nullptr : dynamic_cast<const GmSurfEllipsoid *>(surface->Geometry());
    if (e == nullptr || out.count == out.all.size() || !(e->radii.x > 0.0f && e->radii.y > 0.0f && e->radii.z > 0.0f)) {
        return;
    }
    Ball &b = out.all[out.count++];
    b.tree = const_cast<CPlugTree *>(&tree);
    b.iso = iso;
    b.radii = e->radii;
}

void Place(const Balls &shape, const GmIso4 &pose, Balls &out) {
    out.count = shape.count;
    for (std::size_t k = 0; k < shape.count; ++k) {
        out.all[k] = shape.all[k];
        out.all[k].iso.SetMult(shape.all[k].iso, pose);
    }
}

void Measure(const Door &door, Ball &b) {
    const GmVec3 n{Dot(door.normal, b.iso.rotation.basisX) * b.radii.x,
                   Dot(door.normal, b.iso.rotation.basisY) * b.radii.y,
                   Dot(door.normal, b.iso.rotation.basisZ) * b.radii.z};
    b.height = door.Height(b.iso.translation);
    b.extent = std::sqrt(Dot(n, n));
    b.tip = b.ToWorld(GmVec3{n.x * b.radii.x, n.y * b.radii.y, n.z * b.radii.z} * (1.0f / b.extent));
    b.cut = b.iso.translation + b.tip * -(std::clamp(b.height / b.extent, -1.0f, 1.0f));
}

struct ZoneFields : CHmsZone {
    static const std::vector<CHmsForceField *> &Of(const CHmsZone &zone) {
        return (zone.*(&ZoneFields::ForceFields))();
    }
};

}  // namespace

namespace fv_shim {

struct PortalState final : CHmsPortalHook {
    std::vector<Door> doors;
    // Acceleration of the force field; the same all over a track.
    std::optional<GmVec3> gravity;
    // The door the car reaches through, the one it leads to is `inside ^ 1`.
    int32_t inside = -1;
    bool fresh = true;
    std::array<bool, kMaxPortals> front{};
    // The body of the last substep and its ellipsoids in its own space. Only ever compared, not followed.
    const void *body = nullptr;
    Balls shape;
    CHmsCollisionBuffer beyond;
    std::vector<SHmsPhysicalCollision> kept;

    void Begin() {
        inside = -1;
        fresh = true;
    }

    bool Near(const GmVec3 &center) const {
        for (const Door &d : doors) {
            const GmVec3 v = center - d.center;
            const float reach = kReach + d.half[0] + d.half[1];
            if (d.open && Dot(v, v) < reach * reach) return true;
        }
        return false;
    }

    // Fills `balls` as seen from the door the car is in; false: it is in none.
    template <typename Shape>
    bool Locate(const CHmsDyna &dyna, const Shape &collect, Balls &balls) {
        const GmVec3 center = dyna.WorldCenterOfMass(dyna.CurrentState());
        if (fresh) {
            fresh = false;
            for (std::size_t i = 0; i < doors.size(); ++i) front[i] = doors[i].Height(center) > -kFrontSlack;
        }
        if (inside < 0 && !Near(center)) return false;
        collect(balls);
        if (inside < 0) {
            for (std::size_t i = 0; i < doors.size() && inside < 0; ++i) {
                if (!doors[i].open || !front[i]) continue;
                for (std::size_t k = 0; k < balls.count; ++k) {
                    Measure(doors[i], balls.all[k]);
                    if (std::fabs(balls.all[k].height) < balls.all[k].extent && doors[i].Contains(balls.all[k].cut)) {
                        inside = static_cast<int32_t>(i);
                        break;
                    }
                }
            }
        }
        if (inside < 0) return false;
        for (std::size_t k = 0; k < balls.count; ++k) Measure(doors[static_cast<std::size_t>(inside)], balls.all[k]);
        return balls.count > 0u;
    }

    static const Ball *BallOf(const Balls &balls, const CPlugTree *tree) {
        for (std::size_t k = 0; k < balls.count; ++k) {
            if (balls.all[k].tree == tree) return &balls.all[k];
        }
        return nullptr;
    }

    // Whether a contact found before `door` counts; `side` is 1 for the car's own side, -1 for the other, where
    // `height` still is the ellipsoid's on the car's side.
    static bool Counts(const Door &door, const SHmsPhysicalCollision &c, const Ball *ball, float side) {
        const float h = door.Height(c.contactPoint);
        if (std::fabs(h) < kSeam && ball != nullptr) {
            if (ball->height * side <= 0.0f) return false;
        } else if (h <= 0.0f) {
            return false;
        }
        if (!(h < kSticksOut && door.Contains(c.contactPoint))) return true;
        if (std::fabs(Dot(c.impulseNormal, door.normal)) > 0.7f) return false;
        // An edge between two triangles of the surface itself acts sideways on a ball whose centre is near the plane.
        return h >= kSeam;
    }

    static void Query(CHmsCollisionManager::SZone &zone, CHmsCorpus &corpus, const GmIso4 &pose,
                      CHmsCollisionBuffer &out) {
        out.Clear();
        const u32 groupIndex = corpus.Item()->CollisionGroup();
        const CHmsCollisionManager::SGroup *group = groupIndex == 0u ? nullptr : zone.GroupAtOrNull(groupIndex - 1u);
        if (group == nullptr) return;
        zone.BeginReplayStaticCollisionPass(&out, &corpus);
        for (u32 i = 0; i < group->AgainstGroupCount(); ++i) {
            const auto &against = group->AgainstGroupAt(i);
            if (!against.HasStaticTargetTrees()) continue;
            zone.SelectReplayStaticCollisionTarget(against);
            zone.DetectCollisionBetweenTreeAndStaticCollisionTreeOptimizedCpu(pose, *corpus.CollisionTree());
        }
        zone.MergeQueuedSphereContacts(out);
    }

    // What the ellipsoid touches when it is pushed against the surface beside `at`: whose edge it is.
    const SHmsPhysicalCollision *Beside(CHmsCollisionManager::SZone &zone, CHmsCorpus &corpus, const GmIso4 &pose,
                                        const Door &door, const Ball &ball, const GmVec3 &at) {
        const GmVec3 d = at - door.center;
        const float x = Dot(d, door.right);
        const float y = Dot(d, door.up);
        const float scale = 1.0f + 0.3f / std::sqrt(x * x + y * y + 1e-6f);
        for (const float lift : {0.8f, 0.3f}) {
            const GmVec3 to = door.center + door.right * (x * scale) + door.up * (y * scale) +
                              door.normal * (ball.extent * lift);
            GmIso4 moved = pose;
            moved.translation = pose.translation + (to - ball.iso.translation);
            Query(zone, corpus, moved, beyond);
            for (u32 i = 0; i < beyond.PhysicalCollisionCount(); ++i) {
                const SHmsPhysicalCollision *c = beyond.PhysicalCollisionAtOrNull(i);
                if (c->TreeA() == ball.tree && c->CollisionGroupPair().solveImpulse) return c;
            }
        }
        return nullptr;
    }

    void AddRim(CHmsCollisionManager::SZone &zone, CHmsCorpus &corpus, const GmIso4 &pose, const Door &door,
                const Balls &balls) {
        const auto &rim = Rim();
        const std::size_t before = kept.size();
        for (std::size_t k = 0; k < balls.count; ++k) {
            const Ball &ball = balls.all[k];
            // Over the surface beside the opening, on either side, that surface acts on its own.
            if (std::fabs(ball.height) >= ball.extent || !door.Contains(ball.cut)) continue;
            // The nearest point of the edge on the left and on the right.
            struct Nearest {
                float squared = 1.0f;
                GmVec3 unit{};
            } nearest[2];
            const auto corner = [&](std::size_t i) {
                return ball.ToUnit(door.center + door.right * (rim[i % kRim][0] * door.half[0]) +
                                   door.up * (rim[i % kRim][1] * door.half[1]));
            };
            GmVec3 a = corner(0u);
            for (std::size_t i = 0; i < kRim; ++i) {
                const GmVec3 b = corner(i + 1u);
                const GmVec3 e = b - a;
                const float length = Dot(e, e);
                const float t = length > 1e-12f ? std::clamp(-Dot(a, e) / length, 0.0f, 1.0f) : 0.0f;
                const GmVec3 p = a + e * t;
                Nearest &side = nearest[rim[i][0] + rim[(i + 1u) % kRim][0] < 0.0f ? 0 : 1];
                if (const float s = Dot(p, p); s < side.squared) side = {s, p};
                a = b;
            }
            for (const Nearest &n : nearest) {
                if (n.squared >= 1.0f || n.squared < 1e-8f) continue;
                const float distance = std::sqrt(n.squared);
                const GmVec3 unit = n.unit * (-1.0f / distance);
                GmVec3 normal = ball.ToWorld({unit.x / ball.radii.x, unit.y / ball.radii.y, unit.z / ball.radii.z});
                normal = normal * (1.0f / std::sqrt(Dot(normal, normal)));
                // As FV merges the contacts of one ellipsoid: an edge flush with a surface it lies on is no obstacle.
                const bool known = std::any_of(kept.begin(), kept.end(), [&](const SHmsPhysicalCollision &c) {
                    return c.TreeA() == ball.tree && c.CollisionGroupPair().solveImpulse &&
                           Dot(c.impulseNormal, normal) > PhysicsTolerance::SphereContactNormalAlignment;
                });
                if (known) continue;
                const GmVec3 point =
                        ball.iso.translation + ball.ToWorld({n.unit.x * ball.radii.x, n.unit.y * ball.radii.y,
                                                             n.unit.z * ball.radii.z});
                const SHmsPhysicalCollision *like = Beside(zone, corpus, pose, door, ball, point);
                if (like == nullptr) {
                    for (std::size_t i = 0; i < before && like == nullptr; ++i) {
                        if (kept[i].CollisionGroupPair().solveImpulse) like = &kept[i];
                    }
                }
                if (like == nullptr) continue;
                SHmsPhysicalCollision c = *like;
                c.contactPoint = point;
                c.impulseNormal = normal;
                const float depth = distance - 1.0f;
                c.separation = ball.ToWorld({unit.x * ball.radii.x * depth, unit.y * ball.radii.y * depth,
                                             unit.z * ball.radii.z * depth});
                c.extraNegated = normal;
                c.sphereMergePrimary = false;
                kept.push_back(c);
            }
        }
    }

    void BeforeCollisionResponse(CHmsZoneDynamic &zone, CHmsCollisionManager::SZone &collisionZone,
                                 CHmsCollisionBuffer &buffer, CHmsCorpus &corpus) override {
        const CHmsDyna *dyna = corpus.Dynamics();
        if (dyna == nullptr) return;
        if (!gravity) {
            GmVec3 sum{};
            for (const CHmsForceField *field : ZoneFields::Of(zone)) {
                GmVec3 value{};
                if (field->GetValue(dyna->CurrentState().position, value)) sum = sum + value;
            }
            gravity = sum;
        }
        Balls balls;
        const GmIso4 pose = *corpus.LocationIso();
        const auto collect = [&](Balls &out) {
            GmIso4 own;
            own.SetIdentity();
            shape.count = 0u;
            Collect(*corpus.CollisionTree(), own, shape);
            body = dyna;
            Place(shape, pose, out);
        };
        if (!Locate(*dyna, collect, balls)) return;
        const Door &here = doors[static_cast<std::size_t>(inside)];
        const Door &there = doors[static_cast<std::size_t>(inside ^ 1)];

        kept.clear();
        for (u32 i = 0; i < buffer.PhysicalCollisionCount(); ++i) {
            const SHmsPhysicalCollision &c = *buffer.PhysicalCollisionAtOrNull(i);
            if (c.CorpusA() != &corpus || Counts(here, c, BallOf(balls, c.TreeA()), 1.0f)) kept.push_back(c);
        }

        GmIso4 image;
        image.rotation.basisX = Turn(here, there, pose.rotation.basisX);
        image.rotation.basisY = Turn(here, there, pose.rotation.basisY);
        image.rotation.basisZ = Turn(here, there, pose.rotation.basisZ);
        image.translation = Carry(here, there, pose.translation);
        Query(collisionZone, corpus, image, beyond);
        for (u32 i = 0; i < beyond.PhysicalCollisionCount(); ++i) {
            SHmsPhysicalCollision c = *beyond.PhysicalCollisionAtOrNull(i);
            if (!Counts(there, c, BallOf(balls, c.TreeA()), -1.0f)) continue;
            c.contactPoint = Carry(there, here, c.contactPoint);
            c.impulseNormal = Turn(there, here, c.impulseNormal);
            c.separation = Turn(there, here, c.separation);
            c.extraNegated = Turn(there, here, c.extraNegated);
            kept.push_back(c);
        }

        AddRim(collisionZone, corpus, pose, here, balls);
        collisionZone.BeginReplayStaticCollisionPass(&buffer, &corpus);

        buffer.Clear();
        for (const SHmsPhysicalCollision &c : kept) buffer.AddPhysicalCollision(c);
    }

    // The part beyond the portal is drawn by the gravity there. The force then is the same function of the pose on
    // either side, so it does not leap when the car changes sides.
    void BeforeIntegration(CHmsDyna &dyna) override {
        // A body that was near no portal yet has no shape here; its first substep near one only watches the doors.
        if (!gravity || body != &dyna) return;
        Balls balls;
        GmIso4 pose;
        pose.rotation = dyna.CurrentState().rotation;
        pose.translation = dyna.CurrentState().position;
        if (!Locate(dyna, [&](Balls &out) { Place(shape, pose, out); }, balls)) return;
        const Door &here = doors[static_cast<std::size_t>(inside)];
        const Door &there = doors[static_cast<std::size_t>(inside ^ 1)];
        const GmVec3 pull = Turn(there, here, *gravity) - *gravity;
        if (Dot(pull, pull) <= 1e-6f * Dot(*gravity, *gravity)) return;

        // Shares by volume; the caps' centres are moved so that all parts together balance at the centre of mass.
        float total = 0.0f;
        float share = 0.0f;
        GmVec3 mean{};
        GmVec3 behind{};
        for (std::size_t k = 0; k < balls.count; ++k) {
            const Ball &b = balls.all[k];
            const float volume = b.radii.x * b.radii.y * b.radii.z;
            const float t = std::clamp(b.height / b.extent, -1.0f, 1.0f);
            const float part = volume * (2.0f - 3.0f * t + t * t * t) * 0.25f;
            const float moment = -volume * (1.0f - t * t) * (1.0f - t * t) * (3.0f / 16.0f);
            total += volume;
            share += part;
            mean = mean + (b.iso.translation - pose.translation) * volume;
            behind = behind + (b.iso.translation - pose.translation) * part + b.tip * moment;
        }
        if (!(share > 1e-6f * total)) return;
        const GmVec3 center = dyna.WorldCenterOfMass(dyna.CurrentState());
        const GmVec3 at = center + behind * (1.0f / share) - mean * (1.0f / total);
        const CHmsDynaParams &params = dyna.Parameters();
        const float force = params.mass * params.forceScale;
        dyna.AddForce(pull * (force * share / total), at);

        const float against = -(Dot(pull, *gravity) / Dot(*gravity, *gravity) + 1.0f);
        if (!(against > 0.0f)) return;
        // None while the car hardly reaches through, so that nothing sets in at once.
        const float drag = force * kHung * against * 4.0f * (share / total) * (1.0f - share / total);
        const GmVec3 &spin = dyna.CurrentState().angularSpeed;
        for (std::size_t k = 0; k < balls.count; ++k) {
            const Ball &b = balls.all[k];
            const GmVec3 arm = b.iso.translation - pose.translation - mean * (1.0f / total);
            const GmVec3 turning{spin.y * arm.z - spin.z * arm.y, spin.z * arm.x - spin.x * arm.z,
                                 spin.x * arm.y - spin.y * arm.x};
            const float volume = b.radii.x * b.radii.y * b.radii.z;
            dyna.AddForce((dyna.CurrentState().linearSpeed + turning) * (-drag * volume / total), center + arm);
        }
    }
};

PortalScope::PortalScope(PortalState *state) noexcept : previous_(t_portalHook) {
    if (state != nullptr) state->Begin();
    t_portalHook = state;
}

PortalScope::~PortalScope() { t_portalHook = previous_; }

}  // namespace fv_shim

FV_API int32_t fv_sandbox_set_portals(FvSandbox *sandbox, const FvPortal *portals, size_t count) {
    FV_GUARD_BEGIN
    if (sandbox == nullptr || (portals == nullptr && count != 0u)) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL argument");
    if (count % 2u != 0u || count > kMaxPortals) return Fail(FV_ERR_OUT_OF_RANGE, "portals: not in pairs or too many");
    if (count == 0u) {
        sandbox->portals.reset();
        return FV_OK;
    }
    std::vector<Door> doors(count);
    for (std::size_t i = 0; i < count; ++i) {
        const FvPortal &p = portals[i];
        Door &d = doors[i];
        d.center = Vec(p.center);
        d.right = Vec(p.right);
        d.up = Vec(p.up);
        d.normal = Vec(p.normal);
        d.half[0] = p.half[0];
        d.half[1] = p.half[1];
        d.open = p.open != 0u;
        const GmVec3 axes{Dot(d.right, d.right), Dot(d.up, d.up), Dot(d.normal, d.normal)};
        const GmVec3 cross{Dot(d.right, d.up), Dot(d.up, d.normal), Dot(d.normal, d.right)};
        const auto off = [](float v, float want) { return !(std::fabs(v - want) < 1e-3f); };
        if (off(axes.x, 1.0f) || off(axes.y, 1.0f) || off(axes.z, 1.0f) || off(cross.x, 0.0f) || off(cross.y, 0.0f) ||
            off(cross.z, 0.0f) || !(Dot(d.center, d.center) < 1e12f) || !(d.half[0] > 0.1f && d.half[0] < 100.0f) ||
            !(d.half[1] > 0.1f && d.half[1] < 100.0f)) {
            return Fail(FV_ERR_INVALID_ARGUMENT, "portal: axes, place or size not usable");
        }
    }
    if (!sandbox->portals) sandbox->portals = std::make_shared<fv_shim::PortalState>();
    sandbox->portals->doors = std::move(doors);
    sandbox->portals->inside = -1;
    return FV_OK;
    FV_GUARD_END
}

FV_API int32_t fv_sandbox_portal_inside(const FvSandbox *sandbox, int32_t *out_index) {
    if (sandbox == nullptr || out_index == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL argument");
    *out_index = sandbox->portals ? sandbox->portals->inside : -1;
    return FV_OK;
}

FV_API int32_t fv_portal_hook_active(void) { return t_portalHook != nullptr ? 1 : 0; }
