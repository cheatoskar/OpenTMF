// Visible car model from the vehicle solid in the packs. FV loads this solid but keeps only the
// collision. Two FV limits are worked around without changing FV:
//  1. DefaultVehicleSolidArchive::LoadFromPack does not keep the decoded bytes in the session, so the
//     visuals (slices into them) would have 0 vertices. The solid is therefore loaded like a track
//     scene object via LoadReplayArchives + BuildStaticSceneFromArchive.
//  2. FV attaches materials only through collision surfaces; the car visuals reference external
//     materials without a surface. The tree -> material mapping is read from the solid's tree source
//     links and reference table and resolved with InstalledPackAssetRepository::ResolveMaterialPath.
// Tree walk and mesh/material building are copied from StaticRenderSceneBuilder
// (src/simulation/runtime/replay_simulation_session.cpp, ~lines 488-775, anonymous namespace) and
// extended with LOD groups and wheel parts. Source: ForeverValidator, MIT licence, (c) the
// ForeverValidator authors.

#include "fv_shim.h"
#include "fv_shim_internal.h"

#include <forevervalidator/experimental/physics_sandbox.h>
#include <forevervalidator/native.h>

#include <algorithm>
#include <chrono>
#include <array>
#include <cctype>
#include <cmath>
#include <cstring>
#include <limits>
#include <map>
#include <future>
#include <memory>
#include <mutex>
#include <optional>
#include <sstream>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#include "engine/game/material_definition.h"
#include "engine/game/material_render_definition.h"
#include "engine/game/replay_challenge_map_input.h"
#include "engine/rendering/plug_material.h"
#include "engine/rendering/plug_tree.h"
#include "engine/rendering/plug_visual.h"
#include "engine/scene/plug_solid.h"
#include "engine/scene/replay_scene_placements.h"
#include "engine/scene/static_scene_model.h"
#include "format/archive/archive_class_ids.h"
#include "format/archive/tmnf_gbx_body_reader.h"
#include "format/pack/block_info_catalog/installed_pack_asset_repository.h"
#include "format/pack/default_vehicle_pack_archive.h"
#include "format/pack/installed/byte_buffer.h"
#include "format/pack/installed/installed_pack_key_catalog.h"
#include "format/pack/installed/plug_file_pack.h"
#include "format/pack/installed_vehicle_asset_graph.h"
#include "format/static_solid/static_scene_archive_loader.h"
#include "format/static_solid/static_scene_archive_models.h"
#include "format/static_solid/static_scene_asset_linker.h"
#include "format/static_solid/static_solid_archive_payload_stream.h"
#include "platform/native/installed_pack_asset_source_internal.h"
#include "platform/native/native_system_file_operations.h"
#include "simulation/runtime/replay_simulation_session.h"

namespace fv = forevervalidator;
namespace fvx = forevervalidator::experimental;
using fv_shim::Fail;

namespace {

constexpr int kWheelCount = 4;
// Order as in FV (default_vehicle_solid_archive.cpp, SurfaceRoles).
constexpr std::array<const char *, kWheelCount> kWheelSurfaceNames{{"FLSurf", "FRSurf", "RRSurf", "RLSurf"}};
constexpr std::array<const char *, kWheelCount> kWheelCodes{{"FL", "FR", "RR", "RL"}};

struct Vec3 {
    float x = 0.0f, y = 0.0f, z = 0.0f;
};

struct Basis {
    Vec3 bx{1.0f, 0.0f, 0.0f}, by{0.0f, 1.0f, 0.0f}, bz{0.0f, 0.0f, 1.0f}, t{};
};

Basis FromIso(const GmIso4 &iso) {
    // As PublicTransform() in replay_simulation_session.cpp.
    Basis b;
    b.bx = {iso.rotation.basisX.x, iso.rotation.basisX.y, iso.rotation.basisX.z};
    b.by = {iso.rotation.basisY.x, iso.rotation.basisY.y, iso.rotation.basisY.z};
    b.bz = {iso.rotation.basisZ.x, iso.rotation.basisZ.y, iso.rotation.basisZ.z};
    b.t = {iso.translation.x, iso.translation.y, iso.translation.z};
    return b;
}

// As TransformRenderPoint() in replay_simulation_session.cpp.
Vec3 Apply(const Basis &b, const Vec3 &p) {
    return {b.t.x + b.bx.x * p.x + b.by.x * p.y + b.bz.x * p.z,
            b.t.y + b.bx.y * p.x + b.by.y * p.y + b.bz.y * p.z,
            b.t.z + b.bx.z * p.x + b.by.z * p.y + b.bz.z * p.z};
}

void Copy3(float out[3], const Vec3 &v) {
    out[0] = v.x;
    out[1] = v.y;
    out[2] = v.z;
}

std::string TreeName(const CPlugTree &tree) {
    const char *name = tree.PlugId().GetString();
    return name != nullptr ? std::string(name) : std::string();
}

std::string PreferredPath(const std::string &selected, const std::string &plain) {
    return !selected.empty() ? selected : plain;
}

// StadiumCar tree names are "<lod><wheel><part>", e.g. "1FLWheel", "2RRHub", "1FLGuard", "1FLArmTop";
// LOD groups "1", "2", "3" sit directly below the root.
enum class PartRole { Body, Wheel, Carrier };

struct NameInfo {
    std::optional<std::uint32_t> lodGroup;  // tree named just "<digits>"
    std::optional<int> wheel;
    PartRole role = PartRole::Body;
    bool isBodyNode = false;
};

NameInfo ParseTreeName(const std::string &name) {
    NameInfo info;
    std::size_t i = 0;
    while (i < name.size() && std::isdigit(static_cast<unsigned char>(name[i]))) ++i;
    if (i > 0 && i == name.size() && i <= 2) {
        info.lodGroup = static_cast<std::uint32_t>(std::stoul(name));
        return info;
    }
    const std::string rest = name.substr(i);
    if (i > 0 && rest == "Body") info.isBodyNode = true;
    if (rest.size() < 3) return info;
    for (int w = 0; w < kWheelCount; ++w) {
        if (rest.compare(0, 2, kWheelCodes[static_cast<std::size_t>(w)]) != 0) continue;
        const std::string part = rest.substr(2);
        if (part == "Wheel") {
            info.wheel = w;
            info.role = PartRole::Wheel;
        } else if (part == "Hub" || part == "Guard") {
            info.wheel = w;
            info.role = PartRole::Carrier;
        }
        break;
    }
    return info;
}

struct Part {
    std::uint32_t mesh = 0u;
    std::uint32_t material = 0u;
    int wheel = FV_WHEEL_NONE;
    bool spins = false;
    Basis toCar;  // part -> car
    Basis local;  // after Finish(): part -> car, or part -> wheel pivot
    std::uint32_t lodLevel = 0u;
    float lodFarDistance = 0.0f;
    bool visible = true;
    bool castsShadows = true;
    Vec3 bodyPivot{};
    bool body = false;  // below the "<lod>Body" tree: the node the game tilts with the feedback springs
    std::string treeName;
};

struct Wheel {
    std::string treeName;
    std::string surfaceName;
    Vec3 restTranslation{};
    Vec3 surfaceTranslation{};
    float rollingRadius = 0.0f;
    float visualRadius = 0.0f;
    bool front = false;
};

struct MaterialSource {
    std::string plainPath;
    std::string name;
};

}  // namespace

