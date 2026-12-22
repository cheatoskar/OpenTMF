// A plugin with its own ImGui window from draw_overlay that takes the keyboard with capture_keyboard, as TMVS' F8
// window does: F8 opens and closes it, Esc (read from ImGui) closes it. tests/keyboard.rs drives it.
#include <cstdio>
#include <cstring>

#include "imgui.h"
#include "opentmf_imgui.h"

static const OtmfHostApi* g_host;
static bool g_ui, g_open, g_focus;
static char g_text[64];
static int g_f8, g_hotkeyM, g_esc, g_left, g_cursor;

static void setOpen(bool on) {
    g_open = on;
    g_host->capture_keyboard(g_host->plugin, on ? 1 : 0);
}

static void drawOverlay() {
    if (!g_ui) return;
    g_cursor = ImGui::GetIO().MouseDrawCursor ? 1 : 0;
    if (ImGui::IsKeyPressed(ImGuiKey_LeftArrow, false)) g_left++;
    if (!g_open) return;
    if (ImGui::IsKeyPressed(ImGuiKey_Escape, false)) {
        g_esc++;
        setOpen(false);
        return;
    }
    ImGui::SetNextWindowPos(ImVec2(100, 100));
    ImGui::SetNextWindowSize(ImVec2(400, 200));
    if (ImGui::Begin("keywindow", nullptr, ImGuiWindowFlags_NoSavedSettings)) {
        if (g_focus) ImGui::SetKeyboardFocusHere();
        g_focus = false;
        ImGui::InputText("name", g_text, sizeof(g_text));
    }
    ImGui::End();
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "keywindow", "Key window", "1.0.0",
                                     OTMF_CAP_OVERLAY, OTMF_FLAG_LIVE_TOGGLE, "test", "capture_keyboard"};

extern "C" OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

extern "C" OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    if (!OTMF_HAS(OtmfHostApi, host, capture_keyboard)) return 1;
    g_host = host;
    g_ui = otmf_imgui_attach(host);
    OtmfPluginCallbacks mine = {};
    mine.size = sizeof(mine);
    mine.draw_overlay = &drawOverlay;
    otmf_fill_callbacks(out, &mine);
    host->register_hotkey(host->plugin, "window", "Window", "F8", [](void*) { g_f8++; setOpen(!g_open); }, nullptr);
    host->register_hotkey(host->plugin, "letter", "Letter", "M", [](void*) { g_hotkeyM++; }, nullptr);
    return 0;
}

extern "C" OTMF_EXPORT void otmf_test_focus(void) { g_focus = true; }

extern "C" OTMF_EXPORT const char* otmf_test_result(void) {
    static char s[160];
    std::snprintf(s, sizeof(s), "open=%d f8=%d m=%d esc=%d left=%d cursor=%d text=%s", g_open ? 1 : 0, g_f8, g_hotkeyM, g_esc,
                  g_left, g_cursor, g_text);
    return s;
}
