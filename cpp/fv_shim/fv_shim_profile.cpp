// Load-time diagnostics, off unless an environment variable is set:
//   TMF_FV_PROFILE=1  stage timings and every asset read on stderr
//   TMF_FV_SAMPLE=<text>  stack sampler for the stages whose name contains <text> (1 = all), one stage at a time
//                         (needs a shim built with debug info, see scripts/build-fv.ps1 -Symbols)

#include "fv_shim_internal.h"

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <string>
#include <thread>
#include <vector>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <dbghelp.h>
#endif

namespace fv_shim {

namespace {
bool EnvOn(const char *name) noexcept {
    const char *v = std::getenv(name);
    return v != nullptr && *v != '\0' && std::strcmp(v, "0") != 0;
}
}  // namespace

bool ProfileEnabled() noexcept {
    static const bool on = EnvOn("TMF_FV_PROFILE") || EnvOn("TMF_FV_SAMPLE");
    return on;
}

void ProfileLog(const char *what, double ms) noexcept {
    if (ProfileEnabled()) std::fprintf(stderr, "[fv-prof] %-34s %9.1f ms\n", what, ms);
}

#ifdef _WIN32

namespace {

constexpr int kMaxFrames = 96;
using Stack = std::vector<DWORD64>;

bool SamplingEnabled(const char *stage) noexcept {
    static const char *filter = EnvOn("TMF_FV_SAMPLE") ? std::getenv("TMF_FV_SAMPLE") : nullptr;
    return filter != nullptr && (std::strcmp(filter, "1") == 0 || std::strstr(stage, filter) != nullptr);
}

// dbghelp is single-threaded and a suspended thread may hold the heap lock: sample one stage at a time.
std::atomic<bool> g_sampling{false};

void EnsureSymbols() {
    static std::once_flag once;
    std::call_once(once, [] {
        SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS | SYMOPT_LOAD_LINES);
        HMODULE self = nullptr;
        GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                           reinterpret_cast<LPCSTR>(&EnsureSymbols), &self);
        char path[MAX_PATH] = {};
        GetModuleFileNameA(self, path, MAX_PATH);
        if (char *slash = std::strrchr(path, '\\')) *slash = '\0';
        SymInitialize(GetCurrentProcess(), path, TRUE);
    });
}

std::string Resolve(DWORD64 address) {
    alignas(SYMBOL_INFO) char buffer[sizeof(SYMBOL_INFO) + 512] = {};
    auto *symbol = reinterpret_cast<SYMBOL_INFO *>(buffer);
    symbol->SizeOfStruct = sizeof(SYMBOL_INFO);
    symbol->MaxNameLen = 511;
    DWORD64 displacement = 0;
    if (SymFromAddr(GetCurrentProcess(), address, &displacement, symbol)) return symbol->Name;
    char fallback[32];
    std::snprintf(fallback, sizeof fallback, "0x%llx", static_cast<unsigned long long>(address));
    return fallback;
}

}  // namespace

struct SampleScope::Impl {
    std::string name;
    HANDLE target = nullptr;
    std::atomic<bool> stop{false};
    std::thread worker;
    std::vector<Stack> samples;
    std::chrono::steady_clock::time_point start = std::chrono::steady_clock::now();

    void Run() {
        while (!stop.load(std::memory_order_relaxed)) {
            std::this_thread::sleep_for(std::chrono::microseconds(500));
            if (SuspendThread(target) == static_cast<DWORD>(-1)) continue;
            CONTEXT context = {};
            context.ContextFlags = CONTEXT_FULL;
            Stack frames;
            frames.reserve(kMaxFrames);
            if (GetThreadContext(target, &context)) {
                STACKFRAME64 frame = {};
                frame.AddrPC.Offset = context.Rip;
                frame.AddrFrame.Offset = context.Rbp;
                frame.AddrStack.Offset = context.Rsp;
                frame.AddrPC.Mode = frame.AddrFrame.Mode = frame.AddrStack.Mode = AddrModeFlat;
                while (static_cast<int>(frames.size()) < kMaxFrames &&
                       StackWalk64(IMAGE_FILE_MACHINE_AMD64, GetCurrentProcess(), target, &frame, &context, nullptr,
                                   SymFunctionTableAccess64, SymGetModuleBase64, nullptr) &&
                       frame.AddrPC.Offset != 0) {
                    frames.push_back(frame.AddrPC.Offset);
                }
            }
            ResumeThread(target);
            if (!frames.empty()) samples.push_back(std::move(frames));
        }
    }
};