struct FvVehicleModel {
    fvx::PhysicsSandboxRenderScene scene;  // only meshes and materials are used
    std::vector<Part> parts;
    std::array<Wheel, kWheelCount> wheels;
    std::vector<std::string> diagnostics;
    std::string treeDump;
    FvVehicleVisualTuning tuning{};
};

namespace {

class VehicleSceneBuilder {
public:
    VehicleSceneBuilder(FvVehicleModel &model, MaterialAssetRepository &materials,
                        const std::unordered_map<std::string, MaterialSource> &treeMaterials)
        : model_(model), materials_(materials), treeMaterials_(treeMaterials) {}

    struct Context {
        const CPlugMaterial *material = nullptr;
        const MaterialSource *materialSource = nullptr;
        bool visible = true;
        std::uint32_t lodLevel = 0u;
        float lodFarDistance = 0.0f;
        int wheel = FV_WHEEL_NONE;
        PartRole role = PartRole::Body;
        bool body = false;
        Vec3 bodyPivot{};
        std::string name;
        std::string wheelTree;
    };

    void Walk(CPlugTree &tree, const GmIso4 &parentIso, Context ctx, int depth) {
        GmIso4 worldIso;
        tree.ComposeCollisionIso(parentIso, worldIso);
        ctx.visible = ctx.visible && tree.IsVisible();
        if (tree.Material() != nullptr) ctx.material = tree.Material();
        const std::string ownName = TreeName(tree);
        if (!ownName.empty()) {
            ctx.name = ownName;
            const auto found = treeMaterials_.find(ownName);
            if (found != treeMaterials_.end()) ctx.materialSource = &found->second;
            const NameInfo info = ParseTreeName(ownName);
            if (info.isBodyNode) {
                ctx.body = true;
                ctx.bodyPivot = FromIso(worldIso).t;
            }
            if (info.lodGroup.has_value() && depth == 1 && *info.lodGroup >= 1u) {
                ctx.lodLevel = *info.lodGroup - 1u;
            }
            if (ctx.wheel == FV_WHEEL_NONE && info.wheel.has_value()) {
                ctx.wheel = *info.wheel;
                ctx.role = info.role;
                ctx.wheelTree = ownName;
            }
        }

        CPlugVisual *visual = tree.Visual();
        Dump(tree, worldIso, ctx, ownName, visual, depth);
        if (visual != nullptr) {
            if (std::optional<std::uint32_t> meshIndex = MeshIndex(*visual, ctx.name)) {
                Part part;
                part.mesh = *meshIndex;
                part.material = MaterialIndex(ctx);
                part.wheel = ctx.role == PartRole::Body ? FV_WHEEL_NONE : ctx.wheel;
                part.spins = ctx.role == PartRole::Wheel;
                part.toCar = FromIso(worldIso);
                part.lodLevel = ctx.lodLevel;
                part.lodFarDistance = ctx.lodFarDistance;
                part.visible = ctx.visible;
                part.castsShadows = tree.IsShadowCaster();
                part.body = ctx.body;
                part.bodyPivot = ctx.bodyPivot;
                part.treeName = ctx.wheelTree.empty() ? ctx.name : ctx.wheelTree + "/" + ctx.name;
                model_.parts.push_back(std::move(part));
            }
        }

        auto *mip = dynamic_cast<CPlugTreeVisualMip *>(&tree);
        for (u32 childIndex = 0u; childIndex < tree.GetChildCount(); ++childIndex) {
            CPlugTree *child = tree.GetChild(childIndex);
            if (child == nullptr) continue;
            Context childCtx = ctx;
            if (mip != nullptr) {
                for (u32 level = 0u; level < mip->LevelCount(); ++level) {
                    if (mip->LevelTree(level) == child) {
                        childCtx.lodLevel = PhysicsSandboxRenderLodLevelForVisualMip(
                                ctx.lodLevel, level, static_cast<std::uint32_t>(mip->LevelCount()));
                        childCtx.lodFarDistance = mip->LevelFarZ(level);
                        break;
                    }
                }
            }
            Walk(*child, worldIso, childCtx, depth + 1);
        }
    }

private:
    void Dump(const CPlugTree &tree, const GmIso4 &worldIso, const Context &ctx, const std::string &ownName,
              CPlugVisual *visual, int depth) {
        std::ostringstream line;
        const Basis b = FromIso(worldIso);
        line << std::string(static_cast<std::size_t>(depth) * 2u, ' ') << (ownName.empty() ? "-" : ownName)
             << (ctx.visible ? "" : " [invisible]");
        if (ctx.wheel != FV_WHEEL_NONE && ctx.role != PartRole::Body) {
            line << " [wheel " << ctx.wheel << (ctx.role == PartRole::Wheel ? " spins" : " steers") << "]";
        }
        line << " t=(" << b.t.x << ", " << b.t.y << ", " << b.t.z << ")";
        if (visual != nullptr) line << " visual(" << visual->GetTotalVertexCount() << " v)";
        if (tree.Surface() != nullptr) line << " surface";
        if (ctx.materialSource != nullptr) line << " mat=" << ctx.materialSource->plainPath;
        line << " lod=" << ctx.lodLevel << "\n";
        model_.treeDump += line.str();
    }

