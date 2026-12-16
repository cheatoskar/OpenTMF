// Disk cache of the plaintext of FV's encrypted static-solid payloads (Blowfish + inflate dominate the load of a
// stadium track). Keyed by a hash of the encrypted payload itself, so a changed pack never yields stale data;
// every entry carries a hash of its plaintext, so a truncated or damaged entry is a miss.
//
// Layout: <dir>/seg/<name>.fvs holds plaintexts back to back, <name>.fvi holds one fixed-size record per
// plaintext (key, hash, offset). A process appends to its own segment pair only; all pairs are indexed when the
// first payload is requested. Opening one file per payload (the first layout, <dir>/*.fvd) cost ~0.2 s of a
// 1 s track load on Windows, so those files are only a fallback and get copied into a segment when hit.

#include "fv_shim_internal.h"

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <map>
#include <memory>
#include <mutex>
#include <tuple>
#include <vector>

#ifdef _WIN32
#include <process.h>
#define FV_GETPID _getpid
#else
#include <unistd.h>
#define FV_GETPID getpid
#endif

#include "format/static_solid/static_solid_decoded_cache.h"

namespace fv_shim {

namespace {

constexpr std::uint32_t kLegacyMagic = 0x31445646u;  // "FVD1"
constexpr std::uint32_t kIndexMagic = 0x31495646u;   // "FVI1"
constexpr std::uint32_t kFormat = 1u;

struct Header {
    std::uint32_t magic = kLegacyMagic;
    std::uint32_t format = kFormat;
    std::uint64_t rawHash = 0u;
    std::uint64_t rawCount = 0u;
    std::uint64_t plainHash = 0u;
    std::uint64_t plainCount = 0u;
};

struct IndexRecord {
    Header header;
    std::uint64_t offset = 0u;
};

using Key = std::tuple<std::uint64_t, std::uint64_t, std::uint64_t>;  // raw hash, raw count, plain count

struct Segment {
    std::mutex mutex;
    std::FILE *file = nullptr;
};

struct Where {
    Segment *segment = nullptr;
    std::uint64_t offset = 0u;
    std::uint64_t plainHash = 0u;
};

std::mutex g_mutex;  // g_dir, g_index, g_segments, g_scanned
std::filesystem::path g_dir;
std::map<Key, Where> g_index;
std::vector<std::unique_ptr<Segment>> g_segments;
bool g_scanned = false;

std::mutex g_writeMutex;  // everything below
std::FILE *g_data = nullptr;
std::FILE *g_indexFile = nullptr;
std::filesystem::path g_dataPath;
Segment *g_writerSegment = nullptr;
std::uint64_t g_dataSize = 0u;
bool g_writeFailed = false;

std::FILE *OpenFile(const std::filesystem::path &path, bool write) {
#ifdef _WIN32
    return _wfopen(path.c_str(), write ? L"wb" : L"rb");
#else
    return std::fopen(path.c_str(), write ? "wb" : "rb");
#endif
}

// Four independent multiply-xor lanes over 32-byte blocks; not cryptographic, only to detect changed data.
std::uint64_t HashBytes(const unsigned char *data, std::size_t count) {
    constexpr std::uint64_t k1 = 0x9E3779B97F4A7C15ull;
    constexpr std::uint64_t k2 = 0xC2B2AE3D27D4EB4Full;
    std::uint64_t lane[4] = {k1, k2, k1 ^ 0x1234567ull, k2 ^ 0x7654321ull};
    std::size_t i = 0u;
    for (; i + 32u <= count; i += 32u) {
        std::uint64_t w[4];
        std::memcpy(w, data + i, 32u);
        for (int l = 0; l < 4; ++l) {
            lane[l] = (lane[l] ^ w[l]) * k1;
            lane[l] ^= lane[l] >> 29;
        }
    }
    std::uint64_t tail = count;
    for (; i < count; ++i) tail = (tail ^ data[i]) * k2;
    std::uint64_t h = tail;
    for (int l = 0; l < 4; ++l) {
        h = (h ^ lane[l]) * k2;
        h ^= h >> 32;
    }
    return h;
}

std::filesystem::path LegacyFileFor(const Key &key) {
    char name[96];
    std::snprintf(name, sizeof(name), "%016llx-%llx-%llx.fvd", static_cast<unsigned long long>(std::get<0>(key)),
                  static_cast<unsigned long long>(std::get<1>(key)), static_cast<unsigned long long>(std::get<2>(key)));
    return g_dir / name;
}

// Caller holds g_mutex.
void ScanSegments() {
    g_scanned = true;
    std::error_code ec;
    std::vector<std::filesystem::path> indexes;
    for (std::filesystem::directory_iterator it(g_dir / "seg", ec), end; !ec && it != end; it.increment(ec)) {
        if (it->path().extension() == ".fvi") indexes.push_back(it->path());
    }
    // Names start with the creation time: the newest record of a key wins, so a rewritten entry replaces a damaged one.
    std::sort(indexes.begin(), indexes.end());
    for (const std::filesystem::path &index : indexes) {
        std::filesystem::path data = index;
        data.replace_extension(".fvs");
        std::error_code sizeEc;
        const std::uintmax_t dataSize = std::filesystem::file_size(data, sizeEc);
        const std::uintmax_t indexSize = sizeEc ? 0u : std::filesystem::file_size(index, sizeEc);
        if (sizeEc || indexSize < sizeof(IndexRecord)) continue;
        std::vector<IndexRecord> records(static_cast<std::size_t>(indexSize / sizeof(IndexRecord)));
        std::FILE *file = OpenFile(index, false);
        if (file == nullptr) continue;
        const std::size_t read = std::fread(records.data(), sizeof(IndexRecord), records.size(), file);
        std::fclose(file);
        records.resize(read);
        std::FILE *dataFile = OpenFile(data, false);
        if (dataFile == nullptr) continue;
        std::setvbuf(dataFile, nullptr, _IONBF, 0);
        auto segment = std::make_unique<Segment>();
        segment->file = dataFile;
        for (const IndexRecord &r : records) {
            if (r.header.magic != kIndexMagic || r.header.format != kFormat) break;
            if (r.offset + r.header.plainCount > dataSize) continue;
            g_index[Key{r.header.rawHash, r.header.rawCount, r.header.plainCount}] =
                    Where{segment.get(), r.offset, r.header.plainHash};
        }
        g_segments.push_back(std::move(segment));
    }
}

bool ReadSegment(const Where &where, unsigned char *out, unsigned long count) {
    std::lock_guard<std::mutex> lock(where.segment->mutex);
#ifdef _WIN32
    const bool seeked = _fseeki64(where.segment->file, static_cast<__int64>(where.offset), SEEK_SET) == 0;
#else
    const bool seeked = fseeko(where.segment->file, static_cast<off_t>(where.offset), SEEK_SET) == 0;
#endif
    return seeked &&
           std::fread(out, 1u, count, where.segment->file) == count;
}

bool LoadLegacy(const Key &key, unsigned char *out, unsigned long count) {
    std::FILE *file = OpenFile(LegacyFileFor(key), false);
    if (file == nullptr) return false;
    Header got;
    bool ok = std::fread(&got, sizeof(got), 1u, file) == 1u && got.magic == kLegacyMagic && got.format == kFormat &&
              got.rawHash == std::get<0>(key) && got.rawCount == std::get<1>(key) && got.plainCount == count &&
              std::fread(out, 1u, count, file) == count;
    if (ok) {
        unsigned char extra = 0u;
        ok = std::fread(&extra, 1u, 1u, file) == 0u && HashBytes(out, count) == got.plainHash;
    }
    std::fclose(file);
    return ok;
}

void Append(const Key &key, const unsigned char *bytes, unsigned long count) {
    std::lock_guard<std::mutex> write(g_writeMutex);
    if (g_writeFailed) return;
    {
        std::lock_guard<std::mutex> lock(g_mutex);
        if (g_index.count(key) != 0u) return;
    }
    if (g_data == nullptr) {
        std::error_code ec;
        const std::filesystem::path dir = g_dir / "seg";
        std::filesystem::create_directories(dir, ec);
        char name[64];
        std::snprintf(name, sizeof(name), "%llx-%x",
                      static_cast<unsigned long long>(
                              std::chrono::system_clock::now().time_since_epoch().count() / 1000),
                      static_cast<unsigned>(FV_GETPID()));
        g_dataPath = dir / (std::string(name) + ".fvs");
        std::filesystem::path indexPath = dir / (std::string(name) + ".fvi");
        g_data = OpenFile(g_dataPath, true);
        g_indexFile = g_data != nullptr ? OpenFile(indexPath, true) : nullptr;
        if (g_data == nullptr || g_indexFile == nullptr) {
            if (g_data != nullptr) std::fclose(g_data);
            g_data = g_indexFile = nullptr;
            g_writeFailed = true;
            return;
        }
        g_dataSize = 0u;
        auto segment = std::make_unique<Segment>();
        segment->file = OpenFile(g_dataPath, false);
        if (segment->file == nullptr) {
            g_writeFailed = true;
            return;
        }
        std::setvbuf(segment->file, nullptr, _IONBF, 0);
        std::lock_guard<std::mutex> lock(g_mutex);
        g_writerSegment = segment.get();
        g_segments.push_back(std::move(segment));
    }
    IndexRecord record;
    record.header.magic = kIndexMagic;
    record.header.rawHash = std::get<0>(key);
    record.header.rawCount = std::get<1>(key);
    record.header.plainHash = HashBytes(bytes, count);
    record.header.plainCount = count;
    record.offset = g_dataSize;
    // The index record goes in only after its data is flushed, so a reader never sees a record without data.
    if (std::fwrite(bytes, 1u, count, g_data) != count || std::fflush(g_data) != 0 ||
        std::fwrite(&record, sizeof(record), 1u, g_indexFile) != 1u || std::fflush(g_indexFile) != 0) {
        g_writeFailed = true;
        return;
    }
    g_dataSize += count;
    std::lock_guard<std::mutex> lock(g_mutex);
    g_index.emplace(key, Where{g_writerSegment, record.offset, record.header.plainHash});
}

bool Load(const unsigned char *raw, unsigned long rawCount, unsigned char *out, unsigned long count) {
    const Key key{HashBytes(raw, rawCount), rawCount, count};
    Where where;
    {
        std::lock_guard<std::mutex> lock(g_mutex);
        if (!g_scanned) ScanSegments();
        const auto it = g_index.find(key);
        if (it != g_index.end()) where = it->second;
    }
    if (where.segment != nullptr) {
        if (ReadSegment(where, out, count) && HashBytes(out, count) == where.plainHash) return true;
        // Damaged entry: forget it so the decoded payload is appended again.
        std::lock_guard<std::mutex> lock(g_mutex);
        g_index.erase(key);
    }
    if (!LoadLegacy(key, out, count)) return false;
    Append(key, out, count);
    return true;
}

void Store(const unsigned char *raw, unsigned long rawCount, const unsigned char *bytes, unsigned long count) {
    Append(Key{HashBytes(raw, rawCount), rawCount, count}, bytes, count);
}

}  // namespace

bool SetDecodedCacheDir(const std::string &dir) {
    std::lock_guard<std::mutex> write(g_writeMutex);
    std::lock_guard<std::mutex> lock(g_mutex);
    StaticSolidDecodedCacheHooks &hooks = StaticSolidDecodedCache();
    if (dir.empty() || std::getenv("TMF_FV_NO_DECODED_CACHE") != nullptr) {
        hooks.load = nullptr;
        hooks.store = nullptr;
        return true;
    }
    std::error_code ec;
    const std::filesystem::path path = std::filesystem::u8path(dir);
    std::filesystem::create_directories(path, ec);
    if (ec) return false;
    if (g_dir != path) {
        g_dir = path;
        g_scanned = false;
        g_index.clear();
        if (g_data != nullptr) std::fclose(g_data);
        if (g_indexFile != nullptr) std::fclose(g_indexFile);
        g_data = g_indexFile = nullptr;
        g_writerSegment = nullptr;
        g_writeFailed = false;
    }
    hooks.load = Load;
    hooks.store = Store;
    return true;
}

}  // namespace fv_shim
