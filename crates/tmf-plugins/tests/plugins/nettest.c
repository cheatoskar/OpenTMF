/* Calls http_* and the control functions on request of tests/net.rs and records the answers per slot. */
#include <stdio.h>
#include <string.h>

#include "opentmf_plugin.h"

static const OtmfHostApi* g_host;
static char g_slots[64][512];
static volatile int g_done[64];

static void on_http(void* user, const OtmfHttpResponse* r) {
    int slot = (int)(intptr_t)user;
    const char* loc = "";
    uint32_t i;
    if (slot < 0 || slot >= 64) return;
    for (i = 0; i < r->header_count; i++)
        if (strcmp(r->headers[i].name, "location") == 0) loc = r->headers[i].value;
    snprintf(g_slots[slot], sizeof g_slots[slot], "%d %u %u %u %s|%.*s|%s", r->status, r->body_len, r->waited_ms, r->redirects,
             r->final_url, (int)(r->body_len < 40 ? r->body_len : 40), r->body ? (const char*)r->body : "", loc);
    g_done[slot] = 1;
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, 0, "nettest", "Net test", "1.0.0",
                                     OTMF_CAP_GAME_EVENTS | OTMF_CAP_GAME_CONTROL | OTMF_CAP_NETWORK, 0, "test", "http and control"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    OtmfPluginCallbacks mine = {0};
    g_host = host;
    mine.size = sizeof(mine);
    otmf_fill_callbacks(out, &mine);
    return 0;
}

OTMF_EXPORT int32_t otmf_test_request(const char* method, const char* url, uint32_t flags, int32_t slot, uint32_t timeout_ms,
                                      uint64_t* id) {
    OtmfHttpRequest req;
    static const OtmfHttpHeader h[] = {{"Accept", "*/*"}};
    memset(&req, 0, sizeof req);
    req.size = sizeof req;
    req.method = method;
    req.url = url;
    req.headers = h;
    req.header_count = 1;
    req.flags = flags;
    req.timeout_ms = timeout_ms;
    g_done[slot] = 0;
    g_slots[slot][0] = 0;
    return g_host->http_request(g_host->plugin, &req, &on_http, (void*)(intptr_t)slot, id);
}

OTMF_EXPORT int32_t otmf_test_bad_header(const char* url) {
    OtmfHttpRequest req;
    static const OtmfHttpHeader h[] = {{"User-Agent", "x"}};
    uint64_t id = 0;
    memset(&req, 0, sizeof req);
    req.size = sizeof req;
    req.method = "GET";
    req.url = url;
    req.headers = h;
    req.header_count = 1;
    return g_host->http_request(g_host->plugin, &req, &on_http, (void*)(intptr_t)63, &id);
}

OTMF_EXPORT int32_t otmf_test_done(int32_t slot) { return g_done[slot]; }
OTMF_EXPORT const char* otmf_test_slot(int32_t slot) { return g_slots[slot]; }

/* Blocking request; returns the status, writes "status bytes" to the slot. */
OTMF_EXPORT int32_t otmf_test_sync(const char* url, int32_t slot) {
    OtmfHttpRequest req;
    OtmfHttpResponse* r = NULL;
    OtmfResult res;
    int32_t status;
    memset(&req, 0, sizeof req);
    req.size = sizeof req;
    req.method = "GET";
    req.url = url;
    res = g_host->http_request_sync(g_host->plugin, &req, &r);
    if (res != OTMF_OK || !r) return -1000 + res;
    status = r->status;
    snprintf(g_slots[slot], sizeof g_slots[slot], "%d %u", r->status, r->body_len);
    g_done[slot] = 1;
    g_host->http_free_response(g_host->plugin, r);
    return status;
}

OTMF_EXPORT void otmf_test_cancel(uint64_t id) { g_host->http_cancel(g_host->plugin, id); }
OTMF_EXPORT void otmf_test_cancel_all(void) { g_host->http_cancel_all(g_host->plugin); }
OTMF_EXPORT int32_t otmf_test_play(const char* path, uint32_t flags) { return g_host->play_map_file(g_host->plugin, path, flags); }
OTMF_EXPORT int32_t otmf_test_return(void) { return g_host->return_to_menu(g_host->plugin); }
OTMF_EXPORT int32_t otmf_test_save(const char* name) { return g_host->save_replay(g_host->plugin, name); }
OTMF_EXPORT int32_t otmf_test_allowed(void) { return g_host->actions_allowed(g_host->plugin); }
OTMF_EXPORT const char* otmf_test_data(void) { return g_host->data_folder(g_host->plugin); }