    void FillFromDefinition(const MaterialRenderDefinition &definition, fvx::PhysicsSandboxRenderMaterial &output) {
        output.sourcePath = PreferredPath(definition.MaterialSelectedPath(), definition.MaterialPlainPath());
        output.modelPath = PreferredPath(definition.MaterialModelSelectedPath(), definition.MaterialModelPlainPath());
        output.shaderPath = PreferredPath(definition.ShaderSelectedPath(), definition.ShaderPlainPath());
        output.shaderFlags = definition.ShaderFlags();
        output.water = definition.HasBitmapRenderWater();
        for (const MaterialRenderBitmapDefinition &bitmap : definition.Bitmaps()) {
            output.bitmaps.push_back({bitmap.samplerName, PreferredPath(bitmap.selectedPath, bitmap.plainPath),
                                      bitmap.bitmapClassId, bitmap.renderClassId});
            output.cubeMap = output.cubeMap || bitmap.renderClassId == TMNF_CLASS_CPlugBitmapRenderCubeMap;
            output.renderTarget = output.renderTarget || bitmap.renderClassId == TMNF_CLASS_CPlugBitmapRenderScene3d;
        }
    }

    std::uint32_t MaterialIndex(const Context &ctx) {
        std::string key;
        if (ctx.material != nullptr) {
            key = "fv:" + std::to_string(reinterpret_cast<std::uintptr_t>(ctx.material));
        } else if (ctx.materialSource != nullptr) {
            key = "ref:" + ctx.materialSource->plainPath;
        }
        const auto found = materialIndices_.find(key);
        if (found != materialIndices_.end()) return found->second;

        fvx::PhysicsSandboxRenderMaterial output;
        output.id = model_.scene.materials.size() + 1u;
        if (ctx.material != nullptr) {
            FillFromDefinition(ctx.material->ReplayRenderDefinition(), output);
            output.surfaceMaterialId = static_cast<std::uint8_t>(ctx.material->SurfaceMaterialId());
        } else if (ctx.materialSource != nullptr) {
            std::optional<ResolvedMaterialDefinition> resolved =
                    materials_.ResolveMaterialPath(ctx.materialSource->plainPath);
            if (!resolved && !ctx.materialSource->name.empty()) {
                resolved = materials_.ResolveMaterial(ctx.materialSource->name);
            }
            if (resolved) {
                FillFromDefinition(resolved->material.render, output);
                if (resolved->material.surface.IsDefined()) {
                    output.surfaceMaterialId = static_cast<std::uint8_t>(resolved->material.surface.MaterialId());
                }
            } else {
                model_.diagnostics.push_back("Material not resolvable: " + ctx.materialSource->plainPath);
            }
            if (output.sourcePath.empty()) output.sourcePath = ctx.materialSource->plainPath;
        } else {
            model_.diagnostics.push_back("Part without material: " + ctx.name);
        }
        if (output.bitmaps.empty() && !output.sourcePath.empty()) {
            // FV's DecodeMaterialRenderArchive only returns render data for water materials
            // (ParseMaterialRoot ends in DecodeMaterialModelWaterGraph), so shader and bitmaps stay empty.
            model_.diagnostics.push_back("Material without bitmaps (FV decodes render data only for water): " +
                                         output.sourcePath);
        }
        const auto index = static_cast<std::uint32_t>(model_.scene.materials.size());
        model_.scene.materials.push_back(std::move(output));
        materialIndices_.emplace(key, index);
        return index;
    }

