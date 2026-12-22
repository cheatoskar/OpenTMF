/* A plugin built against a newer header: more callbacks, a longer car state and a host table entry the host does
 * not have yet (size rule, spec 6.2). */
#include <stddef.h>
#include <string.h>

#include "opentmf_plugin.h"

typedef struct NewCallbacks {
    OtmfPluginCallbacks base;
    void (*on_future)(void);
    void (*on_future2)(int32_t);
} NewCallbacks;

typedef struct NewCarState {
    OtmfCarState base;
    float future_a;
    int32_t future_b;
} NewCarState;

typedef struct NewHostApi {
    OtmfHostApi base;
    void (*future_fn)(OtmfPluginHandle);
} NewHostApi;

static const OtmfHostApi* g_host;
static const char* g_result = "not run";

static void future(void) {}
static void future2(int32_t v) { (void)v; }

static void on_event(const OtmfEvent* e) {
    NewCarState s;
    (void)e;
    memset(&s, 0, sizeof(s));
    s.base.size = sizeof(s);
    s.future_a = 7.5f;
    s.future_b = 4242;
    if (g_host->get_car_state(g_host->plugin, OTMF_CAR_FOLLOWED, &s.base) != OTMF_OK) {
        g_result = "get_car_state failed";
        return;
    }
    if (s.base.size != sizeof(OtmfCarState)) {
        g_result = "size not set to the host's sizeof";
        return;
    }
    if (s.future_a != 7.5f || s.future_b != 4242) {
        g_result = "host wrote past its own car state";
        return;
    }
    if (s.base.race_time_ms != 12340) {
        g_result = "race time not filled";
        return;
    }
    g_result = "ok";
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR + 1, "sizerule-new", "New",
                                     "1.0.0", OTMF_CAP_GAME_EVENTS, 0, "test", "newer header"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    NewCallbacks mine;
    uint32_t n, i;
    g_host = host;
    if (!OTMF_HAS(OtmfHostApi, host, disable_self)) g_result = "host table too short";
    if (host->size >= offsetof(NewHostApi, future_fn) + sizeof(void*)) {
        g_result = "host claims an entry it cannot have";
        return 1;
    }
    memset(&mine, 0, sizeof(mine));
    mine.base.size = sizeof(mine);
    mine.base.on_event = &on_event;
    mine.on_future = &future;
    mine.on_future2 = &future2;
    n = out->size < mine.base.size ? out->size : mine.base.size;
    for (i = sizeof(uint32_t); i < n; i++) ((unsigned char*)out)[i] = ((const unsigned char*)&mine)[i];
    out->size = n;
    host->subscribe_ex(host->plugin, OTMF_EVENT_BIT(OTMF_EVENT_CHECKPOINT), 0);
    return 0;
}

OTMF_EXPORT const char* otmf_test_result(void) { return g_result; }
