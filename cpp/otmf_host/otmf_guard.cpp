// Guarded calls into plugins (spec 6.6). Windows: every call runs inside __try/__except, so an access violation or a
// C++ exception thrown through the boundary only stops that plugin. Linux/Android: no SEH; the id of the plugin being
// called sits in an atomic, and a sigaction handler writes it to <data>/plugins/.crash (fd opened at start, write
// only) before the signal goes on, so the next start leaves that plugin out.
#include <atomic>
#include <cstring>

#include "imgui.h"
#include "imgui_internal.h"
#include "otmf_host.h"

#if defined(_WIN32)
#include <windows.h>
#else
#include <fcntl.h>
#include <signal.h>
#include <unistd.h>
#endif

namespace {

std::atomic<const char*> g_current{nullptr};

struct Current {
    const char* prev;
    explicit Current(const char* id) : prev(g_current.exchange(id)) {}
    ~Current() { g_current.store(prev); }
};

#if !defined(_WIN32)
int g_crash_fd = -1;
const int kSignals[] = {SIGSEGV, SIGBUS, SIGILL, SIGABRT};
struct sigaction g_old[4];

void onSignal(int sig, siginfo_t*, void*) {
    const char* id = g_current.load();
    if (id && g_crash_fd >= 0) {
        size_t n = 0;
        while (id[n] && n < 256) n++;
        ssize_t w = write(g_crash_fd, id, n);
        (void)w;
    }
    for (int i = 0; i < 4; i++)
        if (kSignals[i] == sig) sigaction(sig, &g_old[i], nullptr);
    raise(sig);
}
#endif

#if defined(_WIN32)
// No C++ objects with destructors in the __try functions (C2712).
int sehInfo(OtmfPluginInfoFn fn, const OtmfPluginInfo** out) {
    __try {
        *out = fn();
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
int sehInit(OtmfPluginInitFn fn, const OtmfHostApi* host, OtmfPluginCallbacks* out, int32_t* result) {
    __try {
        *result = fn(host, out);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
int sehVoid(void (*fn)(void)) {
    __try {
        fn();
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
int sehI32(void (*fn)(int32_t), int32_t v) {
    __try {
        fn(v);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
int sehEvent(void (*fn)(const OtmfEvent*), const OtmfEvent* e) {
    __try {
        fn(e);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
int sehFrame(void (*fn)(const OtmfFrameInfo*), const OtmfFrameInfo* f) {
    __try {
        fn(f);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
int sehCb(OtmfCallback fn, void* user) {
    __try {
        fn(user);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
int sehHttp(OtmfHttpCallback fn, void* user, const OtmfHttpResponse* r) {
    __try {
        fn(user, r);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
int sehViewImage(OtmfViewImageCallback fn, void* user, const OtmfViewImage* image) {
    __try {
        fn(user, image);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
int sehClipSaved(OtmfClipSavedCallback fn, void* user, const OtmfClipSaved* clip) {
    __try {
        fn(user, clip);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
int sehRecover(const ImGuiErrorRecoveryState* s) {
    __try {
        ImGui::ErrorRecoveryTryToRecoverState(s);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
#else
int sehInfo(OtmfPluginInfoFn fn, const OtmfPluginInfo** out) {
    *out = fn();
    return 1;
}
int sehInit(OtmfPluginInitFn fn, const OtmfHostApi* host, OtmfPluginCallbacks* out, int32_t* result) {
    *result = fn(host, out);
    return 1;
}
int sehVoid(void (*fn)(void)) {
    fn();
    return 1;
}
int sehI32(void (*fn)(int32_t), int32_t v) {
    fn(v);
    return 1;
}
int sehEvent(void (*fn)(const OtmfEvent*), const OtmfEvent* e) {
    fn(e);
    return 1;
}
int sehFrame(void (*fn)(const OtmfFrameInfo*), const OtmfFrameInfo* f) {
    fn(f);
    return 1;
}
int sehCb(OtmfCallback fn, void* user) {
    fn(user);
    return 1;
}
int sehHttp(OtmfHttpCallback fn, void* user, const OtmfHttpResponse* r) {
    fn(user, r);
    return 1;
}
int sehViewImage(OtmfViewImageCallback fn, void* user, const OtmfViewImage* image) {
    fn(user, image);
    return 1;
}
int sehClipSaved(OtmfClipSavedCallback fn, void* user, const OtmfClipSaved* clip) {
    fn(user, clip);
    return 1;
}
int sehRecover(const ImGuiErrorRecoveryState* s) {
    ImGui::ErrorRecoveryTryToRecoverState(s);
    return 1;
}
#endif

} // namespace

// Repairs ImGui's stacks (windows, IDs, styles, colours, fonts, clip rects ...) after a crash or when the call left
// something pushed, like Horizon's imguiGuardedCall (src/host/overlay.cpp).
int otmf_guarded_imgui(int (*call)(void*), void* ctx) {
    ImGuiContext* c = ImGui::GetCurrentContext();
    if (!c || !c->WithinFrameScope) return call(ctx);
    ImGuiErrorRecoveryState before;
    ImGui::ErrorRecoveryStoreState(&before);
    const int ok = call(ctx);
    ImGuiErrorRecoveryState after;
    ImGui::ErrorRecoveryStoreState(&after);
    if (!ok || std::memcmp(&before, &after, sizeof(before)) != 0) {
        if (!sehRecover(&before) && c->WithinFrameScope) ImGui::ErrorRecoveryTryToRecoverState(&c->StackSizesInNewFrame);
    }
    return ok;
}

extern "C" {

int32_t otmf_crash_marker_open(const char* path) {
#if defined(_WIN32)
    (void)path;
    return 1;
#else
    if (g_crash_fd >= 0) return 1;
    g_crash_fd = open(path, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0600);
    if (g_crash_fd < 0) return 0;
    struct sigaction sa;
    std::memset(&sa, 0, sizeof(sa));
    sa.sa_sigaction = &onSignal;
    sa.sa_flags = SA_SIGINFO | SA_ONSTACK;
    sigemptyset(&sa.sa_mask);
    for (int i = 0; i < 4; i++) sigaction(kSignals[i], &sa, &g_old[i]);
    return 1;
#endif
}

int32_t otmf_call_info(const char* id, OtmfPluginInfoFn fn, const OtmfPluginInfo** out) {
    Current cur(id);
    *out = nullptr;
    return sehInfo(fn, out);
}

int32_t otmf_call_init(const char* id, OtmfPluginInitFn fn, const OtmfHostApi* host, OtmfPluginCallbacks* out,
                       int32_t* result) {
    Current cur(id);
    *result = -1;
    return sehInit(fn, host, out, result);
}

int32_t otmf_call_void(const char* id, void (*fn)(void)) {
    Current cur(id);
    return sehVoid(fn);
}

int32_t otmf_call_i32(const char* id, void (*fn)(int32_t), int32_t value) {
    Current cur(id);
    return sehI32(fn, value);
}

int32_t otmf_call_event(const char* id, void (*fn)(const OtmfEvent*), const OtmfEvent* e) {
    Current cur(id);
    return sehEvent(fn, e);
}

int32_t otmf_call_frame(const char* id, void (*fn)(const OtmfFrameInfo*), const OtmfFrameInfo* f) {
    Current cur(id);
    return sehFrame(fn, f);
}

int32_t otmf_call_cb(const char* id, OtmfCallback fn, void* user) {
    Current cur(id);
    struct Ctx {
        OtmfCallback fn;
        void* user;
    } ctx{fn, user};
    return otmf_guarded_imgui([](void* p) {
        Ctx* c = static_cast<Ctx*>(p);
        return sehCb(c->fn, c->user);
    }, &ctx);
}

// HTTP answers, also from the network thread: no ImGui here.
int32_t otmf_call_http(const char* id, OtmfHttpCallback fn, void* user, const OtmfHttpResponse* r) {
    Current cur(id);
    return sehHttp(fn, user, r);
}

int32_t otmf_call_view_image(const char* id, OtmfViewImageCallback fn, void* user, const OtmfViewImage* image) {
    Current cur(id);
    return sehViewImage(fn, user, image);
}

int32_t otmf_call_clip_saved(const char* id, OtmfClipSavedCallback fn, void* user, const OtmfClipSaved* clip) {
    Current cur(id);
    return sehClipSaved(fn, user, clip);
}

int32_t otmf_call_draw(const char* id, void (*fn)(void)) {
    Current cur(id);
    return otmf_guarded_imgui([](void* p) { return sehVoid(reinterpret_cast<void (*)(void)>(p)); },
                              reinterpret_cast<void*>(fn));
}

} // extern "C"
