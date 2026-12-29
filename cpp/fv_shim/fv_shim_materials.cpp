// Render materials for the map scene. FV's static render scene has two gaps:
//  1. Materials reach a tree only through collision surfaces, so most visuals get none; the ones FV
//     attaches are lost again on visual-less parent trees when the solid is cloned per placement.
//  2. FV's material decoder keeps render data only for water, so every source path is empty.
// The shim rebuilds the static scene once more with the same FV functions the sandbox uses (scene
// definition, challenge, archive load, asset linker) and derives a material path per visual from the
// solid archive graph: tree source links name the material node, the payload's GBX reference table
// gives the node's file name, which is then looked up in the opened packs (see Locate), and a tree
// without a link inherits from its parent in the source tree. A visual shared by trees with different
// materials is resolved through the unique tree names the clones get.
// Instances are matched to FV's render scene by walk order and checked per instance against FV's
// vertex and index counts; on any mismatch FV's materials stay untouched.
// A third gap, models FV keeps for the physics only (see WalkDedicatedModel), is filled with extra meshes
// and instances appended after FV's.
// Copied from ForeverValidator (MIT licence, (c) the ForeverValidator authors): AddArchiveSceneModels
// (src/format/static_solid/static_scene_asset_linker.cpp), the tree walk and mesh checks of
// StaticRenderSceneBuilder (src/simulation/runtime/replay_simulation_session.cpp), the preload steps of
// CGameCtnReplayChallengeMapPreload (src/validation/planning/replay_challenge_map_preload.cpp) and
// InstalledPackAssetRepository::BuildStaticSceneWithDecorationAssets with StaticSceneArchiveLoad
// (src/format/static_solid/static_scene_archive_loader.cpp).

#include "fv_shim.h"
#include "fv_shim_internal.h"

#include <forevervalidator/experimental/physics_sandbox.h>
#include <forevervalidator/native.h>

#include <algorithm>
#include <cctype>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <optional>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#include "engine/game/block_race_role.h"
#include "engine/game/material_definition.h"
#include "engine/game/material_render_definition.h"
#include "engine/physics/geometry/gm_surface.h"
#include "engine/physics/geometry/plug_surface.h"
#include "engine/rendering/plug_material.h"
#include "engine/rendering/plug_tree.h"
#include "engine/rendering/plug_visual.h"
#include "engine/game/game_ctn_block.h"
#include "engine/scene/plug_solid.h"
#include "engine/scene/scene_mobil.h"
#include "engine/scene/replay_scene_placements.h"
#include "engine/scene/replay_static_scene_corpuses.h"
#include "engine/scene/static_scene_model.h"
#include "format/archive/archive_class_ids.h"
#include "format/archive/tmnf_archive_ids.h"
#include "format/archive/tmnf_gbx_body_reader.h"
#include "format/pack/block_info_catalog/installed_pack_asset_repository.h"
#include "format/pack/block_info_catalog/installed_pack_asset_repository_internal.h"
#include "format/pack/installed/byte_buffer.h"
#include "format/pack/installed/installed_pack_key_catalog.h"
#include "format/pack/installed/plug_file_pack.h"
#include "format/replay/replay_file.h"
#include "format/materials/skin_material_remap_catalog.h"
#include "format/static_solid/static_scene_archive_loader.h"
#include "format/static_solid/static_scene_archive_models.h"
#include "format/static_solid/static_solid_archive_assembler.h"
#include "format/static_solid/static_solid_geometry_decoder.h"
#include "format/static_solid/static_solid_archive_reference.h"
#include "platform/native/installed_pack_asset_source_internal.h"
#include "platform/native/native_system_file_operations.h"
#include "simulation/replay/replay_challenge_construction.h"
#include "simulation/replay/replay_challenge_factory.h"
#include "simulation/replay/replay_scene_definition.h"
#include "simulation/replay/replay_scene_definition_factory.h"
#include "simulation/runtime/replay_simulation_session.h"
#include "validation/planning/replay_asset_route.h"

// Defined with external linkage in src/format/static_solid/static_scene_asset_linker.cpp but not
// declared in a header.
bool LinkStaticSceneAssets(StaticSolidArchiveLoadSession &payloads, StaticSolidArchiveAssembler &archive,
                           CGameCtnReplayArchiveStaticModelCollection &archiveModels,
                           const ReplaySceneBlockPlacements &placements,
                           const StaticSolidArchiveReferenceCatalog &references);

namespace fv = forevervalidator;
namespace fvx = forevervalidator::experimental;

namespace {

using Clock = std::chrono::steady_clock;
using NodeIdentity = CGameCtnReplayStaticSolidArchiveNodeIdentity;

constexpr std::uint32_t kMissingMaterial = static_cast<std::uint32_t>(fvx::PhysicsSandboxRenderDiagnosticCode::MissingMaterial);
constexpr std::uint32_t kCollisionOnlySkipped =
        static_cast<std::uint32_t>(fvx::PhysicsSandboxRenderDiagnosticCode::CollisionOnlyObjectSkipped);

// Tree names as the game makes them unique for a solid cloned from this root: preorder, the
// n-th repeat of a name becomes "<name>_<n>" (number right-aligned to two characters).
void UniqueTreeNames(const CPlugTree &root, std::unordered_map<const CPlugTree *, std::string> &out) {
    std::unordered_map<std::string, u32> repeats;
    std::vector<const CPlugTree *> pending{&root};
    while (!pending.empty()) {
        const CPlugTree *tree = pending.back();
        pending.pop_back();
        const char *raw = tree->PlugId().GetString();
        std::string name = raw != nullptr ? raw : "";
        if (!name.empty()) {
            const auto [it, first] = repeats.try_emplace(name, 0u);
            if (!first) {
                const std::string digits = std::to_string(++it->second);
                name += "_" + std::string(digits.size() < 2u ? 2u - digits.size() : 0u, ' ') + digits;
            }
        }
        out.emplace(tree, std::move(name));
        for (u32 i = tree->GetChildCount(); i != 0u; --i) {
            if (const CPlugTree *child = const_cast<CPlugTree *>(tree)->GetChild(i - 1u)) pending.push_back(child);
        }
    }
}

std::uint64_t NodeKey(NodeIdentity node) {
    return (static_cast<std::uint64_t>(node.ArchiveId()) << 32u) | node.ArchiveIndex();
}

struct MaterialSource {
    std::string path;  // plain pack path of the .Material.Gbx (or .Shader.Gbx)
    MaterialAssetRepository *repository = nullptr;
};

struct Stats {
    std::size_t treeLinks = 0u;
    std::size_t linkPaths = 0u;
    std::size_t linkNoPath = 0u;
    std::size_t shaderOnly = 0u;
    std::size_t visualTrees = 0u;
    std::size_t visualPaths = 0u;
    std::size_t visualConflicts = 0u;
    std::size_t ambiguousInstances = 0u;
    std::size_t payloads = 0u;
    std::size_t payloadNoReferences = 0u;
    std::size_t referencesLocated = 0u;
    std::size_t referencesNotInPack = 0u;
    std::size_t solidPayloads = 0u;
    std::size_t solidTileUnknown = 0u;
    std::size_t visualSolidConflicts = 0u;
    std::size_t corporaWithoutSolid = 0u;
    std::size_t spritesSkipped = 0u;
};

// The placed solid's file; TM reads PreLightGenTileCountU from its chunk 0x09005012.
struct SolidSource {
    std::string path;
    std::optional<std::uint8_t> tileCountU;
};

struct Pack {
    std::string name;
    std::shared_ptr<const fv::AssetBytes> bytes;
    std::unique_ptr<InstalledPackAssetRepository> repository;
    const CPlugFilePack *plugPack = nullptr;
};

class OverlayBuilder {
public:
    explicit OverlayBuilder(fv_shim::MaterialOverlay &out) : out_(out) {}

    // Phase 1 needs only the packs and the track, so it can run while FV loads the same track.
    bool Prepare(const std::string &packsDir, const std::vector<std::uint8_t> &scenario, bool canonical);
    // Phase 2 matches the walk against FV's render scene.
    bool Finish(const fvx::PhysicsSandboxRenderScene &fvScene);

    std::string StatsText() const;

    std::string error;
    std::string timing = "Timings (ms):";

private:
    struct PayloadReferences {
        bool parsed = false;
        std::unordered_map<std::uint32_t, MaterialSource> sources;  // archive node index -> material file
    };

    struct WalkInstance {
        const CPlugVisual *visual = nullptr;
        const CPlugMaterial *material = nullptr;
        bool ownMaterial = false;
        const char *treeName = nullptr;
        std::size_t vertices = 0u;
        std::size_t indices = 0u;
        std::uint32_t lod = 0u;  // archive visual-mip level (0 = nearest), see AppendTree
        float lodFar = 0.0f;
        bool terrainRemap = false;  // block on a terrain modifier: render materials follow the remap rules
        const std::string *terrainModifier = nullptr;  // the block's column modifier id (e.g. Fabric, Dirt)
    };

    struct MeshCounts {
        bool valid = false;
        std::size_t vertices = 0u;
        std::size_t indices = 0u;
    };