    std::optional<std::uint32_t> MeshIndex(CPlugVisual &visual, const std::string &name) {
        const auto found = meshIndices_.find(&visual);
        if (found != meshIndices_.end()) return found->second;
        const unsigned long vertexCount = visual.GetTotalVertexCount();
        std::vector<GxVertex> source = visual.CanonicalVertices(1, 1, 1);
        if (vertexCount == 0u || source.size() != vertexCount) {
            model_.diagnostics.push_back("Visual without supported vertex stream: " + name);
            return std::nullopt;
        }

        fvx::PhysicsSandboxRenderMesh mesh;
        mesh.id = model_.scene.meshes.size() + 1u;
        mesh.vertices.resize(vertexCount);
        GxTexCoordSet uv0;
        GxTexCoordSet uv1;
        mesh.hasUv0 = visual.VStreamOrClassic_GetTexCoordSet(uv0, 0u, nullptr) != 0 && uv0.Count() == vertexCount;
        mesh.hasUv1 = visual.VStreamOrClassic_GetTexCoordSet(uv1, 1u, nullptr) != 0 && uv1.Count() == vertexCount;
        const auto *visual3d = dynamic_cast<const CPlugVisual3D *>(&visual);
        mesh.hasTangents = visual3d != nullptr && visual3d->TangentCount() == vertexCount;
        mesh.hasNormals = visual.HasVertexNormal();
        mesh.hasVertexColors = visual.HasVertexColor();
        for (u32 index = 0u; index < vertexCount; ++index) {
            const GxVertex &input = source[index];
            auto &output = mesh.vertices[index];
            output.position = {input.position.x, input.position.y, input.position.z};
            output.normal = {input.normal.x, input.normal.y, input.normal.z};
            output.color = {input.color[0], input.color[1], input.color[2], input.color[3]};
            if (mesh.hasTangents) {
                const GmVec3 &tangent = visual3d->tangents[index];
                output.tangent = {tangent.x, tangent.y, tangent.z, 1.0f};
            }
            if (mesh.hasUv0) {
                const GxTexCoord4 uv = uv0.Coordinate4At(index);
                output.uv0 = {uv.u, uv.v};
            }
            if (mesh.hasUv1) {
                const GxTexCoord4 uv = uv1.Coordinate4At(index);
                output.uv1 = {uv.u, uv.v};
            }
        }

        unsigned long indexCount = 0u;
        unsigned short *indices = nullptr;
        visual.GetVertexIndexation(indexCount, indices);
        if (indexCount == 0u) {
            mesh.indices.reserve(vertexCount);
            for (u32 index = 0u; index < vertexCount; ++index) mesh.indices.push_back(index);
        } else if (indices == nullptr) {
            model_.diagnostics.push_back("Index stream without storage: " + name);
            return std::nullopt;
        } else {
            mesh.indices.reserve(indexCount);
            for (u32 index = 0u; index < indexCount; ++index) mesh.indices.push_back(indices[index]);
        }
        bool topologyValid = mesh.indices.size() % 3u == 0u;
        for (std::uint32_t index : mesh.indices) topologyValid = topologyValid && index < vertexCount;
        if (!topologyValid) {
            model_.diagnostics.push_back("Index stream is not a triangle list: " + name);
            return std::nullopt;
        }
        if (!mesh.hasUv0) model_.diagnostics.push_back("Visual without UV0: " + name);

        const GmBoxAligned &box = visual.BoundingBox();
        mesh.boundsMin = {box.center.x - std::fabs(box.halfExtents.x), box.center.y - std::fabs(box.halfExtents.y),
                          box.center.z - std::fabs(box.halfExtents.z)};
        mesh.boundsMax = {box.center.x + std::fabs(box.halfExtents.x), box.center.y + std::fabs(box.halfExtents.y),
                          box.center.z + std::fabs(box.halfExtents.z)};
        mesh.subsets.push_back({0u, static_cast<std::uint32_t>(mesh.indices.size()), 0u});
        const auto result = static_cast<std::uint32_t>(model_.scene.meshes.size());
        model_.scene.meshes.push_back(std::move(mesh));
        meshIndices_.emplace(&visual, result);
        return result;
    }

