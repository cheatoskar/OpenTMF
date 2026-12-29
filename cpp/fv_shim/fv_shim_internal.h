// Shared internals of the fv_shim translation units; not part of the C ABI.
#ifndef FV_SHIM_INTERNAL_H
#define FV_SHIM_INTERNAL_H

#include "fv_shim.h"

#include <forevervalidator/experimental/physics_sandbox.h>
#include <forevervalidator/validation.h>

#include <chrono>
#include "platform/native/installed_pack_asset_source_internal.h"

#include <cstdint>
#include <future>
#include <memory>
#include <mutex>
#include <string>
#include <utility>
#include <vector>

namespace fv_shim {

// Load-time profile on stderr when TMF_FV_PROFILE is set (any value but empty/0).
bool ProfileEnabled() noexcept;
void ProfileLog(const char *what, double ms) noexcept;

class ProfileTimer {
public:
    double Peek() const noexcept {
        return std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start_).count();
    }
    // Logs the time since the last Lap (or construction) and restarts.
    double Lap(const char *what) noexcept {
        const double ms = Peek();
        ProfileLog(what, ms);
        start_ = std::chrono::steady_clock::now();
        return ms;
    }

private:
    std::chrono::steady_clock::time_point start_ = std::chrono::steady_clock::now();
};

// Whole file from the Packs folder, read once per process (re-read when size or mtime change).
forevervalidator::Result<std::shared_ptr<const forevervalidator::AssetBytes>> ReadPackCached(
        const forevervalidator::native_detail::InstalledPackRoot &root, const std::string &id);
// Asset provider for FV on top of ReadPackCached.
forevervalidator::AssetProvider CachedPackProvider(const forevervalidator::native_detail::InstalledPackRoot &root);

// Starts loading the car model and the race cameras of a vehicle pack on worker threads (no-op when already
// loading or loaded). fv_vehicle_model_load / fv_camera_rig_open then wait for these instead of loading again.
void PrefetchVehicleAssets(const std::string &packsDir, const std::string &packName);
void PrefetchCameraEnvironment(const std::string &packsDir, const std::string &packName);
// Installs (or, with an empty path, removes) the decoded-payload cache hooks of the patched FV loader.
bool SetDecodedCacheDir(const std::string &dir);
// Last error text of the calling thread (see fv_last_error).
std::string LastErrorText();
// Prefetching on worker threads is on unless TMF_FV_NO_PREFETCH is set.
bool PrefetchEnabled() noexcept;

// Samples the calling thread's stack while alive and prints the hottest functions on destruction
// (TMF_FV_SAMPLE=1, shim built with -Symbols); otherwise does nothing.
class SampleScope {
public:
    explicit SampleScope(const char *name);
    ~SampleScope();
    SampleScope(const SampleScope &) = delete;
    SampleScope &operator=(const SampleScope &) = delete;

private:
    struct Impl;
    Impl *impl_ = nullptr;
};

// Shim diagnostic code next to FV's PhysicsSandboxRenderDiagnosticCode values: material overlay summary.
constexpr std::uint32_t kDiagnosticMaterialOverlay = 100u;

struct RenderDiagnostic {
    std::uint32_t code = 0u;
    std::string message;
};

// See FvSpriteVertex / FvSpriteBatchView.
struct SpriteVertex {
    float position[3] = {};
    float size = 0.0f;
    std::uint32_t frame = 0u;
    float extra = 0.0f;
    std::uint32_t color = 0u;
};
struct SpriteBatch {
    std::uint32_t material = 0u;
    forevervalidator::experimental::PhysicsSandboxTransform transform;
    std::uint32_t lodLevel = 0u;
    float lodFar = 0.0f;
    bool visible = true;
    bool castsShadows = false;
    std::uint8_t purpose = 0u;
    std::uint32_t atlasColumns = 1u;
    std::uint32_t atlasRows = 1u;
    std::uint32_t flags = 0u;
    float scale = 1.0f;
    std::string blockName;
    std::vector<SpriteVertex> vertices;
};

// See FvLinkedSolidView.
struct LinkedSolid {
    std::string solidPath;
    std::string name;
    std::string blockName;
    forevervalidator::experimental::PhysicsSandboxTransform transform;
};

// See FvTriggerView.
struct Trigger {
    std::vector<float> positions;
    std::string blockName;
    forevervalidator::experimental::PhysicsSandboxTransform spawn;
    bool hasSpawn = false;
    std::uint32_t role = 0u;
};

// See FvLightmapCorpusView.
struct LightmapCorpus {
    float center[3] = {};
    float halfExtents[3] = {};
    std::uint32_t tileCountU = 0u;
    bool tileCountKnown = false;
    bool outside = false;
    bool hasLightmap = false;
    std::uint8_t purpose = 0u;
    std::string solidPath;
    std::string sceneObjectId;
};

