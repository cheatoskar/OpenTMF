// A plugin with its own ImGui window on the blurred frame (OtmfStyle::menu_blur) from draw_overlay, drawn as TMVS draws
// its F8 window (menu.cpp:3406 and glass(), menu.cpp:4112). F8 opens and closes it. tests/glass.rs drives it.
#include "imgui.h"
#include "imgui_internal.h"
#include "opentmf_imgui.h"

static const OtmfHostApi* g_host;
static bool g_ui, g_open;

static void drawOverlay() {
    if (!g_ui || !g_open) return;
    const OtmfStyle* style = g_host->style();
    const ImVec2 d = ImGui::GetIO().DisplaySize;
    ImGui::SetNextWindowPos(ImVec2(d.x * 0.05f, d.y * 0.05f));
    ImGui::SetNextWindowSize(ImVec2(d.x * 0.6f, d.y * 0.9f));
    ImGui::PushStyleColor(ImGuiCol_WindowBg, ImVec4(0.0f, 0.0f, 0.0f, 0.0f));
    const bool open = ImGui::Begin("Glass window", nullptr, ImGuiWindowFlags_NoSavedSettings | ImGuiWindowFlags_NoTitleBar);
    ImGui::PopStyleColor();
    if (open) {
        ImGuiWindow* w = ImGui::GetCurrentWindow();
        const ImVec2 a = w->Pos, b(a.x + w->Size.x, a.y + w->Size.y);
        if (style->menu_blur)
            w->DrawList->AddImage(static_cast<ImTextureID>(style->menu_blur), a, b, ImVec2(a.x / d.x, a.y / d.y), ImVec2(b.x / d.x, b.y / d.y));
        const OtmfColor t = style->menu_tint;
        w->DrawList->AddRectFilled(a, b, ImGui::ColorConvertFloat4ToU32(ImVec4(t.r, t.g, t.b, t.a)));
        ImGui::TextUnformatted("A plugin's own window on the blurred frame");
    }
    ImGui::End();
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "glasswindow", "Glass window", "1.0.0",
                                     OTMF_CAP_OVERLAY, OTMF_FLAG_LIVE_TOGGLE, "test", "menu_blur"};

extern "C" OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

extern "C" OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    g_host = host;
    g_ui = otmf_imgui_attach(host);
    OtmfPluginCallbacks mine = {};
    mine.size = sizeof(mine);
    mine.draw_overlay = &drawOverlay;
    otmf_fill_callbacks(out, &mine);
    host->register_hotkey(host->plugin, "window", "Window", "F8", [](void*) {
        g_open = !g_open;
        if (OTMF_HAS(OtmfHostApi, g_host, capture_keyboard)) g_host->capture_keyboard(g_host->plugin, g_open ? 1 : 0);
    }, nullptr);
    return 0;
}