    FvVehicleModel &model_;
    MaterialAssetRepository &materials_;
    const std::unordered_map<std::string, MaterialSource> &treeMaterials_;
    std::unordered_map<const CPlugVisual *, std::uint32_t> meshIndices_;
    std::unordered_map<std::string, std::uint32_t> materialIndices_;
};

int32_t PackError(const std::string &what, const fv::ValidationError &error) {
    return Fail(FV_ERR_ASSET_SOURCE, what + ": " + fv_shim::DescribeValidationError(error));
}

// Copy of ParseReferenceTable() from src/format/pack/installed_vehicle_asset_graph.cpp (MIT).
bool ParseReferenceTable(CPlugFilePack &pack, const InstalledVehicleAssetReference &asset,
                         GbxBodyReferenceTable *references) {
    if (references == nullptr || !asset.IsValid()) return false;
    const CPlugFileFidContainer_SFileDesc *file = pack.FindFileDescByPath(asset.selectedPath.c_str());
    if (file == nullptr || file->classId != asset.classId) return false;
    ByteBuffer extracted;
    u32 classId = 0u;
    if (pack.ExtractPath(asset.selectedPath.c_str(), &extracted) && extracted.Size() <= UINT32_MAX &&
        GbxBodyOffsetReader::TryParseWithReferences(extracted.Data(), static_cast<u32>(extracted.Size()), &classId,
                                                    references)) {
        return classId == asset.classId;
    }
    if (!file->IsEncryptedPayload()) return false;
    StaticSolidArchivePayload payload;
    if (!payload.BuildEncryptedPackFilePayload(
                {*file, pack.dataStart, 0u, 0u, asset.logicalPath.c_str(), asset.selectedPath.c_str()})) {
        return false;
    }
    const std::size_t payloadOffset = payload.PackPayloadOffset();
    if (payloadOffset > pack.bytes.Size() || payload.RawByteCount() > pack.bytes.Size() - payloadOffset) return false;
    CGameCtnReplayStaticSolidDecodedPayload header;
    if (!CGameCtnReplayStaticSolidArchivePayloadReader::DecodeReferenceTablePrefixWithStreamFeedback(
                pack.key, payload,
                StaticSolidArchiveRawBytes::FromBytes(pack.bytes.Data() + payloadOffset, payload.RawByteCount()),
                &header) ||
        !GbxBodyOffsetReader::TryParseWithReferences(header.Bytes(), header.ByteCount(), &classId, references)) {
        return false;
    }
    return classId == asset.classId;
}

// Tree name -> external material reference, via the solid's tree source links and reference table.
std::unordered_map<std::string, MaterialSource> TreeMaterialSources(CPlugFilePack &pack,
                                                                    const InstalledVehicleAssetReference &solidAsset,
                                                                    const CGameCtnReplayStaticSolidArchiveGraph &graph,
                                                                    StaticSolidArchiveId payload,
                                                                    std::vector<std::string> &diagnostics) {
    std::unordered_map<std::string, MaterialSource> result;
    GbxBodyReferenceTable references;
    if (!ParseReferenceTable(pack, solidAsset, &references)) {
        diagnostics.push_back("Reference table of the vehicle solid not readable (no materials)");
        return result;
    }
    std::unordered_map<u32, MaterialSource> byNode;
    for (const GbxBodyExternalReference &reference : references.externalReferences) {
        MaterialSource source;
        source.name = reference.name;
        if (references.ResolvePlainPathForReference(solidAsset.logicalPath, reference, &source.plainPath)) {
            byNode.emplace(reference.nodeIndex, std::move(source));
        }
    }
    std::unordered_map<u32, std::string> treeNames;
    graph.ForEachNamedTree(payload, [&](const CGameCtnReplayStaticSolidArchiveNamedTree &tree) {
        if (tree.Name() != nullptr) treeNames.emplace(tree.Tree().ArchiveIndex(), tree.Name());
        return true;
    });
    graph.TreeGraph().ForEachTreeSourceLink([&](const CGameCtnReplayStaticSolidArchiveTreeSourceLink &link) {
        if (!link.HasMaterialOrShader() || !link.Tree().MatchesIndex(payload.Index())) return true;
        const auto name = treeNames.find(link.Tree().ArchiveIndex());
        if (name == treeNames.end()) return true;
        const CGameCtnReplayStaticSolidArchiveNodeIdentity node =
                link.HasMaterialNode() ? link.Material() : link.Shader();
        const auto source = byNode.find(node.ArchiveIndex());
        if (source != byNode.end()) result.emplace(name->second, source->second);
        return true;
    });
    return result;
}

void FillTuning(const ReplayVehicleTuningDefinition &tuning, FvVehicleVisualTuning *out) {
    std::memset(out, 0, sizeof(*out));
    out->default_max_steer_deg = 30.0f;  // WheelVisualDefaultMaxSteerDegrees (scene_vehicle_car_internal.h)
    out->wheel_speed_base = tuning.visual.wheelSpeedBase;
    out->wheel_speed_scale = tuning.visual.wheelSpeedScale;
    if (tuning.curves.wheelVisualSteerAngleFromSpeed.has_value()) {
        const ReplayTuningCurveDefinition &curve = *tuning.curves.wheelVisualSteerAngleFromSpeed;
        const std::size_t n = std::min<std::size_t>(curve.keys.size(), 16u);
        out->steer_curve_key_count = static_cast<std::uint32_t>(n);
        out->steer_curve_linear = curve.interpolation == ReplayTuningCurveInterpolation::Linear ? 1u : 0u;
        for (std::size_t i = 0; i < n; ++i) {
            out->steer_curve_x[i] = curve.keys[i].position;
            out->steer_curve_y[i] = curve.keys[i].value;
        }
    }
}

// Wheel pivot = bounding-box centre of the spinning parts of the finest LOD (the wheel tree origin is the
// inner face, not the centre).
void Finish(FvVehicleModel &model) {
    for (int w = 0; w < kWheelCount; ++w) {
        Wheel &wheel = model.wheels[static_cast<std::size_t>(w)];
        wheel.front = w == 0 || w == 1;
        std::uint32_t bestLod = std::numeric_limits<std::uint32_t>::max();
        for (const Part &part : model.parts) {
            if (part.wheel == w && part.spins) bestLod = std::min(bestLod, part.lodLevel);
        }
        Vec3 lo{std::numeric_limits<float>::max(), std::numeric_limits<float>::max(),
                std::numeric_limits<float>::max()};
        Vec3 hi{-lo.x, -lo.y, -lo.z};
        bool any = false;
        for (const Part &part : model.parts) {
            if (part.wheel != w || !part.spins || part.lodLevel != bestLod) continue;
            if (wheel.treeName.empty()) wheel.treeName = part.treeName.substr(0, part.treeName.find('/'));
            for (const auto &v : model.scene.meshes[part.mesh].vertices) {
                const Vec3 p = Apply(part.toCar, {v.position.x, v.position.y, v.position.z});
                lo = {std::min(lo.x, p.x), std::min(lo.y, p.y), std::min(lo.z, p.z)};
                hi = {std::max(hi.x, p.x), std::max(hi.y, p.y), std::max(hi.z, p.z)};
                any = true;
            }
        }
        if (any) {
            wheel.restTranslation = {(lo.x + hi.x) * 0.5f, (lo.y + hi.y) * 0.5f, (lo.z + hi.z) * 0.5f};
            wheel.visualRadius = (hi.y - lo.y) * 0.5f;
        } else {
            wheel.restTranslation = wheel.surfaceTranslation;
            wheel.visualRadius = wheel.rollingRadius;
            model.diagnostics.push_back(std::string("no visible wheel ") + kWheelCodes[static_cast<std::size_t>(w)] +
                                        " found, pivot = collision surface");
        }
    }
    for (Part &part : model.parts) {
        part.local = part.toCar;
        if (part.wheel != FV_WHEEL_NONE) {
            const Vec3 &c = model.wheels[static_cast<std::size_t>(part.wheel)].restTranslation;
            part.local.t = {part.toCar.t.x - c.x, part.toCar.t.y - c.y, part.toCar.t.z - c.z};
        }
    }
}

int32_t LoadVehicleModel(const char *packsDir, const char *packName, FvVehicleModel &model) {
    fv_shim::SampleScope sample("LoadVehicleModel");
    using Clock = std::chrono::steady_clock;
    Clock::time_point mark = Clock::now();
    std::string timing = "Timings (ms):";
    const auto lap = [&](const char *what) {
        const Clock::time_point now = Clock::now();
        timing += std::string(" ") + what + " " +
                  std::to_string(std::chrono::duration_cast<std::chrono::milliseconds>(now - mark).count());
        mark = now;
    };
    tmnf::platform::InstallNativeSystemFileOperations();
    fv::Result<fv::native_detail::InstalledPackRoot> resolved = fv::native_detail::ResolveInstalledPackRoot(packsDir);
    if (!resolved) return PackError("packs folder", resolved.Error());
    const fv::native_detail::InstalledPackRoot packRoot = std::move(resolved).Value();
    auto packlist = fv_shim::ReadPackCached(packRoot, "packlist.dat");
    if (!packlist) return PackError("packlist.dat", packlist.Error());
    const std::string pakId = std::string(packName) + ".pak";
    auto pak = fv_shim::ReadPackCached(packRoot, pakId);
    if (!pak) return PackError(pakId, pak.Error());
    const fv::AssetBytes &packlistBytes = *packlist.Value();
    const fv::AssetBytes &pakBytes = *pak.Value();

    InstalledPackKeyCatalog keys;
    CPlugFilePack pack;
    if (!keys.LoadFromMemory(packlistBytes.data(), packlistBytes.size(), "") ||
        !pack.OpenFromMemory(pakBytes.data(), pakBytes.size(), keys, packName)) {
        return Fail(FV_ERR_ASSET_SOURCE, pakId + " could not be authenticated/opened");
    }
    std::optional<InstalledVehicleAssetGraph> assets = InstalledVehicleAssetGraph::ResolveFromPack(pack);
    if (!assets.has_value() || !assets->IsComplete()) {
        return Fail(FV_ERR_ASSET_SOURCE, "Vehicle asset graph in " + pakId + " not resolvable");
    }
    lap("Pack");
    model.treeDump = "Solid: " + assets->solid.logicalPath + " (" + assets->solid.selectedPath + ")\n";

    if (std::optional<DefaultVehiclePackData> vehicle = DefaultVehiclePackArchive::LoadFromPack(pack, *assets)) {
        FillTuning(vehicle->tuning, &model.tuning);
    } else {
        FillTuning(MakeDefaultVehicleTuningDefinition(), &model.tuning);
        model.diagnostics.push_back("Tuning not loadable, default values for the wheel display");
    }

    lap("Tuning");
    // The solid as the only scene object of an empty map (see file header).
    InstalledPackAssetRepository repository;
    if (!repository.Configure(reinterpret_cast<const std::byte *>(pakBytes.data()), pakBytes.size(), keys, packName)) {
        return Fail(FV_ERR_ASSET_SOURCE, "Asset repository for " + pakId + " not configurable");
    }
    lap("Repository");
    CGameCtnReplayArchiveStaticModelCollection archiveModels;
    {
        StaticSceneArchiveModelRecord record;
        const float identityIso[12] = {1.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f, 0.0f};
        if (!record.ConfigureFromSceneObject(identityIso, UINT32_MAX, "Vehicle", assets->solid.selectedPath.c_str(),
                                             nullptr) ||
            !archiveModels.AppendDecodedSceneObject(record)) {
            return Fail(FV_ERR_ASSET_SOURCE, "scene object for the vehicle solid cannot be created");
        }
    }
    CGameCtnReplayMapInput mapInput;
    ReplaySceneBlockPlacements placements;
    StaticSolidArchiveLoadSession archive;
    const StaticSolidArchiveLoadSession::ReplayArchiveResult loaded = archive.LoadReplayArchives(
            {repository, mapInput, placements, archiveModels, ReplayStaticArchiveRole::Map});
    if (!loaded.loaded) return Fail(FV_ERR_ASSET_SOURCE, "vehicle solid not decodable");
    if (loaded.selectedMissing != 0u) {
        model.diagnostics.push_back(std::to_string(loaded.selectedMissing) +
                                    " required dependencies of the solid are missing");
    }
    lap("decode");
    StaticSceneModelCollection sceneModels;
    if (!BuildStaticSceneFromArchive(archive, archiveModels, placements, sceneModels) ||
        sceneModels.Models().empty()) {
        return Fail(FV_ERR_ASSET_SOURCE, "vehicle solid cannot be assembled");
    }
    lap("assemble");
    const StaticSolidArchiveId solidPayload = archive.SelectPayloadForDescriptor(assets->solid.selectedPath.c_str());
    CPlugSolid *solid = sceneModels.Models().front().Prototype().SourceSolid();
    CPlugTree *root = solid != nullptr ? solid->CollisionTree() : nullptr;
    if (root == nullptr) return Fail(FV_ERR_ASSET_SOURCE, "vehicle solid without root tree");

    // Wheel collision rest poses as in AddTreeDefinition() (default_vehicle_solid_archive.cpp).
    archive.ArchiveGraph().ForEachNamedTree(
            solidPayload, [&](const CGameCtnReplayStaticSolidArchiveNamedTree &namedTree) {
                if (namedTree.Name() == nullptr) return true;
                for (int w = 0; w < kWheelCount; ++w) {
                    if (std::strcmp(namedTree.Name(), kWheelSurfaceNames[static_cast<std::size_t>(w)]) != 0) continue;
                    Wheel &wheel = model.wheels[static_cast<std::size_t>(w)];
                    wheel.surfaceName = namedTree.Name();
                    if (namedTree.HasSurfaceGeometry() && namedTree.SurfaceGeom() != nullptr) {
                        wheel.rollingRadius = namedTree.SurfaceGeom()->BoundingBox().halfExtents.y;
                    }
                    if (CPlugTree *t = root->GetPlugFromId(CMwId::CreateFromLocalName(namedTree.Name()))) {
                        GmIso4 pose;
                        t->GetThisToRootTransfo(pose, 1, nullptr);
                        wheel.surfaceTranslation = {pose.translation.x, pose.translation.y, pose.translation.z};
                    }
                }
                return true;
            });

    const std::unordered_map<std::string, MaterialSource> treeMaterials =
            TreeMaterialSources(pack, assets->solid, archive.ArchiveGraph(), solidPayload, model.diagnostics);
    model.treeDump += "Material references on trees: " + std::to_string(treeMaterials.size()) + "\n";

    GmIso4 identity;
    identity.SetIdentity();
    VehicleSceneBuilder builder(model, repository, treeMaterials);
    builder.Walk(*root, identity, VehicleSceneBuilder::Context{}, 0);
    if (model.parts.empty()) {
        return Fail(FV_ERR_ASSET_SOURCE, "vehicle solid contains no visible meshes. Tree:\n" + model.treeDump);
    }
    Finish(model);
    lap("meshes+materials");
    model.treeDump += timing + "\n";
    fv_shim::ProfileLog(timing.c_str(), 0.0);
    return FV_OK;
}

void FillBasis(const Basis &b, float bx[3], float by[3], float bz[3], float t[3]) {
    Copy3(bx, b.bx);
    Copy3(by, b.by);
    Copy3(bz, b.bz);
    Copy3(t, b.t);
}

}  // namespace

