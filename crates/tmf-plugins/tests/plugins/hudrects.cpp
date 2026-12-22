// Draws the outlines of get_hud_rects (ABI 1.1) from draw_overlay; tests/hud.rs reads them through the export, and a run
// of the client with this plugin shows whether they match the picture.
#include "imgui.h"
#include "opentmf_imgui.h"

static const OtmfHostApi* g_host;
static bool g_ui;

static void drawOverlay() {
    if (!g_ui) return;
    OtmfHudRect r[32];
    int32_t n = g_host->get_hud_rects(g_host->plugin, r, 32);
    if (n > 32) n = 32;
    for (int32_t i = 0; i < n; i++) {
        const ImU32 c = r[i].kind == OTMF_HUD_TOUCH ? IM_COL32(0, 255, 255, 255) : IM_COL32(255, 0, 255, 255);
        ImGui::GetForegroundDrawList()->AddRect(ImVec2(r[i].x, r[i].y), ImVec2(r[i].x + r[i].w, r[i].y + r[i].h), c, 0.0f, 0, 2.0f);
    }
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "hudrects", "HUD rects", "1.0.0",
                                     OTMF_CAP_OVERLAY, OTMF_FLAG_LIVE_TOGGLE, "test", "get_hud_rects"};

extern "C" OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

extern "C" OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    if (!OTMF_HAS(OtmfHostApi, host, get_hud_rects)) return 1;
    g_host = host;
    g_ui = otmf_imgui_attach(host);
    OtmfPluginCallbacks mine = {};
    mine.size = sizeof(mine);
    mine.draw_overlay = &drawOverlay;
    otmf_fill_callbacks(out, &mine);
    return 0;
}

extern "C" OTMF_EXPORT int32_t otmf_test_rects(OtmfHudRect* out, int32_t capacity) {
    return g_host->get_hud_rects(g_host->plugin, out, capacity);
}
