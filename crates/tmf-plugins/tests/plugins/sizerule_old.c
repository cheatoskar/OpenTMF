/* A plugin built against an older header: its callback table and car state end earlier (size rule, spec 6.2). */
#include <string.h>

#include "opentmf_plugin.h"

typedef struct OldCallbacks {
    uint32_t size;
    void (*shutdown)(void);
    void (*set_enabled)(int32_t enabled);
    void (*on_event)(const OtmfEvent* e);
    void (*draw_menu)(void);
} OldCallbacks;

typedef struct OldCarState {
    uint32_t size;
    uint32_t flags;
    int32_t player_index;
    int32_t race_time_ms;
} OldCarState;

static const OtmfHostApi* g_host;
static const char* g_result = "not run";
static int g_events;

static void on_event(const OtmfEvent* e) {
    struct {
        OldCarState s;
        unsigned char guard[64];
    } buf;
    int i;
    (void)e;
    g_events++;
    memset(&buf, 0, sizeof(buf));
    memset(buf.guard, 0xAB, sizeof(buf.guard));
    buf.s.size = sizeof(OldCarState);
    if (g_host->get_car_state(g_host->plugin, OTMF_CAR_FOLLOWED, (OtmfCarState*)&buf.s) != OTMF_OK) {
        g_result = "get_car_state failed";
        return;
    }
    for (i = 0; i < (int)sizeof(buf.guard); i++)
        if (buf.guard[i] != 0xAB) {
            g_result = "host wrote past the old car state";
            return;
        }
    if (buf.s.size != sizeof(OldCarState)) {
        g_result = "size not set to the old sizeof";
        return;
    }
    if (buf.s.race_time_ms != 12340) {
        g_result = "race time not filled";
        return;
    }
    g_result = "ok";
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, 0, "sizerule-old", "Old", "1.0.0",
                                     OTMF_CAP_GAME_EVENTS, 0, "test", "older header"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    OldCallbacks mine;
    uint32_t n, i;
    g_host = host;
    memset(&mine, 0, sizeof(mine));
    mine.size = sizeof(mine);
    mine.on_event = &on_event;
    /* otmf_fill_callbacks of the older header */
    n = out->size < mine.size ? out->size : mine.size;
    for (i = sizeof(uint32_t); i < n; i++) ((unsigned char*)out)[i] = ((const unsigned char*)&mine)[i];
    out->size = n;
    host->subscribe(host->plugin, 1u << OTMF_EVENT_CHECKPOINT);
    return 0;
}

OTMF_EXPORT const char* otmf_test_result(void) { return g_result; }
