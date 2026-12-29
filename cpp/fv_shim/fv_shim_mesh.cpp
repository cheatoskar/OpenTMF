// Collision mesh of the caller in place of the loaded map's (experiment `track3d`), through the hook of
// cpp/fv_patches/track3d-static-models.patch, and own blocks beside the map's (zworld-own-blocks.patch).
#include "fv_shim_internal.h"

#include "engine/physics/geometry/gm_surface.h"
#include "engine/physics/geometry/plug_surface.h"
#include "engine/physics/geometry/plug_surface_material_library.h"
#include "engine/rendering/plug_tree.h"
#include "engine/scene/plug_solid.h"
#include "engine/scene/static_scene_model.h"
#include "simulation/replay/replay_map_scene.h"

#include <array>
#include <cmath>
#include <optional>
#include <unordered_map>

using fv_shim::Fail;

namespace {

// Beyond this a float position is coarser than 1 mm.
constexpr float kMaxCoordinate = 8192.0f;
// GmMeshOctree::Build recurses once per split and has no depth limit; its depth is bounded by the triangle count.
constexpr std::size_t kMaxChunkTriangles = 1024u;
// OptimizedCpuStaticSurfaceTransformCache searches its meshes linearly for every surface.
constexpr std::size_t kMaxChunks = 8192u;

std::unique_ptr<StaticSceneOverride> &PendingOverride() {
    static thread_local std::unique_ptr<StaticSceneOverride> pending;
    return pending;
}

void ClearOverride() {
    t_staticSceneOverride = nullptr;
    PendingOverride().reset();
}

bool ValidVector(const float *v, float limit) {
    for (int i = 0; i < 3; ++i) {
        if (!std::isfinite(v[i]) || std::fabs(v[i]) > limit) return false;
    }
    return true;
}

// Follows the fixture of FV's tools/optimized_cpu_static_transform_cache_differential.cpp.
CMwNodRef<CPlugSolid> BuildChunk(const FvStaticMesh &source, std::size_t begin, std::size_t end) {
    std::vector<GmVec3> vertices;
    std::vector<GmSurfMeshTriangle> triangles;
    triangles.reserve(end - begin);
    std::unordered_map<std::uint32_t, std::uint32_t> remap;
    std::array<std::int32_t, EPlugSurfaceMaterialId_Count> localMaterial;
    localMaterial.fill(-1);
    std::vector<std::uint8_t> materials;
    for (std::size_t t = begin; t < end; ++t) {
        GmSurfMeshTriangle triangle{};
        for (std::size_t corner = 0; corner < 3; ++corner) {
            const std::uint32_t index = source.indices[t * 3 + corner];
            const auto [slot, added] = remap.emplace(index, static_cast<std::uint32_t>(vertices.size()));
            if (added) {
                const float *p = source.positions + static_cast<std::size_t>(index) * 3;
                vertices.push_back({p[0], p[1], p[2]});
            }
            triangle.vertexIndex[corner] = slot->second;
        }
        const std::uint8_t surface = source.surfaces[t];
        if (localMaterial[surface] < 0) {
            localMaterial[surface] = static_cast<std::int32_t>(materials.size());
            materials.push_back(surface);
        }
        triangle.material = GmLocalMaterialIndex::FromIndex(static_cast<std::uint16_t>(localMaterial[surface]));
        triangles.push_back(triangle);
    }

    auto mesh = std::make_unique<GmSurfMesh>();
    mesh->material = GmLocalMaterialIndex::FromIndex(0u);
    if (!mesh->SetGeometry(std::move(vertices), std::move(triangles), {}, GmSurfMesh::PlaneSource::Generated)) {
        return {};
    }
    CMwNodRef<CPlugSurfaceGeom> geometry = MakeMwNod<CPlugSurfaceGeom>();
    geometry->SetGmSurf(std::move(mesh));
    CMwNodRef<CPlugSurface> surface = MakeMwNod<CPlugSurface>();
    surface->SetGeometry(geometry.Get());
    if (surface->SetMaterialCount(static_cast<u32>(materials.size())) == 0) return {};
    for (std::size_t i = 0; i < materials.size(); ++i) {
        surface->SetMaterialAt(static_cast<u32>(i), PlugSurfaceMaterials().Default(static_cast<u32>(materials[i])));
    }

    auto tree = std::make_unique<CPlugTree>();
    CPlugTree::SFlags flags;
    flags.collisionEnabled = true;
    flags.rooted = false;
    flags.locationDirty = false;
    tree->ApplyLoadedState(flags);
    tree->SetSurface(surface.Get());
    tree->SetTreeBounds(surface->GeomBox());
    CMwNodRef<CPlugSolid> solid = MakeMwNod<CPlugSolid>();
    solid->SetOwnedTree(std::move(tree), 0);
    return solid;
}

int32_t CheckMesh(const FvStaticMesh &m, bool added) {
    if (m.positions == nullptr || m.indices == nullptr || m.surfaces == nullptr || m.chunk_ends == nullptr ||
        m.vertex_count == 0u || m.triangle_count == 0u || m.chunk_count == 0u) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "static mesh: empty or NULL array");
    }
    if (m.chunk_count > kMaxChunks) return Fail(FV_ERR_OUT_OF_RANGE, "static mesh: too many chunks");
    for (std::size_t i = 0; i < m.vertex_count; ++i) {
        if (!ValidVector(m.positions + i * 3, kMaxCoordinate)) {
            return Fail(FV_ERR_OUT_OF_RANGE, "static mesh: vertex not finite or beyond 8192 m");
        }
    }
    std::size_t begin = 0;
    for (std::size_t c = 0; c < m.chunk_count; ++c) {
        const std::size_t end = m.chunk_ends[c];
        if (end <= begin || end - begin > kMaxChunkTriangles || end > m.triangle_count) {
            return Fail(FV_ERR_OUT_OF_RANGE, "static mesh: chunk ends not ascending or chunk above 1024 triangles");
        }
        begin = end;
    }
    if (begin != m.triangle_count) return Fail(FV_ERR_OUT_OF_RANGE, "static mesh: chunks do not cover all triangles");
    for (std::size_t t = 0; t < m.triangle_count; ++t) {
        if (m.surfaces[t] >= EPlugSurfaceMaterialId_Count) {
            return Fail(FV_ERR_OUT_OF_RANGE, "static mesh: unknown surface material");
        }
        for (std::size_t corner = 0; corner < 3; ++corner) {
            if (m.indices[t * 3 + corner] >= m.vertex_count) {
                return Fail(FV_ERR_OUT_OF_RANGE, "static mesh: vertex index out of range");
            }
        }
    }
    if (added) return FV_OK;
    if (!ValidVector(m.spawn_basis_x, 1.001f) || !ValidVector(m.spawn_basis_y, 1.001f) ||
        !ValidVector(m.spawn_basis_z, 1.001f) || !ValidVector(m.spawn_translation, kMaxCoordinate)) {
        return Fail(FV_ERR_OUT_OF_RANGE, "static mesh: start pose not usable");
    }
    return FV_OK;
}