    void Lap(const char *what);
    bool OpenPack(const fv::native_detail::InstalledPackRoot &root, std::string_view name);
    bool BuildLoad(StaticSceneArchiveLoad &load, InstalledPackAssetRepository &repository,
                   const CGameCtnReplayMapInput &mapInput, const ReplaySceneBlockPlacements &placements,
                   ReplayStaticArchiveRole role, CatalogArchiveStaticModelUsage usage);
    void CollectVisualMaterials(StaticSolidArchiveLoadSession &session, StaticSolidArchiveAssembler &assembler);
    const MaterialSource *NodeSource(StaticSolidArchiveLoadSession &session,
                                     std::vector<PayloadReferences> &references, NodeIdentity node);
    std::optional<MaterialSource> Locate(const CPlugFilePack *sessionPack, const GbxBodyReferenceTable &table,
                                         const GbxBodyExternalReference &reference, const char *logical);
    void CollectSolidSources(StaticSolidArchiveLoadSession &session, StaticSolidArchiveAssembler &assembler);
    const SolidSource *TreeSolidSource(CPlugTree *tree) const;
    const SolidSource *ModelSolidSource(const StaticSceneModel &model);
    void AddCorpus(const StaticSceneModel &model, const CPlugTree &tree, const SolidSource *source);
    void WalkModel(const StaticSceneModel &model);
    void CollectLinkedSolids(const ReplaySceneBlockPlacements &placements,
                             const StaticSolidArchiveReferenceCatalog *references);
    void CollectTrigger(const StaticSceneModel &model);
    void WalkDedicatedModel(const StaticSceneModel &model);
    void AppendDedicatedTree(const StaticSceneModel &model, CPlugTree &tree, const GmIso4 &parentIso,
                             const CPlugMaterial *inheritedMaterial, bool inheritedVisibility, std::uint32_t lodLevel,
                             float lodFarDistance);
    std::uint32_t ExtraMesh(CPlugVisual &visual);
    std::uint32_t InstanceMesh(std::size_t instance) const;
    void CollectUvSets();
    void CollectSprites(const StaticSceneModel &model, CPlugTree &tree, const GmIso4 &parentIso,
                        const CPlugMaterial *inheritedMaterial, bool inheritedVisibility, std::uint32_t lod,
                        float lodFar);
    void AppendTree(CPlugTree &tree, const CPlugMaterial *inheritedMaterial, std::uint32_t lod = 0u,
                    float lodFar = 0.0f);
    MeshCounts Counts(CPlugVisual &visual);
    bool Match();
    std::uint32_t OutputMaterial(const WalkInstance &instance);
    void SelectRemap(const StaticSceneModel &model);
    std::string ModifierTarget(const std::string &target, const std::string *modifier,
                               MaterialAssetRepository &repository);

public:
    std::size_t dedicatedModels = 0u;
    std::vector<std::string> dedicatedWithoutVisual;

private:

    const fvx::PhysicsSandboxRenderScene *fvScene_ = nullptr;
    fv_shim::MaterialOverlay &out_;
    std::unique_ptr<StaticSceneArchiveLoad> mapLoad_;
    std::unique_ptr<StaticSceneArchiveLoad> decorationLoad_;
    bool single_ = false;
    Clock::time_point mark_ = Clock::now();
    InstalledPackKeyCatalog keys_;
    std::vector<std::unique_ptr<Pack>> packs_;
    Stats stats_;
    struct TreeSource {
        std::string treeName;
        MaterialSource source;
    };
    // Usually one material per visual; a shared mesh with different materials (e.g. the warp flags)
    // is told apart by tree name, which the per-placement clones keep.
    std::unordered_map<const CPlugVisual *, std::vector<TreeSource>> visualMaterials_;
    std::unordered_map<const CPlugMaterial *, MaterialSource> fvMaterials_;
    std::unordered_map<const CPlugVisual *, MeshCounts> meshCounts_;
    std::vector<WalkInstance> walk_;
    // CPlugVisualSprite visuals (FV exports none), with the world placement of their tree.
    struct SpriteEntry {
        WalkInstance walk;
        GmIso4 iso;
        bool visible = true;
        bool castsShadows = false;
        std::uint8_t purpose = 0u;
        std::string block;
    };
    std::vector<SpriteEntry> sprites_;
    // Block placements (by installation ordinal, which automatic-base terrain has too) whose materials FV remaps
    // for a terrain modifier, with the modifier id of their column, and the catalog of the rules.
    // FV applies the remap to the physics surface of a model's materials only; the render material is ours.
    struct RemapBlock {
        std::string blockName;
        std::string modifier;
    };
    std::unordered_map<std::uint64_t, RemapBlock> remapBlocks_;
    const std::string *currentModifier_ = nullptr;
    const CPlugFilePack *remapPack_ = nullptr;
    SkinMaterialRemapCatalog remapCatalog_;
    bool remapCatalogLoaded_ = false;
    bool currentRemap_ = false;
    std::unordered_map<std::string, std::optional<ResolvedMaterialDefinition>> resolved_;
    std::unordered_map<std::string, std::uint32_t> outputIndices_;
    std::unordered_map<std::string, std::optional<MaterialSource>> located_;
    std::vector<std::unique_ptr<SolidSource>> solidSources_;
    std::unordered_map<const CPlugVisual *, const SolidSource *> visualSolids_;
    std::unordered_map<const CPlugSolid *, const SolidSource *> modelSolids_;
    std::vector<std::int32_t> walkCorpus_;
    // Output mesh index per visual, FV's (from the matched walk) and the shim's extra meshes.
    std::unordered_map<const CPlugVisual *, std::uint32_t> meshByVisual_;
};

std::string OverlayBuilder::StatsText() const {
    return "Tree links " + std::to_string(stats_.treeLinks) + " (" + std::to_string(stats_.linkPaths) +
           " with path, of which " + std::to_string(stats_.shaderOnly) + " via the shader field; " +
           std::to_string(stats_.linkNoPath) + " without), visual trees " + std::to_string(stats_.visualTrees) + " (" +
           std::to_string(stats_.visualPaths) + " with path, " + std::to_string(stats_.visualConflicts) +
           " with several materials, " + std::to_string(stats_.ambiguousInstances) +
           " instances of them ambiguous), payloads " + std::to_string(stats_.payloads) + " (" +
           std::to_string(stats_.payloadNoReferences) + " without reference table), references found in the pack " +
           std::to_string(stats_.referencesLocated) + ", not found " + std::to_string(stats_.referencesNotInPack) +
           "; solid payloads " + std::to_string(stats_.solidPayloads) + " (" + std::to_string(stats_.solidTileUnknown) +
           " without readable 0x09005012), visuals in several solids " + std::to_string(stats_.visualSolidConflicts) +
           ", corpora without solid " + std::to_string(stats_.corporaWithoutSolid);
}

void OverlayBuilder::Lap(const char *what) {
    const Clock::time_point now = Clock::now();
    timing += std::string(" ") + what + " " +
              std::to_string(std::chrono::duration_cast<std::chrono::milliseconds>(now - mark_).count());
    mark_ = now;
}

bool OverlayBuilder::OpenPack(const fv::native_detail::InstalledPackRoot &root, std::string_view name) {
    for (const auto &pack : packs_) {
        if (pack->name == name) return true;
    }
    auto pack = std::make_unique<Pack>();
    pack->name = std::string(name);
    auto bytes = fv_shim::ReadPackCached(root, pack->name + ".pak");
    if (!bytes) {
        error = pack->name + ".pak not readable: " + fv_shim::DescribeValidationError(bytes.Error());
        return false;
    }
    pack->bytes = std::move(bytes).Value();
    pack->repository = std::make_unique<InstalledPackAssetRepository>();
    if (!pack->repository->Configure(pack->bytes->data(), pack->bytes->size(), keys_, pack->name.c_str())) {
        error = pack->name + ".pak: asset repository not configurable";
        return false;
    }
    pack->plugPack = InstalledPackAssetRepositoryAccess::Pack(*pack->repository);
    if (pack->plugPack == nullptr) {
        error = pack->name + ".pak not readable";
        return false;
    }
    packs_.push_back(std::move(pack));
    return true;
}

// Copy of AddArchiveSceneModels() from static_scene_asset_linker.cpp (anonymous namespace there).
bool AddArchiveSceneModels(const CGameCtnReplayArchiveStaticModelCollection &archiveModels,
                           StaticSceneModelCollection &models, bool openGround) {
    bool ok = models.Reserve(archiveModels.Count());
    archiveModels.ForEachRecord([&](const StaticSceneArchiveModelRecord &record) {
        if (record.dependencyOnly) return 1;
        if (openGround && !record.source.sceneObjectId.empty()) return 1;  // cpp/fv_patches/zworld-open-ground.patch
        const CGameCtnReplayArchiveStaticModel &source = record.model;
        if (!source.Prototype().IsValid()) {
            models.MarkIncomplete();
            return 1;
        }
        std::string lowerPath = record.source.selectedDescriptorPath;
        std::transform(lowerPath.begin(), lowerPath.end(), lowerPath.begin(),
                       [](unsigned char value) { return static_cast<char>(std::tolower(value)); });
        StaticScenePurpose purpose = StaticScenePurpose::Environment;
        if (!record.source.sceneObjectId.empty()) purpose = StaticScenePurpose::Generated;
        if (lowerPath.find("terrain") != std::string::npos || lowerPath.find("ground") != std::string::npos ||
            lowerPath.find("land") != std::string::npos) {
            purpose = StaticScenePurpose::Terrain;
        } else if (lowerPath.find("decoration") != std::string::npos || lowerPath.find("sky") != std::string::npos) {
            purpose = StaticScenePurpose::Decoration;
        }
        StaticSceneModel model(source.Prototype(), source.WorldIso(), purpose);
        StaticSceneProvenance provenance;
        provenance.descriptorPath = record.source.selectedDescriptorPath;
        provenance.sceneObjectId = record.source.sceneObjectId;
        provenance.componentIndex = record.source.treeNodeIndex.value_or(0u);
        provenance.authored = false;
        model.SetProvenance(std::move(provenance));
        if (source.ItemProperties().has_value()) model.SetItemProperties(*source.ItemProperties());
        if (!models.Add(std::move(model))) {
            ok = false;
            return 0;
        }
        return 1;
    });
    return ok;
}

// StaticSceneArchiveLoad::Build/BuildMap/BuildDecoration with BuildStaticSceneFromArchive inlined, so the
// assembler (source trees) is reachable before the linker clones it.
bool OverlayBuilder::BuildLoad(StaticSceneArchiveLoad &load, InstalledPackAssetRepository &repository,
                               const CGameCtnReplayMapInput &mapInput, const ReplaySceneBlockPlacements &placements,
                               ReplayStaticArchiveRole role, CatalogArchiveStaticModelUsage usage) {
    load.Free();
    if (role != ReplayStaticArchiveRole::Decoration &&
        (InstalledPackAssetRepositoryAccess::Pack(repository) == nullptr ||
         !LoadCatalogArchiveStaticModels(repository, load.archiveModels, usage))) {
        error = "catalogue scene objects not loadable";
        return false;
    }
    const StaticSolidArchiveLoadSession::ReplayArchiveResult result =
            load.archive.LoadReplayArchives({repository, mapInput, placements, load.archiveModels, role});
    load.selectedMissing = result.selectedMissing;
    if (!result.loaded || result.selectedMissing != 0u) {
        error = "Solid archives not loadable (" + std::to_string(result.selectedMissing) + " missing)";
        return false;
    }
    Lap("archives");
    StaticSolidArchiveAssembler assembler;
    StaticSolidArchiveReferenceCatalog *references = load.archive.SolidReferences();
    if (references == nullptr || !assembler.Assemble(load.archive.ArchiveGraph(), load.archive)) {
        error = "solid archives cannot be assembled";
        return false;
    }
    Lap("assemble");
    CollectVisualMaterials(load.archive, assembler);
    CollectSolidSources(load.archive, assembler);
    Lap("material mapping");
    load.sceneModels.Clear();
    if (!LinkStaticSceneAssets(load.archive, assembler, load.archiveModels, placements, *references) ||
        !AddArchiveSceneModels(load.archiveModels, load.sceneModels, mapInput.OpenGround()) ||
        !AppendBlockPlacementModels(placements, load.sceneModels)) {
        load.sceneModels.Clear();
        error = "scene models cannot be linked";
        return false;
    }
    Lap("link");
    return true;
}

bool ParseReferences(const CPlugFilePack *pack, const StaticSolidArchivePayload &payload,
                     GbxBodyReferenceTable *references) {
    u32 classId = 0u;
    const std::vector<unsigned char> &decoded = payload.decodedBytes;
    if (decoded.size() >= 17u && decoded.size() <= UINT32_MAX && decoded[0] == 'G' && decoded[1] == 'B' &&
        decoded[2] == 'X' &&
        GbxBodyOffsetReader::TryParseWithReferences(decoded.data(), static_cast<u32>(decoded.size()), &classId,
                                                    references)) {
        return true;
    }
    ByteBuffer prefix;
    return pack != nullptr && payload.SelectedDescriptorPath() != nullptr &&
           pack->ExtractReferenceTablePrefix(payload.SelectedDescriptorPath(), &prefix) &&
           prefix.Size() <= UINT32_MAX &&
           GbxBodyOffsetReader::TryParseWithReferences(prefix.Data(), static_cast<u32>(prefix.Size()), &classId,
                                                       references);
}

bool EndsWithNoCase(const std::string &text, const char *suffix) {
    const std::size_t n = std::strlen(suffix);
    if (text.size() < n) return false;
    for (std::size_t i = 0; i < n; ++i) {
        if (std::tolower(static_cast<unsigned char>(text[text.size() - n + i])) !=
            std::tolower(static_cast<unsigned char>(suffix[i]))) {
            return false;
        }
    }
    return true;
}

// The reference table's folders are relative to an ancestor of the solid's own folder, but most solids
// sit in the packs under hashed names that lose that folder. Candidates are therefore tried in the
// opened packs, plain or hashed as the game's pack file lookup resolves them: the regular resolution, the
// declared path below the solid's own "<folder>\Media\", below "<pack>\Media\" and "<pack>\", and FV's MaterialPackRepository::Resolve convention
// "<pack>\Media\Material\<name>".
std::optional<MaterialSource> OverlayBuilder::Locate(const CPlugFilePack *sessionPack,
                                                     const GbxBodyReferenceTable &table,
                                                     const GbxBodyExternalReference &reference, const char *logical) {
    std::string declared;
    if (reference.IsResource() ||
        !(EndsWithNoCase(reference.name, ".Material.Gbx") || EndsWithNoCase(reference.name, ".Shader.Gbx")) ||
        !table.PlainPathForReference(reference, &declared)) {
        return std::nullopt;
    }
    std::string relative;
    if (logical == nullptr || !table.ResolvePlainPathForReference(logical, reference, &relative)) relative.clear();
    const std::string key = (sessionPack != nullptr ? sessionPack->PackName() : std::string()) + "|" + declared + "|" + relative;
    if (const auto found = located_.find(key); found != located_.end()) return found->second;

    std::vector<const Pack *> order;
    for (const auto &pack : packs_) {
        if (pack->plugPack == sessionPack) order.insert(order.begin(), pack.get());
        else order.push_back(pack.get());
    }
    std::vector<std::string> candidates;
    if (!relative.empty()) candidates.push_back(relative);
    // The solid's own top folder, e.g. "Island\Media\" for the Island sky stored in Bay.pak.
    if (const char *media = logical != nullptr ? std::strstr(logical, "\\Media\\") : nullptr) {
        candidates.push_back(std::string(logical, media + 7) + declared);
    }
    for (const Pack *pack : order) {
        candidates.push_back(pack->name + "\\Media\\" + declared);
        candidates.push_back(pack->name + "\\" + declared);
    }
    candidates.push_back(declared);
    for (const Pack *pack : order) candidates.push_back(pack->name + "\\Media\\Material\\" + reference.name);

    std::optional<MaterialSource> result;
    char selected[512];
    for (const std::string &candidate : candidates) {
        for (const Pack *pack : order) {
            if (pack->plugPack->SelectedPathForPlainRef(candidate.c_str(), selected, sizeof(selected))) {
                result = MaterialSource{candidate, pack->repository.get()};
                break;
            }
        }
        if (result) break;
    }
    ++(result ? stats_.referencesLocated : stats_.referencesNotInPack);
    located_.emplace(key, result);
    return result;
}

const MaterialSource *OverlayBuilder::NodeSource(StaticSolidArchiveLoadSession &session,
                                                 std::vector<PayloadReferences> &references, NodeIdentity node) {
    const std::uint32_t payloadIndex = node.ArchiveId();
    if (payloadIndex >= references.size()) return nullptr;
    PayloadReferences &entry = references[payloadIndex];
    if (!entry.parsed) {
        entry.parsed = true;
        ++stats_.payloads;
        session.ForEachPayload([&](StaticSolidArchiveId id, const StaticSolidArchivePayload &payload) {
            if (!id.MatchesIndex(payloadIndex)) return 1;
            GbxBodyReferenceTable table;
            if (!ParseReferences(session.ExternalPack(), payload, &table)) {
                ++stats_.payloadNoReferences;
                return 0;
            }
            for (const GbxBodyExternalReference &reference : table.externalReferences) {
                if (std::optional<MaterialSource> source =
                            Locate(session.ExternalPack(), table, reference, payload.PlainPackPath())) {
                    entry.sources.emplace(reference.nodeIndex, std::move(*source));
                }
            }
            return 0;
        });
    }
    const auto found = entry.sources.find(node.ArchiveIndex());
    return found != entry.sources.end() ? &found->second : nullptr;
}

// A CPlugSolid file ends with its own last chunk, 0x09005012 (one byte), and the end-of-node marker.
// FV skips the byte; the high word of the chunk id may be the alternate one FV normalises.
std::optional<std::uint8_t> TileCountFromPayload(const StaticSolidArchivePayload &payload) {
    const std::vector<unsigned char> &d = payload.decodedBytes;
    if (d.size() < 9u) return std::nullopt;
    const unsigned char *t = d.data() + d.size() - 9u;
    const auto u32At = [](const unsigned char *p) {
        return static_cast<u32>(p[0]) | static_cast<u32>(p[1]) << 8u | static_cast<u32>(p[2]) << 16u |
               static_cast<u32>(p[3]) << 24u;
    };
    if (u32At(t + 5) != CMwNodArchiveFacadeSentinel ||
        TMNF_CPlugSolidCanonicalChunkIdFromArchiveWord(u32At(t)) != 0x09005012u) {
        return std::nullopt;
    }
    return t[4];
}

template <typename F>
void ForEachTree(CPlugTree *root, F &&visit) {
    std::vector<CPlugTree *> pending;
    if (root != nullptr) pending.push_back(root);
    while (!pending.empty()) {
        CPlugTree *tree = pending.back();
        pending.pop_back();
        visit(*tree);
        for (u32 i = 0u; i < tree->GetChildCount(); ++i) {
            if (CPlugTree *child = tree->GetChild(i)) pending.push_back(child);
        }
    }
}

// Visual -> solid file of this load. Prototypes are clones of the payload's collision root that keep
// the visual pointers, so a placed model finds its file through any of its visuals.
void OverlayBuilder::CollectSolidSources(StaticSolidArchiveLoadSession &session,
                                         StaticSolidArchiveAssembler &assembler) {
    session.ForEachPayload([&](StaticSolidArchiveId id, const StaticSolidArchivePayload &payload) {
        if (payload.DescriptorClassId() != TMNF_CLASS_CPlugSolid) return 1;
        auto source = std::make_unique<SolidSource>();
        source->path = payload.SelectedDescriptorPath() != nullptr ? payload.SelectedDescriptorPath() : "";
        source->tileCountU = TileCountFromPayload(payload);
        ++stats_.solidPayloads;
        if (!source->tileCountU) ++stats_.solidTileUnknown;
        ForEachTree(assembler.CollisionRoot(id), [&](CPlugTree &tree) {
            if (tree.Visual() == nullptr) return;
            const auto [it, inserted] = visualSolids_.emplace(tree.Visual(), source.get());
            if (!inserted && it->second != source.get()) ++stats_.visualSolidConflicts;
        });
        solidSources_.push_back(std::move(source));
        return 1;
    });
}

const SolidSource *OverlayBuilder::TreeSolidSource(CPlugTree *root) const {
    const SolidSource *source = nullptr;
    ForEachTree(root, [&](CPlugTree &tree) {
        if (source != nullptr || tree.Visual() == nullptr) return;
        if (const auto v = visualSolids_.find(tree.Visual()); v != visualSolids_.end()) source = v->second;
    });
    return source;
}

const SolidSource *OverlayBuilder::ModelSolidSource(const StaticSceneModel &model) {
    CPlugSolid *solid = model.Prototype().SourceSolid();
    if (solid == nullptr) return nullptr;
    if (const auto found = modelSolids_.find(solid); found != modelSolids_.end()) return found->second;
    const SolidSource *source = TreeSolidSource(solid->CollisionTree());
    modelSolids_.emplace(solid, source);
    return source;
}

// Material path per visual from the source trees of this load (before the linker clones them; the clones
// keep the visual pointers).
void OverlayBuilder::CollectVisualMaterials(StaticSolidArchiveLoadSession &session,
                                            StaticSolidArchiveAssembler &assembler) {
    const CGameCtnReplayStaticSolidArchiveGraph &graph = session.ArchiveGraph();
    std::vector<PayloadReferences> references(session.ArchiveCount());

    // Last link per tree wins, as in StaticSolidTreeAssembler::ApplyTreeSourceLinks. Older tree chunks
    // carry the material in the shader slot.
    std::unordered_map<std::uint64_t, const CGameCtnReplayStaticSolidArchiveTreeSourceLink *> treeLinks;
    graph.TreeGraph().ForEachTreeSourceLink([&](const CGameCtnReplayStaticSolidArchiveTreeSourceLink &link) {
        if (link.HasMaterialOrShader()) treeLinks[NodeKey(link.Tree())] = &link;
        return 1;
    });
    std::unordered_map<std::uint64_t, MaterialSource> treeSources;
    for (const auto &[key, link] : treeLinks) {
        ++stats_.treeLinks;
        const MaterialSource *source =
                link->HasMaterialNode() ? NodeSource(session, references, link->Material()) : nullptr;
        if (source == nullptr && link->HasShaderNode()) {
            source = NodeSource(session, references, link->Shader());
            if (source != nullptr) ++stats_.shaderOnly;
        }
        if (source == nullptr) {
            ++stats_.linkNoPath;
            continue;
        }
        ++stats_.linkPaths;
        treeSources.emplace(key, *source);
    }

    // Source tree object -> archive node. ModelRoot is a linear lookup, so this is O(trees^2) like FV's
    // own ApplyTreeSourceLinks.
    std::unordered_map<const CPlugTree *, std::uint64_t> treeKeys;
    std::vector<CPlugTree *> visualTrees;
    graph.Nodes().ForEachTree([&](u32, const CGameCtnReplayStaticSolidArchiveNode &node) {
        const NodeIdentity id = node.Identity();
        CPlugTree *tree = assembler.ModelRoot(id.Payload(), id.ArchiveIndex());
        if (tree != nullptr) {
            treeKeys.emplace(tree, NodeKey(id));
            if (tree->Visual() != nullptr) visualTrees.push_back(tree);
            if (tree->Material() != nullptr) {
                const auto source = treeSources.find(NodeKey(id));
                if (source != treeSources.end()) fvMaterials_.emplace(tree->Material(), source->second);
            }
        }
        return 1;
    });

    std::unordered_map<const CPlugTree *, std::string> uniqueNames;
    for (const auto &[tree, key] : treeKeys) {
        if (tree->ParentTree() == nullptr) UniqueTreeNames(*tree, uniqueNames);
    }

    for (CPlugTree *tree : visualTrees) {
        ++stats_.visualTrees;
        const MaterialSource *source = nullptr;
        for (const CPlugTree *t = tree; t != nullptr && source == nullptr; t = t->ParentTree()) {
            const auto key = treeKeys.find(t);
            if (key == treeKeys.end()) break;
            const auto found = treeSources.find(key->second);
            if (found != treeSources.end()) source = &found->second;
        }
        if (source == nullptr) continue;
        ++stats_.visualPaths;
        std::vector<TreeSource> &entries = visualMaterials_[tree->Visual()];
        if (!entries.empty() && entries.front().source.path != source->path) ++stats_.visualConflicts;
        const auto unique = uniqueNames.find(tree);
        entries.push_back({unique != uniqueNames.end() ? unique->second : std::string(), *source});
    }
}

// Validity checks of StaticRenderSceneBuilder::MeshIndex without building the mesh.
OverlayBuilder::MeshCounts OverlayBuilder::Counts(CPlugVisual &visual) {
    const auto found = meshCounts_.find(&visual);
    if (found != meshCounts_.end()) return found->second;
    MeshCounts counts;
    const unsigned long vertexCount = visual.GetTotalVertexCount();
    if (vertexCount != 0u && visual.CanonicalVertices(1, 1, 1).size() == vertexCount) {
        unsigned long indexCount = 0u;
        unsigned short *indices = nullptr;
        visual.GetVertexIndexation(indexCount, indices);
        if (indexCount == 0u) {
            counts.valid = vertexCount % 3u == 0u;
            counts.indices = vertexCount;
        } else if (indices != nullptr) {
            counts.valid = indexCount % 3u == 0u;
            for (unsigned long i = 0u; i < indexCount && counts.valid; ++i) counts.valid = indices[i] < vertexCount;
            counts.indices = indexCount;
        }
        counts.vertices = vertexCount;
    }
    meshCounts_.emplace(&visual, counts);
    return counts;
}

// Diagnostic (TMF_FV_TREEDUMP=<block name part>): the tree of every model of that block.
void DumpTree(CPlugTree &tree, int depth) {
    auto *mip = dynamic_cast<CPlugTreeVisualMip *>(&tree);
    std::string line(static_cast<std::size_t>(depth) * 2u, ' ');
    line += mip != nullptr ? "mip" : "tree";
    line += " id=" + std::string(tree.PlugId().GetString() != nullptr ? tree.PlugId().GetString() : "-");
    line += std::string(" visible=") + (tree.IsVisible() ? "1" : "0") + " shadow=" + (tree.IsShadowCaster() ? "1" : "0");
    if (CPlugVisual *visual = tree.Visual()) {
        unsigned long count = 0u;
        unsigned short *indices = nullptr;
        visual->GetVertexIndexation(count, indices);
        line += " visual indices=" + std::to_string(count);
    }
    if (mip != nullptr) {
        line += " levels=" + std::to_string(mip->LevelCount()) + " far=";
        for (unsigned long i = 0u; i < mip->LevelCount(); ++i) line += std::to_string(mip->LevelFarZ(i)) + ",";
    }
    std::fprintf(stderr, "[fv-tree] %s\n", line.c_str());
    for (u32 i = 0u; i < tree.GetChildCount(); ++i) {
        if (CPlugTree *child = tree.GetChild(i)) DumpTree(*child, depth + 1);
    }
}

// Same order as StaticRenderSceneBuilder::AppendTree.
// FV builds the children of a CPlugTreeVisualMip as plain trees; the loader's patch records their level
// (archived mip level of the tree). A deeper level wins over the ancestors', so nested mips keep the coarsest.
void OverlayBuilder::AppendTree(CPlugTree &tree, const CPlugMaterial *inheritedMaterial, std::uint32_t lod,
                                float lodFar) {
    const CPlugTree::ArchiveMipLevel &mip = tree.ArchiveMip();
    if (mip.level != 0xffffffffu && mip.level >= lod) {
        lod = mip.level;
        lodFar = mip.level + 1u >= mip.levelCount ? 0.0f : mip.farZ;
    }
    const CPlugMaterial *material = tree.Material() != nullptr ? tree.Material() : inheritedMaterial;
    if (CPlugVisual *visual = tree.Visual()) {
        const MeshCounts counts = Counts(*visual);
        if (counts.valid) {
            walk_.push_back({visual, material, tree.Material() != nullptr, tree.PlugId().GetString(),
                             counts.vertices, counts.indices, lod, lodFar, currentRemap_, currentModifier_});
        }
    }
    for (u32 childIndex = 0u; childIndex < tree.GetChildCount(); ++childIndex) {
        if (CPlugTree *child = tree.GetChild(childIndex)) AppendTree(*child, material, lod, lodFar);
    }
}

// As the game's lightmap packer does: box = root tree box (SetMult with the placement), tile count from
// the solid's file, outside = scene object "Warp".
void OverlayBuilder::AddCorpus(const StaticSceneModel &model, const CPlugTree &tree, const SolidSource *source) {
    fv_shim::LightmapCorpus corpus;
    GmBoxAligned box;
    box.SetMult(tree.Box(), model.WorldIso());
    corpus.center[0] = box.center.x;
    corpus.center[1] = box.center.y;
    corpus.center[2] = box.center.z;
    corpus.halfExtents[0] = box.halfExtents.x;
    corpus.halfExtents[1] = box.halfExtents.y;
    corpus.halfExtents[2] = box.halfExtents.z;
    corpus.purpose = static_cast<std::uint8_t>(model.Purpose());
    corpus.sceneObjectId = model.Provenance().sceneObjectId;
    corpus.outside = corpus.sceneObjectId == "Warp";
    if (source != nullptr) {
        corpus.solidPath = source->path;
        corpus.tileCountKnown = source->tileCountU.has_value();
        corpus.tileCountU = source->tileCountU.value_or(0u);
    } else {
        ++stats_.corporaWithoutSolid;
    }
    out_.corpora.push_back(std::move(corpus));
}

void OverlayBuilder::SelectRemap(const StaticSceneModel &model) {
    currentRemap_ = false;
    currentModifier_ = nullptr;
    const StaticSceneProvenance &provenance = model.Provenance();
    if (!provenance.placementIdentity.has_value()) return;
    const auto found = remapBlocks_.find(*provenance.placementIdentity);
    if (found == remapBlocks_.end() || found->second.blockName != provenance.blockName) return;
    currentRemap_ = true;
    if (!found->second.modifier.empty()) currentModifier_ = &found->second.modifier;
}

// FV's catalog merges the rules of all modifiers of the collection and returns the first match (Stadium: Dirt before
// Fabric). Every modifier of the game has its replacement folder <Env>\Media\MaterialTerrainModifier<Id>\ (Stadium
// Dirt/Fabric, Alpine Tundra, Rally RockyGrass, Speed Rock), so the block's own modifier selects the folder.
std::string OverlayBuilder::ModifierTarget(const std::string &target, const std::string *modifier,
                                           MaterialAssetRepository &repository) {
    static constexpr std::string_view kFolder = "MaterialTerrainModifier";
    if (modifier == nullptr) return target;
    const std::size_t file = target.rfind('\\');
    if (file == std::string::npos) return target;
    const std::size_t folder = target.rfind('\\', file - 1u);
    const std::size_t start = folder == std::string::npos ? 0u : folder + 1u;
    if (target.compare(start, kFolder.size(), kFolder) != 0) return target;
    std::string candidate = target.substr(0u, start) + std::string(kFolder) + *modifier + target.substr(file);
    if (candidate == target) return target;
    auto [it, inserted] = resolved_.try_emplace(candidate);
    if (inserted) it->second = repository.ResolveMaterialPath(candidate);
    return it->second.has_value() ? candidate : target;
}

// One corpus per walked model. FV merges the clip sides of a block into one model (a visual-less root
// with one located child per side); TM places every side as its own mobil, so each child is a corpus.
void OverlayBuilder::WalkModel(const StaticSceneModel &model) {
    if (model.Purpose() == StaticScenePurpose::DedicatedInitialCollision) return;
    SelectRemap(model);
    CPlugSolid *solid = model.Prototype().SourceSolid();
    CPlugTree *root = solid != nullptr ? solid->CollisionTree() : nullptr;
    if (root == nullptr) return;
    if (model.Purpose() == StaticScenePurpose::Clip && root->Visual() == nullptr && root->GetChildCount() != 0u) {
        // Clip sides carry sprites too (the tree rows of the Rally field clips).
        CollectSprites(model, *root, model.WorldIso(), nullptr, true, 0u, 0.0f);
        for (u32 i = 0u; i < root->GetChildCount(); ++i) {
            CPlugTree *side = root->GetChild(i);
            if (side == nullptr) continue;
            const auto corpusIndex = static_cast<std::int32_t>(out_.corpora.size());
            AddCorpus(model, *side, TreeSolidSource(side));
            AppendTree(*side, root->Material());
            walkCorpus_.resize(walk_.size(), corpusIndex);
        }
        return;
    }
    if (const char *filter = std::getenv("TMF_FV_TREEDUMP");
        filter != nullptr && *filter != '\0' && model.Provenance().blockName.find(filter) != std::string::npos) {
        std::fprintf(stderr, "[fv-tree] model block=%s purpose=%d variant=%u\n", model.Provenance().blockName.c_str(),
                     static_cast<int>(model.Purpose()), static_cast<unsigned>(model.Provenance().variant.value_or(9999u)));
        DumpTree(*root, 0);
    }
    CollectSprites(model, *root, model.WorldIso(), nullptr, true, 0u, 0.0f);
    const auto corpusIndex = static_cast<std::int32_t>(out_.corpora.size());
    AddCorpus(model, *root, ModelSolidSource(model));
    AppendTree(*root, nullptr);
    walkCorpus_.resize(walk_.size(), corpusIndex);
}

fvx::PhysicsSandboxRenderProvenance PublicProvenance(const StaticSceneProvenance &source) {
    fvx::PhysicsSandboxRenderProvenance result;
    result.blockName = source.blockName;
    result.collection = source.collection;
    result.descriptorPath = source.descriptorPath;
    result.sceneObjectId = source.sceneObjectId;
    result.placementIdentity = source.placementIdentity;
    result.blockInstanceId = source.blockInstanceId;
    result.variant = source.variant;
    result.componentIndex = source.componentIndex;
    result.authored = source.authored;
    return result;
}

fvx::PhysicsSandboxTransform PublicTransform(const GmIso4 &s) {
    return {{s.rotation.basisX.x, s.rotation.basisX.y, s.rotation.basisX.z},
            {s.rotation.basisY.x, s.rotation.basisY.y, s.rotation.basisY.z},
            {s.rotation.basisZ.x, s.rotation.basisZ.y, s.rotation.basisZ.z},
            {s.translation.x, s.translation.y, s.translation.z}};
}

// FV builds these models (the block's main solid at the placement, flagged with the mobil's initial item
// properties) for the physics only; StaticRenderSceneBuilder::Build skips them, which leaves holes where
// such blocks carry the ground (Rally trees, fences, speed-up road). Drawn here as FV would draw any
// placed block, in the static pose; the leaves motion is not animated.
void OverlayBuilder::WalkDedicatedModel(const StaticSceneModel &model) {
    if (model.Purpose() != StaticScenePurpose::DedicatedInitialCollision) return;
    ++dedicatedModels;
    CPlugSolid *solid = model.Prototype().SourceSolid();
    CPlugTree *root = solid != nullptr ? solid->CollisionTree() : nullptr;
    const std::size_t before = walk_.size();
    SelectRemap(model);
    if (root != nullptr) CollectSprites(model, *root, model.WorldIso(), nullptr, true, 0u, 0.0f);
    if (root != nullptr) {
        const auto corpusIndex = static_cast<std::int32_t>(out_.corpora.size());
        AddCorpus(model, *root, ModelSolidSource(model));
        AppendDedicatedTree(model, *root, model.WorldIso(), nullptr, true, 0u, 0.0f);
        walkCorpus_.resize(walk_.size(), corpusIndex);
    }
    if (walk_.size() == before) {
        const GmVec3 &t = model.WorldIso().translation;
        dedicatedWithoutVisual.push_back(model.Provenance().blockName + " at (" + std::to_string(t.x) + ", " +
                                         std::to_string(t.y) + ", " + std::to_string(t.z) + ")");
    }
}

// StaticRenderSceneBuilder::MeshIndex for a visual FV's scene does not contain.
std::uint32_t OverlayBuilder::ExtraMesh(CPlugVisual &visual) {
    if (const auto found = meshByVisual_.find(&visual); found != meshByVisual_.end()) return found->second;
    const unsigned long vertexCount = visual.GetTotalVertexCount();
    std::vector<GxVertex> source = visual.CanonicalVertices(1, 1, 1);
    fvx::PhysicsSandboxRenderMesh mesh;
    mesh.id = fvScene_->meshes.size() + out_.extraMeshes.size() + 1u;
    mesh.vertices.resize(vertexCount);
    GxTexCoordSet uv0;
    GxTexCoordSet uv1;
    mesh.hasUv0 = visual.VStreamOrClassic_GetTexCoordSet(uv0, 0u, nullptr) != 0 && uv0.Count() == vertexCount;
    mesh.hasUv1 = visual.VStreamOrClassic_GetTexCoordSet(uv1, 1u, nullptr) != 0 && uv1.Count() == vertexCount;
    const auto *visual3d = dynamic_cast<const CPlugVisual3D *>(&visual);
    mesh.hasTangents = visual3d != nullptr && visual3d->TangentCount() == vertexCount;
    mesh.hasNormals = visual.HasVertexNormal();
    mesh.hasVertexColors = visual.HasVertexColor();
    for (u32 i = 0u; i < vertexCount; ++i) {
        const GxVertex &in = source[i];
        auto &out = mesh.vertices[i];
        out.position = {in.position.x, in.position.y, in.position.z};
        out.normal = {in.normal.x, in.normal.y, in.normal.z};
        out.color = {in.color[0], in.color[1], in.color[2], in.color[3]};
        if (mesh.hasTangents) {
            const GmVec3 &tangent = visual3d->tangents[i];
            out.tangent = {tangent.x, tangent.y, tangent.z, 1.0f};
        }
        if (mesh.hasUv0) {
            const GxTexCoord4 uv = uv0.Coordinate4At(i);
            out.uv0 = {uv.u, uv.v};
        }
        if (mesh.hasUv1) {
            const GxTexCoord4 uv = uv1.Coordinate4At(i);
            out.uv1 = {uv.u, uv.v};
        }
    }
    unsigned long indexCount = 0u;
    unsigned short *indices = nullptr;
    visual.GetVertexIndexation(indexCount, indices);
    if (indexCount == 0u) {
        mesh.indices.reserve(vertexCount);
        for (u32 i = 0u; i < vertexCount; ++i) mesh.indices.push_back(i);
    } else {
        mesh.indices.assign(indices, indices + indexCount);
    }
    const GmBoxAligned &box = visual.BoundingBox();
    mesh.boundsMin = {box.center.x - std::fabs(box.halfExtents.x), box.center.y - std::fabs(box.halfExtents.y),
                      box.center.z - std::fabs(box.halfExtents.z)};
    mesh.boundsMax = {box.center.x + std::fabs(box.halfExtents.x), box.center.y + std::fabs(box.halfExtents.y),
                      box.center.z + std::fabs(box.halfExtents.z)};
    mesh.subsets.push_back({0u, static_cast<std::uint32_t>(mesh.indices.size()), 0u});
    const auto index = static_cast<std::uint32_t>(fvScene_->meshes.size() + out_.extraMeshes.size());
    out_.extraMeshes.push_back(std::move(mesh));
    meshByVisual_.emplace(&visual, index);
    return index;
}

// StaticRenderSceneBuilder::AppendTree; Counts() applies MeshIndex's validity checks.
void OverlayBuilder::AppendDedicatedTree(const StaticSceneModel &model, CPlugTree &tree, const GmIso4 &parentIso,
                                         const CPlugMaterial *inheritedMaterial, bool inheritedVisibility,
                                         std::uint32_t lodLevel, float lodFarDistance) {
    GmIso4 worldIso;
    tree.ComposeCollisionIso(parentIso, worldIso);
    const bool visible = inheritedVisibility && tree.IsVisible();
    const CPlugMaterial *material = tree.Material() != nullptr ? tree.Material() : inheritedMaterial;
    if (CPlugVisual *visual = tree.Visual()) {
        const MeshCounts counts = Counts(*visual);
        if (counts.valid) {
            fvx::PhysicsSandboxRenderInstance instance;
            instance.id = fvScene_->instances.size() + out_.extraInstances.size() + 1u;
            instance.meshIndex = ExtraMesh(*visual);
            instance.worldTransform = PublicTransform(worldIso);
            instance.provenance = PublicProvenance(model.Provenance());
            instance.purpose = fvx::PhysicsSandboxScenePurpose::DedicatedInitialCollision;
            instance.lodLevel = lodLevel;
            instance.lodFarDistance = lodFarDistance;
            instance.visible = visible;
            instance.castsShadows = tree.IsShadowCaster();
            out_.extraInstances.push_back(std::move(instance));
            walk_.push_back({visual, material, tree.Material() != nullptr, tree.PlugId().GetString(),
                             counts.vertices, counts.indices});
        }
    }
    auto *mip = dynamic_cast<CPlugTreeVisualMip *>(&tree);
    for (u32 childIndex = 0u; childIndex < tree.GetChildCount(); ++childIndex) {
        CPlugTree *child = tree.GetChild(childIndex);
        if (child == nullptr) continue;
        std::uint32_t childLod = lodLevel;
        float childFar = lodFarDistance;
        const CPlugTree::ArchiveMipLevel &archiveMip = child->ArchiveMip();
        if (archiveMip.level != 0xffffffffu && archiveMip.level >= childLod) {
            childLod = archiveMip.level;
            childFar = archiveMip.level + 1u >= archiveMip.levelCount ? 0.0f : archiveMip.farZ;
        }
        if (mip != nullptr) {
            for (u32 level = 0u; level < mip->LevelCount(); ++level) {
                if (mip->LevelTree(level) == child) {
                    childLod = PhysicsSandboxRenderLodLevelForVisualMip(lodLevel, level,
                                                                        static_cast<std::uint32_t>(mip->LevelCount()));
                    childFar = mip->LevelFarZ(level);
                    break;
                }
            }
        }
        AppendDedicatedTree(model, *child, worldIso, material, visible, childLod, childFar);
    }
}

// Sprite visuals keep their records in StaticSolidSpriteData (FV drops their vertices); each tree that holds one
// becomes a batch placed like AppendDedicatedTree places a tree.
void OverlayBuilder::CollectSprites(const StaticSceneModel &model, CPlugTree &tree, const GmIso4 &parentIso,
                                    const CPlugMaterial *inheritedMaterial, bool inheritedVisibility, std::uint32_t lod,
                                    float lodFar) {
    const CPlugTree::ArchiveMipLevel &mip = tree.ArchiveMip();
    if (mip.level != 0xffffffffu && mip.level >= lod) {
        lod = mip.level;
        lodFar = mip.level + 1u >= mip.levelCount ? 0.0f : mip.farZ;
    }
    GmIso4 worldIso;
    tree.ComposeCollisionIso(parentIso, worldIso);
    const bool visible = inheritedVisibility && tree.IsVisible();
    const CPlugMaterial *material = tree.Material() != nullptr ? tree.Material() : inheritedMaterial;
    CPlugVisual *visual = tree.Visual();
    if (const auto *archive = dynamic_cast<const StaticSolidArchiveVisual *>(visual)) {
        const StaticSolidSpriteData &data = archive->Sprite();
        if (data.isSprite && !data.records.empty()) {
            SpriteEntry entry;
            entry.walk = {visual, material, tree.Material() != nullptr, tree.PlugId().GetString(), 0u, 0u, lod, lodFar,
                          currentRemap_, currentModifier_};
            entry.iso = worldIso;
            entry.visible = visible;
            entry.castsShadows = tree.IsShadowCaster();
            entry.purpose = static_cast<std::uint8_t>(model.Purpose());
            entry.block = model.Provenance().blockName;
            sprites_.push_back(std::move(entry));
        }
    }
    for (u32 childIndex = 0u; childIndex < tree.GetChildCount(); ++childIndex) {
        if (CPlugTree *child = tree.GetChild(childIndex)) {
            CollectSprites(model, *child, worldIso, material, visible, lod, lodFar);
        }
    }
}

std::uint32_t OverlayBuilder::InstanceMesh(std::size_t instance) const {
    const std::size_t n = fvScene_->instances.size();
    return instance < n ? fvScene_->instances[instance].meshIndex : out_.extraInstances[instance - n].meshIndex;
}

void OverlayBuilder::CollectUvSets() {
    constexpr u32 kMaxSets = 8u;
    const std::size_t meshCount = fvScene_->meshes.size() + out_.extraMeshes.size();
    out_.meshUvSets.assign(meshCount, {});
    std::vector<bool> done(meshCount, false);
    for (std::size_t i = 0; i < walk_.size(); ++i) {
        const std::uint32_t mesh = InstanceMesh(i);
        if (done[mesh]) continue;
        done[mesh] = true;
        const CPlugVisual &visual = *walk_[i].visual;
        const std::size_t vertices = walk_[i].vertices;
        std::vector<std::vector<float>> &sets = out_.meshUvSets[mesh];
        for (u32 k = 0u; k < kMaxSets; ++k) {
            GxTexCoordSet set;
            std::vector<float> uv;
            if (visual.VStreamOrClassic_GetTexCoordSet(set, k, nullptr) != 0 && set.Count() == vertices) {
                uv.resize(vertices * 2u);
                for (std::size_t v = 0; v < vertices; ++v) {
                    const GxTexCoord4 c = set.Coordinate4At(static_cast<unsigned long>(v));
                    uv[2u * v] = c.u;
                    uv[2u * v + 1u] = c.v;
                }
            }
            sets.push_back(std::move(uv));
        }
        while (!sets.empty() && sets.back().empty()) sets.pop_back();
    }
}

bool OverlayBuilder::Match() {
    const auto &instances = fvScene_->instances;
    if (walk_.size() != instances.size()) {
        error = "Instance count differs: shim " + std::to_string(walk_.size()) + ", FV " +
                std::to_string(instances.size());
        return false;
    }
    for (std::size_t i = 0; i < instances.size(); ++i) {
        const std::uint32_t meshIndex = instances[i].meshIndex;
        if (meshIndex >= fvScene_->meshes.size()) {
            error = "Instance " + std::to_string(i) + " refers to a missing mesh";
            return false;
        }
        const auto &mesh = fvScene_->meshes[meshIndex];
        if (mesh.vertices.size() != walk_[i].vertices || mesh.indices.size() != walk_[i].indices) {
            error = "Instance " + std::to_string(i) + ": shim " + std::to_string(walk_[i].vertices) + "/" +
                    std::to_string(walk_[i].indices) + " vertices/indices, FV " + std::to_string(mesh.vertices.size()) +
                    "/" + std::to_string(mesh.indices.size());
            return false;
        }
    }
    return true;
}

std::string PreferredPath(const std::string &selected, const std::string &plain) {
    return !selected.empty() ? selected : plain;
}

void FillFromDefinition(const MaterialRenderDefinition &definition, fvx::PhysicsSandboxRenderMaterial &output) {
    output.sourcePath = PreferredPath(definition.MaterialSelectedPath(), definition.MaterialPlainPath());
    output.modelPath = PreferredPath(definition.MaterialModelSelectedPath(), definition.MaterialModelPlainPath());
    output.shaderPath = PreferredPath(definition.ShaderSelectedPath(), definition.ShaderPlainPath());
    output.shaderFlags = definition.ShaderFlags();
    output.water = definition.HasBitmapRenderWater();
    output.bitmaps.clear();
    for (const MaterialRenderBitmapDefinition &bitmap : definition.Bitmaps()) {
        output.bitmaps.push_back({bitmap.samplerName, PreferredPath(bitmap.selectedPath, bitmap.plainPath),
                                  bitmap.bitmapClassId, bitmap.renderClassId});
        output.cubeMap = output.cubeMap || bitmap.renderClassId == TMNF_CLASS_CPlugBitmapRenderCubeMap;
        output.renderTarget = output.renderTarget || bitmap.renderClassId == TMNF_CLASS_CPlugBitmapRenderScene3d;
    }
}

std::uint32_t OverlayBuilder::OutputMaterial(const WalkInstance &instance) {
    // Own FV material (exact material node), then the visual's source tree, then an inherited FV material.
    const MaterialSource *source = nullptr;
    const auto fvSource = [&]() -> const MaterialSource * {
        const auto m = instance.material != nullptr ? fvMaterials_.find(instance.material) : fvMaterials_.end();
        return m != fvMaterials_.end() ? &m->second : nullptr;
    };
    if (instance.ownMaterial) source = fvSource();
    if (source == nullptr) {
        if (const auto v = visualMaterials_.find(instance.visual); v != visualMaterials_.end()) {
            const std::vector<TreeSource> &entries = v->second;
            source = &entries.front().source;
            const bool uniform = std::all_of(entries.begin(), entries.end(), [&](const TreeSource &e) {
                return e.source.path == entries.front().source.path;
            });
            if (!uniform) {
                const auto named = std::find_if(entries.begin(), entries.end(), [&](const TreeSource &e) {
                    return instance.treeName != nullptr && !e.treeName.empty() && e.treeName == instance.treeName;
                });
                if (named != entries.end()) source = &named->source;
                else ++stats_.ambiguousInstances;
            }
        }
    }
    if (source == nullptr) source = fvSource();
    // Blocks on a terrain modifier: the render material is the rule's target (Grass -> Dirt), see remapBlocks_.
    std::optional<MaterialSource> remapTarget;
    if (instance.terrainRemap && source != nullptr && source->repository != nullptr &&
        !EndsWithNoCase(source->path, ".Shader.Gbx") && remapPack_ != nullptr) {
        if (!remapCatalogLoaded_) {
            remapCatalogLoaded_ = true;
            remapCatalog_.Load(*remapPack_);
        }
        if (const auto rule = remapCatalog_.FindDecorationTerrainModifier(source->path)) {
            remapTarget = MaterialSource{ModifierTarget(rule->target, instance.terrainModifier, *source->repository),
                                         source->repository};
            source = &*remapTarget;
        }
    }
    const bool remapped = remapTarget.has_value();
    std::string key;
    if (source != nullptr) {
        key = (remapped ? "r:" : "p:") + source->path;
        if (instance.material != nullptr) key += "|" + std::to_string(instance.material->SurfaceMaterialId());
    } else if (instance.material != nullptr) {
        key = "fv:" + std::to_string(reinterpret_cast<std::uintptr_t>(instance.material));
    }
    if (const auto found = outputIndices_.find(key); found != outputIndices_.end()) return found->second;

    fvx::PhysicsSandboxRenderMaterial output;
    output.id = out_.materials.size() + 1u;
    if (instance.material != nullptr) {
        FillFromDefinition(instance.material->ReplayRenderDefinition(), output);
        output.surfaceMaterialId = static_cast<std::uint8_t>(instance.material->SurfaceMaterialId());
    }
    if (source != nullptr) {
        const bool shader = EndsWithNoCase(source->path, ".Shader.Gbx");
        if (!shader && source->repository != nullptr) {
            auto [it, inserted] = resolved_.try_emplace(source->path);
            if (inserted) it->second = source->repository->ResolveMaterialPath(source->path);
            if (it->second.has_value()) {
                if (output.sourcePath.empty() && output.bitmaps.empty()) {
                    FillFromDefinition(it->second->material.render, output);
                }
                if (instance.material == nullptr && it->second->material.surface.IsDefined()) {
                    output.surfaceMaterialId = static_cast<std::uint8_t>(it->second->material.surface.MaterialId());
                }
            }
        }
        if (shader && output.shaderPath.empty()) output.shaderPath = source->path;
        if (output.sourcePath.empty()) output.sourcePath = source->path;
    }
    const auto index = static_cast<std::uint32_t>(out_.materials.size());
    out_.materials.push_back(std::move(output));
    outputIndices_.emplace(std::move(key), index);
    return index;
}

// Mobils linked into a block's main mobil (CSceneObjectLink, e.g. the windmill blades of Rally): FV neither loads
// nor places them. World placement as FV's CheckpointTriggerWorldIso: link location times the block placement.
// Trigger, helper and sub-mobils are FV's own and left out.
void OverlayBuilder::CollectLinkedSolids(const ReplaySceneBlockPlacements &placements,
                                         const StaticSolidArchiveReferenceCatalog *references) {
    for (const ReplaySceneBlockPlacement &placement : placements.Placements()) {
        if (placement.IsSuppressed()) continue;
        const CGameCtnBlock &block = placement.Block();
        CSceneMobil *main = block.MainMobil();
        if (main == nullptr) continue;
        for (const CMwNodRef<CSceneObjectLink> &linkRef : main->Links()) {
            CSceneObjectLink *link = linkRef.Get();
            auto *child = dynamic_cast<CSceneMobil *>(link != nullptr ? link->Object() : nullptr);
            if (child == nullptr || child == block.TriggerMobil() || child == block.HelperMobil()) continue;
            bool sub = false;
            for (const CMwNodRef<CSceneMobil> &s : block.SubMobils()) sub = sub || s.Get() == child;
            if (sub) continue;
            const StaticSolidArchiveAssetSource *source =
                    references != nullptr ? references->Source(child->StaticSolidAsset()) : nullptr;
            fv_shim::LinkedSolid out;
            if (source != nullptr) {
                out.solidPath = !source->plainPackPath.empty() ? source->plainPackPath : source->selectedDescriptorPath;
            }
            const char *name = child->id.GetString();
            out.name = name != nullptr ? name : "";
            const char *blockName = block.Identifier().id.GetString();
            out.blockName = blockName != nullptr ? blockName : "";
            GmIso4 iso = link->RelativeLocation();
            iso.Mult(placement.WorldIso());
            out.transform = PublicTransform(iso);
            out_.linkedSolids.push_back(std::move(out));
        }
    }
}

static_assert(static_cast<int>(BlockRaceRole::StartLine) == FV_ROLE_START &&
              static_cast<int>(BlockRaceRole::FinishLine) == FV_ROLE_FINISH &&
              static_cast<int>(BlockRaceRole::Checkpoint) == FV_ROLE_CHECKPOINT &&
              static_cast<int>(BlockRaceRole::None) == FV_ROLE_NONE &&
              static_cast<int>(BlockRaceRole::StartFinishLine) == FV_ROLE_START_FINISH);

void AppendSurface(const CPlugSurface &surface, const GmIso4 &iso, std::vector<float> &out) {
    const auto put = [&](const GmVec3 &p) {
        const GmMat3 &r = iso.rotation;
        const GmVec3 &t = iso.translation;
        out.push_back(t.x + r.basisX.x * p.x + r.basisY.x * p.y + r.basisZ.x * p.z);
        out.push_back(t.y + r.basisX.y * p.x + r.basisY.y * p.y + r.basisZ.y * p.z);
        out.push_back(t.z + r.basisX.z * p.x + r.basisY.z * p.y + r.basisZ.z * p.z);
    };
    if (const auto *mesh = dynamic_cast<const GmSurfMesh *>(surface.Geometry())) {
        for (u32 i = 0u; i < mesh->TriangleCount(); ++i) {
            for (const u32 v : mesh->Triangle(i).vertexIndex) put(mesh->Vertex(v));
        }
        return;
    }
    if (surface.Geometry() == nullptr) return;
    const GmBoxAligned &box = surface.GeomBox();
    const auto corner = [&](unsigned k) {
        return GmVec3{box.center.x + ((k & 1u) != 0u ? box.halfExtents.x : -box.halfExtents.x),
                      box.center.y + ((k & 2u) != 0u ? box.halfExtents.y : -box.halfExtents.y),
                      box.center.z + ((k & 4u) != 0u ? box.halfExtents.z : -box.halfExtents.z)};
    };
    constexpr unsigned kFaces[6][4] = {{0, 2, 6, 4}, {1, 5, 7, 3}, {0, 4, 5, 1}, {2, 3, 7, 6}, {0, 1, 3, 2}, {4, 6, 7, 5}};
    for (const auto &f : kFaces) {
        for (const unsigned k : {f[0], f[1], f[2], f[0], f[2], f[3]}) put(corner(k));
    }
}

void AppendSurfaces(const CPlugTree &tree, const GmIso4 &parentIso, std::vector<float> &out) {
    GmIso4 iso;
    tree.ComposeCollisionIso(parentIso, iso);
    if (tree.Surface() != nullptr) AppendSurface(*tree.Surface(), iso, out);
    for (u32 i = 0u; i < tree.GetChildCount(); ++i) {
        if (const CPlugTree *child = tree.GetChild(i)) AppendSurfaces(*child, iso, out);
    }
}

void OverlayBuilder::CollectTrigger(const StaticSceneModel &model) {
    if (model.Purpose() != StaticScenePurpose::CheckpointTrigger) return;
    CPlugSolid *solid = model.Prototype().SourceSolid();
    const CPlugTree *root = solid != nullptr ? solid->CollisionTree() : nullptr;
    if (root == nullptr) return;
    fv_shim::Trigger out;
    AppendSurfaces(*root, model.WorldIso(), out.positions);
    if (out.positions.empty()) return;
    out.blockName = model.Provenance().blockName;
    out.role = static_cast<std::uint32_t>(
            model.CheckpointIdentity().has_value() ? model.CheckpointIdentity()->raceRole : BlockRaceRole::None);
    if (model.CheckpointSpawnIso().has_value()) {
        out.spawn = PublicTransform(*model.CheckpointSpawnIso());
        out.hasSpawn = true;
    }
    out_.triggers.push_back(std::move(out));
}

bool OverlayBuilder::Prepare(const std::string &packsDir, const std::vector<std::uint8_t> &scenario, bool canonical) {
    ReplayFile replay;
    ReplayFileReadError readError = ReadReplayBytes(scenario.data(), scenario.size(), &replay);
    if (readError == ReplayFileReadError::InvalidContainer && canonical) {
        readError = ReadChallengeBytes(scenario.data(), scenario.size(), &replay);
    }
    if (readError != ReplayFileReadError::Success) {
        error = std::string("Scenario not readable: ") + ReplayFileReadErrorName(readError);
        return false;
    }
    ReplayAssetRoute route;
    if (const ReplayAssetRouteResult r = BuildReplayAssetRoute(replay, &route); r != ReplayAssetRouteResult::Success) {
        error = std::string("Asset-Route: ") + ReplayAssetRouteResultName(r);
        return false;
    }

    tmnf::platform::InstallNativeSystemFileOperations();
    fv_shim::PrefetchVehicleAssets(packsDir, std::string(route.vehiclePackName));
    fv::Result<fv::native_detail::InstalledPackRoot> root = fv::native_detail::ResolveInstalledPackRoot(packsDir);
    if (!root) {
        error = "packs folder: " + fv_shim::DescribeValidationError(root.Error());
        return false;
    }
    auto packlist = fv_shim::ReadPackCached(root.Value(), "packlist.dat");
    if (!packlist || !keys_.LoadFromMemory(packlist.Value()->data(), packlist.Value()->size(), "")) {
        error = "packlist.dat not readable";
        return false;
    }
    if (!OpenPack(root.Value(), route.mapPackName) || !OpenPack(root.Value(), route.decorationPackName)) return false;
    const auto repositoryFor = [&](std::string_view name) -> InstalledPackAssetRepository & {
        for (const auto &pack : packs_) {
            if (pack->name == name) return *pack->repository;
        }
        return *packs_.front()->repository;
    };
    InstalledPackAssetRepository &mapAssets = repositoryFor(route.mapPackName);
    InstalledPackAssetRepository &decorationAssets = repositoryFor(route.decorationPackName);
    Lap("packs");

    // Scene definition and challenge construction as the game preloads them for a replay.
    const CGameCtnReplayMapInput &mapInput = replay.MapInput();
    ReplaySceneDefinition sceneDefinition;
    if (!BuildReplaySceneDefinition(mapInput, mapAssets, decorationAssets, sceneDefinition) ||
        !sceneDefinition.AppendAutomaticBase(mapInput, mapAssets)) {
        error = "scene definition cannot be built";
        return false;
    }
    CGameCtnChallengeConstruction construction;
    ReplayChallengeBuildReport report;
    if (!BuildReplayChallenge(mapInput, sceneDefinition, construction, report) || construction.Challenge() == nullptr) {
        error = "track cannot be constructed";
        return false;
    }
    remapPack_ = InstalledPackAssetRepositoryAccess::Pack(mapAssets);
    ReplaySceneBlockPlacements placements;
    placements.PopulateFromChallenge(*construction.Challenge());
    for (const ReplaySceneBlockPlacement &placement : placements.Placements()) {
        auto &block = const_cast<CGameCtnBlock &>(placement.Block());
        if (block.UsesReplacementMaterialRemap() || block.UsesDecorationSkinMaterialRemap()) {
            // CMwId::GetString of a temporary points into shared storage: copy each name while its id lives.
            const CMwId modifierId = block.GetTerrainModifiedId();
            const char *modifier = modifierId.IsInvalid() ? nullptr : modifierId.GetString();
            RemapBlock entry{"", modifier != nullptr ? modifier : ""};
            const char *name = block.Identifier().id.GetString();
            entry.blockName = name != nullptr ? name : "";
            remapBlocks_.emplace(placement.InstallationOrdinal(), std::move(entry));
        }
    }
    placements.SetRetainedLogicalStartPlacements(construction.RetainedLogicalStartPlacements());
    Lap("track");

    // InstalledPackAssetRepository::BuildStaticSceneWithDecorationAssets.
    const CPlugFilePack *mapPack = InstalledPackAssetRepositoryAccess::Pack(mapAssets);
    const CPlugFilePack *decorationPack = InstalledPackAssetRepositoryAccess::Pack(decorationAssets);
    single_ = &mapAssets == &decorationAssets ||
              (mapPack != nullptr && decorationPack != nullptr && mapPack->PackName() == decorationPack->PackName());
    mapLoad_ = std::make_unique<StaticSceneArchiveLoad>();
    decorationLoad_ = std::make_unique<StaticSceneArchiveLoad>();
    StaticSceneArchiveLoad &mapLoad = *mapLoad_;
    StaticSceneArchiveLoad &decorationLoad = *decorationLoad_;
    if (single_) {
        if (!BuildLoad(mapLoad, mapAssets, mapInput, placements, ReplayStaticArchiveRole::Complete,
                       CatalogArchiveStaticModelUsage::DependencyOnly)) {
            return false;
        }
    } else {
        ReplaySceneBlockPlacements noPlacements;
        if (!BuildLoad(mapLoad, mapAssets, mapInput, placements, ReplayStaticArchiveRole::Map,
                       CatalogArchiveStaticModelUsage::SceneModel) ||
            !BuildLoad(decorationLoad, decorationAssets, mapInput, noPlacements, ReplayStaticArchiveRole::Decoration,
                       CatalogArchiveStaticModelUsage::SceneModel)) {
            return false;
        }
        if (!decorationLoad.sceneModels.IsComplete() || !mapLoad.sceneModels.IsComplete()) {
            error = "scene models incomplete";
            return false;
        }
    }

    // Decoration models first, as in MergeRoutedStaticSceneModels.
    if (!single_) {
        for (const StaticSceneModel &model : decorationLoad.sceneModels.Models()) WalkModel(model);
    }
    for (const StaticSceneModel &model : mapLoad.sceneModels.Models()) WalkModel(model);
    Lap("walk");
    CollectLinkedSolids(placements, mapLoad.archive.SolidReferences());
    for (const StaticSceneModel &model : mapLoad.sceneModels.Models()) CollectTrigger(model);
    return true;
}

bool OverlayBuilder::Finish(const fvx::PhysicsSandboxRenderScene &fvScene) {
    fvScene_ = &fvScene;
    StaticSceneArchiveLoad &mapLoad = *mapLoad_;
    StaticSceneArchiveLoad &decorationLoad = *decorationLoad_;
    mark_ = Clock::now();
    if (!Match()) return false;
    for (std::size_t i = 0; i < walk_.size(); ++i) meshByVisual_.emplace(walk_[i].visual, fvScene_->instances[i].meshIndex);
    if (!single_) {
        for (const StaticSceneModel &model : decorationLoad.sceneModels.Models()) WalkDedicatedModel(model);
    }
    for (const StaticSceneModel &model : mapLoad.sceneModels.Models()) WalkDedicatedModel(model);
    Lap("collision objects");

    out_.instanceMaterials.reserve(walk_.size());
    out_.instanceLod.reserve(walk_.size());
    out_.instanceLodFar.reserve(walk_.size());
    for (const WalkInstance &instance : walk_) {
        out_.instanceMaterials.push_back(OutputMaterial(instance));
        out_.instanceLod.push_back(instance.lod);
        out_.instanceLodFar.push_back(instance.lodFar);
    }
    // Record layout of the sprite visuals of the packs (flags 0, stride 28): position, size, atlas frame, a float
    // that is 1.0 in all of them, BGRA colour. Anything else is skipped.
    constexpr std::uint32_t kSpriteStride = 28u;
    for (const SpriteEntry &entry : sprites_) {
        const auto &data = static_cast<const StaticSolidArchiveVisual *>(entry.walk.visual)->Sprite();
        if (data.recordStride != kSpriteStride || data.records.size() < std::size_t{data.vertexCount} * kSpriteStride) {
            ++stats_.spritesSkipped;
            continue;
        }
        fv_shim::SpriteBatch batch;
        batch.material = OutputMaterial(entry.walk);
        batch.transform = PublicTransform(entry.iso);
        batch.lodLevel = entry.walk.lod;
        batch.lodFar = entry.walk.lodFar;
        batch.visible = entry.visible;
        batch.castsShadows = entry.castsShadows;
        batch.purpose = entry.purpose;
        batch.atlasColumns = data.hasAtlas ? (data.atlas & 0xFFFFu) : 1u;
        batch.atlasRows = data.hasAtlas ? (data.atlas >> 16u) : 1u;
        batch.flags = data.hasParams ? data.params[0] : 0u;
        std::memcpy(&batch.scale, &data.params[2], sizeof(float));
        batch.blockName = entry.block;
        batch.vertices.resize(data.vertexCount);
        for (std::uint32_t v = 0u; v < data.vertexCount; ++v) {
            const std::uint8_t *r = data.records.data() + std::size_t{v} * kSpriteStride;
            fv_shim::SpriteVertex &out = batch.vertices[v];
            std::memcpy(out.position, r, 12u);
            std::memcpy(&out.size, r + 12, 4u);
            std::memcpy(&out.frame, r + 16, 4u);
            std::memcpy(&out.extra, r + 20, 4u);
            std::memcpy(&out.color, r + 24, 4u);
        }
        out_.sprites.push_back(std::move(batch));
    }
    Lap("materials");
    // Lightmap block count: a shader of the corpus with flag 0x1000.
    constexpr std::uint32_t kShaderLightMap = 0x1000u;
    out_.instanceCorpus = walkCorpus_;
    for (std::size_t i = 0; i < walk_.size(); ++i) {
        if ((out_.materials[out_.instanceMaterials[i]].shaderFlags & kShaderLightMap) != 0u) {
            out_.corpora[static_cast<std::size_t>(walkCorpus_[i])].hasLightmap = true;
        }
    }
    CollectUvSets();
    Lap("lightmap data");
    return true;
}

}  // namespace

