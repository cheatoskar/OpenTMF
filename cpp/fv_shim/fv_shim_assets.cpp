// Whole-file reads from the installed Packs folder, kept for the lifetime of the process: FV, the vehicle
// loader, the camera loader and the material overlay each read the same .pak (up to 90 MB) per track.

#include "fv_shim_internal.h"

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <filesystem>
#include <map>
#include <mutex>
#include <thread>
#include <vector>

#include "platform/native/installed_pack_asset_source_internal.h"
#include "validation/api/borrowed_asset.h"

namespace fv = forevervalidator;

namespace fv_shim {

namespace {

struct Entry {
    std::uintmax_t size = 0u;
    std::filesystem::file_time_type mtime{};
    std::shared_ptr<const fv::AssetBytes> bytes;
};

std::mutex g_mutex;
std::map<std::string, Entry> g_files;
// One reader per file at a time: threads asking for the same pack while it is being read wait for it.
std::map<std::string, std::shared_ptr<std::mutex>> g_readLocks;

std::shared_ptr<const fv::AssetBytes> Find(const std::string &key, std::uintmax_t size,
                                           std::filesystem::file_time_type mtime) {
    std::lock_guard<std::mutex> lock(g_mutex);
    const auto it = g_files.find(key);
    if (it != g_files.end() && it->second.size == size && it->second.mtime == mtime) return it->second.bytes;
    return nullptr;
}

// A plain pack name such as "Stadium.pak"; anything else goes through FV's own path checks.
bool IsPlainFileName(const std::string &id) {
    return !id.empty() && id.find_first_of("/\\:") == std::string::npos && id.find("..") == std::string::npos;
}

// Reads a large file with several threads: a 90 MB pack read in one go is the longest step of a track load.
bool ReadParallel(const std::filesystem::path &path, std::uintmax_t size, fv::AssetBytes &out) {
    constexpr unsigned kThreads = 4u;
    out.resize(static_cast<std::size_t>(size));
    std::vector<std::thread> workers;
    std::atomic<bool> ok{true};
    const std::uintmax_t slice = (size + kThreads - 1u) / kThreads;
    for (unsigned t = 0u; t < kThreads; ++t) {
        const std::uintmax_t begin = t * slice;
        const std::uintmax_t end = std::min<std::uintmax_t>(size, begin + slice);
        if (begin >= end) break;
        workers.emplace_back([&, begin, end] {
#ifdef _WIN32
            std::FILE *file = _wfopen(path.c_str(), L"rb");
#else
            std::FILE *file = std::fopen(path.c_str(), "rb");
#endif
            bool good = file != nullptr;
            if (good) {
                std::setvbuf(file, nullptr, _IONBF, 0);
#ifdef _WIN32
                good = _fseeki64(file, static_cast<__int64>(begin), SEEK_SET) == 0;
#else
                good = fseeko(file, static_cast<off_t>(begin), SEEK_SET) == 0;
#endif
                good = good && std::fread(out.data() + begin, 1u, static_cast<std::size_t>(end - begin), file) == end - begin;
                std::fclose(file);
            }
            if (!good) ok = false;
        });
    }
    for (std::thread &w : workers) w.join();
    return ok.load();
}

}  // namespace

fv::Result<std::shared_ptr<const fv::AssetBytes>> ReadPackCached(const fv::native_detail::InstalledPackRoot &root,
                                                                 const std::string &id) {
    using Out = fv::Result<std::shared_ptr<const fv::AssetBytes>>;
    const std::filesystem::path path = std::filesystem::u8path(root.canonicalPath) / std::filesystem::u8path(id);
    std::error_code ec;
    const std::uintmax_t size = std::filesystem::file_size(path, ec);
    const std::filesystem::file_time_type mtime = ec ? std::filesystem::file_time_type{} : std::filesystem::last_write_time(path, ec);
    const bool known = !ec;
    const std::string key = root.canonicalPath + "|" + id;
    std::unique_lock<std::mutex> reading;
    if (known) {
        if (auto hit = Find(key, size, mtime)) return Out::Success(std::move(hit));
        std::shared_ptr<std::mutex> readLock;
        {
            std::lock_guard<std::mutex> lock(g_mutex);
            auto &slot = g_readLocks[key];
            if (!slot) slot = std::make_shared<std::mutex>();
            readLock = slot;
        }
        reading = std::unique_lock<std::mutex>(*readLock);
        if (auto hit = Find(key, size, mtime)) return Out::Success(std::move(hit));
    }
    fv::AssetRequest request;
    request.logicalIdentifier = id;
    ProfileTimer timer;
    constexpr std::uintmax_t kParallelFrom = 8u << 20;
    std::shared_ptr<const fv::AssetBytes> bytes;
    if (known && size >= kParallelFrom && IsPlainFileName(id)) {
        auto big = std::make_shared<fv::AssetBytes>();
        if (ReadParallel(path, size, *big)) bytes = std::move(big);
    }
    if (!bytes) {
        fv::Result<fv::AssetBytes> read = fv::native_detail::ReadInstalledPackAsset(root, request);
        if (!read) return Out::Failure(std::move(read).Error());
        bytes = std::make_shared<const fv::AssetBytes>(std::move(read).Value());
    }
    if (ProfileEnabled()) {
        std::fprintf(stderr, "[fv-prof]   read %s: %.1f ms, %zu bytes\n", id.c_str(), timer.Peek(), bytes->size());
    }
    if (known) {
        std::lock_guard<std::mutex> lock(g_mutex);
        g_files[key] = Entry{size, mtime, bytes};
    }
    return Out::Success(std::move(bytes));
}

fv::AssetProvider CachedPackProvider(const fv::native_detail::InstalledPackRoot &root) {
    return [root](const fv::AssetRequest &request) -> fv::Result<fv::AssetBytes> {
        auto cached = ReadPackCached(root, request.logicalIdentifier);
        if (!cached) return fv::Result<fv::AssetBytes>::Failure(std::move(cached).Error());
        fv::detail::BorrowedAsset &borrow = fv::detail::Borrowed();
        if (borrow.accept && cached.Value()->size() >= (1u << 20)) {
            borrow.bytes = cached.Value();
            return fv::Result<fv::AssetBytes>::Success(fv::AssetBytes{});
        }
        return fv::Result<fv::AssetBytes>::Success(*cached.Value());
    };
}

}  // namespace fv_shim