int32_t SetMesh(const FvStaticMesh *mesh, bool added) {
    ClearOverride();
    if (mesh == nullptr) return FV_OK;
    if (const int32_t code = CheckMesh(*mesh, added); code != FV_OK) return code;

    auto pending = std::make_unique<StaticSceneOverride>();
    pending->added = added;
    GmIso4 identity;
    identity.SetIdentity();
    if (!pending->models.Reserve(mesh->chunk_count)) return Fail(FV_ERR_ALLOCATION, "out of memory");
    std::size_t begin = 0;
    for (std::size_t c = 0; c < mesh->chunk_count; ++c) {
        const std::size_t end = mesh->chunk_ends[c];
        const CMwNodRef<CPlugSolid> solid = BuildChunk(*mesh, begin, end);
        if (solid == nullptr) return Fail(FV_ERR_ALLOCATION, "static mesh: chunk not built");
        if (!pending->models.Add(StaticSceneModel(StaticSolidPrototype(solid.Get()), identity,
                                                  StaticScenePurpose::Generated))) {
            return Fail(FV_ERR_ALLOCATION, "out of memory");
        }
        begin = end;
    }
    if (!added) {
        // GmMat3::basisX/Y/Z are the world directions of the local axes (GmIso4::GetDir returns basisZ).
        const auto vec = [](const float *v) { return GmVec3{v[0], v[1], v[2]}; };
        pending->spawn.rotation.basisX = vec(mesh->spawn_basis_x);
        pending->spawn.rotation.basisY = vec(mesh->spawn_basis_y);
        pending->spawn.rotation.basisZ = vec(mesh->spawn_basis_z);
        pending->spawn.translation = vec(mesh->spawn_translation);
    }
    PendingOverride() = std::move(pending);
    t_staticSceneOverride = PendingOverride().get();
    return FV_OK;
}

}  // namespace

extern "C" {

FV_API int32_t fv_set_static_mesh(const FvStaticMesh *mesh) {
    FV_GUARD_BEGIN
    return SetMesh(mesh, false);
    FV_GUARD_END
}

FV_API int32_t fv_add_static_mesh(const FvStaticMesh *mesh) {
    FV_GUARD_BEGIN
    return SetMesh(mesh, true);
    FV_GUARD_END
}

}  // extern "C"