namespace {

// The car model only depends on the installed pack, so it is loaded once per process (possibly ahead of time
// on a worker thread, see PrefetchVehicleAssets); every track of the environment gets a copy.
struct VehicleLoad {
    int32_t rc = FV_OK;
    std::string error;
    std::shared_ptr<const FvVehicleModel> model;
};

std::mutex g_vehicleMutex;
std::map<std::string, std::shared_future<VehicleLoad>> g_vehicleLoads;

std::shared_future<VehicleLoad> VehicleFuture(const std::string &packsDir, const std::string &packName,
                                              std::launch policy) {
    const std::string key = packsDir + "|" + packName;
    std::lock_guard<std::mutex> lock(g_vehicleMutex);
    const auto hit = g_vehicleLoads.find(key);
    if (hit != g_vehicleLoads.end()) return hit->second;
    std::shared_future<VehicleLoad> future =
            std::async(policy, [packsDir, packName] {
                VehicleLoad out;
                auto model = std::make_unique<FvVehicleModel>();
                try {
                    out.rc = LoadVehicleModel(packsDir.c_str(), packName.c_str(), *model);
                } catch (const std::exception &ex) {
                    out.rc = FV_ERR_UNEXPECTED;
                    Fail(out.rc, std::string("exception: ") + ex.what());
                }
                if (out.rc == FV_OK) {
                    out.model = std::move(model);
                } else {
                    out.error = fv_shim::LastErrorText();
                }
                return out;
            }).share();
    g_vehicleLoads.emplace(key, future);
    return future;
}

}  // namespace