// Replaces the materials of FV's static render scene (see fv_shim_materials.cpp). If not applied,
// materials and instance material indices stay FV's and only diagnostics is used.
struct MaterialOverlay {
    bool applied = false;
    std::vector<forevervalidator::experimental::PhysicsSandboxRenderMaterial> materials;
    std::vector<std::uint32_t> instanceMaterials;
    // Visual-mip level per instance (0 = nearest, most detailed) and the far distance of that level.
    std::vector<std::uint32_t> instanceLod;
    std::vector<float> instanceLodFar;
    std::vector<RenderDiagnostic> diagnostics;  // replaces FV's list
    std::vector<LightmapCorpus> corpora;
    std::vector<std::int32_t> instanceCorpus;
    // [mesh][set] -> u, v per vertex; an empty set is missing.
    std::vector<std::vector<std::vector<float>>> meshUvSets;
    // Visuals of the models FV leaves out of its render scene (StaticScenePurpose::DedicatedInitialCollision:
    // blocks whose main mobil has a motion, e.g. the Rally trees with a leaves emitter). Indexed after FV's
    // meshes and instances; instanceMaterials, instanceCorpus and meshUvSets cover them too.
    std::vector<forevervalidator::experimental::PhysicsSandboxRenderMesh> extraMeshes;
    std::vector<forevervalidator::experimental::PhysicsSandboxRenderInstance> extraInstances;
    // CPlugVisualSprite batches; their material indices refer to `materials`.
    std::vector<SpriteBatch> sprites;
    std::vector<LinkedSolid> linkedSolids;
    std::vector<Trigger> triggers;
};

// Material overlay in two steps: Prepare reads the packs and rebuilds the track (independent of FV's render
// scene, so it may run on a worker thread while FV loads the track); Finish matches the result to the scene.
struct OverlayPrep;
std::shared_ptr<OverlayPrep> PrepareMaterialOverlay(const std::string &packsDir,
                                                    const std::vector<std::uint8_t> &scenario, bool canonical);
std::shared_ptr<const MaterialOverlay> FinishMaterialOverlay(
        const std::shared_ptr<OverlayPrep> &prep,
        const forevervalidator::experimental::PhysicsSandboxRenderScene &fvScene);
std::shared_ptr<const MaterialOverlay> BuildMaterialOverlay(
        const std::string &packsDir, const std::vector<std::uint8_t> &scenario, bool canonical,
        const forevervalidator::experimental::PhysicsSandboxRenderScene &fvScene);

struct PortalState;
struct LiftState;

}  // namespace fv_shim

struct FvSandbox {
    FvSandbox(forevervalidator::experimental::PhysicsSandbox s, std::uint32_t tick,
              forevervalidator::experimental::PhysicsSandboxSceneView view)
        : sandbox(std::move(s)), tickMs(tick), scene(std::move(view)) {}

    forevervalidator::experimental::PhysicsSandbox sandbox;
    std::uint32_t tickMs = 10u;
    forevervalidator::experimental::PhysicsSandboxSceneView scene;
    // Inputs for the material overlay, built on the first fv_sandbox_render_scene call. Its first phase
    // normally runs on a worker thread from fv_sandbox_open on (overlayPrep).
    std::string packsDir;
    mutable std::future<std::shared_ptr<fv_shim::OverlayPrep>> overlayPrep;
    std::vector<std::uint8_t> scenarioBytes;
    bool canonical = false;
    mutable std::mutex overlayMutex;
    mutable std::shared_ptr<const fv_shim::MaterialOverlay> overlay;
    // Empty without portals (fv_shim_portal.cpp).
    std::shared_ptr<fv_shim::PortalState> portals;
    // Empty without lifts (fv_shim_lift.cpp).
    std::shared_ptr<fv_shim::LiftState> lifts;
};

namespace fv_shim {

// Sets the thread-local error text and returns code.
int32_t Fail(int32_t code, std::string message) noexcept;
std::string DescribeValidationError(const forevervalidator::ValidationError &error);
// Environment pack name for FvStateView::vehicle_model, nullptr if unknown.
const char *VehiclePackName(uint8_t vehicleModel) noexcept;

}  // namespace fv_shim

#define FV_GUARD_BEGIN try {
#define FV_GUARD_END                                                                      \
    }                                                                                     \
    catch (const std::bad_alloc &) {                                                      \
        return ::fv_shim::Fail(FV_ERR_ALLOCATION, "out of memory");                  \
    }                                                                                     \
    catch (const std::exception &ex) {                                                    \
        return ::fv_shim::Fail(FV_ERR_UNEXPECTED, std::string("exception: ") + ex.what()); \
    }                                                                                     \
    catch (...) {                                                                         \
        return ::fv_shim::Fail(FV_ERR_UNEXPECTED, "unknown exception");                 \
    }

#endif