SampleScope::SampleScope(const char *name) {
    if (!SamplingEnabled(name) || g_sampling.exchange(true)) return;
    EnsureSymbols();
    impl_ = new Impl;
    impl_->name = name;
    DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &impl_->target,
                    THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, FALSE, 0);
    impl_->worker = std::thread([impl = impl_] { impl->Run(); });
}

SampleScope::~SampleScope() {
    if (impl_ == nullptr) return;
    impl_->stop = true;
    impl_->worker.join();
    CloseHandle(impl_->target);
    const double ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - impl_->start).count();
    std::map<DWORD64, std::string> names;
    std::map<std::string, int> inclusive, self;
    std::map<std::string, std::map<std::string, int>> callers;
    for (const Stack &stack : impl_->samples) {
        std::vector<const std::string *> seen;
        for (std::size_t i = 0; i < stack.size(); ++i) {
            auto it = names.find(stack[i]);
            if (it == names.end()) it = names.emplace(stack[i], Resolve(stack[i])).first;
            const std::string &fn = it->second;
            if (i == 0) {
                ++self[fn];
                if (stack.size() > 2) {
                    for (std::size_t up = 1; up < stack.size() && up <= 3; ++up) {
                        auto c = names.find(stack[up]);
                        if (c == names.end()) c = names.emplace(stack[up], Resolve(stack[up])).first;
                        ++callers[fn][c->second + (up > 1 ? " <- up" + std::to_string(up) : "")];
                    }
                }
            }
            if (std::find_if(seen.begin(), seen.end(), [&](const std::string *s) { return *s == fn; }) == seen.end()) {
                seen.push_back(&fn);
                ++inclusive[fn];
            }
        }
    }
    const auto print = [&](const char *title, const std::map<std::string, int> &counts, std::size_t limit) {
        std::vector<std::pair<std::string, int>> rows(counts.begin(), counts.end());
        std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second > b.second; });
        std::fprintf(stderr, "[fv-sample] %s: %s (%zu samples, %.0f ms)\n", impl_->name.c_str(), title,
                     impl_->samples.size(), ms);
        for (std::size_t i = 0; i < rows.size() && i < limit; ++i) {
            std::string label = rows[i].first.substr(0, 150);
            std::fprintf(stderr, "[fv-sample]   %5.1f%% %6.0f ms  %s\n",
                         100.0 * rows[i].second / std::max<std::size_t>(1, impl_->samples.size()),
                         ms * rows[i].second / std::max<std::size_t>(1, impl_->samples.size()), label.c_str());
        }
    };
    print("inclusive", inclusive, 60);
    print("self", self, 30);
    {
        std::vector<std::pair<std::string, int>> rows(self.begin(), self.end());
        std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second > b.second; });
        for (std::size_t i = 0; i < rows.size() && i < 6; ++i) {
            std::fprintf(stderr, "[fv-sample] callers of %s:\n", rows[i].first.c_str());
            std::vector<std::pair<std::string, int>> up(callers[rows[i].first].begin(), callers[rows[i].first].end());
            std::sort(up.begin(), up.end(), [](const auto &a, const auto &b) { return a.second > b.second; });
            for (std::size_t j = 0; j < up.size() && j < 8; ++j) {
                std::fprintf(stderr, "[fv-sample]     %4d  %s\n", up[j].second, up[j].first.substr(0, 130).c_str());
            }
        }
    }
    delete impl_;
}

#else

struct SampleScope::Impl {};
SampleScope::SampleScope(const char *) {}
SampleScope::~SampleScope() = default;

#endif

}  // namespace fv_shim