namespace fv_shim {

struct OverlayPrep {
    std::shared_ptr<MaterialOverlay> overlay = std::make_shared<MaterialOverlay>();
    std::unique_ptr<OverlayBuilder> builder = std::make_unique<OverlayBuilder>(*overlay);
    bool ok = false;
    std::chrono::steady_clock::duration spent{};
};

std::shared_ptr<OverlayPrep> PrepareMaterialOverlay(const std::string &packsDir, const std::vector<std::uint8_t> &scenario,
                                                    bool canonical) {
    const Clock::time_point start = Clock::now();
    auto prep = std::make_shared<OverlayPrep>();
    try {
        prep->ok = prep->builder->Prepare(packsDir, scenario, canonical);
    } catch (const std::bad_alloc &) {
        prep->builder->error = "out of memory";
    } catch (const std::exception &ex) {
        prep->builder->error = std::string("exception: ") + ex.what();
    }
    prep->spent = Clock::now() - start;
    ProfileLog("overlay: prepare (worker)", std::chrono::duration<double, std::milli>(prep->spent).count());
    return prep;
}

std::shared_ptr<const MaterialOverlay> BuildMaterialOverlay(const std::string &packsDir,
                                                            const std::vector<std::uint8_t> &scenario, bool canonical,
                                                            const fvx::PhysicsSandboxRenderScene &fvScene) {
    return FinishMaterialOverlay(PrepareMaterialOverlay(packsDir, scenario, canonical), fvScene);
}

std::shared_ptr<const MaterialOverlay> FinishMaterialOverlay(const std::shared_ptr<OverlayPrep> &prep,
                                                             const fvx::PhysicsSandboxRenderScene &fvScene) {
    const Clock::time_point start = Clock::now();
    const std::shared_ptr<MaterialOverlay> &overlay = prep->overlay;
    OverlayBuilder &builder = *prep->builder;
    bool ok = prep->ok;
    if (ok) {
        try {
            ok = builder.Finish(fvScene);
        } catch (const std::bad_alloc &) {
            ok = false;
            builder.error = "out of memory";
        } catch (const std::exception &ex) {
            ok = false;
            builder.error = std::string("exception: ") + ex.what();
        }
    }
    const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(prep->spent + (Clock::now() - start)).count();
    if (!ok) {
        *overlay = MaterialOverlay{};
        for (const auto &d : fvScene.diagnostics) {
            overlay->diagnostics.push_back({static_cast<std::uint32_t>(d.code), d.message});
        }
        overlay->diagnostics.push_back({kDiagnosticMaterialOverlay,
                                        "Material matching failed, FV materials are kept: " + builder.error +
                                                " (" + std::to_string(ms) + " ms; " + builder.StatsText() + "; " +
                                                builder.timing + ")"});
        return overlay;
    }
    overlay->applied = true;
    // FV's "collision-only object omitted" entries are replaced: those models are drawn now.
    for (const auto &d : fvScene.diagnostics) {
        const auto code = static_cast<std::uint32_t>(d.code);
        if (code != kMissingMaterial && code != kCollisionOnlySkipped) {
            overlay->diagnostics.push_back({code, d.message});
        }
    }
    for (const std::string &where : builder.dedicatedWithoutVisual) {
        overlay->diagnostics.push_back({kCollisionOnlySkipped, "collision-only object without visual: " + where});
    }
    std::size_t withoutPath = 0u;
    for (std::size_t i = 0; i < overlay->instanceMaterials.size(); ++i) {
        if (overlay->materials[overlay->instanceMaterials[i]].sourcePath.empty()) {
            ++withoutPath;
            overlay->diagnostics.push_back({kMissingMaterial, "visual has no material path (instance " +
                                                                      std::to_string(i) + ")"});
        }
    }
    overlay->diagnostics.push_back(
            {kDiagnosticMaterialOverlay,
             "Material matching: " + std::to_string(overlay->instanceMaterials.size()) + " instances, " +
                     std::to_string(withoutPath) + " without path, " + std::to_string(overlay->materials.size()) +
                     " materials, " + std::to_string(ms) + " ms; collision objects added: " +
                     std::to_string(builder.dedicatedModels) + " models, " +
                     std::to_string(overlay->extraInstances.size()) + " instances, " +
                     std::to_string(overlay->extraMeshes.size()) + " new meshes; " + builder.StatsText() + "; " +
                     builder.timing});
    return overlay;
}

}  // namespace fv_shim
