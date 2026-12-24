// horizon-ui-core on its own: the scale rule, anchors, the font setup without any platform font, and a headless ImGui
// frame with the menu, the bar, a toast and a widget of a fake plugin (PanelHost with an in-memory settings map).
// Runs on every platform the library builds for (no window, no GPU). Exit code 0 = all passed.
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <map>
#include <string>
#include <vector>

#include "horizon_ui/anchor.h"
#include "horizon_ui/host_keys.h"
#include "horizon_ui/panels.h"
#include "horizon_ui/scale.h"
#include "horizon_ui/toast_queue.h"
#include "horizon_ui/ui.h"
#include "imgui.h"
#include "imgui_internal.h" // FindWindowByName, the windows' order
#include "horizon_imgui.h" // HZ_ICON_* (after imgui.h)
#include "horizon_ui/otmf_icons.h"
#include "horizon_ui/ckui.h"

#ifndef HORIZON_UI_FONT_DIR
#define HORIZON_UI_FONT_DIR ""
#endif

namespace {

int g_fail = 0, g_pass = 0;
void check(bool ok, const char* what) {
    if (ok) {
        g_pass++;
    } else {
        g_fail++;
        std::printf("FAIL %s\n", what);
    }
}
void check(bool ok, const std::string& what) { check(ok, what.c_str()); }
bool near(float a, float b) { return std::fabs(a - b) < 0.0015f; }

using namespace horizon::ui;

void testScale() {
    DisplayScale d = displayScale(1080, 1920, 1080, 0, 0, false);
    check(near(d.base, 1.0f) && d.contentPct == 100 && d.menuPct == 85 && near(d.user, 1.0f) && near(d.scale, 1.0f), "1080p auto: 1.0");
    d = displayScale(1440, 2560, 1440, 0, 0, false);
    check(near(d.base, 1440.0f / 1080.0f) && d.contentPct == 90 && d.menuPct == 80 && near(d.user, 1.2f), "1440p auto: base 1.33 x 90 %");
    d = displayScale(2160, 3840, 2160, 0, 0, false);
    check(near(d.base, 2.0f) && near(d.user, 1.8f) && near(d.scale, 1.8f), "2160p auto: 1.8");
    d = displayScale(4320, 7680, 4320, 0, 0, false);
    check(near(d.base, 2.0f), "base at most 2");
    d = displayScale(720, 1280, 720, 0, 0, false);
    check(near(d.base, 1.0f) && d.contentPct == 100, "base at least 1, 720p");
    d = displayScale(1440, 2560, 1440, 110, 70, false);
    check(d.contentPct == 110 && d.menuPct == 70 && near(d.user, 1440.0f / 1080.0f * 1.1f), "settings used");
    d = displayScale(1080, 1920, 1080, 130, 65, false);
    check(d.contentPct == 100 && d.menuPct == 85, "out-of-range settings = auto");
    d = displayScale(1080, 1920, 1080, 79, 0, false);
    check(d.contentPct == 100, "79 % = auto");
    // the game window is small on a big monitor (TMUF at 640x480 on 2160p): the menu is made smaller to fit
    d = displayScale(2160, 640, 480, 0, 0, false);
    check(d.scale < d.user && d.scale >= 0.8f - 0.001f, "small window: fitted, not below 0.8");
    check(near(d.scale, fitScale(d.user, 640, 480, 85)), "same as fitScale");
    d = displayScale(2160, 0, 0, 0, 0, false);
    check(near(d.scale, d.user), "no window size: user scale");
    d = displayScale(1080, 1920, 1080, 0, 90, true);
    check(near(d.scale, fitScale(d.user, 1920, 1080, 95)), "fullscreen menu: 95 % share");
    check(contentSettingFrom(80) == 80 && contentSettingFrom(125) == 125 && contentSettingFrom(126) == 0, "content setting range");
    check(menuSizeSettingFrom(60) == 60 && menuSizeSettingFrom(75) == 0, "menu size values");
}

void testAnchor() {
    const Anchor a = anchorOf(1700, 900, 200, 100, 1920, 1080);
    check(a.valid && a.ax == 1.0f && a.ay == 1.0f, "bottom right anchor");
    float x = 0, y = 0;
    placeAt(a, 200, 100, 1920, 1080, x, y);
    check(near(x, 1700) && near(y, 900), "anchor round trip");
    placeAt(a, 200, 100, 3840, 2160, x, y);
    check(near(3840 - (x + 200), (1920 - 1900) * 2.0f), "keeps its edge at 4K");
    check(splitEntry("1,1,0,0,1,100,10,20,300,90,0,1.00", 1, 3) == "1,1,0,0,1,100,10,50,300,30,0,1.00", "split entry");
}

// ---- fake host for the panels
std::map<std::string, std::string> g_settings;
std::vector<std::string> g_log;
int g_draws = 0, g_widgetClicks = 0;
bool g_widgetButton = false;
HorizonStyle g_style = {};
struct FakePlugin {
    std::string id, name;
    bool running = true, enabled = true;
} g_plugin{"wr-hunter", "WR Hunter"};

PanelOwner* owner() { return reinterpret_cast<PanelOwner*>(&g_plugin); }
PanelOwnerInfo info(const PanelOwner* o) {
    const FakePlugin* p = reinterpret_cast<const FakePlugin*>(o);
    PanelOwnerInfo i;
    i.id = p->id;
    i.name = p->name;
    return i;
}
PanelOwnerState stateOf(const PanelOwner* o) {
    const FakePlugin* p = reinterpret_cast<const FakePlugin*>(o);
    return PanelOwnerState{p->running, p->enabled, false};
}
void drawWidget(void*) {
    g_draws++;
    ImGui::TextUnformatted("12.345");
    if (g_widgetButton && ImGui::SmallButton("Go")) g_widgetClicks++;
}

void frame(float w, float h, bool menu) {
    ImGuiIO& io = ImGui::GetIO();
    io.DisplaySize = ImVec2(w, h);
    io.DeltaTime = 1.0f / 60.0f;
    ImGui::NewFrame();
    panelsBeginFrame();
    PanelsFrame f;
    f.menuOpen = menu;
    panelsDrawWindows(f);
    Model m;
    m.hostVersion = "test";
    Actions a;
    bool open = menu;
    if (menu) drawMenu(m, a, &open);
    bool openMenu = false;
    drawBar(m, a, false, menu, &openMenu);
    std::vector<ToastView> toasts(1);
    toasts[0].owner = "host";
    toasts[0].title = "Toast";
    toasts[0].text = "from the test";
    drawToasts(toasts);
    ImGui::Render();
}

// The race's HUD and the menu. Fullscreen: a widget and a window a plugin draws itself lie under the menu, every click is
// the menu's. Window menu and menu closed: both are above and take the clicks on them. A panel or window opened on purpose
// stays above either menu.
void testMenuOverHud() {
    ImGuiIO& io = ImGui::GetIO();
    ImGuiWindow* win = ImGui::FindWindowByName("###hzpanel.wr-hunter.run");
    check(win != nullptr, "the widget's window");
    if (!win) return;
    g_widgetButton = true;
    bool menu = true, full = true, open = true, own = false, free = false;
    int ownClicks = 0, switched = 0;
    ImVec2 ownPos(0.0f, 0.0f);
    Model m;
    PluginView pv;
    pv.id = "tmvs";
    pv.name = "TM Vibrant Shaders";
    pv.enabled = true;
    pv.status = PluginStatus::On;
    m.plugins.push_back(pv);
    showPage("mods");
    auto run = [&](int n) {
        for (int i = 0; i < n; ++i) {
            io.DisplaySize = ImVec2(1920, 1080);
            io.DeltaTime = 1.0f / 60.0f;
            ImGui::NewFrame();
            if (own) { // the plugin's overlay, first in the frame as in both hosts (TMVS: windowFlags in misc.cpp)
                ImGui::SetNextWindowPos(ownPos);
                ImGui::SetNextWindowSize(ImVec2(300, 90));
                ImGui::Begin("Split times##tmvs", nullptr,
                             ImGuiWindowFlags_NoTitleBar | ImGuiWindowFlags_NoScrollbar | ImGuiWindowFlags_NoSavedSettings |
                                 ImGuiWindowFlags_NoFocusOnAppearing | ImGuiWindowFlags_NoNav);
                if (ImGui::InvisibleButton("row", ImVec2(280, 70))) ownClicks++;
                ImGui::End();
            }
            if (free) { // a plugin's free window (TMVS: F8)
                ImGui::SetNextWindowPos(ownPos);
                ImGui::SetNextWindowSize(ImVec2(300, 90));
                ImGui::Begin("free", nullptr, ImGuiWindowFlags_NoTitleBar | ImGuiWindowFlags_NoSavedSettings);
                ImGui::End();
            }
            panelsBeginFrame();
            m.menuFullscreen = full;
            Actions a;
            a.setPluginEnabled = [&](const std::string&, bool) { switched++; };
            PanelsFrame f;
            if (!menu || !open) panelsDrawWindows(f);
            else {
                drawMenu(m, a, &open);
                f.menuOpen = true;
                panelsDrawWindows(f);
            }
            ImGui::Render();
        }
    };
    auto order = [](const char* name) {
        ImGuiWindow* w = ImGui::FindWindowByName(name);
        return w ? ImGui::FindWindowDisplayIndex(w) : -1;
    };
    auto pointer = [] {
        ImGuiWindow* w = ImGui::GetCurrentContext()->HoveredWindow;
        return std::string(w ? w->RootWindow->Name : "");
    };
    const char* const kMenu = "##horizon_panel";
    const char* const kOwn = "Split times##tmvs";
    auto centre = [&] { return ImVec2(win->Pos.x + win->Size.x * 0.5f, win->Pos.y + win->Size.y * 0.5f); };
    auto button = [&](bool down) {
        io.AddMouseButtonEvent(0, down);
        run(2);
    };
    // the widget's text (its upper part) at p, the pointer on it
    auto put = [&](ImVec2 p) {
        ImGui::SetWindowPos(win, ImVec2(p.x - win->Size.x * 0.5f, p.y - 12.0f));
        io.AddMousePosEvent(p.x, p.y);
        run(3);
    };
    // drags the widget from p by d; true when it moved about that far (it snaps to edges and centre lines)
    auto drags = [&](ImVec2 p, ImVec2 d) {
        put(p);
        const ImVec2 was = centre();
        button(true);
        io.AddMousePosEvent(p.x + d.x, p.y + d.y);
        run(3);
        button(false);
        return std::fabs(centre().x - was.x - d.x) < 14.0f && std::fabs(centre().y - was.y - d.y) < 14.0f;
    };
    auto clicksItsButton = [&] {
        const int n = g_widgetClicks;
        io.AddMousePosEvent(win->Pos.x + win->WindowPadding.x + 8.0f, win->Pos.y + win->Size.y - win->WindowPadding.y - 6.0f);
        run(3);
        button(true);
        button(false);
        return g_widgetClicks == n + 1;
    };
    const ImVec2 close(1920.0f - 40.0f - 22.0f, 26.0f + 22.0f), gap(960.0f, 1080.0f - 26.0f - 23.0f); // ring; footer, no control
    auto hudUnder = [&] { return order("##horizon_glass") < order(kMenu) && ImGui::FindWindowDisplayIndex(win) < order("##horizon_glass"); };

    // the menu opens over a widget and a plugin's own window that are there already
    menu = false;
    own = true;
    ownPos = ImVec2(100.0f, 400.0f);
    run(3);
    menu = true;
    run(1);
    check(hudUnder() && order(kOwn) < order("##horizon_glass"), "fullscreen menu: over the HUD from its first frame");
    run(20);
    check(hudUnder() && order(kOwn) >= 0 && order(kOwn) < order("##horizon_glass"), "fullscreen menu: widget and plugin window under the glass");
    check(!drags(gap, ImVec2(-250.0f, -10.0f)) && pointer() == kMenu && open, "fullscreen menu: a widget is not dragged (layout mode does that)");
    check(!clicksItsButton() && open, "fullscreen menu: nor its button clicked");
    // the switch in the mod list under the plugin's window: found by clicking down the list's right end
    int hits = 0;
    for (float y = 200.0f; y < 700.0f && hits == 0; y += 12.0f)
        for (float x = 300.0f; x < 640.0f && hits == 0; x += 24.0f) {
            ownPos = ImVec2(x - 150.0f, y - 40.0f);
            ImGui::SetWindowPos(win, ImVec2(x - win->Size.x * 0.5f, y - 12.0f));
            io.AddMousePosEvent(x, y);
            run(2);
            button(true);
            button(false);
            hits = switched;
        }
    check(hits == 1 && ownClicks == 0 && open, "fullscreen menu: a mod is switched off under a widget and a plugin's window");
    own = false;
    run(2);
    own = true; // appears while the menu is open
    run(2);
    check(order(kOwn) < order("##horizon_glass"), "fullscreen menu: a plugin window that appears later is under it too");
    ownPos = close;
    free = true; // opened on purpose
    ownPos = ImVec2(1700.0f, 10.0f);
    run(3);
    io.AddMousePosEvent(close.x, close.y);
    run(3);
    check(pointer() == "free" && order("free") > order(kMenu), "fullscreen menu: a plugin's free window stays above it");
    button(true);
    button(false);
    check(open, "fullscreen menu: and keeps the click");
    free = false;
    put(close);
    button(true);
    button(false);
    check(!open && ownClicks == 0, "fullscreen menu: a click on the close button under both closes it");

    // the menu as a window: both are above it again, also right after the fullscreen menu
    full = false;
    open = true;
    ownPos = ImVec2(700.0f, 500.0f);
    io.AddMousePosEvent(850.0f, 540.0f);
    run(20);
    check(ImGui::FindWindowDisplayIndex(win) > order(kMenu) && order(kOwn) > order(kMenu), "window menu: widget and plugin window above it");
    check(pointer() == kOwn, "window menu: the plugin's window has the pointer");
    button(true);
    button(false);
    check(ownClicks == 1 && open, "window menu: and takes the click");
    own = false;
    const float share = menuShare(m.menuSizePct, 1920.0f, 1080.0f);
    const float pw = std::floor(1920.0f * share), ph = std::floor(1080.0f * share);
    const ImVec2 wclose(std::floor((1920.0f - pw) * 0.5f) + pw - 28.0f - 22.0f, std::floor((1080.0f - ph) * 0.5f) + 22.0f + 22.0f);
    put(wclose);
    check(pointer() == win->Name, "window menu: the widget over the close button has the pointer");
    button(true);
    button(false);
    check(open, "window menu: a click on it does not close the menu");
    check(drags(wclose, ImVec2(-300.0f, 200.0f)) && open, "window menu: the widget is dragged from there");
    check(drags(ImVec2(60.0f, 500.0f), ImVec2(0.0f, 150.0f)) && open, "window menu: a widget beside the menu is dragged, the menu stays open");
    put(ImVec2(60.0f, 500.0f));
    check(clicksItsButton() && open, "window menu: the widget's own button");
    ImGui::SetWindowPos(win, ImVec2(300.0f, 700.0f));
    io.AddMousePosEvent(wclose.x, wclose.y);
    run(3);
    button(true);
    button(false);
    check(!open, "window menu: the close button without a widget over it");

    // menu closed: both take clicks, the widget stays where it is
    menu = false;
    own = true;
    ownPos = ImVec2(1000.0f, 600.0f);
    io.AddMousePosEvent(1100.0f, 640.0f);
    run(3);
    button(true);
    button(false);
    check(ownClicks == 2, "menu closed: the plugin's window takes the click");
    own = false;
    put(ImVec2(600.0f, 400.0f));
    check(pointer() == win->Name && clicksItsButton(), "menu closed: the widget's own button");
    check(!drags(ImVec2(600.0f, 400.0f), ImVec2(150.0f, 100.0f)), "menu closed: the widget does not move");
    io.AddMousePosEvent(-FLT_MAX, -FLT_MAX);
    g_widgetButton = false;
    run(2);
}

// Glyphs of player names: Latin Extended (Barlow), then the fallback font: Greek, Cyrillic, symbols, kana, and since
// 1.0.4 the "fancy" letters of nicknames (IPA, modifier letters, small capitals, super/subscripts, Latin Extended-D,
// Hebrew, Thai, Devanagari, halfwidth katakana).
const struct {
    ImWchar cp;
    const char* what;
} kNames[] = {{0x0142, "l with stroke"}, {0x0110, "D with stroke"}, {0x1EA1, "a with dot below"}, {0x0416, "Zhe"},
              {0x0436, "zhe"},           {0x03A9, "Omega"},         {0x03B1, "alpha"},          {0x2605, "black star"},
              {0x2660, "spade"},         {0x2192, "arrow right"},   {0x2713, "check mark"},     {0x30C4, "katakana tu"},
              {0x3042, "hiragana a"},    {0xFF21, "fullwidth A"},   {0x266A, "eighth note"},    {0x0250, "turned a"},
              {0x0281, "small capital inverted R"}, {0x02B7, "modifier w"}, {0x1D00, "small capital A"},
              {0x1D2C, "modifier capital A"}, {0x1D43, "modifier a"}, {0x1D9C, "modifier c"}, {0x2093, "subscript x"},
              {0x207F, "superscript n"}, {0xA730, "small capital F"}, {0xA731, "small capital S"}, {0x05D3, "dalet"},
              {0x05E7, "qof"}, {0x0E23, "thai ro rua"}, {0x0E2A, "thai so suea"}, {0x093F, "devanagari i sign"},
              {0x0968, "devanagari two"}, {0xFF6F, "halfwidth small tu"}, {0x2C71, "v with right hook"}};

// Names in the title font (ck::mixedText, 1.0.5): the title font has no fallback glyphs, the bold font lends them.
void testMixedText() {
    const ck::Look L = ck::look(&g_style);
    ImFont* title = ck::font(L, ck::kFontTitle);
    ImFont* bold = ck::font(L, ck::kFontBold);
    const float size = title->FontSize * 0.72f;
    ImDrawList a(ImGui::GetDrawListSharedData()), b(ImGui::GetDrawListSharedData());
    for (ImDrawList* dl : {&a, &b}) {
        dl->_ResetForNewFrame();
        dl->PushTextureID(ImGui::GetIO().Fonts->TexID);
        dl->PushClipRect(ImVec2(0, 0), ImVec2(1920, 1080));
    }
    // a name the title font has: the same vertices as one AddText
    const char* plain = "A01-RACE \xC3\x9C\xC5\x81 $?";
    check(ck::mixedPlain(L, title, plain), "mixed: Latin name is plain");
    a.AddText(title, size, ImVec2(10.3f, 20.7f), IM_COL32_WHITE, plain);
    ck::mixedText(L, &b, title, size, ImVec2(10.3f, 20.7f), IM_COL32_WHITE, plain, ck::titleShear(L), ck::titleBold(L));
    check(a.VtxBuffer.Size > 0 && a.VtxBuffer.Size == b.VtxBuffer.Size &&
              std::memcmp(a.VtxBuffer.Data, b.VtxBuffer.Data, static_cast<size_t>(a.VtxBuffer.size_in_bytes())) == 0,
          "mixed: Latin name draws as before");
    check(ck::mixedWidth(L, title, size, plain) == title->CalcTextSizeA(size, 1e9f, 0.0f, plain).x, "mixed: Latin width as before");
    if (!*HORIZON_UI_FONT_DIR) return;
    // every name glyph: from the title font itself or from the bold font, never the "?"
    for (const auto& g : kNames) {
        char u8[5] = {}, what[96];
        ImTextCharToUtf8(u8, g.cp);
        const ck::MixedRun r = ck::mixedRun(title, bold, u8, u8 + std::strlen(u8));
        std::snprintf(what, sizeof(what), "mixed: %s (U+%04X) in a title", g.what, static_cast<unsigned>(g.cp));
        check(r.end == u8 + std::strlen(u8) && r.font->FindGlyphNoFallback(g.cp) != nullptr, what);
    }
    // "A" star "B": three runs, the star's quad with the bold font's texture coordinates, on the title's baseline
    const char* fancy = "A\xE2\x98\x85" "B";
    check(!title->FindGlyphNoFallback(0x2605) && !ck::mixedPlain(L, title, fancy), "mixed: the star is not in the title font");
    b.VtxBuffer.resize(0);
    b._ResetForNewFrame();
    b.PushTextureID(ImGui::GetIO().Fonts->TexID);
    b.PushClipRect(ImVec2(0, 0), ImVec2(1920, 1080));
    ck::mixedText(L, &b, title, size, ImVec2(10.0f, 20.0f), IM_COL32_WHITE, fancy);
    const ImFontGlyph* star = bold->FindGlyphNoFallback(0x2605);
    check(b.VtxBuffer.Size == 12, "mixed: three quads");
    if (b.VtxBuffer.Size == 12 && star) {
        check(b.VtxBuffer[4].uv.x == star->U0 && b.VtxBuffer[4].uv.y == star->V0, "mixed: the star is the bold font's");
        check(b.VtxBuffer[4].pos.x >= b.VtxBuffer[0].pos.x && b.VtxBuffer[8].pos.x > b.VtxBuffer[4].pos.x, "mixed: left to right");
        const float k = ck::mixedSize(title, bold, size) / bold->FontSize;
        const float baseline = 20.0f + title->Ascent * size / title->FontSize;
        const float want = baseline + (star->Y0 - bold->Ascent) * k;
        check(std::fabs(b.VtxBuffer[4].pos.y - want) <= 1.0f, "mixed: on the title's baseline");
    }
    const float sum = title->CalcTextSizeA(size, 1e9f, 0.0f, "A").x + bold->CalcTextSizeA(ck::mixedSize(title, bold, size), 1e9f, 0.0f, "\xE2\x98\x85").x +
                      title->CalcTextSizeA(size, 1e9f, 0.0f, "B").x;
    check(near(ck::mixedWidth(L, title, size, fancy), sum), "mixed: width is the sum of the runs");
    // a borrowed capital is as high as the title font's own (within a pixel or two of rounding)
    const ImFontGlyph* capH = title->FindGlyphNoFallback('H');
    const ImFontGlyph* zhe = bold->FindGlyphNoFallback(0x0416);
    check(capH && zhe && std::fabs((zhe->Y1 - zhe->Y0) * ck::mixedSize(title, bold, size) / bold->FontSize - (capH->Y1 - capH->Y0) * size / title->FontSize) < 0.5f,
          "mixed: capitals of one height");
    // a character nobody has (kanji), broken UTF-8, the empty string: one run in the title font, no endless loop
    check(ck::mixedPlain(L, title, "\xE6\xBC\xA2") && ck::mixedPlain(L, title, "a\xE2\x98") && ck::mixedPlain(L, title, ""), "mixed: unknown stays");
}

void testFontsAndFrame() {
    ImGui::CreateContext();
    ImGuiIO& io = ImGui::GetIO();
    io.IniFilename = nullptr;
    // no system fonts anywhere (Linux/Android without a resolver): every slot must still get a font
    setSystemFontResolver([](const char*) { return std::string(); });
    setFontFolder(HORIZON_UI_FONT_DIR);
    setIconFontFile(std::string(HORIZON_UI_FONT_DIR) + "lucide-subset.ttf");
    setTheme(kThemeStadium, HORIZON_GAME_TMNF);
    const float s = displayScale(1080, 1920, 1080, 0, 0, false).scale;
    loadFonts(s);
    applyStyle(s);
    const Fonts& f = fonts();
    check(f.body && f.bodyBold && f.title && f.small && f.mono && f.label && f.display, "seven font slots");
    unsigned char* px = nullptr;
    int tw = 0, th = 0;
    io.Fonts->GetTexDataAsRGBA32(&px, &tw, &th);
    check(px && tw > 0 && th > 0, "atlas builds");
    const bool barlow = *HORIZON_UI_FONT_DIR && f.body && f.body != f.mono && f.body->FindGlyphNoFallback(0x2014) != nullptr;
    check(!*HORIZON_UI_FONT_DIR || barlow, "Barlow from the font folder");
    check(!*HORIZON_UI_FONT_DIR || (f.body && f.body->FindGlyphNoFallback(static_cast<ImWchar>(HZ_ICON_LAYOUT_GRID)) != nullptr), "icons merged");
    if (*HORIZON_UI_FONT_DIR) {
        // player names (kNames): every glyph in the three fonts that show names
        for (ImFont* slot : {f.body, f.bodyBold, f.small})
            for (const auto& g : kNames) {
                char what[96];
                std::snprintf(what, sizeof(what), "name glyph %s (U+%04X)", g.what, static_cast<unsigned>(g.cp));
                check(slot->FindGlyphNoFallback(g.cp) != nullptr, what);
            }
        std::printf("atlas %d x %d, %d glyphs in body\n", tw, th, f.body->Glyphs.Size);
    }
    check(std::string(productLabel()) == "Horizon Client", "default product label");
    setProductLabel("OpenTMF");
    check(std::string(productLabel()) == "OpenTMF", "product label set");
    setProductLabel("");
    check(std::string(productLabel()) == "Horizon Client", "product label reset");
    fillHorizonStyle(g_style);
    check(g_style.size >= sizeof(HorizonStyle) - 64 && near(g_style.scale, s), "HorizonStyle filled");
    testMixedText();

    PanelHost h;
    h.ownerInfo = &info;
    h.ownerState = &stateOf;
    h.style = []() -> const HorizonStyle* { return &g_style; };
    h.gameState = []() { return static_cast<int>(HORIZON_STATE_SOLO_RACE); };
    h.getString = [](const std::string& k, const std::string& fb) {
        auto it = g_settings.find(k);
        return it == g_settings.end() ? fb : it->second;
    };
    h.setString = [](const std::string& k, const std::string& v) { g_settings[k] = v; };
    h.getInt = [](const std::string& k, int fb) {
        auto it = g_settings.find(k);
        return it == g_settings.end() ? fb : std::atoi(it->second.c_str());
    };
    h.setInt = [](const std::string& k, int v) { g_settings[k] = std::to_string(v); };
    h.log = [](int, const char* who, const char* text) { g_log.push_back(std::string(who) + ": " + text); };
    setPanelHost(h);

    HorizonPanelDef def = {};
    def.size = sizeof(def);
    def.key = "run";
    def.title = "Run";
    def.flags = HORIZON_PANEL_HUD;
    def.draw = &drawWidget;
    check(panelRegister(owner(), &def) == HORIZON_OK, "register a HUD panel");
    def.key = "Bad Key";
    check(panelRegister(owner(), &def) == HORIZON_ERR_INVALID_ARG, "bad key refused");
    check(!g_log.empty() && g_log[0].rfind("wr-hunter: panel \"run\"", 0) == 0, "logged under the plugin id");

    for (int i = 0; i < 4; i++) frame(1920, 1080, false);
    check(g_draws > 0, "widget drawn with the menu closed");
    float r[6] = {};
    check(panelTestInfo("wr-hunter", "run", r) == 1 && r[2] > 0.0f && r[4] >= 0.0f, "widget placed in its slot");
    check(panelVisible(owner(), "run") == 1, "panel visible");
    for (int i = 0; i < 3; i++) frame(1920, 1080, true);
    check(true, "menu frame");
    testMenuOverHud();

    // a map name as an item in the title font: the same place and height as TextUnformatted, with every character drawn
    ImGui::NewFrame();
    ImGui::Begin("titles");
    const ck::Look L = ck::look(&g_style);
    const float y0 = ImGui::GetCursorPosY();
    ck::titleItem(L, "A01");
    const float step = ImGui::GetCursorPosY() - y0;
    const int v0 = ImGui::GetWindowDrawList()->VtxBuffer.Size;
    ck::titleItem(L, "A\xE2\x98\x85" "B");
    check(near(ImGui::GetCursorPosY() - y0, step * 2.0f), "title item: line height as plain text");
    check(!ImGui::IsItemVisible() || ImGui::GetWindowDrawList()->VtxBuffer.Size - v0 >= 12, "title item: drawn");
    check(ImGui::GetItemRectSize().x >= ck::mixedWidth(L, ck::font(L, ck::kFontTitle), ck::font(L, ck::kFontTitle)->FontSize, "A\xE2\x98\x85" "B"), "title item: width");
    ImGui::End();
    ImGui::Render();

    panelsSaveAll();
    const std::string entry = g_settings[std::string(keys::kPanelPrefix) + "wr-hunter.run"];
    int fields = entry.empty() ? 0 : 1;
    for (char c : entry) fields += c == ',';
    check(fields == 16, "saved entry: 12 fields + anchor");

    g_plugin.enabled = false;
    g_draws = 0;
    for (int i = 0; i < 2; i++) frame(1920, 1080, false);
    check(g_draws == 0, "switched-off plugin: no draw");
    g_plugin.enabled = true;

    panelsRemoveOwner(owner());
    check(panelTestInfo("wr-hunter", "run", r) == -1, "removed with its owner");
    ImGui::DestroyContext();
}

// ---- widgets beside the game's own display (panelsSetHudRects, hud_place.h)

void testPlaceOffHud() {
    float x = -1, y = -1;
    // the race time at the bottom centre: straight above it, 8 px away
    check(placeOffHud({860, 944, 200, 120}, 1920, 1080, 16, 8, {}, {{760, 980, 400, 100}}, x, y) && x == 860 && y == 852, "above the race time");
    // a widget above it already: beside or above that one, not over it
    const HudRect other{860, 852, 200, 120};
    check(placeOffHud({860, 944, 200, 120}, 1920, 1080, 16, 8, {other}, {{760, 980, 400, 100}}, x, y) &&
              !hudOverlap({x, y, 200, 120}, other, 0) && !hudOverlap({x, y, 200, 120}, {760, 980, 400, 100}, 0),
          "off the other widget too");
    // room for the widget but not for the gap
    check(placeOffHud({0, 0, 300, 120}, 400, 300, 10, 8, {}, {{0, 0, 400, 176}}, x, y) && y == 176, "tight room is used");
    x = y = -1;
    check(!placeOffHud({10, 10, 300, 120}, 400, 300, 10, 8, {}, {{0, 0, 400, 300}}, x, y) && x == -1 && y == -1, "no room: false");
    check(!placeOffHud({0, 0, 500, 120}, 400, 300, 10, 8, {}, {{0, 0, 40, 30}}, x, y), "larger than the screen: false");
}

float g_boxW = 200, g_boxH = 60;
void drawBox(void*) { ImGui::Dummy(ImVec2(g_boxW, g_boxH)); }

struct Seen {
    float x, y, w, h, keptX, keptY;
    bool operator==(const Seen& o) const { return x == o.x && y == o.y; }
};
Seen seen(const char* key) {
    float r[6] = {};
    panelTestInfo("wr-hunter", key, r);
    return Seen{r[0], r[1], r[2], r[3], r[4], r[5]};
}
std::string at(const Seen& s) { return " (" + std::to_string(static_cast<int>(s.x)) + "," + std::to_string(static_cast<int>(s.y)) + ")"; }
bool clear(const Seen& s, const HudRect& r) { return !hudOverlap({s.x, s.y, s.w, s.h}, r, 0); }

// n frames of 1/60 s without the menu's own window; the mouse at (mx, my)
void frames(int n, bool menu = false, float mx = -1, float my = -1, bool down = false, bool layout = false) {
    ImGuiIO& io = ImGui::GetIO();
    for (int i = 0; i < n; i++) {
        io.DisplaySize = ImVec2(1920, 1080);
        io.DeltaTime = 1.0f / 60.0f;
        if (mx >= 0) {
            io.AddMousePosEvent(mx, my);
            io.AddMouseButtonEvent(0, down);
        }
        ImGui::NewFrame();
        panelsBeginFrame();
        PanelsFrame f;
        f.menuOpen = menu;
        f.layout = layout;
        panelsDrawWindows(f);
        if (layout) panelsDrawLayout();
        ImGui::Render();
    }
}
void addBox(const char* key, float x, float y) {
    HorizonPanelDef def = {};
    def.size = sizeof(def);
    def.key = key;
    def.title = key;
    def.flags = HORIZON_PANEL_HUD;
    def.draw = &drawBox;
    def.default_x = x;
    def.default_y = y;
    panelRegister(owner(), &def);
}

void testHudRects() {
    ImGui::CreateContext();
    ImGui::GetIO().IniFilename = nullptr;
    unsigned char* px = nullptr;
    int tw = 0, th = 0;
    ImGui::GetIO().Fonts->GetTexDataAsRGBA32(&px, &tw, &th);
    g_settings.clear();
    g_style.scale = 1.0f; // margin 16, gap 8

    // never called: top right, the second one below the first; nothing new in the settings
    addBox("one", 0.70f, 0.22f);
    addBox("two", 0.70f, 0.10f);
    frames(90);
    const Seen one0 = seen("one"), two0 = seen("two");
    check(one0.x == 1920 - 16 - one0.w && one0.y == 16 && two0.x == one0.x && two0.y == 16 + one0.h + 8, "without areas: the slots" + at(one0) + at(two0));
    check(g_settings.count("panel.wr-hunter.one") == 1 && g_settings.count("panel.wr-hunter.one.auto") == 0, "without areas: no new setting");

    // placed by a host that reports areas (none yet): the same places
    panelsRemoveOwner(owner());
    g_settings.clear();
    panelsSetHudRects(nullptr, 0);
    addBox("one", 0.70f, 0.22f);
    addBox("two", 0.70f, 0.10f);
    frames(90);
    check(seen("one") == one0 && seen("two") == two0, "an empty list: the same places");
    const std::string saved = g_settings["panel.wr-hunter.one"];

    // the player list appears top right: both move off it and off each other, the saved places stay
    HudRect list{1700, 10, 210, 300};
    panelsSetHudRects(&list, 1);
    frames(2);
    const Seen one1 = seen("one"), two1 = seen("two");
    check(clear(one1, list) && clear(two1, list), "beside the area" + at(one1) + at(two1));
    check(clear(one1, HudRect{two1.x, two1.y, two1.w, two1.h}), "and not over each other");
    check(one1.keptX == one0.x && one1.keptY == one0.y && g_settings["panel.wr-hunter.one"] == saved, "the saved place is the default place");

    // the area changes a little every frame: nothing moves
    bool still = true;
    for (int i = 0; i < 300; i++) {
        HudRect r = list;
        r.x += static_cast<float>(i % 7) - 3.0f;
        r.w += static_cast<float>(i % 5) - 2.0f;
        r.h += static_cast<float>(i % 3) * 3.0f - 3.0f;
        panelsSetHudRects(&r, 1);
        frames(1);
        still &= seen("one") == one1 && seen("two") == two1;
    }
    check(still, "an area that changes a little: no movement in 300 frames");
    // it is gone and back within a second, and no areas at all (a menu): nothing moves
    const HudRect away{0, 900, 50, 50};
    panelsSetHudRects(&away, 1);
    frames(40);
    panelsSetHudRects(&list, 1);
    frames(5);
    still = seen("one") == one1;
    panelsSetHudRects(nullptr, 0);
    frames(120);
    check(still && seen("one") == one1 && seen("two") == two1, "gone for a moment, or no areas for 2 s: no movement");
    frames(300);
    check(seen("one") == one0 && seen("two") == two0, "no areas for 7 s: back" + at(seen("one")) + at(seen("two")));
    panelsSetHudRects(&list, 1);
    frames(30);
    check(clear(seen("one"), list) && clear(seen("two"), list), "and beside the area again");
    // gone for good: back to the default places
    panelsSetHudRects(&away, 1);
    frames(150);
    check(seen("one") == one0 && seen("two") == two0, "the area is gone: back" + at(seen("one")) + at(seen("two")));
    // something passes for a few frames: no movement
    panelsSetHudRects(&list, 1);
    frames(8);
    still = seen("one") == one0;
    panelsSetHudRects(&away, 1);
    frames(30);
    check(still && seen("one") == one0, "an area for 8 frames: no movement");
    // no room anywhere: stays
    const HudRect all{0, 0, 1920, 1080};
    panelsSetHudRects(&all, 1);
    frames(60);
    check(seen("one") == one0 && seen("two") == two0, "no room: where it was");

    // the next start: still known as not moved, aside at once
    panelsSaveAll();
    panelsRemoveOwner(owner());
    addBox("one", 0.70f, 0.22f);
    panelsSetHudRects(&list, 1);
    frames(8);
    check(clear(seen("one"), list), "after a restart: beside the area" + at(seen("one")));
    // grows while aside: still off the area and on the screen
    g_boxW = 420;
    frames(60);
    const Seen big = seen("one");
    check(clear(big, list) && big.x >= 0 && big.x + big.w <= 1920 && big.w > 400, "grows while aside" + at(big));
    g_boxW = 200;
    frames(60);

    // the player drags it onto the area: it stays there, now and after a restart
    const Seen from = seen("one");
    frames(2, true, from.x + 30, from.y + 30, false);
    frames(2, true, from.x + 30, from.y + 30, true);
    for (int i = 1; i <= 10; i++) {
        const float t = static_cast<float>(i) / 10.0f;
        frames(1, true, from.x + 30 + (1690 - from.x) * t, from.y + 30 + (150 - from.y) * t, true);
    }
    frames(3, true, 1720, 180, false);
    frames(120, false);
    const Seen put = seen("one");
    check(std::fabs(put.x - 1690) < 40 && std::fabs(put.y - 150) < 40 && !clear(put, list), "moved by the player: stays there" + at(put));
    check(put.keptX == put.x && put.keptY == put.y, "and that is its saved place");
    panelsRemoveOwner(owner());
    addBox("one", 0.70f, 0.22f);
    frames(120);
    const Seen again = seen("one");
    check(std::fabs(again.x - put.x) < 1 && std::fabs(again.y - put.y) < 1, "after a restart too" + at(again));

    // an entry without the mark (saved before) counts as moved
    panelsRemoveOwner(owner());
    g_settings.clear();
    g_settings["panel.wr-hunter.one"] = "1,1,0,0,1,100,1700,20,0,0,0,1.00";
    addBox("one", 0.70f, 0.22f);
    frames(60);
    check(seen("one").x == 1700 && seen("one").y == 20, "an older entry: stays" + at(seen("one")));

    // Reset layout: default place, aside again
    panelsResetLayout();
    frames(60);
    check(clear(seen("one"), list), "Reset: beside the area again" + at(seen("one")));

    // layout mode: seen where it is; a click leaves it there and not moved, a drag moves it for good
    const Seen lay = seen("one");
    frames(3, false, lay.x + 20, lay.y + 20, false, true);
    frames(2, false, lay.x + 20, lay.y + 20, true, true);
    frames(2, false, lay.x + 20, lay.y + 20, false, true);
    check(seen("one") == lay && g_settings["panel.wr-hunter.one.auto"] == "1", "layout mode: a click moves nothing" + at(seen("one")));
    frames(2, false, lay.x + 20, lay.y + 20, true, true);
    frames(3, false, 900, 500, true, true);
    frames(3, false, 900, 500, false, true);
    frames(60);
    const Seen dragged = seen("one");
    check(std::fabs(dragged.x - 880) < 40 && std::fabs(dragged.y - 480) < 40 && g_settings["panel.wr-hunter.one.auto"] == "0",
          "layout mode: dragged, stays there" + at(dragged));

    panelsSetHudRects(nullptr, 0);
    panelsRemoveOwner(owner());
    ImGui::DestroyContext();
}

void testProductName() {
    check(std::string(horizon::ui::productName()) == "HORIZON", "product name: default");
    horizon::ui::setProductName("OPENTMF");
    check(std::string(horizon::ui::productName()) == "OPENTMF", "product name: set");
    horizon::ui::setProductName(nullptr);
    check(std::string(horizon::ui::productName()) == "HORIZON", "product name: nullptr falls back");
    horizon::ui::setProductName("OPENTMF");
    horizon::ui::setProductName("");
    check(std::string(horizon::ui::productName()) == "HORIZON", "product name: empty falls back");
}

void testToastQueue() {
    horizon::ToastQueue q;
    horizon::ToastItem t;
    t.title = "a";
    q.push(t);
    horizon::ToastConditions c;
    q.step(16, c);
    check(q.visible().size() == 1, "toast shown");
}

// ---- atlas size per scale (Stadium, no system fonts: what a phone gets)
struct AtlasInfo {
    int w = 0, h = 0, usedH = 0, glyphs = 0;
    unsigned long long hash = 0; // FNV-1a over the Alpha8 pixels: the same number = the same atlas
    double ms = 0.0;
    bool names = true; // body, bodyBold and small have the name glyphs of kNames
};

AtlasInfo atlasAt(float scale) {
    ImGuiContext* ctx = ImGui::CreateContext();
    ImGuiIO& io = ImGui::GetIO();
    io.IniFilename = nullptr;
    setSystemFontResolver([](const char*) { return std::string(); });
    setFontFolder(HORIZON_UI_FONT_DIR);
    setIconFontFile(std::string(HORIZON_UI_FONT_DIR) + "lucide-subset.ttf");
    setTheme(kThemeStadium, HORIZON_GAME_TMNF);
    AtlasInfo a;
    const auto t0 = std::chrono::steady_clock::now();
    loadFonts(scale);
    unsigned char* px = nullptr;
    io.Fonts->GetTexDataAsAlpha8(&px, &a.w, &a.h);
    a.ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
    a.hash = 1469598103934665603ull;
    for (size_t i = 0, n = static_cast<size_t>(a.w) * static_cast<size_t>(a.h); px && i < n; ++i)
        a.hash = (a.hash ^ px[i]) * 1099511628211ull;
    for (int y = a.h - 1; px && y >= 0 && !a.usedH; --y)
        for (int x = 0; x < a.w; ++x)
            if (px[static_cast<size_t>(y) * a.w + x]) {
                a.usedH = y + 1;
                break;
            }
    for (int i = 0; i < io.Fonts->Fonts.Size; ++i) a.glyphs += io.Fonts->Fonts[i]->Glyphs.Size;
    const Fonts& f = fonts();
    for (ImFont* slot : {f.body, f.bodyBold, f.small})
        for (const auto& g : kNames)
            if (!slot || !slot->FindGlyphNoFallback(g.cp)) a.names = false;
    ImGui::DestroyContext(ctx);
    return a;
}

// The phone case (OpenTMF, content scale 125 %): scale 1.25 (720p/1080p), 1.67 (1440p), 2.5 (2160p). 1.0 is the desktop
// at 1080p and must stay as it was; 1.8 is the desktop at 2160p. Bounds: 1.0 within 2048 x 2048 (1.0.2), every scale
// within 2048 x 4096 (8 MB as Alpha8), all with the name glyphs.
void testAtlasSizes() {
    if (!*HORIZON_UI_FONT_DIR) return; // without the bundled fonts the atlas says nothing
    for (float s : {1.0f, 1.2f, 1.25f, 1.67f, 1.8f, 2.0f, 2.5f}) {
        const AtlasInfo a = atlasAt(s);
        std::printf("atlas scale %.2f: %d x %d (%.0f MB Alpha8, rows used %d), %d glyphs, %s, hash %016llx, %.0f ms\n", s, a.w, a.h,
                    a.w * static_cast<double>(a.h) / (1024.0 * 1024.0), a.usedH, a.glyphs, a.names ? "name glyphs" : "NAME GLYPHS MISSING",
                    a.hash, a.ms);
        char what[96];
        std::snprintf(what, sizeof(what), "atlas at scale %.2f within %s", s, s < 1.1f ? "2048 x 2048" : "2048 x 4096");
        check(s < 1.1f ? (a.w <= 2048 && a.h <= 2048) : (a.w <= 2048 && a.h <= 4096) || (a.w <= 4096 && a.h <= 2048), what);
        std::snprintf(what, sizeof(what), "name glyphs at scale %.2f", s);
        check(a.names, what);
    }
}

// The first-start screen: Start inside the window and clickable at every size, the cards above it, the last card reachable
// (by scrolling where the window is too small). Up to 1.0.5 Start was below the edge of small windows, and the screen
// came back with every press of the menu key.
void testWelcome() {
    struct Size {
        float monitorH, w, h;
        bool scrolls;
    };
    const Size sizes[] = {
        {1080, 1280, 720, false},  {1440, 1600, 900, false}, {1920, 1600, 900, false}, {1080, 1600, 900, false},
        {1440, 1920, 1080, false}, {2160, 1920, 1080, false}, {1080, 1920, 1080, false}, {1440, 2560, 1440, false},
        {2160, 3840, 2160, false}, {1080, 800, 600, true},   {1080, 640, 480, true},   {2160, 640, 480, true},
        {1920, 1080, 1920, false}, {2400, 1080, 2400, false}, {1080, 2400, 1080, false}, {800, 360, 800, true},
        {360, 800, 360, true},     {1080, 320, 240, true},
    };
    for (int theme : {static_cast<int>(kThemeStadium), static_cast<int>(kThemeExchange), static_cast<int>(kThemeClassic)}) {
        for (const Size& z : sizes) {
            ImGuiContext* ctx = ImGui::CreateContext();
            ImGuiIO& io = ImGui::GetIO();
            io.IniFilename = nullptr;
            setTheme(theme, HORIZON_GAME_TMNF);
            const float s = displayScale(z.monitorH, z.w, z.h, 0, 0, true).scale;
            loadFonts(s);
            applyStyle(s);
            unsigned char* px = nullptr;
            int tw = 0, th = 0;
            io.Fonts->GetTexDataAsAlpha8(&px, &tw, &th);
            io.DisplaySize = ImVec2(z.w, z.h);
            io.DeltaTime = 1.0f / 30.0f;
            Model m;
            m.welcome = true;
            m.theme = theme;
            m.menuFullscreen = true;
            Actions a;
            int started = 0, mode = -1;
            a.finishWelcome = [&] { started++; };
            a.setMenuMode = [&](int v) { mode = v; };
            auto run = [&](int n) {
                for (int i = 0; i < n; ++i) {
                    bool open = true;
                    ImGui::NewFrame();
                    drawMenu(m, a, &open);
                    ImGui::Render();
                }
            };
            auto click = [&](const float* r) {
                io.AddMousePosEvent(r[0] + r[2] * 0.5f, r[1] + r[3] * 0.5f);
                run(2);
                io.AddMouseButtonEvent(0, true);
                run(2);
                io.AddMouseButtonEvent(0, false);
                run(2);
            };
            run(20);
            const MenuMetrics& mm = menuMetrics();
            char name[96];
            std::snprintf(name, sizeof(name), "welcome %.0fx%.0f on %.0f lines, theme %d, scale %.2f: ", z.w, z.h, z.monitorH, theme, s);
            const std::string n = name;
            check(mm.start[0] >= 0.0f && mm.start[1] >= 0.0f && mm.start[0] + mm.start[2] <= z.w && mm.start[1] + mm.start[3] <= z.h, n + "Start inside the window");
            check(mm.cards[1] + mm.cards[3] <= mm.start[1], n + "the cards end above Start");
            check(mm.lastCard[0] + mm.lastCard[2] <= z.w, n + "the last card is not cut off at the right");
            const bool below = mm.lastCard[1] + mm.lastCard[3] > mm.cards[1] + mm.cards[3] + 0.5f;
            check(below == z.scrolls, n + (below ? "scrolls" : "does not scroll"));
            click(mm.start);
            check(started == 1, n + "a click on Start");
            if (below) {
                io.AddMousePosEvent(z.w * 0.5f, mm.cards[3] * 0.5f);
                run(2);
                for (int i = 0; i < 60; ++i) {
                    io.AddMouseWheelEvent(0.0f, -1.0f);
                    run(1);
                }
                check(mm.lastCard[1] + mm.lastCard[3] <= mm.cards[1] + mm.cards[3] + 1.0f, n + "the wheel reaches the last card");
            }
            click(mm.lastCard);
            check(mode == kMenuWindow && started == 1, n + "a click on the last card");
            ImGui::DestroyContext(ctx);
        }
    }
    setTheme(kThemeStadium, HORIZON_GAME_TMNF);
}

// A host with its own look and mark: Exchange's shapes, and its windowed menu lies above the widgets.
void testHostLook() {
    hostTheme().name = "Mine";
    hostTheme().tokens.accent = hexRgba(0x123456);
    hostTheme().font = "Barlow-Regular.ttf";
    hostTheme().fontBold = "Barlow-SemiBold.ttf";
    check(themeFromSetting(kThemeHost) == kThemeHost && std::string(themeName(kThemeHost)) == "Mine", "host look: known by its name");
    for (bool brand : {false, true}) {
        ImGuiContext* ctx = ImGui::CreateContext();
        ImGuiIO& io = ImGui::GetIO();
        io.IniFilename = nullptr;
        setTheme(kThemeHost, HORIZON_GAME_TMNF);
        setBrand(brand ? [](ImDrawList*, ImVec2, float) {} : static_cast<MarkFn>(nullptr), brand ? "Powered by a test" : nullptr);
        loadFonts(1.0f);
        applyStyle(1.0f);
        check(near(tokens().accent.r, 0x12 / 255.0f) && exchangeShapes(tokens().theme), "host look: its colours, Exchange's shapes");
        unsigned char* px = nullptr;
        int tw = 0, th = 0;
        io.Fonts->GetTexDataAsAlpha8(&px, &tw, &th);
        io.DisplaySize = ImVec2(1280.0f, 720.0f);
        io.DeltaTime = 1.0f / 30.0f;
        Model m;
        m.theme = kThemeHost;
        m.menuFullscreen = false;
        for (int i = 0; i < 10; ++i) {
            bool open = true;
            ImGui::NewFrame();
            ImGui::SetNextWindowPos(ImVec2(600.0f, 80.0f));
            ImGui::Begin("hud", nullptr, ImGuiWindowFlags_NoTitleBar | ImGuiWindowFlags_NoFocusOnAppearing);
            ImGui::TextUnformatted("1:23.45");
            ImGui::End();
            drawMenu(m, Actions(), &open);
            ImGui::Render();
        }
        const bool under = ImGui::FindWindowDisplayIndex(ImGui::FindWindowByName("hud")) < ImGui::FindWindowDisplayIndex(ImGui::FindWindowByName("##horizon_panel"));
        check(under == brand, brand ? "host mark: the widgets lie under the windowed menu" : "no host mark: above it, as before");
        ImGui::DestroyContext(ctx);
    }
    check(std::string(tr("Log")) == "Log", "tr: the word itself");
    setText("Log", "Protokoll");
    check(std::string(tr("Log")) == "Protokoll", "tr: the host's word");
    setText("Log", "Log");
    setBrand(nullptr, nullptr);
    setTheme(kThemeStadium, HORIZON_GAME_TMNF);
}

// ck::stripCodes: the game's rules for $ codes, UTF-8 kept whole, "fancy" letters outside the BMP turned into letters.
void testStripCodes() {
    check(ck::stripCodes("$f00Red$oBold $$5 $l[http://x.y]Link$l $123$h[abc]Help") == "RedBold $5 Link Help", "codes, links");
    check(ck::stripCodes("$fffA$0g$$$") == "Ag$", "1-digit colour, $ at the end");
    check(ck::stripCodes("$09BC") == "C", "at most 3 colour digits");
    // "$f" + subscript x (E2 82 93): the colour stops at the non-hex byte, the x stays whole
    check(ck::stripCodes("$f\xE2\x82\x93y") == "\xE2\x82\x93y", "colour before a multi-byte letter");
    // "$" + Thai ro rua (E0 B8 A3): one code, the whole character (before: one byte, the rest drew as \"?\")
    check(ck::stripCodes("a$\xE0\xB8\xA3" "b") == "ab", "code letter is a whole character");
    // mathematical bold A (F0 9D 90 80), script small b (F0 9D 92 B7), bold digit 7 (F0 9D 9F 95), bold alpha (F0 9D 9B 82)
    check(ck::stripCodes("\xF0\x9D\x90\x80\xF0\x9D\x92\xB7\xF0\x9D\x9F\x95") == "Ab7", "math letters and digits");
    check(ck::stripCodes("\xF0\x9D\x9B\x82") == "\xCE\xB1", "math Greek alpha");
    // squared A, negative circled B, regional indicators D E (F0 9F 84 B0, F0 9F 85 91, F0 9F 87 A9, F0 9F 87 AA)
    check(ck::stripCodes("\xF0\x9F\x84\xB0\xF0\x9F\x85\x91\xF0\x9F\x87\xA9\xF0\x9F\x87\xAA") == "ABDE", "enclosed letters");
    check(ck::stripCodes("\xF0\x9F\x98\x80x") == "\xF0\x9F\x98\x80x", "other characters outside the BMP stay");
    check(ck::stripCodes("\xFF" "a\xC3") == "\xFF" "a\xC3", "bytes that are not UTF-8 stay");
    check(ck::plainLetter(0x1D455) == 'h' && ck::plainLetter(0x1D7FF) == '9' && ck::plainLetter(0x1F600) == 0, "plainLetter");
}

// otmf_icons.h (OpenTMF names) has the same values as the HZ_ICON_* list; tools/gen_otmf_icons.py --check compares all.
void testOtmfIcons() {
    check(OTMF_ICON_SETTINGS == HZ_ICON_SETTINGS && std::string(OTMF_ICON_SETTINGS_U8) == HZ_ICON_SETTINGS_U8, "otmf icon: settings");
    check(OTMF_ICON_MENU == HZ_ICON_MENU && std::string(OTMF_ICON_MENU_U8) == HZ_ICON_MENU_U8, "otmf icon: menu");
    check(OTMF_ICON_LAYOUT_GRID == HZ_ICON_LAYOUT_GRID && std::string(OTMF_ICON_LAYOUT_GRID_U8) == HZ_ICON_LAYOUT_GRID_U8,
          "otmf icon: layout grid");
    check(OTMF_ICON_COUNT >= 50, "otmf icon count");
}

} // namespace

int main() {
    testScale();
    testAnchor();
    testProductName();
    testToastQueue();
    testStripCodes();
    testFontsAndFrame();
    testPlaceOffHud();
    testHudRects();
    testAtlasSizes();
    testWelcome();
    testHostLook();
    testOtmfIcons();
    std::printf("horizon-ui-core: %d passed, %d failed\n", g_pass, g_fail);
    return g_fail ? 1 : 0;
}