namespace fv_shim {

void PrefetchVehicleAssets(const std::string &packsDir, const std::string &packName) {
    if (!PrefetchEnabled()) return;
    VehicleFuture(packsDir, packName, std::launch::async);
    PrefetchCameraEnvironment(packsDir, packName);
}

}  // namespace fv_shim

extern "C" {

FV_API int32_t fv_vehicle_model_load(const char *packs_dir_utf8, uint8_t vehicle_model, FvVehicleModel **out_model) {
    FV_GUARD_BEGIN
    if (packs_dir_utf8 == nullptr || out_model == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    *out_model = nullptr;
    const char *packName = fv_shim::VehiclePackName(vehicle_model);
    if (packName == nullptr) {
        return Fail(FV_ERR_INVALID_ARGUMENT, "unknown vehicle model " + std::to_string(vehicle_model));
    }
    const std::shared_future<VehicleLoad> future = VehicleFuture(packs_dir_utf8, packName, std::launch::deferred);
    fv_shim::ProfileTimer timer;
    const VehicleLoad &load = future.get();
    timer.Lap("vehicle model: wait/load");
    if (load.rc != FV_OK) {
        {
            std::lock_guard<std::mutex> lock(g_vehicleMutex);
            g_vehicleLoads.erase(std::string(packs_dir_utf8) + "|" + packName);
        }
        return Fail(load.rc, load.error);
    }
    *out_model = new FvVehicleModel(*load.model);
    return FV_OK;
    FV_GUARD_END
}

FV_API void fv_vehicle_model_free(FvVehicleModel *model) { delete model; }

FV_API int32_t fv_vehicle_model_counts(const FvVehicleModel *model, FvVehicleModelCounts *out) {
    if (model == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    out->meshes = model->scene.meshes.size();
    out->materials = model->scene.materials.size();
    out->parts = model->parts.size();
    out->wheels = kWheelCount;
    out->diagnostics = model->diagnostics.size();
    return FV_OK;
}

FV_API int32_t fv_vehicle_model_mesh(const FvVehicleModel *model, size_t index, FvRenderMeshView *out) {
    if (model == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    const auto &meshes = model->scene.meshes;
    if (index >= meshes.size()) return Fail(FV_ERR_OUT_OF_RANGE, "mesh index out of range");
    const auto &m = meshes[index];
    std::memset(out, 0, sizeof(*out));
    out->id = m.id;
    out->vertices = reinterpret_cast<const FvRenderVertex *>(m.vertices.data());
    out->vertex_count = m.vertices.size();
    out->indices = m.indices.data();
    out->index_count = m.indices.size();
    out->subsets = reinterpret_cast<const FvRenderSubset *>(m.subsets.data());
    out->subset_count = m.subsets.size();
    out->bounds_min[0] = m.boundsMin.x;
    out->bounds_min[1] = m.boundsMin.y;
    out->bounds_min[2] = m.boundsMin.z;
    out->bounds_max[0] = m.boundsMax.x;
    out->bounds_max[1] = m.boundsMax.y;
    out->bounds_max[2] = m.boundsMax.z;
    out->has_normals = m.hasNormals ? 1u : 0u;
    out->has_tangents = m.hasTangents ? 1u : 0u;
    out->has_vertex_colors = m.hasVertexColors ? 1u : 0u;
    out->has_uv0 = m.hasUv0 ? 1u : 0u;
    out->has_uv1 = m.hasUv1 ? 1u : 0u;
    return FV_OK;
}

FV_API int32_t fv_vehicle_model_material(const FvVehicleModel *model, size_t index, FvRenderMaterialView *out) {
    if (model == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    const auto &materials = model->scene.materials;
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

FV_API int32_t fv_vehicle_model_material_bitmap(const FvVehicleModel *model, size_t material, size_t bitmap,
                                                FvMaterialBitmapView *out) {
    if (model == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    const auto &materials = model->scene.materials;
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

FV_API int32_t fv_vehicle_model_part(const FvVehicleModel *model, size_t index, FvVehiclePartView *out) {
    if (model == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    if (index >= model->parts.size()) return Fail(FV_ERR_OUT_OF_RANGE, "part index out of range");
    const Part &p = model->parts[index];
    std::memset(out, 0, sizeof(*out));
    out->mesh_index = p.mesh;
    out->material_index = p.material;
    out->wheel = p.wheel;
    FillBasis(p.local, out->basis_x, out->basis_y, out->basis_z, out->translation);
    out->lod_level = p.lodLevel;
    out->lod_far_distance = p.lodFarDistance;
    out->visible = p.visible ? 1u : 0u;
    out->casts_shadows = p.castsShadows ? 1u : 0u;
    out->spins = p.spins ? 1u : 0u;
    out->body = p.body ? 1u : 0u;
    out->body_pivot[0] = p.bodyPivot.x;
    out->body_pivot[1] = p.bodyPivot.y;
    out->body_pivot[2] = p.bodyPivot.z;
    out->tree_name = p.treeName.c_str();
    return FV_OK;
}

FV_API int32_t fv_vehicle_model_wheel(const FvVehicleModel *model, size_t index, FvVehicleWheelView *out) {
    if (model == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    if (index >= model->wheels.size()) return Fail(FV_ERR_OUT_OF_RANGE, "wheel index out of range");
    const Wheel &w = model->wheels[index];
    std::memset(out, 0, sizeof(*out));
    Copy3(out->rest_translation, w.restTranslation);
    Copy3(out->surface_translation, w.surfaceTranslation);
    out->rolling_radius = w.rollingRadius;
    out->visual_radius = w.visualRadius;
    out->front = w.front ? 1u : 0u;
    out->tree_name = w.treeName.c_str();
    out->surface_name = w.surfaceName.c_str();
    return FV_OK;
}

FV_API int32_t fv_vehicle_model_visual_tuning(const FvVehicleModel *model, FvVehicleVisualTuning *out) {
    if (model == nullptr || out == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    *out = model->tuning;
    return FV_OK;
}

FV_API int32_t fv_vehicle_model_diagnostic(const FvVehicleModel *model, size_t index, const char **out_message) {
    if (model == nullptr || out_message == nullptr) return Fail(FV_ERR_INVALID_ARGUMENT, "NULL-Argument");
    if (index >= model->diagnostics.size()) return Fail(FV_ERR_OUT_OF_RANGE, "diagnostic index out of range");
    *out_message = model->diagnostics[index].c_str();
    return FV_OK;
}

FV_API const char *fv_vehicle_model_tree_dump(const FvVehicleModel *model) {
    return model != nullptr ? model->treeDump.c_str() : "";
}

}  // extern "C"
