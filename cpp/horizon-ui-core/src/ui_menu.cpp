// The menu: Stadium fullscreen (or a window) with round tabs at the top, Exchange a centred window (or fullscreen) with
// the sidebar (mods, Horizon pages, other mods) and the selected page; the glass behind it; the first-start screen.
#include "horizon_ui/ui.h"
#include "horizon_ui/ui_common.h"

#include "imgui.h"
#include "imgui_internal.h" // the windows' order (HUD under the fullscreen menu)
#include "horizon_imgui.h" // HZ_ICON_*

#include <algorithm>
#include <cmath>
#include <cstring>

namespace horizon {
namespace ui {

using namespace detail;

namespace {

struct MenuState {
    std::string sel;          // "general", "hotkeys", "log", "about", "plugin:<id>", "other:<file>", "mods" (resolve), "" (first open)
    int logFilter = 0;        // 0 all, 1 problems
    int captureHandle = 0;    // hotkey waiting for a key
    bool captureEnded = false;
    std::string note;         // short message under the key controls
    double noteUntil = 0.0;
    double openedAt = 0.0;
    int lastFrame = -10;
    std::string tabPlugin;    // selectPanelTab: plugin whose page selects tabKey once
    std::string tabKey;       // "" = Settings
    bool tabPending = false;
    int scaleDrag = 0;        // content scale slider value while it is dragged (0 = not dragged)
    bool narrowPage = false;  // narrow menu (small window): the page is shown instead of the list
    bool narrow = false;      // the last frame used the narrow layout
    bool rowClicked = false;  // a sidebar row was clicked in this frame
    float menuAlpha = 1.0f;   // menu background opacity (General) relative to the default 94 %: sidebar and dim layer
    std::string lastMod;      // Stadium: the mod page the Mods tab opens on
    std::vector<std::pair<std::string, std::string>> ownTab; // HORIZON_PANEL_OWN_TABS: plugin id -> the panel shown ("" Settings)
};
MenuState g;
MenuMetrics g_metrics;

float clamp01(float v) {
    return v < 0.0f ? 0.0f : (v > 1.0f ? 1.0f : v);
}

const PluginView* findPlugin(const Model& m, const std::string& id) {
    for (const PluginView& p : m.plugins) {
        if (p.id == id) return &p;
    }
    return nullptr;
}
const GroupView* findGroup(const Model& m, const std::string& id) {
    for (const GroupView& gv : m.groups)
        if (gv.id == id) return &gv;
    return nullptr;
}
// The group a module is shown in (nullptr: listed alone).
const GroupView* groupOfPlugin(const Model& m, const std::string& pluginId) {
    for (const GroupView& gv : m.groups)
        for (const GroupFeatureView& fv : gv.features)
            if (fv.pluginId == pluginId) return &gv;
    return nullptr;
}
const OtherModView* findOther(const Model& m, const std::string& file) {
    for (const OtherModView& o : m.otherMods) {
        if (o.file == file) return &o;
    }
    return nullptr;
}
bool startsWith(const std::string& s, const char* prefix) {
    return s.compare(0, std::strlen(prefix), prefix) == 0;
}

// The pointer is over a window that takes the mouse (a widget, a popped-out panel, a free plugin window, a
// plugin's own window). ImGui finds it at the start of the frame from last frame's windows.
bool pointerOverAnyWindow() {
    return ImGui::IsWindowHovered(ImGuiHoveredFlags_AnyWindow | ImGuiHoveredFlags_AllowWhenBlockedByPopup |
                                  ImGuiHoveredFlags_AllowWhenBlockedByActiveItem);
}

// The fullscreen menu covers the race's HUD: the host's widgets and the windows a plugin draws for the race itself (TMVS'
// split times). At their default places they lay over the mod list and the close button and took the clicks there. They
// are moved in layout mode. Order, back to front: HUD, glass, menu, then what is opened on purpose (popped-out panels,
// free plugin windows). The menu as a window leaves the race visible beside it: there the HUD stays above, except
// in a host with its own mark (then `glass` is the menu itself).
struct MenuCover {
    int frame = -10;             // the ImGui frame the fullscreen menu was drawn in
    ImGuiWindow* glass = nullptr; // valid in that frame
    std::vector<ImGuiID> lowered; // windows put under it, to come back above the window menu
};
MenuCover g_cover;

void lower(ImGuiWindow* w) {
    w = w->RootWindow;
    if (std::find(g_cover.lowered.begin(), g_cover.lowered.end(), w->ID) == g_cover.lowered.end()) g_cover.lowered.push_back(w->ID);
    if (ImGui::FindWindowDisplayIndex(w) > ImGui::FindWindowDisplayIndex(g_cover.glass)) ImGui::BringWindowToDisplayBehind(w, g_cover.glass);
}

// A window a plugin drew this frame, before the menu, that is there to be looked at: no title bar, and it never takes the
// focus or the mouse. Horizon's own windows are not meant (the bar).
bool pluginHud(const ImGuiWindow* w) {
    return w->Active && w->LastFrameActive == ImGui::GetFrameCount() && w->RootWindow == w && (w->Flags & ImGuiWindowFlags_NoTitleBar) &&
           (w->Flags & (ImGuiWindowFlags_NoFocusOnAppearing | ImGuiWindowFlags_NoMouseInputs)) &&
           !(w->Flags & (ImGuiWindowFlags_ChildWindow | ImGuiWindowFlags_Popup | ImGuiWindowFlags_Tooltip | ImGuiWindowFlags_Modal)) &&
           std::strncmp(w->Name, "##horizon_", 10) != 0 && std::strncmp(w->Name, "##hz", 4) != 0;
}

// After the Begin of the fullscreen menu (or the first-start screen): the glass right under it, the HUD under the glass.
void coverHud(ImGuiWindow* glass) {
    if (glass != ImGui::GetCurrentWindow()) ImGui::BringWindowToDisplayBehind(glass, ImGui::GetCurrentWindow());
    g_cover.frame = ImGui::GetFrameCount();
    g_cover.glass = glass;
    std::vector<ImGuiWindow*> hud;
    for (ImGuiWindow* w : ImGui::GetCurrentContext()->Windows)
        if (pluginHud(w)) hud.push_back(w);
    for (ImGuiWindow* w : hud) lower(w);
}

// After the Begin of the menu as a window: what the fullscreen menu covered is above it again.
void uncoverHud() {
    ImGuiWindow* menu = ImGui::GetCurrentWindow();
    for (ImGuiID id : g_cover.lowered) {
        ImGuiWindow* w = ImGui::FindWindowByID(id);
        if (w && ImGui::FindWindowDisplayIndex(w) < ImGui::FindWindowDisplayIndex(menu)) ImGui::BringWindowToDisplayBehind(menu, w);
    }
    g_cover.lowered.clear();
}

// The theme's segmented control (ckui: slanted boxes in Stadium, a sunken strip in Exchange). Returns the (new) selection.
int segmented(const char* id, const char* const* labels, int n, int sel, float h, ImFont* font) {
    (void)font; // the theme's label font
    return ck::segmented(look(), id, labels, n, sel, h);
}

// Close button with a cross (round in Exchange, square in Stadium); true when clicked.
bool closeButton(ImVec2 p, float d) {
    const float s = scale();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    ImGui::SetCursorScreenPos(p);
    const bool clicked = ImGui::InvisibleButton("##close", ImVec2(d, d));
    const bool hov = ImGui::IsItemHovered();
    if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    const ImVec2 c(p.x + d * 0.5f, p.y + d * 0.5f);
    if (cardTheme()) dl->AddCircleFilled(c, d * 0.5f, hov ? W(0.14f) : W(0.07f), 32);
    else ck::slantBox(dl, p, ImVec2(p.x + d, p.y + d), 0.0f, 0.0f, hov ? W(0.16f) : W(0.08f));
    const float a = d * 0.2f;
    const ImU32 col = U(hov ? tokens().text : tokens().text2);
    dl->AddLine(ImVec2(c.x - a, c.y - a), ImVec2(c.x + a, c.y + a), col, 1.6f * s);
    dl->AddLine(ImVec2(c.x - a, c.y + a), ImVec2(c.x + a, c.y - a), col, 1.6f * s);
    return clicked;
}

// Switch with its own hit area and animation. Returns true when clicked (and usable).
bool inlineSwitch(const char* id, ImVec2 pos, ImVec2 size, bool on, bool usable, bool* hoveredOut) {
    const float s = scale();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    ImGui::SetCursorScreenPos(ImVec2(pos.x - 4.0f * s, pos.y - 4.0f * s));
    const bool clicked = ImGui::InvisibleButton(id, ImVec2(size.x + 8.0f * s, size.y + 8.0f * s));
    const bool hov = ImGui::IsItemHovered();
    float& anim = *ImGui::GetStateStorage()->GetFloatRef(ImGui::GetItemID(), on ? 1.0f : 0.0f);
    const float target = on ? 1.0f : 0.0f;
    const float step = ImGui::GetIO().DeltaTime / 0.12f;
    if (anim < target) anim = std::min(target, anim + step);
    if (anim > target) anim = std::max(target, anim - step);
    drawSwitch(dl, pos, size, anim, usable, hov && usable);
    if (hov && usable) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    if (hoveredOut) *hoveredOut = hov;
    return clicked && usable;
}

// ---- Stadium: shared pieces --------------------------------------------------------------------------

bool stadium() { return !cardTheme(); }

// Text cut to maxW at a font size (letter spacing sp), "..." at the end; UTF-8 safe.
std::string fitText(ImFont* f, float size, const std::string& text, float maxW, float sp = 0.0f) {
    f = F(f);
    if (ck::spacedWidth(f, size, text.c_str(), sp) <= maxW) return text;
    std::string cut = text;
    while (!cut.empty()) {
        cut.pop_back();
        while (!cut.empty() && (static_cast<unsigned char>(cut.back()) & 0xC0u) == 0x80u) cut.pop_back();
        if (ck::spacedWidth(f, size, (cut + "...").c_str(), sp) <= maxW) return cut + "...";
    }
    return "...";
}
// A label in the theme's label font (Stadium: capitals, letter-spaced) at p, size px. Returns its width.
float labelText(ImDrawList* dl, ImVec2 p, float size, ImU32 col, const std::string& text, float maxW = 1e9f) {
    const ck::Look L = look();
    ImFont* f = F(fonts().label);
    const float sp = ck::labelSpacing(L, size);
    const std::string up = fitText(f, size, ck::caps(L, text.c_str()), maxW, sp);
    ck::spacedText(dl, f, size, p, col, up.c_str(), sp);
    return ck::spacedWidth(f, size, up.c_str(), sp);
}
float labelWidth(float size, const std::string& text) {
    const ck::Look L = look();
    return ck::spacedWidth(F(fonts().label), size, ck::caps(L, text.c_str()).c_str(), ck::labelSpacing(L, size));
}
// Big title text in the display font (Stadium: italic capitals) at p, size px, cut to maxW. Returns its width.
float displayText(ImDrawList* dl, ImVec2 p, float size, ImU32 col, const std::string& text, float maxW = 1e9f) {
    ImFont* f = F(fonts().display);
    const std::string shown = fitText(f, size, tokens().upperLabels ? ck::caps(look(), text.c_str()) : text, maxW);
    dl->AddText(f, size, p, col, shown.c_str());
    return f->CalcTextSizeA(size, FLT_MAX, 0.0f, shown.c_str()).x;
}

// The accent slab with the product name (default "HORIZON") (Stadium: slanted, dark ink on the accent; Exchange: rounded). size: the text's px.
// Returns its height; *wOut its width.
float drawSlab(ImDrawList* dl, ImVec2 p, float size, float* wOut = nullptr) {
    const float s = scale();
    const Tokens& t = tokens();
    ImFont* f = F(fonts().display);
    const char* text = productName();
    const float tw = f->CalcTextSizeA(size, FLT_MAX, 0.0f, text).x;
    const float h = std::floor(size * 1.18f);
    const float k = h * t.skew;
    const float w = tw + 36.0f * s + k;
    ck::slantBox(dl, p, ImVec2(p.x + w, p.y + h), t.skew, t.radiusSm * s, U(t.accent));
    dl->AddText(f, size, ImVec2(std::floor(p.x + (w - tw) * 0.5f), std::floor(p.y + (h - size) * 0.5f)), U(t.accentInk), text);
    if (wOut) *wOut = w;
    return h;
}

// The host's mark and the product's name (setBrand), h high. Returns the width.
float drawBrand(ImDrawList* dl, ImVec2 p, float h) {
    brandMark()(dl, p, h);
    ImFont* f = F(fonts().display);
    const float size = std::floor(h * 0.62f), x = p.x + h + std::floor(h * 0.28f);
    dl->AddText(f, size, ImVec2(x, std::floor(p.y + (h - size) * 0.5f)), U(tokens().text), productName());
    return x - p.x + f->CalcTextSizeA(size, FLT_MAX, 0.0f, productName()).x;
}

// A round button: a white ring (filled when active), lighter under the pointer. Returns true when clicked.
bool ringButton(const char* id, ImVec2 c, float r, bool active, bool* hovOut = nullptr) {
    const float s = scale();
    ImGui::SetCursorScreenPos(ImVec2(c.x - r, c.y - r));
    const bool clicked = ImGui::InvisibleButton(id, ImVec2(r * 2.0f, r * 2.0f));
    const bool hov = ImGui::IsItemHovered();
    if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    ImDrawList* dl = ImGui::GetWindowDrawList();
    if (active) dl->AddCircleFilled(c, r, W(1.0f), 48);
    else if (hov) dl->AddCircleFilled(c, r, W(0.12f), 48);
    dl->AddCircle(c, r - 1.0f * s, W(active || hov ? 1.0f : 0.9f), 48, 2.0f * s);
    if (hovOut) *hovOut = hov;
    return clicked;
}

// One icon (UTF-8, one codepoint) centred on c by the box it really draws (the glyph's X0..X1, Y0..Y1 at this size, its
// GlyphOffset included), not by its advance and the line height: those put Lucide icons off centre by a pixel or two.
void drawGlyphCentred(ImDrawList* dl, ImFont* font, float size, ImVec2 c, ImU32 col, const char* utf8) {
    font = F(font);
    unsigned int cp = 0;
    ImTextCharFromUtf8(&cp, utf8, nullptr);
    const ImFontGlyph* gl = cp ? font->FindGlyphNoFallback(static_cast<ImWchar>(cp)) : nullptr;
    if (!gl) {
        const ImVec2 sz = font->CalcTextSizeA(size, FLT_MAX, 0.0f, utf8);
        dl->AddText(font, size, ImVec2(std::floor(c.x - sz.x * 0.5f), std::floor(c.y - sz.y * 0.5f)), col, utf8);
        return;
    }
    const float k = size / font->FontSize;
    const float gx = (gl->X0 + gl->X1) * 0.5f * k, gy = (gl->Y0 + gl->Y1) * 0.5f * k;
    dl->AddText(font, size, ImVec2(std::floor(c.x - gx + 0.5f), std::floor(c.y - gy + 0.5f)), col, utf8);
}

// A slanted chip (Stadium) with a capital label; filled: the colour as ground with dark ink, else a tint of it.
// Returns its width.
float slantChipWidth(float h, float size, const std::string& text, bool dot) {
    const float s = scale();
    return labelWidth(size, text) + 20.0f * s + (dot ? 12.0f * s : 0.0f) + h * tokens().skew;
}
float slantChip(ImDrawList* dl, ImVec2 p, float h, float size, const std::string& text, const Rgba& c, bool filled, bool dot) {
    const float s = scale();
    const Tokens& t = tokens();
    const float w = slantChipWidth(h, size, text, dot);
    const float k = h * t.skew;
    ck::slantBox(dl, p, ImVec2(p.x + w, p.y + h), t.skew, 0.0f, filled ? U(c) : U(c, 0.16f));
    float x = p.x + 10.0f * s + k * 0.5f;
    const ImU32 tc = filled ? U(t.accentInk) : U(lighten(c, 0.25f));
    if (dot) {
        const float d = 3.0f * s;
        dl->AddRectFilled(ImVec2(x, p.y + h * 0.5f - d), ImVec2(x + d * 2.0f, p.y + h * 0.5f + d), filled ? tc : U(c));
        x += 12.0f * s;
    }
    labelText(dl, ImVec2(x, std::floor(p.y + (h - size) * 0.5f)), size, tc, text);
    return w;
}

// Stadium's list row: a translucent bar 52 px high, an accent bar on the selected one, the mod's icon as a square tile
// (iconFor(iconKey); without one its initials on a dark tile), the name (with its status under it when that is more than
// on/off), a square switch at the right. Returns true when the row (not the switch) was clicked.
// The host's own page has the switches of the mods: the list only leads to their pages, which have one too.
bool listSwitches() { return !brandMark(); }

bool stadiumRow(const char* id, const std::string& name, const std::string& sub, const Rgba& subColour, bool selected, bool dimName,
                bool hasSwitch, bool on, bool usable, bool* switchClicked, bool* switchHovered, const std::string& iconKey) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 pos = ImGui::GetCursorScreenPos();
    const ImVec2 size(ImGui::GetContentRegionAvail().x, 52.0f * s);
    ImGui::PushID(id);
    ImGui::SetNextItemAllowOverlap();
    const bool clicked = ImGui::InvisibleButton("##row", size);
    const bool hov = ImGui::IsWindowHovered() && ImGui::IsMouseHoveringRect(pos, ImVec2(pos.x + size.x, pos.y + size.y));
    dl->AddRectFilled(pos, ImVec2(pos.x + size.x, pos.y + size.y), selected ? W(0.14f) : hov ? W(0.09f) : W(0.045f));
    const float cy = pos.y + size.y * 0.5f;
    if (selected) {
        // a slanted bar 6 px wide, 30 px high (narrower than its slant, so drawn by hand)
        const float bh = 15.0f * s, bw = 6.0f * s, k = bh * 2.0f * t.skew;
        const ImVec2 q[4] = {ImVec2(pos.x + 14.0f * s + k, cy - bh), ImVec2(pos.x + 14.0f * s + k + bw, cy - bh), ImVec2(pos.x + 14.0f * s + bw, cy + bh),
                             ImVec2(pos.x + 14.0f * s, cy + bh)};
        dl->AddConvexPolyFilled(q, 4, U(t.accent));
    }
    {
        const float ts = std::floor(30.0f * s);
        const ImVec2 ta(std::floor(pos.x + 36.0f * s), std::floor(cy - ts * 0.5f)), tb(ta.x + ts, ta.y + ts);
        if (const unsigned long long tex = iconFor(iconKey)) {
            dl->AddImage(static_cast<ImTextureID>(tex), ta, tb);
        } else {
            dl->AddRectFilled(ta, tb, U(Rgba{0.0f, 0.0f, 0.0f, 0.40f}));
            const float isz = std::floor(14.0f * s);
            const std::string ini = initials(name);
            const float iw = labelWidth(isz, ini);
            labelText(dl, ImVec2(std::floor(ta.x + (ts - iw) * 0.5f), std::floor(ta.y + (ts - isz) * 0.5f)), isz, U(dimName ? t.muted : t.text2), ini);
        }
        dl->AddRect(ta, tb, W(selected ? 0.60f : 0.22f), 0.0f, 0, 1.0f);
    }
    const float textX = pos.x + 78.0f * s;
    const ImVec2 swSize(44.0f * s, 22.0f * s);
    const ImVec2 swPos(pos.x + size.x - 14.0f * s - swSize.x, cy - swSize.y * 0.5f);
    const float textW = (hasSwitch ? swPos.x - 12.0f * s : pos.x + size.x - 12.0f * s) - textX;
    ImFont* nameFont = F(selected ? f.bodyBold : f.body);
    const float bodyH = nameFont->FontSize, smallH = F(f.small)->FontSize;
    const float top = sub.empty() ? cy - bodyH * 0.5f : cy - (bodyH + smallH + 1.0f * s) * 0.5f;
    drawText(dl, nameFont, ImVec2(textX, top), U(dimName ? t.muted : t.text), ellipsize(nameFont, name, textW));
    if (!sub.empty()) drawText(dl, f.small, ImVec2(textX, top + bodyH + 1.0f * s), U(subColour), ellipsize(f.small, sub, textW));
    bool swHov = false;
    bool swClicked = false;
    if (hasSwitch) swClicked = inlineSwitch("##sw", swPos, swSize, on, usable, &swHov);
    if (switchClicked) *switchClicked = swClicked;
    if (switchHovered) *switchHovered = swHov;
    if (hov && !swHov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    ImGui::SetCursorScreenPos(ImVec2(pos.x, pos.y + size.y));
    ImGui::Dummy(ImVec2(1.0f, 3.0f * s));
    ImGui::PopID();
    if (clicked && !swHov) g.rowClicked = true;
    return clicked && !swHov;
}

// ---- settings rows of the host's pages (ckui rows: Stadium bars, Exchange lines) ----------------------

float g_colW = 600.0f; // the column the rows of the current page fill

void hSection(const char* text, bool first = false) {
    const float s = scale();
    ImGui::Dummy(ImVec2(0.0f, (first ? 2.0f : 14.0f) * s));
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const ck::Look L = look();
    const float size = F(fonts().label)->FontSize;
    const float h = ck::drawSectionHeader(L, ImGui::GetWindowDrawList(), p, g_colW, text, size);
    ImGui::Dummy(ImVec2(g_colW, h + 6.0f * s));
}
void hRowBegin(const char* label, const std::string& sub = std::string(), bool enabled = true, const char* help = nullptr) {
    const float s = scale();
    ck::rowBeginL(look(), g_colW, ImGui::GetFrameHeight() + (sub.empty() ? 12.0f : 18.0f) * s, label, help, sub.empty() ? nullptr : sub.c_str(),
                  enabled);
}
void hRowEnd() { ck::rowEndL(look()); }
ImVec2 switchSize() {
    const float s = scale();
    return cardTheme() ? ImVec2(44.0f * s, 24.0f * s) : ImVec2(44.0f * s, 22.0f * s);
}
bool hSwitch(const char* id, bool on, bool usable) {
    const ImVec2 sz = switchSize();
    ck::rowControl(sz.x, sz.y);
    return ck::toggle(look(), id, sz, on, usable);
}
float cyclerW() { return std::min(250.0f * scale(), ck::rowControlRoom()); }
int hCycler(const char* id, const char* const* labels, int n, int sel, bool enabled = true) {
    if (tokens().theme == kThemeClassic) {
        // Classic: the segmented strip of 0.3
        const ck::Look L = look();
        const float h = ImGui::GetFrameHeight();
        ck::rowControl(ck::segmentedWidth(L, labels, n, h, 12.0f), h);
        ImGui::BeginDisabled(!enabled);
        const int r = ck::segmented(L, id, labels, n, sel, h, nullptr, 12.0f);
        ImGui::EndDisabled();
        return enabled ? r : sel;
    }
    const float w = cyclerW();
    ck::rowControl(w, ImGui::GetFrameHeight());
    return ck::cycler(look(), id, labels, n, sel, w, 0.0f, enabled);
}
bool hSlider(const char* id, int* v, int mn, int mx, const char* fmt, int step = 1, bool* active = nullptr, float extraRight = 0.0f) {
    const float w = std::min(300.0f * scale(), ck::rowControlRoom() - extraRight);
    ck::rowControl(w + extraRight, ImGui::GetFrameHeight());
    if (tokens().theme == kThemeClassic) {
        // Classic: ImGui's slider of 0.3, the value in the frame
        ImGui::SetNextItemWidth(w);
        const bool c = ImGui::SliderInt(id, v, mn, mx, fmt);
        if (active) *active = ImGui::IsItemActive();
        return c;
    }
    return ck::sliderInt(look(), id, v, mn, mx, fmt, w, step, true, active);
}
// Read-only value at the right of a row.
void hValue(const std::string& value, const Rgba* colour = nullptr) {
    const float maxW = ck::rowControlRoom();
    const std::string shown = ellipsize(ImGui::GetFont(), value.empty() ? std::string("-") : value, maxW);
    const float w = ImGui::CalcTextSize(shown.c_str()).x;
    ck::rowControl(w, ImGui::GetFontSize());
    ImGui::PushStyleColor(ImGuiCol_Text, toVec(colour ? *colour : tokens().text2));
    ImGui::TextUnformatted(shown.c_str());
    ImGui::PopStyleColor();
}
void hValueRow(const char* label, const std::string& value) {
    hRowBegin(label);
    hValue(value);
    hRowEnd();
}

// ---- header ----------------------------------------------------------------------------------------

void drawHeader(const Model& model, bool* open) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const float width = ImGui::GetContentRegionAvail().x;
    const float titleH = F(f.title)->FontSize;
    const float smallH = F(f.small)->FontSize;
    const float height = titleH + smallH + 6.0f * s;

    // Exchange: the header row on a #222 bar over the whole window top, a 3 px accent line under it (the website's)
    if (t.header.a > 0.0f) {
        const ImVec2 wp = ImGui::GetWindowPos();
        const float ww = ImGui::GetWindowSize().x;
        const float bottom = std::floor(p.y + height + 8.0f * s);
        const float line = std::floor(3.0f * s + 0.5f);
        dl->AddRectFilled(wp, ImVec2(wp.x + ww, bottom), U(t.header), t.radiusLg * s, ImDrawFlags_RoundCornersTop);
        dl->AddRectFilled(ImVec2(wp.x, bottom), ImVec2(wp.x + ww, bottom + line), U(t.accent));
    }

    float aspect = 1.0f;
    float logoEnd = p.x;
    if (brandMark()) {
        logoEnd = p.x + drawBrand(dl, p, height);
    } else if (const unsigned long long logo = logoWordmark(&aspect)) {
        // the TM Horizon wordmark (planet + chrome TM + HORIZON), as tall as the title line
        const float lh = titleH * 1.15f;
        dl->AddImage(static_cast<ImTextureID>(logo), ImVec2(p.x, p.y - titleH * 0.08f), ImVec2(p.x + lh * aspect, p.y - titleH * 0.08f + lh));
        logoEnd = p.x + lh * aspect;
    } else {
        const std::string tm = "TM ";
        drawText(dl, f.title, p, U(t.text), tm);
        drawText(dl, f.title, ImVec2(p.x + textSize(f.title, tm).x, p.y), U(t.accent), productName());
        logoEnd = p.x + textSize(f.title, tm + productName()).x;
    }

    const float closeD = 30.0f * s;
    const float rightX = p.x + width;
    const float midY = p.y + height * 0.5f;
    if (closeButton(ImVec2(rightX - closeD, midY - closeD * 0.5f), closeD)) *open = false;

    struct Chip {
        std::string text;
        Rgba colour;
        bool dot;
        std::string tip;
    };
    std::vector<Chip> chips;
    if (model.safeMode) chips.push_back({tr("Safe mode"), t.warn, false, tr("No mods this start.")});
    if (model.runGate) chips.push_back({"Run check", t.warn, false, "Solo-only modules paused."});
    if (!brandMark()) {
        // the launcher (TM Horizon) over the bridge: 3 = connected, 2 = waiting for Allow, 0 = switched off
        const int b = model.bridgeState;
        const char* text = b == 3 ? "Launcher connected" : b == 2 ? "Launcher: allow?" : b == 0 ? "Launcher off" : "Launcher not connected";
        const Rgba& c = b == 3 ? t.ok : b == 2 ? t.warn : t.muted;
        chips.push_back({text, c, true, model.bridgeText.empty() ? std::string("TM Horizon") : "TM Horizon: " + model.bridgeText});
    }
    chips.push_back({tr(model.online ? "Game: online" : "Game: offline"), model.online ? t.ok : t.muted, true,
                     tr("Solo-only modules pause online.")});
    // Chips between the logo and the close button. When the full chips do not fit (small window), each
    // shrinks to a coloured dot and its text moves into the tooltip.
    const float chipH = 26.0f * s;
    const float gapX = 8.0f * s;
    const float room = rightX - closeD - 16.0f * s - (logoEnd + 16.0f * s);
    float full = 0.0f;
    for (const Chip& c : chips) full += chipWidth(f.small, c.text, c.dot) + gapX;
    const bool dots = full > room;
    float x = rightX - closeD - 16.0f * s;
    for (size_t i = chips.size(); i-- > 0;) {
        const float cw = dots ? chipH : chipWidth(f.small, chips[i].text, chips[i].dot);
        x -= cw;
        const ImVec2 cp(x, midY - chipH * 0.5f);
        if (dots) {
            const ImVec2 c(cp.x + chipH * 0.5f, cp.y + chipH * 0.5f);
            if (cardTheme()) {
                dl->AddCircleFilled(c, chipH * 0.5f, W(0.06f), 24);
                dl->AddCircleFilled(c, 4.0f * s, U(chips[i].colour), 16);
            } else {
                dl->AddRectFilled(cp, ImVec2(cp.x + chipH, cp.y + chipH), W(0.06f));
                dl->AddRectFilled(ImVec2(c.x - 3.5f * s, c.y - 3.5f * s), ImVec2(c.x + 3.5f * s, c.y + 3.5f * s), U(chips[i].colour));
            }
        } else {
            drawChip(dl, cp, chipH, f.small, chips[i].text, chips[i].colour, chips[i].dot);
        }
        if (ImGui::IsWindowHovered() && ImGui::IsMouseHoveringRect(cp, ImVec2(cp.x + cw, cp.y + chipH))) {
            if (dots) ImGui::SetTooltip("%s%s%s", chips[i].text.c_str(), chips[i].tip.empty() ? "" : "\n", chips[i].tip.c_str());
            else if (!chips[i].tip.empty()) ImGui::SetTooltip("%s", chips[i].tip.c_str());
        }
        x -= gapX;
    }
    // the game name under the logo, cut before the chips
    std::string sub = brandMark() ? std::string() : model.gameName;
    if (!model.exeVersion.empty()) sub += (sub.empty() ? "" : "  \xC2\xB7  ") + model.exeVersion;
    const float subX = p.x + 1.0f * s;
    const float subW = x - 8.0f * s - subX;
    drawText(dl, f.small, ImVec2(subX, p.y + titleH + 4.0f * s), U(t.muted), ellipsize(f.small, sub, std::max(0.0f, subW)));
    ImGui::SetCursorScreenPos(p);
    ImGui::Dummy(ImVec2(width, height));
}

// ---- sidebar ---------------------------------------------------------------------------------------

// A sidebar section ("MODS", "HORIZON") in the theme: Stadium capitals with a white underline, Exchange the label font.
void sectionLabel(const char* text) {
    const float s = scale();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    if (tokens().theme == kThemeClassic) {
        // Classic: the small muted label of 0.3
        drawText(ImGui::GetWindowDrawList(), fonts().small, ImVec2(p.x + 10.0f * s, p.y + 6.0f * s), U(tokens().muted), text);
        ImGui::Dummy(ImVec2(1.0f, F(fonts().small)->FontSize + 10.0f * s));
        return;
    }
    const float w = ImGui::GetContentRegionAvail().x;
    const ck::Look L = look();
    const float size = F(fonts().label)->FontSize * (cardTheme() ? 0.9f : 0.92f);
    const Rgba& c = cardTheme() ? tokens().muted : tokens().text;
    const HorizonColor hc{c.r, c.g, c.b, c.a};
    const float h = ck::drawSectionHeader(L, ImGui::GetWindowDrawList(), ImVec2(p.x + 4.0f * s, p.y + 10.0f * s), w - 8.0f * s, text, size, &hc);
    ImGui::Dummy(ImVec2(1.0f, h + 16.0f * s));
}

// Row background (selected / hover). Returns true when clicked.
bool rowButton(const char* id, ImVec2 size, bool selected, bool* hoveredOut) {
    const float s = scale();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    ImGui::SetNextItemAllowOverlap();
    const bool clicked = ImGui::InvisibleButton(id, size);
    if (clicked) g.rowClicked = true;
    const bool hov = ImGui::IsWindowHovered() && ImGui::IsMouseHoveringRect(p, ImVec2(p.x + size.x, p.y + size.y));
    const Tokens& t = tokens();
    const ImVec2 br(p.x + size.x, p.y + size.y);
    if (selected) {
        dl->AddRectFilled(p, br, U(t.rowSelected), t.radiusSm * s);
        dl->AddRectFilled(ImVec2(p.x, p.y + size.y * 0.25f), ImVec2(p.x + 3.0f * s, p.y + size.y * 0.75f), U(t.accent),
                          cardTheme() ? 2.0f * s : 0.0f);
    } else if (hov) {
        dl->AddRectFilled(p, br, U(t.rowHover), t.radiusSm * s);
    } else if (t.row.a > 0.0f) {
        dl->AddRectFilled(p, br, U(t.row), t.radiusSm * s);
    }
    if (hoveredOut) *hoveredOut = hov;
    return clicked;
}

void horizonRow(const char* label, const char* page, const char* icon) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const ImVec2 size(ImGui::GetContentRegionAvail().x, 32.0f * s);
    const bool selected = g.sel == page;
    bool hov = false;
    if (rowButton(label, size, selected, &hov)) g.sel = page;
    if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    const float iconW = textSize(f.body, icon).x;
    drawText(dl, f.body, ImVec2(p.x + 16.0f * s, p.y + (size.y - F(f.body)->FontSize) * 0.5f), U(selected ? t.accent : t.muted),
             icon);
    drawText(dl, selected ? f.bodyBold : f.body,
             ImVec2(p.x + 16.0f * s + iconW + 10.0f * s, p.y + (size.y - F(f.body)->FontSize) * 0.5f),
             U(selected ? t.text : t.text2), label);
}

void pluginRow(const PluginView& p, const Actions& actions) {
    if (stadium()) {
        const std::string key = "plugin:" + p.id;
        const bool plain = p.status == PluginStatus::On || p.status == PluginStatus::Off;
        bool sw = false, swHov = false;
        if (stadiumRow(key.c_str(), p.name, plain ? std::string() : std::string(statusLabel(p.status, true)), statusColour(p.status), g.sel == key,
                       !p.enabled, listSwitches(), p.enabled, canToggle(p.status), &sw, &swHov, p.id))
            g.sel = key;
        if (sw && actions.setPluginEnabled) actions.setPluginEnabled(p.id, !p.enabled);
        if (swHov && canToggle(p.status) && p.restartToSwitch)
            ImGui::SetTooltip("%s", p.restartText.empty() ? "Applies after a restart." : p.restartText.c_str());
        return;
    }
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 pos = ImGui::GetCursorScreenPos();
    const ImVec2 size(ImGui::GetContentRegionAvail().x, 40.0f * s);
    const std::string key = "plugin:" + p.id;
    ImGui::PushID(p.id.c_str());
    const bool selected = g.sel == key;
    bool hov = false;
    if (rowButton("##row", size, selected, &hov)) g.sel = key;

    const float iconR = 13.0f * s;
    drawIcon(dl, ImVec2(pos.x + 14.0f * s + iconR, pos.y + size.y * 0.5f), iconR, p.id, p.name, f.small);
    const float textX = pos.x + 14.0f * s + iconR * 2.0f + 10.0f * s;
    const ImVec2 swSize(36.0f * s, 20.0f * s);
    const ImVec2 swPos(pos.x + size.x - 12.0f * s - swSize.x, pos.y + (size.y - swSize.y) * 0.5f);
    const float textW = swPos.x - 10.0f * s - textX;
    const float bodyH = F(f.body)->FontSize, smallH = F(f.small)->FontSize;
    const float top = pos.y + (size.y - bodyH - smallH - 1.0f * s) * 0.5f;
    drawText(dl, selected ? f.bodyBold : f.body, ImVec2(textX, top), U(t.text), ellipsize(f.body, p.name, listSwitches() ? textW : textW + swSize.x));
    const Rgba sc = statusColour(p.status);
    dl->AddCircleFilled(ImVec2(textX + 3.0f * s, top + bodyH + 1.0f * s + smallH * 0.5f + 1.0f * s), 3.0f * s, U(sc), 12);
    drawText(dl, f.small, ImVec2(textX + 11.0f * s, top + bodyH + 1.0f * s), U(sc), statusLabel(p.status, true));

    bool swHov = false;
    if (listSwitches() && inlineSwitch("##sw", swPos, swSize, p.enabled, canToggle(p.status), &swHov) && actions.setPluginEnabled) {
        actions.setPluginEnabled(p.id, !p.enabled);
    }
    if (swHov && canToggle(p.status) && p.restartToSwitch) {
        ImGui::SetTooltip("%s", p.restartText.empty() ? "Applies after a restart." : p.restartText.c_str());
    } else if (hov && !swHov && !p.statusText.empty()) {
        ImGui::SetTooltip("%s", p.statusText.c_str());
    }
    if (hov && !swHov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    ImGui::SetCursorScreenPos(ImVec2(pos.x, pos.y + size.y));
    ImGui::Dummy(ImVec2(1.0f, 2.0f * s));
    ImGui::PopID();
}

// A module group (Legacy Essentials): like a module row, one switch for all of its features.
void groupRow(const GroupView& gv, const Actions& actions) {
    if (stadium()) {
        const std::string key = "group:" + gv.id;
        int on = 0;
        for (const GroupFeatureView& fv : gv.features) on += fv.enabled ? 1 : 0;
        const std::string sub = gv.enabled ? std::to_string(on) + " of " + std::to_string(gv.features.size()) + " on" : std::string();
        bool sw = false;
        if (stadiumRow(key.c_str(), gv.name, sub, tokens().muted, g.sel == key, !gv.enabled, true, gv.enabled, true, &sw, nullptr, key)) g.sel = key;
        if (sw && actions.setGroupEnabled) actions.setGroupEnabled(gv.id, !gv.enabled);
        return;
    }
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 pos = ImGui::GetCursorScreenPos();
    const ImVec2 size(ImGui::GetContentRegionAvail().x, 40.0f * s);
    const std::string key = "group:" + gv.id;
    ImGui::PushID(key.c_str());
    const bool selected = g.sel == key;
    bool hov = false;
    if (rowButton("##row", size, selected, &hov)) g.sel = key;
    const float iconR = 13.0f * s;
    drawIcon(dl, ImVec2(pos.x + 14.0f * s + iconR, pos.y + size.y * 0.5f), iconR, key, gv.name, f.small);
    const float textX = pos.x + 14.0f * s + iconR * 2.0f + 10.0f * s;
    const ImVec2 swSize(36.0f * s, 20.0f * s);
    const ImVec2 swPos(pos.x + size.x - 12.0f * s - swSize.x, pos.y + (size.y - swSize.y) * 0.5f);
    const float textW = swPos.x - 10.0f * s - textX;
    const float bodyH = F(f.body)->FontSize, smallH = F(f.small)->FontSize;
    const float top = pos.y + (size.y - bodyH - smallH - 1.0f * s) * 0.5f;
    drawText(dl, selected ? f.bodyBold : f.body, ImVec2(textX, top), U(t.text), ellipsize(f.body, gv.name, textW));
    int on = 0;
    for (const GroupFeatureView& fv : gv.features) on += fv.enabled ? 1 : 0;
    const Rgba sc = statusColour(gv.enabled ? PluginStatus::On : PluginStatus::Off);
    const std::string sub = gv.enabled ? std::to_string(on) + " of " + std::to_string(gv.features.size()) + " on" : std::string("Off");
    dl->AddCircleFilled(ImVec2(textX + 3.0f * s, top + bodyH + 1.0f * s + smallH * 0.5f + 1.0f * s), 3.0f * s, U(sc), 12);
    drawText(dl, f.small, ImVec2(textX + 11.0f * s, top + bodyH + 1.0f * s), U(sc), sub);
    bool swHov = false;
    if (inlineSwitch("##sw", swPos, swSize, gv.enabled, true, &swHov) && actions.setGroupEnabled) actions.setGroupEnabled(gv.id, !gv.enabled);
    if (hov && !swHov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    ImGui::SetCursorScreenPos(ImVec2(pos.x, pos.y + size.y));
    ImGui::Dummy(ImVec2(1.0f, 2.0f * s));
    ImGui::PopID();
}

void otherRow(const OtherModView& o) {
    if (stadium()) {
        const std::string key = "other:" + o.file;
        if (stadiumRow(key.c_str(), o.name, o.kind, tokens().muted, g.sel == key, false, false, false, false, nullptr, nullptr, "other:" + o.name)) g.sel = key;
        return;
    }
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 pos = ImGui::GetCursorScreenPos();
    const ImVec2 size(ImGui::GetContentRegionAvail().x, 40.0f * s);
    const std::string key = "other:" + o.file;
    ImGui::PushID(o.file.c_str());
    const bool selected = g.sel == key;
    bool hov = false;
    if (rowButton("##row", size, selected, &hov)) g.sel = key;
    if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    const float iconR = 13.0f * s;
    const ImVec2 c(pos.x + 14.0f * s + iconR, pos.y + size.y * 0.5f);
    if (!drawPictureIcon(dl, c, iconR, "other:" + o.name)) {
        dl->AddCircleFilled(c, iconR, W(0.10f), 32);
        drawTextCentred(dl, f.small, ImVec2(c.x, c.y - 0.5f), U(t.text2), initials(o.name));
    }
    const float textX = pos.x + 14.0f * s + iconR * 2.0f + 10.0f * s;
    const float textW = pos.x + size.x - 12.0f * s - textX;
    const float bodyH = F(f.body)->FontSize, smallH = F(f.small)->FontSize;
    const float top = pos.y + (size.y - bodyH - smallH - 1.0f * s) * 0.5f;
    drawText(dl, selected ? f.bodyBold : f.body, ImVec2(textX, top), U(t.text2), ellipsize(f.body, o.name, textW));
    drawText(dl, f.small, ImVec2(textX, top + bodyH + 1.0f * s), U(t.muted), ellipsize(f.small, o.kind, textW));
    ImGui::SetCursorScreenPos(ImVec2(pos.x, pos.y + size.y));
    ImGui::Dummy(ImVec2(1.0f, 2.0f * s));
    ImGui::PopID();
}

// A host page and nothing else to show: no other tab or row.
bool hostPageOnly(const Model& model) {
    return !model.hostPage.empty() && model.plugins.empty() && model.groups.empty() && model.otherMods.empty();
}

void drawSidebar(const Model& model, const Actions& actions, float width, float height) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImGui::PushStyleColor(ImGuiCol_ChildBg, toVec(t.sidebar, t.sidebar.a * g.menuAlpha));
    ImGui::PushStyleVar(ImGuiStyleVar_ChildRounding, t.radius * s);
    ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, t.sidebar.a > 0.0f ? ImVec2(8.0f * s, 6.0f * s) : ImVec2(0.0f, 0.0f));
    ImGui::PushStyleVar(ImGuiStyleVar_ItemSpacing, ImVec2(0.0f, 0.0f));
    const bool shown = ImGui::BeginChild("##sidebar", ImVec2(width, height), ImGuiChildFlags_AlwaysUseWindowPadding);
    ImGui::PopStyleVar(3);
    if (shown && !model.hostPage.empty()) horizonRow(model.hostPage.c_str(), "host", HZ_ICON_SLIDERS_HORIZONTAL_U8);
    if (shown && !hostPageOnly(model)) {
        sectionLabel("MODS");
        if (model.plugins.empty()) {
            const ImVec2 p = ImGui::GetCursorScreenPos();
            const float w = ImGui::GetContentRegionAvail().x - 20.0f * s;
            const std::string msg = model.safeMode ? "Safe mode: no mods." : "No mods.";
            const std::vector<std::string> lines = wrapLines(f.small, msg, w, 4);
            const float lh = F(f.small)->FontSize + 3.0f * s;
            ImDrawList* dl = ImGui::GetWindowDrawList();
            for (size_t i = 0; i < lines.size(); ++i) {
                drawText(dl, f.small, ImVec2(p.x + 10.0f * s, p.y + 2.0f * s + static_cast<float>(i) * lh), U(t.text2), lines[i]);
            }
            ImGui::Dummy(ImVec2(1.0f, static_cast<float>(lines.size()) * lh + 10.0f * s));
        }
        for (const GroupView& gv : model.groups) groupRow(gv, actions);
        for (const PluginView& p : model.plugins)
            if (!groupOfPlugin(model, p.id)) pluginRow(p, actions);

        sectionLabel(productName());
        horizonRow(tr("General"), "general", HZ_ICON_SETTINGS_U8);
        horizonRow(tr("Hotkeys"), "hotkeys", HZ_ICON_KEYBOARD_U8);
        horizonRow(tr("Log"), "log", HZ_ICON_SCROLL_TEXT_U8);
        horizonRow(tr("About"), "about", HZ_ICON_INFO_U8);

        if (!model.otherMods.empty()) {
            sectionLabel("OTHER MODS");
            for (const OtherModView& o : model.otherMods) otherRow(o);
        }
    }
    ImGui::EndChild();
    ImGui::PopStyleColor();
}

// ---- pages -----------------------------------------------------------------------------------------

void dim(const std::string& text, bool small) {
    const Fonts& f = fonts();
    ImGui::PushFont(F(small ? f.small : f.body));
    ImGui::PushStyleColor(ImGuiCol_Text, toVec(tokens().muted));
    ImGui::TextUnformatted(text.c_str());
    ImGui::PopStyleColor();
    ImGui::PopFont();
}

void infoRow(const char* label, const std::string& value) {
    const float s = scale();
    const Tokens& t = tokens();
    const float labelW = 150.0f * s;
    const float x0 = ImGui::GetCursorPosX();
    ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.muted));
    ImGui::AlignTextToFramePadding();
    ImGui::TextUnformatted(label);
    ImGui::PopStyleColor();
    ImGui::SameLine(x0 + labelW);
    ImGui::AlignTextToFramePadding();
    ImGui::PushTextWrapPos(0.0f);
    ImGui::TextUnformatted(value.empty() ? "-" : value.c_str());
    ImGui::PopTextWrapPos();
}

bool beginCard(const char* id, float padX, float padY, bool autoHeight, float minHeight = 0.0f) {
    const float s = scale();
    const Tokens& t = tokens();
    // Stadium: no card, the rows are bars of their own (ckui rows)
    ImGui::PushStyleColor(ImGuiCol_ChildBg, stadium() ? ImVec4(0.0f, 0.0f, 0.0f, 0.0f) : toVec(t.card));
    ImGui::PushStyleVar(ImGuiStyleVar_ChildRounding, t.radius * s);
    ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, stadium() ? ImVec2(0.0f, padY * 0.25f * s) : ImVec2(padX * s, padY * s));
    const float h = !autoHeight && ImGui::GetContentRegionAvail().y < minHeight ? minHeight : 0.0f;
    const bool shown = ImGui::BeginChild(id, ImVec2(0.0f, h),
                                         ImGuiChildFlags_AlwaysUseWindowPadding |
                                             (autoHeight ? ImGuiChildFlags_AutoResizeY : 0));
    ImGui::PopStyleVar(2);
    return shown;
}
void endCard() {
    ImGui::EndChild();
    ImGui::PopStyleColor();
}

// What the last page header drew: the centre line of its title (the widget switches sit on it) and whether the meta
// line was shown (Stadium puts it under the description when the switches take its place).
struct HeaderInfo {
    float cy = 0.0f;
    bool metaShown = true;
};
HeaderInfo g_hdr;

// Stadium's page header: the title big in italic capitals, a slanted status chip, the meta line at the right end. The
// header is the same for every page (the TMX Browser's dark blue band is gone, 2026-11-27: one look for all modules).
// rightReserve: room kept free at the right end (the widget switches of a plugin page).
void stadiumPageHeader(const std::string& id, const std::string& name, const char* chipText, const Rgba* chipColour, const std::string& meta,
                       float rightReserve) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p0 = ImGui::GetCursorScreenPos();
    const float fullW = ImGui::GetContentRegionAvail().x;
    (void)id;
    const bool band = false;
    const float size = std::floor(40.0f * s);
    const float inX = band ? 22.0f * s : 0.0f, inY = band ? 16.0f * s : 0.0f;
    const float lineH = std::floor(size * 1.08f);
    const float blockH = lineH + inY * 2.0f;
    if (band) {
        const float k = blockH * t.skew;
        const ImVec2 q[4] = {p0, ImVec2(p0.x + fullW, p0.y), ImVec2(p0.x + fullW - k, p0.y + blockH), ImVec2(p0.x, p0.y + blockH)};
        dl->AddConvexPolyFilled(q, 4, U(t.headerBand));
        dl->AddRectFilled(p0, ImVec2(p0.x + 3.0f * s, p0.y + blockH), U(t.accent));
    }
    const ImVec2 p(p0.x + inX, p0.y + inY);
    const float right = p0.x + fullW - rightReserve - (band ? inX + blockH * t.skew : 0.0f);
    const float chipH = 22.0f * s, chipSize = 13.0f * s;
    const float chipW = chipText ? slantChipWidth(chipH, chipSize, chipText, false) + 16.0f * s : 0.0f;
    const float metaW = meta.empty() || rightReserve > 0.0f ? 0.0f : std::min(textSize(f.small, meta).x, fullW * 0.3f) + 20.0f * s;
    const float titleW = displayText(dl, ImVec2(p.x, p.y + (lineH - size) * 0.5f), size, U(t.text), name, std::max(40.0f * s, right - p.x - chipW - metaW));
    if (chipText) {
        const bool on = chipColour && chipColour->r == t.ok.r && chipColour->g == t.ok.g && chipColour->b == t.ok.b;
        slantChip(dl, ImVec2(p.x + titleW + 16.0f * s, std::floor(p.y + (lineH - chipH) * 0.5f)), chipH, chipSize, chipText,
                  on ? t.accent : (chipColour ? *chipColour : t.muted), on, false);
    }
    g_hdr.cy = p.y + lineH * 0.5f;
    g_hdr.metaShown = metaW > 0.0f;
    if (g_hdr.metaShown) {
        const std::string m = ellipsize(f.small, meta, metaW - 20.0f * s);
        drawText(dl, f.small, ImVec2(right - textSize(f.small, m).x, g_hdr.cy - F(f.small)->FontSize * 0.5f), U(band ? t.text2 : t.muted), m);
    }
    ImGui::SetCursorScreenPos(p0);
    ImGui::Dummy(ImVec2(fullW, blockH + (band ? 12.0f : 2.0f) * s));
}

// Big page header: icon, title, chip, meta line. Returns nothing; advances the cursor.
// rightReserve: room kept free at the right end (the widget switches of a plugin page).
void pageHeader(const std::string& id, const std::string& name, bool greyIcon, const char* chipText, const Rgba* chipColour,
                const std::string& meta, float rightReserve = 0.0f) {
    if (stadium()) {
        stadiumPageHeader(id, name, chipText, chipColour, meta, rightReserve);
        return;
    }
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const float fullWidth = ImGui::GetContentRegionAvail().x;
    const float iconR = 26.0f * s;
    const float width = std::max(0.0f, fullWidth - rightReserve);
    const ImVec2 c(p.x + iconR, p.y + iconR);
    if (greyIcon) {
        if (!drawPictureIcon(dl, c, iconR, "other:" + name)) {
            dl->AddCircleFilled(c, iconR, W(0.10f), 40);
            drawTextCentred(dl, f.bodyBold, ImVec2(c.x, c.y - 0.5f), U(t.text2), initials(name));
        }
    } else {
        drawIcon(dl, c, iconR, id, name, f.bodyBold);
    }
    const float tx = p.x + iconR * 2.0f + 16.0f * s;
    const float titleH = F(f.title)->FontSize;
    const float smallH = F(f.small)->FontSize;
    const float top = p.y + (iconR * 2.0f - titleH - smallH - 2.0f * s) * 0.5f;
    const float textW = std::max(0.0f, p.x + width - tx);
    const std::string title = ellipsize(f.title, name, textW);
    drawText(dl, f.title, ImVec2(tx, top), U(t.text), title);
    if (chipText) {
        const float chipH = 26.0f * s;
        const float chipX = tx + textSize(f.title, title).x + 16.0f * s;
        if (chipX + chipWidth(f.small, chipText, false) <= p.x + width)
            drawChip(dl, ImVec2(chipX, top + (titleH - chipH) * 0.5f + 2.0f * s), chipH, f.small, chipText, *chipColour, false);
    }
    drawText(dl, f.small, ImVec2(tx + 1.0f * s, top + titleH + 2.0f * s), U(t.muted), ellipsize(f.small, meta, textW));
    g_hdr.cy = c.y;
    g_hdr.metaShown = true;
    ImGui::SetCursorScreenPos(p);
    ImGui::Dummy(ImVec2(fullWidth, iconR * 2.0f + 14.0f * s));
}

// The widgets of a plugin page (HUD panels), at most three: a switch each at the right end of the header, so a
// widget can be shown or hidden without opening its tab. Width 0 when there are none or no room.
std::vector<const PanelView*> headerWidgets(const PluginView& plugin) {
    std::vector<const PanelView*> out;
    for (const PanelView& pv : plugin.panels)
        if (pv.hud && out.size() < 3) out.push_back(&pv);
    return out;
}
float headerWidgetsWidth(const std::vector<const PanelView*>& ws) {
    const float s = scale();
    float w = 0.0f;
    for (const PanelView* pv : ws) w += textSize(fonts().small, pv->title).x + 8.0f * s + (stadium() ? 44.0f : 36.0f) * s + 18.0f * s;
    return w;
}
void drawHeaderWidgets(const PluginView& plugin, const std::vector<const PanelView*>& ws, ImVec2 headerPos, float headerW,
                       const Actions& actions) {
    if (ws.empty()) return;
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 back = ImGui::GetCursorScreenPos();
    const float cy = g_hdr.cy; // the title's centre line (Exchange: the icon's)
    float x = headerPos.x + headerW - headerWidgetsWidth(ws) + 18.0f * s;
    ImGui::PushID("##hdrwidgets");
    for (const PanelView* pv : ws) {
        const float lw = textSize(f.small, pv->title).x;
        drawText(dl, f.small, ImVec2(x, cy - F(f.small)->FontSize * 0.5f), U(pv->usable ? t.text2 : t.muted), pv->title);
        x += lw + 8.0f * s;
        const ImVec2 swSize = stadium() ? ImVec2(44.0f * s, 22.0f * s) : ImVec2(36.0f * s, 20.0f * s);
        bool hov = false;
        ImGui::PushID(pv->key.c_str());
        if (inlineSwitch("##wsw", ImVec2(x, cy - swSize.y * 0.5f), swSize, pv->onScreen, pv->usable, &hov) && actions.setWidgetShown)
            actions.setWidgetShown(plugin.id, pv->key, !pv->onScreen);
        ImGui::PopID();
        if (hov) ImGui::SetTooltip(pv->usable ? (pv->onScreen ? "Hide the widget." : "Show the widget on screen.") : "The mod is off.");
        x += swSize.x + 18.0f * s;
    }
    ImGui::PopID();
    ImGui::SetCursorScreenPos(back);
}

void drawPluginBody(const PluginView& plugin, const Actions& actions);

void drawPluginPage(const PluginView& plugin, const Actions& actions) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    std::string meta = plugin.version;
    if (!plugin.author.empty()) meta += (meta.empty() ? "" : "  \xC2\xB7  ") + plugin.author;
    if (!plugin.statusText.empty()) meta += (meta.empty() ? "" : "  \xC2\xB7  ") + plugin.statusText;
    const Rgba sc = statusColour(plugin.status);
    // the widget switches, when the header has room for them next to a readable title
    std::vector<const PanelView*> widgets = headerWidgets(plugin);
    const ImVec2 headerPos = ImGui::GetCursorScreenPos();
    const float headerW = ImGui::GetContentRegionAvail().x;
    while (!widgets.empty() && headerWidgetsWidth(widgets) > headerW - 220.0f * s) widgets.pop_back();
    // The switch on this page says on or off itself; an off mod has nothing below it.
    const bool ownSwitch = !listSwitches(), off = ownSwitch && plugin.status == PluginStatus::Off;
    const char* chip = ownSwitch && (off || plugin.status == PluginStatus::On) ? nullptr : statusLabel(plugin.status, false);
    pageHeader(plugin.id, plugin.name, false, chip, &sc, meta, widgets.empty() ? 0.0f : headerWidgetsWidth(widgets));
    drawHeaderWidgets(plugin, widgets, headerPos, headerW, actions);
    float switchRoom = 0.0f;
    const ImVec2 sw = stadium() ? ImVec2(44.0f * s, 22.0f * s) : ImVec2(42.0f * s, 24.0f * s);
    auto pageSwitch = [&](ImVec2 p) {
        if (inlineSwitch("##pagesw", p, sw, plugin.enabled, canToggle(plugin.status), nullptr) && actions.setPluginEnabled)
            actions.setPluginEnabled(plugin.id, !plugin.enabled);
    };
    if (ownSwitch && !off) {
        const ImVec2 at = ImGui::GetCursorScreenPos();
        const char* state = tr(plugin.enabled ? "On" : "Off");
        const float tw = textSize(f.body, state).x;
        switchRoom = sw.x + tw + 30.0f * s;
        const float x = at.x + headerW - sw.x;
        drawText(ImGui::GetWindowDrawList(), f.body, ImVec2(x - tw - 10.0f * s, at.y + (sw.y - F(f.body)->FontSize) * 0.5f), U(t.text2), state);
        pageSwitch(ImVec2(x, at.y));
        ImGui::SetCursorScreenPos(at);
        if (plugin.description.empty()) ImGui::Dummy(ImVec2(1.0f, sw.y));
    }
    if (!plugin.description.empty()) {
        ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.text2));
        ImGui::PushTextWrapPos(switchRoom > 0.0f ? ImGui::GetCursorPosX() + headerW - switchRoom : 0.0f);
        ImGui::TextUnformatted(plugin.description.c_str());
        ImGui::PopTextWrapPos();
        ImGui::PopStyleColor();
        ImGui::Dummy(ImVec2(0.0f, 6.0f * s));
    }
    if (!g_hdr.metaShown && !meta.empty()) dim(meta, true); // Stadium: the widget switches took its place in the header
    if (stadium()) ImGui::Dummy(ImVec2(0.0f, 8.0f * s));
    if (off) {
        ImGui::Dummy(ImVec2(0.0f, 8.0f * s));
        dim(tr(plugin.enabled ? "No mods this start." : "This mod is off."), false); // switched on, yet off: safe mode
        ImGui::Dummy(ImVec2(0.0f, 2.0f * s));
        pageSwitch(ImGui::GetCursorScreenPos());
        return;
    }
    if (beginCard("##plugin_page", 20.0f, 16.0f, false, 240.0f * s)) drawPluginBody(plugin, actions);
    endCard();
}

// A group's page: one switch per feature, then the members' own pages as tabs.
void drawGroupPage(const Model& model, const GroupView& gv, const Actions& actions) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    const Rgba sc = statusColour(gv.enabled ? PluginStatus::On : PluginStatus::Off);
    pageHeader("group:" + gv.id, gv.name, false, gv.enabled ? "On" : "Off", &sc, "");
    if (!gv.description.empty()) {
        ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.text2));
        ImGui::PushTextWrapPos(0.0f);
        ImGui::TextUnformatted(gv.description.c_str());
        ImGui::PopTextWrapPos();
        ImGui::PopStyleColor();
        ImGui::Dummy(ImVec2(0.0f, 6.0f * s));
    }
    // the features, one switch each
    if (beginCard("##group_features", 20.0f, 12.0f, true)) {
        ImDrawList* dl = ImGui::GetWindowDrawList();
        for (const GroupFeatureView& fv : gv.features) {
            ImGui::PushID(fv.label.c_str());
            const ImVec2 p = ImGui::GetCursorScreenPos();
            const float w = ImGui::GetContentRegionAvail().x;
            const float rowH = 34.0f * s;
            drawText(dl, f.body, ImVec2(p.x, p.y + (rowH - F(f.body)->FontSize) * 0.5f), U(fv.usable ? t.text : t.muted), fv.label);
            if (!fv.statusText.empty()) {
                const float lx = p.x + textSize(f.body, fv.label).x + 12.0f * s;
                drawText(dl, f.small, ImVec2(lx, p.y + (rowH - F(f.small)->FontSize) * 0.5f), U(t.muted),
                         ellipsize(f.small, fv.statusText, std::max(0.0f, p.x + w - 60.0f * s - lx)));
            }
            const ImVec2 swSize(36.0f * s, 20.0f * s);
            const ImVec2 swPos(p.x + w - swSize.x, p.y + (rowH - swSize.y) * 0.5f);
            if (inlineSwitch("##fsw", swPos, swSize, fv.enabled, fv.usable, nullptr)) {
                if (!fv.pluginId.empty() && actions.setPluginEnabled) actions.setPluginEnabled(fv.pluginId, !fv.enabled);
                else if (fv.hostFeature == "login-fix" && actions.setOnlineFix) actions.setOnlineFix(!fv.enabled);
            }
            ImGui::SetCursorScreenPos(p);
            ImGui::Dummy(ImVec2(w, rowH));
            ImGui::PopID();
        }
    }
    endCard();
    ImGui::Dummy(ImVec2(0.0f, 6.0f * s));
    // the members' pages
    std::vector<const PluginView*> pages;
    for (const GroupFeatureView& fv : gv.features)
        if (const PluginView* pv = fv.pluginId.empty() ? nullptr : findPlugin(model, fv.pluginId))
            if (pv->hasMenu || !pv->panels.empty()) pages.push_back(pv);
    if (pages.empty()) return;
    if (beginCard("##group_pages", 20.0f, 16.0f, false, 200.0f * s)) {
        const ImVec2 room = ImGui::GetContentRegionAvail();
        g_metrics.pageW = room.x;
        g_metrics.pageH = room.y;
        const ck::Look L = look();
        if (ck::beginTabs(L, "##members")) {
            for (const PluginView* pv : pages) {
                std::string label = pv->name;
                for (const GroupFeatureView& fv : gv.features)
                    if (fv.pluginId == pv->id) label = fv.label;
                const bool pick = g.tabPending && g.tabPlugin == pv->id;
                if (ck::tabItem(L, (label + "###m_" + pv->id).c_str(), nullptr, pick ? ImGuiTabItemFlags_SetSelected : 0)) {
                    if (pick && g.tabKey.empty()) g.tabPending = false;
                    ImGui::Spacing();
                    drawPluginBody(*pv, actions);
                    ImGui::EndTabItem();
                }
            }
            ck::endTabs();
        }
    }
    endCard();
}

// The plugin's own page inside its card: its DrawMenu, or Settings + one tab per panel.
void drawPluginBody(const PluginView& plugin, const Actions& actions) {
    {
        const ImVec2 room = ImGui::GetContentRegionAvail();
        g_metrics.pageW = room.x;
        g_metrics.pageH = room.y;
        ImGui::PushID(plugin.id.c_str());
        // ui_metrics' page_w/page_h: the room right where the plugin draws (PageRoom)
        auto page = [&] {
            const ImVec2 a = ImGui::GetContentRegionAvail();
            const PageRoom r(a.x, a.y);
            actions.drawPluginPage(plugin.id);
        };
        const ck::Look L = look();
        bool ownTabs = false;
        for (const PanelView& pv : plugin.panels) ownTabs = ownTabs || pv.ownTabs;
        if (plugin.panels.empty()) {
            if (actions.drawPluginPage) page();
        } else if (ownTabs && stadium()) {
            // the plugin draws its own navigation: no tab strip, the panel picked last (select_panel, open_page)
            std::string* cur = nullptr;
            for (auto& e : g.ownTab)
                if (e.first == plugin.id) cur = &e.second;
            if (!cur) {
                g.ownTab.emplace_back(plugin.id, std::string());
                cur = &g.ownTab.back().second;
            }
            if (g.tabPending && g.tabPlugin == plugin.id) {
                *cur = g.tabKey;
                g.tabPending = false;
            }
            const PanelView* shown = nullptr;
            for (const PanelView& pv : plugin.panels)
                if (pv.key == *cur) shown = &pv;
            if (!shown) cur->clear();
            if (!shown && plugin.hasMenu) {
                if (actions.drawPluginPage) page();
            } else if (actions.drawPanelTab) {
                const std::string key = shown ? shown->key : plugin.panels[0].key;
                const ImVec2 a = ImGui::GetContentRegionAvail();
                const PageRoom r(a.x, a.y);
                actions.drawPanelTab(plugin.id, key);
            }
        } else if (ck::beginTabs(L, "##panels")) {
            const bool pick = g.tabPending && g.tabPlugin == plugin.id;
            // Settings (the plugin's DrawMenu) first, then one tab per panel (ABI minor 2)
            if (plugin.hasMenu && ck::tabItem(L, "Settings###settings", nullptr, pick && g.tabKey.empty() ? ImGuiTabItemFlags_SetSelected : 0)) {
                if (actions.drawPluginPage) page();
                ImGui::EndTabItem();
            }
            for (const PanelView& pv : plugin.panels) {
                const std::string label = pv.label + "###tab_" + pv.key;
                if (ck::tabItem(L, label.c_str(), nullptr, pick && g.tabKey == pv.key ? ImGuiTabItemFlags_SetSelected : 0)) {
                    ImGui::Spacing();
                    if (actions.drawPanelTab) {
                        const ImVec2 a = ImGui::GetContentRegionAvail();
                        const PageRoom r(a.x, a.y);
                        actions.drawPanelTab(plugin.id, pv.key);
                    }
                    ImGui::EndTabItem();
                }
            }
            ck::endTabs();
            if (pick) g.tabPending = false;
        }
        ImGui::PopID();
    }
}

void drawOtherPage(const OtherModView& o) {
    const float s = scale();
    const Tokens& t = tokens();
    std::string meta = o.kind;
    pageHeader(o.file, o.name, true, nullptr, nullptr, meta);
    if (beginCard("##other_page", 24.0f, 20.0f, true)) {
        infoRow("Version", o.version);
        infoRow("File", o.file);
        infoRow("Kind", o.kind);
        infoRow("Hotkeys", o.keys);
        if (!o.note.empty()) infoRow("Note", o.note);
    }
    endCard();
    ImGui::Dummy(ImVec2(0.0f, 10.0f * s));
    ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.muted));
    ImGui::PushTextWrapPos(0.0f);
    ImGui::TextUnformatted("Not controlled by Horizon.");
    ImGui::PopTextWrapPos();
    ImGui::PopStyleColor();
}

// Finishes a running key capture. Called once per frame.
void pollCapture(const Model& model, const Actions& actions) {
    if (g.captureHandle <= 0) return;
    bool known = g.captureHandle == model.menuHotkey;
    for (const HotkeyView& h : model.hotkeys) known = known || h.handle == g.captureHandle;
    std::string key;
    if (!known) {
        g.captureHandle = 0;
    } else if (actions.pollKeyCapture && actions.pollKeyCapture(g.captureHandle, key)) {
        if (!key.empty() && actions.rebindHotkey && !actions.rebindHotkey(g.captureHandle, key)) {
            g.note = "Key not available";
            g.noteUntil = ImGui::GetTime() + 3.0;
        }
        g.captureHandle = 0;
        g.captureEnded = true;
    }
}

void startCapture(int handle, const Actions& actions) {
    g.captureHandle = handle;
    if (actions.beginKeyCapture) actions.beginKeyCapture(handle);
}

void drawGeneral(const Model& model, const Actions& actions) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImGui::PushStyleVar(ImGuiStyleVar_ItemSpacing, ImVec2(12.0f * s, 8.0f * s));
    if (beginCard("##general", 24.0f, 12.0f, false)) {
        g_colW = std::min(ImGui::GetContentRegionAvail().x, 860.0f * s);
        // Stadium fullscreen: the column in the middle of the page
        const float indent = stadium() ? std::floor((ImGui::GetContentRegionAvail().x - g_colW) * 0.5f) : 0.0f;
        if (indent > 0.0f) ImGui::Indent(indent);

        // ---- display
        hSection("Display", true);
        {
            std::vector<int> ids = {kThemeStadium, kThemeExchange, kThemeClassic};
            if (hostTheme().name) ids.insert(ids.begin(), kThemeHost);
            std::vector<const char*> themes;
            for (int id : ids) themes.push_back(themeName(id));
            const int cur = static_cast<int>(std::find(ids.begin(), ids.end(), themeFromSetting(model.theme)) - ids.begin());
            hRowBegin("Theme", "Menus and widgets");
            const int picked = hCycler("##theme", themes.data(), static_cast<int>(themes.size()), cur);
            hRowEnd();
            if (picked != cur && actions.setTheme) actions.setTheme(ids[static_cast<size_t>(picked)]);
        }
        {
            const char* modes[2] = {"Fullscreen", "Window"};
            const int cur = model.menuFullscreen ? 0 : 1;
            hRowBegin("Menu", model.menuFullscreen ? "Covers the game" : "A panel in the middle");
            const int picked = hCycler("##menumode", modes, 2, cur, actions.setMenuMode != nullptr);
            hRowEnd();
            if (picked != cur && actions.setMenuMode) actions.setMenuMode(picked == 0 ? kMenuFullscreen : kMenuWindow);
        }
        {
            hRowBegin("Blur", "The game behind menus");
            if (hSwitch("##blur", model.blur, actions.setBlur != nullptr) && actions.setBlur) actions.setBlur(!model.blur);
            hRowEnd();
        }
        {
            const char* levels[3] = {"Light", "Medium", "Dark"}; // in kBackground* order
            const int cur = backgroundFromSetting(model.background);
            hRowBegin("Background", "Tint over the game");
            const int picked = hCycler("##background", levels, 3, cur, actions.setBackground != nullptr);
            hRowEnd();
            if (picked != cur && actions.setBackground) actions.setBackground(picked);
        }
        if (actions.showWelcome) {
            hRowBegin("Welcome", "Theme and menu choice");
            const char* label = "Show##welcome";
            ImGui::SameLine(std::fmax(ImGui::GetCursorPosX(), ImGui::GetContentRegionMax().x - buttonW(label)));
            if (button(label)) actions.showWelcome();
            hRowEnd();
        }
        {
            const std::string autoLabel = "Auto (" + std::to_string(model.menuSizeAuto) + "%)";
            const char* labels[5] = {autoLabel.c_str(), "60%", "70%", "80%", "90%"};
            const int values[5] = {0, 60, 70, 80, 90};
            int sel = 0;
            for (int i = 0; i < 5; ++i)
                if (values[i] == model.menuSizeSetting) sel = i;
            hRowBegin("Menu size", model.menuFullscreen ? "Window only" : "Share of screen", !model.menuFullscreen);
            const int picked = hCycler("##menusize", labels, 5, sel, !model.menuFullscreen);
            hRowEnd();
            if (picked != sel && actions.setMenuSize) actions.setMenuSize(values[picked]);
        }
        {
            // applied when the slider is let go: the fonts are rebuilt at the new size
            int pct = g.scaleDrag > 0 ? g.scaleDrag : model.contentPct;
            const bool isAuto = model.contentSetting == 0;
            hRowBegin("Text and icons", isAuto ? "Auto  \xC2\xB7  Ctrl + wheel" : "Ctrl + wheel");
            const char* autoText = "Auto##contentscale";
            const float bw = buttonW(autoText);
            bool active = false;
            hSlider("##contentscale", &pct, 80, 125, "%d%%", 5, &active, bw + 12.0f * s);
            if (active) {
                g.scaleDrag = pct;
            } else if (g.scaleDrag > 0) {
                if (actions.setContentScale) actions.setContentScale((g.scaleDrag + 2) / 5 * 5);
                g.scaleDrag = 0;
            }
            ImGui::SameLine(0.0f, 12.0f * s);
            ImGui::BeginDisabled(isAuto);
            if (button(autoText) && actions.setContentScale) actions.setContentScale(0);
            ImGui::EndDisabled();
            if (ImGui::IsItemHovered(ImGuiHoveredFlags_AllowWhenDisabled)) ImGui::SetTooltip("Auto: %d%%", model.contentAuto);
            hRowEnd();
        }
        {
            const char* styles[2] = {"Distinct", "Saturn"};
            hRowBegin("Module icons", "In-game only");
            const int picked = hCycler("##iconstyle", styles, 2, model.iconStyle);
            hRowEnd();
            if (picked != model.iconStyle && actions.setIconStyle) actions.setIconStyle(picked);
        }
        {
            // the opaque card of Exchange and Classic; Stadium's menu is glass (Background sets its tint)
            int op = std::max(50, std::min(100, model.menuOpacity));
            hRowBegin("Menu background", cardTheme() ? "Lower shows more of the game" : "Not in Stadium", cardTheme());
            ImGui::BeginDisabled(!cardTheme());
            if (hSlider("##menuopacity", &op, 50, 100, "%d%%") && actions.setMenuOpacity) actions.setMenuOpacity(op);
            ImGui::EndDisabled();
            hRowEnd();
        }
        {
            hRowBegin("Top bar", "Top screen edge");
            if (hSwitch("##bar", model.barEnabled, true) && actions.setBarEnabled) actions.setBarEnabled(!model.barEnabled);
            hRowEnd();
        }

        // ---- widgets
        hSection("Widgets");
        {
            std::string sub = model.layoutKey.empty() ? std::string("No key") : "Key: " + model.layoutKey;
            if (model.forever) sub += "  \xC2\xB7  game menus only";
            hRowBegin("Widget layout", sub);
            const char* label = "Edit layout";
            ck::rowControl(buttonW(label), ImGui::GetFrameHeight());
            ImGui::BeginDisabled(!model.layoutAllowed);
            if (button(label) && actions.toggleLayout) actions.toggleLayout();
            ImGui::EndDisabled();
            if (!model.layoutAllowed && ImGui::IsItemHovered(ImGuiHoveredFlags_AllowWhenDisabled)) ImGui::SetTooltip("%s", model.layoutWhy.c_str());
            hRowEnd();
        }
        {
            int op = model.widgetOpacity;
            hRowBegin("Widget background", "Lower shows more of the game");
            if (hSlider("##widgetbg", &op, 20, 100, "%d%%") && actions.setWidgetOpacity) actions.setWidgetOpacity(op);
            hRowEnd();
        }

        // ---- notifications and TM Horizon (ABI minor 3)
        hSection("Notifications");
        {
            hRowBegin("Do not disturb", "List only");
            if (hSwitch("##dnd", model.dnd, actions.setDnd != nullptr) && actions.setDnd) actions.setDnd(!model.dnd);
            hRowEnd();
            hRowBegin("Quiet while driving", "After the run");
            if (hSwitch("##holdtoasts", model.holdToasts, actions.setHoldToasts != nullptr) && actions.setHoldToasts) actions.setHoldToasts(!model.holdToasts);
            hRowEnd();
        }
        if (!model.recentToasts.empty()) {
            ImGui::Dummy(ImVec2(0.0f, 4.0f * s));
            dim("Recent notifications", true);
            for (const Model::Recent& r : model.recentToasts) {
                const Rgba& c = r.kind == 1 ? t.ok : r.kind == 2 ? t.warn : r.kind == 3 ? t.bad : t.accent;
                ImGui::PushStyleColor(ImGuiCol_Text, toVec(c));
                ImGui::TextUnformatted(r.kind == 3 ? HZ_ICON_CIRCLE_ALERT_U8 : r.kind == 2 ? HZ_ICON_TRIANGLE_ALERT_U8 : r.kind == 1 ? HZ_ICON_CHECK_U8 : HZ_ICON_INFO_U8);
                ImGui::PopStyleColor();
                ImGui::SameLine();
                std::string line = r.title;
                if (!r.text.empty()) line += "  " + r.text;
                ImGui::PushStyleColor(ImGuiCol_Text, toVec(r.missed ? t.text2 : t.muted));
                ImGui::TextUnformatted(line.c_str());
                ImGui::PopStyleColor();
                if (!r.owner.empty()) {
                    ImGui::SameLine();
                    ImGui::TextDisabled("(%s)", r.owner.c_str());
                }
            }
        }
        hSection("TM Horizon");
        {
            hRowBegin("Connection", model.bridgeEnabled ? (model.bridgeText.empty() ? std::string("On") : model.bridgeText) : std::string("Off"));
            if (hSwitch("##bridge", model.bridgeEnabled, actions.setBridgeEnabled != nullptr) && actions.setBridgeEnabled)
                actions.setBridgeEnabled(!model.bridgeEnabled);
            hRowEnd();
            if (model.bridgePaired && actions.forgetBridge) {
                hRowBegin("Pairing", "TM Horizon asks for Allow again");
                ck::rowControl(buttonW("Forget"), ImGui::GetFrameHeight());
                if (button("Forget")) actions.forgetBridge();
                hRowEnd();
            }
        }

        // ---- shared setup: one setup for every game of this Windows user (docs/shared-setup.md)
        if (model.setupAvailable) {
            hSection("Shared setup");
            std::string sub = model.setupShared ? "All games" : "This game only";
            if (model.setupRestart) sub += "  \xC2\xB7  Restart to apply";
            hRowBegin("Shared setup", sub);
            if (hSwitch("##sharedsetup", model.setupShared, actions.setSharedSetup != nullptr) && actions.setSharedSetup)
                actions.setSharedSetup(!model.setupShared);
            hRowEnd();
            hRowBegin("Setup");
            const float gap = 8.0f * s;
            const char* labels[4] = {"Copy from this game", "Reset##sharedsetup", "Export", "Import"};
            float total = gap * 3.0f;
            for (const char* l : labels) total += buttonW(l);
            ck::rowControl(total, ImGui::GetFrameHeight());
            if (button(labels[0]) && actions.copySetupFromGame) actions.copySetupFromGame();
            if (ImGui::IsItemHovered()) ImGui::SetTooltip("This game's setup becomes the shared one.");
            ImGui::SameLine(0.0f, gap);
            if (button(labels[1])) ImGui::OpenPopup("##resetsetup");
            if (ImGui::IsItemHovered()) ImGui::SetTooltip("Shared setup back to defaults.");
            ImGui::SameLine(0.0f, gap);
            if (button(labels[2]) && actions.exportSetup) actions.exportSetup();
            if (ImGui::IsItemHovered()) ImGui::SetTooltip("Saves the setup as a file.");
            ImGui::SameLine(0.0f, gap);
            if (button(labels[3])) ImGui::OpenPopup("##importsetup");
            if (ImGui::BeginPopup("##resetsetup")) {
                ImGui::TextUnformatted("Reset shared setup?");
                if (button("Reset##confirm", ImVec2(0.0f, 0.0f), true) && actions.resetSharedSetup) {
                    actions.resetSharedSetup();
                    ImGui::CloseCurrentPopup();
                }
                ImGui::SameLine();
                if (button("Cancel##resetsetup")) ImGui::CloseCurrentPopup();
                ImGui::EndPopup();
            }
            if (ImGui::BeginPopup("##importsetup")) {
                if (model.setupFiles.empty()) ImGui::TextDisabled("No files");
                for (size_t i = 0; i < model.setupFiles.size() && i < 12; i++) {
                    if (ImGui::Selectable(model.setupFiles[i].c_str()) && actions.importSetup) actions.importSetup(model.setupFiles[i]);
                }
                ImGui::Separator();
                if (ImGui::Selectable("Open folder") && actions.openSetupFolder) actions.openSetupFolder();
                ImGui::EndPopup();
            }
            hRowEnd();
        }

        // ---- online login fix (ESWC, Sunrise, Original), unless its group shows it
        bool loginFixGrouped = false;
        for (const GroupView& gv : model.groups)
            for (const GroupFeatureView& fv : gv.features) loginFixGrouped = loginFixGrouped || fv.hostFeature == "login-fix";
        if (model.onlineFix >= 0 && !loginFixGrouped) {
            hSection("Online");
            hRowBegin("Login-Fix (Fehler 12157)", "Windows 10/11, next start");
            if (hSwitch("##onlinefix", model.onlineFix == 1, true) && actions.setOnlineFix) actions.setOnlineFix(model.onlineFix != 1);
            hRowEnd();
        }

        // ---- fast track lists (TMNF/TMUF): the track and replay lists load from an index of headers (trackindex.cpp)
        if (model.trackIndex >= 0) {
            hSection("Track lists");
            hRowBegin("Fast track lists", model.trackIndexBlocked ? "Off with Competition Patch" : "Faster start and Reload, next start");
            if (hSwitch("##trackindex", model.trackIndex != 0, !model.trackIndexBlocked) && actions.setTrackIndex)
                actions.setTrackIndex(model.trackIndex == 0);
            hRowEnd();
            // search (browsersearch.cpp): '/' in the game's track and replay lists, the game's own dialog
            if (model.browserSearch >= 0) {
                hRowBegin("Search in lists", model.trackIndexBlocked ? "Off with Competition Patch" : "Search field in the track and replay list");
                if (hSwitch("##browsersearch", model.browserSearch != 0, !model.trackIndexBlocked) && actions.setBrowserSearch)
                    actions.setBrowserSearch(model.browserSearch == 0);
                hRowEnd();
                if (model.browserSearch == 1) {
                    hRowBegin("Newest replays first", "Folders stay on top");
                    if (hSwitch("##replaysnewest", model.replaysNewest == 1, !model.trackIndexBlocked) && actions.setListOrder)
                        actions.setListOrder(true, model.replaysNewest != 1);
                    hRowEnd();
                    hRowBegin("Newest tracks first", "Folders stay on top");
                    if (hSwitch("##tracksnewest", model.tracksNewest == 1, !model.trackIndexBlocked) && actions.setListOrder)
                        actions.setListOrder(false, model.tracksNewest != 1);
                    hRowEnd();
                }
            }
        }

        // ---- menu key
        hSection("Menu key");
        {
            const bool capturing = model.menuHotkey > 0 && g.captureHandle == model.menuHotkey;
            hRowBegin("Menu key", "Open / close");
            const char* change = capturing ? "Press a key (Esc cancels)##menukey" : "Change##menukey";
            const std::string key = model.menuKey.empty() ? std::string("None") : model.menuKey;
            const float kw = textSize(f.bodyBold, key).x;
            const float bw = buttonW(change);
            ck::rowControl(kw + 16.0f * s + bw, ImGui::GetFrameHeight());
            const ImVec2 kp = ImGui::GetCursorScreenPos();
            drawText(ImGui::GetWindowDrawList(), f.bodyBold, ImVec2(kp.x, kp.y + (ImGui::GetFrameHeight() - F(f.bodyBold)->FontSize) * 0.5f), U(t.accent2), key);
            ImGui::SetCursorScreenPos(ImVec2(kp.x + kw + 16.0f * s, kp.y));
            if (button(change, ImVec2(0.0f, 0.0f), capturing) && !capturing && model.menuHotkey > 0) startCapture(model.menuHotkey, actions);
            hRowEnd();
            if (!model.menuKeySuggestions.empty()) {
                ImGui::Dummy(ImVec2(0.0f, 2.0f * s));
                dim("Quick picks", true);
                const float right = ImGui::GetCursorScreenPos().x + g_colW;
                bool first = true;
                for (const std::string& sug : model.menuKeySuggestions) {
                    const float bw2 = std::max(buttonW(sug.c_str()), 52.0f * s);
                    if (!first && ImGui::GetItemRectMax().x + ImGui::GetStyle().ItemSpacing.x + bw2 <= right) ImGui::SameLine();
                    first = false;
                    const bool current = sug == model.menuKey;
                    ImGui::PushID(sug.c_str());
                    const bool picked = button(sug.c_str(), ImVec2(bw2, 0.0f), current);
                    ImGui::PopID();
                    if (picked && model.menuHotkey > 0 && actions.rebindHotkey && !actions.rebindHotkey(model.menuHotkey, sug)) {
                        g.note = "Key not available";
                        g.noteUntil = ImGui::GetTime() + 3.0;
                    }
                }
            }
            if (!g.note.empty() && ImGui::GetTime() < g.noteUntil) {
                ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.warn));
                ImGui::TextUnformatted(g.note.c_str());
                ImGui::PopStyleColor();
            }
        }

        // ---- this start
        hSection("This start");
        hValueRow("Safe mode", model.safeMode ? "On (no mods)" : "Off");
        hValueRow("Profile", model.profileName.empty() ? "none" : model.profileName);
        hValueRow("Game state", model.gameState);
        ImGui::Dummy(ImVec2(0.0f, 8.0f * s));
        if (indent > 0.0f) ImGui::Unindent(indent);
    }
    endCard();
    ImGui::PopStyleVar();
}

void drawHotkeys(const Model& model, const Actions& actions) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();

    dim("Click a key to change", true);
    ImGui::Dummy(ImVec2(0.0f, 2.0f * s));
    if (model.hotkeys.empty()) {
        dim("No hotkeys", false);
        return;
    }
    const float noteH = 28.0f * s;
    const ImGuiTableFlags flags = ImGuiTableFlags_RowBg | ImGuiTableFlags_ScrollY | ImGuiTableFlags_PadOuterX |
                                  ImGuiTableFlags_BordersInnerH | ImGuiTableFlags_SizingStretchProp;
    if (ImGui::BeginTable("##hotkeys", 4, flags, ImVec2(0.0f, ImGui::GetContentRegionAvail().y - noteH))) {
        ImGui::TableSetupScrollFreeze(0, 1);
        ImGui::TableSetupColumn("Mod", ImGuiTableColumnFlags_WidthStretch, 1.0f);
        ImGui::TableSetupColumn("Action", ImGuiTableColumnFlags_WidthStretch, 1.1f);
        ImGui::TableSetupColumn("Key", ImGuiTableColumnFlags_WidthFixed, 230.0f * s);
        ImGui::TableSetupColumn("Conflict", ImGuiTableColumnFlags_WidthStretch, 1.4f);
        ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.muted));
        ImGui::PushFont(F(f.small));
        ImGui::TableHeadersRow();
        ImGui::PopFont();
        ImGui::PopStyleColor();
        for (const HotkeyView& h : model.hotkeys) {
            ImGui::TableNextRow();
            ImGui::PushID(h.handle);
            ImGui::TableSetColumnIndex(0);
            ImGui::AlignTextToFramePadding();
            ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.text2));
            ImGui::TextUnformatted(h.ownerName.c_str());
            ImGui::PopStyleColor();
            ImGui::TableSetColumnIndex(1);
            ImGui::AlignTextToFramePadding();
            ImGui::TextUnformatted(h.name.c_str());
            ImGui::TableSetColumnIndex(2);
            const bool capturing = g.captureHandle == h.handle;
            if (capturing) {
                ImGui::PushStyleColor(ImGuiCol_Button, toVec(t.accent));
                ImGui::PushStyleColor(ImGuiCol_ButtonHovered, toVec(t.accent2));
                ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.accentInk));
            }
            const std::string label = capturing ? "Press a key (Esc cancels)" : (h.key.empty() ? "None" : h.key);
            if (!capturing && h.key.empty()) ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.muted));
            if (button((label + "##key").c_str(), ImVec2(-FLT_MIN, 0.0f)) && !capturing) startCapture(h.handle, actions);
            if (!capturing && h.key.empty()) ImGui::PopStyleColor();
            if (capturing) ImGui::PopStyleColor(3);
            if (ImGui::IsItemHovered()) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
            ImGui::TableSetColumnIndex(3);
            if (!h.conflict.empty()) {
                ImGui::AlignTextToFramePadding();
                ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.warn));
                ImGui::TextWrapped("%s", h.conflict.c_str());
                ImGui::PopStyleColor();
            }
            ImGui::PopID();
        }
        ImGui::EndTable();
    }
    if (!g.note.empty() && ImGui::GetTime() < g.noteUntil) {
        ImGui::Dummy(ImVec2(0.0f, 4.0f * s));
        ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.warn));
        ImGui::TextUnformatted(g.note.c_str());
        ImGui::PopStyleColor();
    }
}

void drawLog(const Model& model, const Actions& actions) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();

    const char* filters[2] = {"All", "Problems"};
    ImGui::PushFont(F(f.body));
    g.logFilter = segmented("logfilter", filters, 2, g.logFilter, 34.0f * s, F(f.body));
    ImGui::PopFont();
    ImGui::SameLine();
    const float btnW = buttonW("Open folder");
    const float btnX = ImGui::GetCursorPosX();
    ImGui::SetCursorPosX(btnX + std::max(0.0f, ImGui::GetContentRegionAvail().x - btnW));
    ImGui::SetCursorPosY(ImGui::GetCursorPosY() + (34.0f * s - ImGui::GetFrameHeight()) * 0.5f);
    if (button("Open folder") && actions.openLogFolder) actions.openLogFolder();
    ImGui::Dummy(ImVec2(0.0f, 2.0f * s));

    ImGui::PushStyleColor(ImGuiCol_ChildBg, toVec(t.well));
    ImGui::PushStyleVar(ImGuiStyleVar_ChildRounding, t.radius * s);
    ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(16.0f * s, 12.0f * s));
    const bool shown = ImGui::BeginChild("##log", ImVec2(0.0f, 0.0f), ImGuiChildFlags_AlwaysUseWindowPadding,
                                         ImGuiWindowFlags_HorizontalScrollbar);
    ImGui::PopStyleVar(2);
    if (shown) {
        const bool atBottom = ImGui::GetScrollY() >= ImGui::GetScrollMaxY() - 2.0f;
        ImGui::PushFont(F(f.mono));
        std::vector<int> idx;
        if (model.log) {
            for (size_t i = 0; i < model.log->size(); ++i) {
                if (g.logFilter == 0 || (*model.log)[i].level >= 2) idx.push_back(static_cast<int>(i));
            }
        }
        if (idx.empty()) {
            ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.muted));
            ImGui::TextUnformatted(g.logFilter == 1 && model.log && !model.log->empty() ? "No problems" : "Empty");
            ImGui::PopStyleColor();
        } else {
            ImGuiListClipper clipper;
            clipper.Begin(static_cast<int>(idx.size()));
            while (clipper.Step()) {
                for (int row = clipper.DisplayStart; row < clipper.DisplayEnd; ++row) {
                    const LogLine& line = (*model.log)[static_cast<size_t>(idx[static_cast<size_t>(row)])];
                    Rgba c = t.text2;
                    if (line.level <= 0) c = t.muted;
                    if (line.level == 2) c = t.warn;
                    if (line.level >= 3) c = t.bad;
                    ImGui::PushStyleColor(ImGuiCol_Text, toVec(c));
                    ImGui::TextUnformatted(line.text.c_str());
                    ImGui::PopStyleColor();
                }
            }
            if (atBottom) ImGui::SetScrollHereY(1.0f);
        }
        ImGui::PopFont();
    }
    ImGui::EndChild();
    ImGui::PopStyleColor();
}

void drawAbout(const Model& model) {
    const float s = scale();
    const Tokens& t = tokens();
    if (beginCard("##about", 24.0f, 20.0f, true)) {
        infoRow(productLabel(), model.hostVersion);
        infoRow("Game", model.gameName);
        infoRow("Game version", model.exeVersion);
        infoRow("Profile", model.profileName.empty() ? "none" : model.profileName);
        infoRow("Menu key", model.menuKey);
        infoRow("Log file", model.logPath);
        if (!model.notes.empty()) {
            ImGui::Dummy(ImVec2(0.0f, 8.0f * s));
            dim("Notes", true);
            for (const std::string& n : model.notes) {
                ImGui::PushStyleColor(ImGuiCol_Text, toVec(t.warn));
                ImGui::PushTextWrapPos(0.0f);
                ImGui::Bullet();
                ImGui::TextUnformatted(n.c_str());
                ImGui::PopTextWrapPos();
                ImGui::PopStyleColor();
            }
        }
        ImGui::Dummy(ImVec2(0.0f, 12.0f * s));
        dim("Dear ImGui (MIT, Omar Cornut)", true);
    }
    endCard();
}

std::string footerText(const Model& model) {
    const std::string version = std::string(productLabel()) + " " + model.hostVersion;
    return *brandFooter() ? std::string(brandFooter()) + "  \xC2\xB7  " + version : version;
}

void drawFooter(const Model& model, float height) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const float width = ImGui::GetContentRegionAvail().x;
    dl->AddLine(ImVec2(p.x, p.y), ImVec2(p.x + width, p.y), W(0.07f), 1.0f);
    const float ty = p.y + (height - F(f.small)->FontSize) * 0.5f + 2.0f * s;
    const std::string key = model.menuKey.empty() ? std::string("Esc") : tr(model.menuKey.c_str()) + std::string(tr(" or Esc"));
    const std::string right = footerText(model);
    const float rightW = textSize(f.small, right).x;
    const float leftW = width - rightW - 16.0f * s;
    const std::string closes = key + tr(" closes");
    std::string left = closes + "  \xC2\xB7  " + tr("Ctrl + wheel: text size ") + std::to_string(model.contentPct) + "%";
    if (textSize(f.small, left).x > leftW) left = closes;
    if (textSize(f.small, left).x <= leftW) drawText(dl, f.small, ImVec2(p.x, ty), U(t.muted), left);
    drawText(dl, f.small, ImVec2(p.x + width - rightW, ty), U(t.muted), right);
    ImGui::Dummy(ImVec2(width, height));
}

// Makes sure sel points at something that exists.
void resolveSelection(const Model& model) {
    if (hostPageOnly(model)) g.sel = "host";
    if (g.sel == "host" && model.hostPage.empty()) g.sel = "general";
    if (g.sel.empty() && !model.hostPage.empty()) g.sel = "host";
    if (g.sel.empty() || g.sel == "mods") {
        if (!model.groups.empty()) g.sel = "group:" + model.groups[0].id;
        else g.sel = model.plugins.empty() ? "general" : "plugin:" + model.plugins[0].id;
    }
    // a module shown inside a group: the group's page, on that module's tab
    if (startsWith(g.sel, "plugin:")) {
        if (const GroupView* gv = groupOfPlugin(model, g.sel.substr(7))) {
            if (!(g.tabPending && g.tabPlugin == g.sel.substr(7))) {
                g.tabPlugin = g.sel.substr(7);
                g.tabKey.clear();
                g.tabPending = true;
            }
            g.sel = "group:" + gv->id;
        }
    }
    if (startsWith(g.sel, "group:") && !findGroup(model, g.sel.substr(6))) g.sel = "general";
    if (startsWith(g.sel, "plugin:") && !findPlugin(model, g.sel.substr(7))) g.sel = "general";
    if (startsWith(g.sel, "other:") && !findOther(model, g.sel.substr(6))) g.sel = "general";
}

void drawPage(const Model& model, const Actions& actions, float height) {
    const float s = scale();
    ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(0.0f, 0.0f));
    const bool scrolls = g.sel == "general" || g.sel == "host" || g.sel == "about" || startsWith(g.sel, "other:") || height < 360.0f * s;
    ImGui::BeginChild("##page", ImVec2(0.0f, height), 0, scrolls ? 0 : ImGuiWindowFlags_NoScrollbar);
    ImGui::PopStyleVar();
    (void)s;
    if (startsWith(g.sel, "group:")) {
        if (const GroupView* gv = findGroup(model, g.sel.substr(6))) drawGroupPage(model, *gv, actions);
    } else if (startsWith(g.sel, "plugin:")) {
        if (const PluginView* p = findPlugin(model, g.sel.substr(7))) drawPluginPage(*p, actions);
    } else if (startsWith(g.sel, "other:")) {
        if (const OtherModView* o = findOther(model, g.sel.substr(6))) drawOtherPage(*o);
    } else if (g.sel == "hotkeys") {
        drawHotkeys(model, actions);
    } else if (g.sel == "log") {
        drawLog(model, actions);
    } else if (g.sel == "about") {
        drawAbout(model);
    } else if (g.sel == "host") {
        if (actions.drawHostPage) actions.drawHostPage();
    } else {
        drawGeneral(model, actions);
    }
    ImGui::EndChild();
}

// ---- the glass behind the menu -----------------------------------------------------------------------

// The glass, under every window: the blurred game (when there is one) and the theme's tint, its alpha the player's
// Background (General). Fullscreen: over the whole screen. Window (ca..cb, corners cr): the game stays sharp around the
// card under a light dim; Stadium's card is glass too (the blurred game inside it, the same tint), Exchange and Classic
// draw their own card. Without the blur the tint is darker, so the menu stays readable.
// Returns the glass' window when fullscreen: the HUD lies under it (coverHud), so it needs a place in the windows' order.
ImGuiWindow* drawGlass(const Model& model, float eased, bool full, ImVec2 ca, ImVec2 cb, float cr) {
    const Tokens& t = tokens();
    const ImVec2 d = ImGui::GetIO().DisplaySize;
    const bool blur = model.blur && model.blurTex != 0;
    const float level = t.menuTint.a;
    const float glassA = blur ? level : level + (1.0f - level) * 0.6f;
    auto tint = [&](float a) { return ImGui::ColorConvertFloat4ToU32(ImVec4(t.menuTint.r, t.menuTint.g, t.menuTint.b, std::min(0.97f, a) * eased)); };
    const ImU32 white = IM_COL32(255, 255, 255, static_cast<int>(255.0f * eased));
    if (full) {
        ImGui::SetNextWindowPos(ImVec2(0.0f, 0.0f));
        ImGui::SetNextWindowSize(d);
        ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, 0.0f);
        ImGui::Begin("##horizon_glass", nullptr,
                     ImGuiWindowFlags_NoDecoration | ImGuiWindowFlags_NoBackground | ImGuiWindowFlags_NoInputs | ImGuiWindowFlags_NoSavedSettings |
                         ImGuiWindowFlags_NoFocusOnAppearing | ImGuiWindowFlags_NoBringToFrontOnFocus);
        ImGui::PopStyleVar();
        ImGuiWindow* window = ImGui::GetCurrentWindow();
        ImDrawList* dl = window->DrawList;
        dl->PushClipRectFullScreen();
        if (blur) dl->AddImage(static_cast<ImTextureID>(model.blurTex), ImVec2(0.0f, 0.0f), d, ImVec2(0.0f, 0.0f), ImVec2(1.0f, 1.0f), white);
        dl->AddRectFilled(ImVec2(0.0f, 0.0f), d, tint(glassA));
        dl->PopClipRect();
        ImGui::End();
        return window;
    }
    ImDrawList* bg = ImGui::GetBackgroundDrawList();
    bg->AddRectFilled(ImVec2(0.0f, 0.0f), d, tint(level * 0.45f));
    if (!stadium() || d.x <= 0.0f || d.y <= 0.0f) return nullptr;
    if (blur)
        bg->AddImageRounded(static_cast<ImTextureID>(model.blurTex), ca, cb, ImVec2(ca.x / d.x, ca.y / d.y), ImVec2(cb.x / d.x, cb.y / d.y), white, cr);
    bg->AddRectFilled(ca, cb, tint(glassA), cr);
    return nullptr;
}

// ---- Stadium: header with round tabs, lists, footer -------------------------------------------------

enum StadiumTab { kTabMods = 0, kTabGeneral, kTabHotkeys, kTabLog, kTabAbout, kTabOther, kTabHost };

int stadiumTabOf(const std::string& sel) {
    if (startsWith(sel, "plugin:") || startsWith(sel, "group:") || sel == "mods") return kTabMods;
    if (startsWith(sel, "other:")) return kTabOther;
    if (sel == "hotkeys") return kTabHotkeys;
    if (sel == "log") return kTabLog;
    if (sel == "about") return kTabAbout;
    if (sel == "host") return kTabHost;
    return kTabGeneral;
}

void stadiumSelectTab(int tab, const Model& model) {
    g.narrowPage = false;
    switch (tab) {
    case kTabMods: g.sel = g.lastMod.empty() ? std::string("mods") : g.lastMod; break;
    case kTabOther: g.sel = model.otherMods.empty() ? std::string("general") : "other:" + model.otherMods[0].file; break;
    case kTabHotkeys: g.sel = "hotkeys"; break;
    case kTabLog: g.sel = "log"; break;
    case kTabAbout: g.sel = "about"; break;
    case kTabHost: g.sel = "host"; break;
    default: g.sel = "general"; break;
    }
}

// "Insert" -> "Ins" in the key boxes of the footer.
std::string shortKey(const std::string& key) {
    if (key == "Insert") return "Ins";
    if (key == "Delete") return "Del";
    if (key == "Escape") return "Esc";
    return key.size() > 10 ? key.substr(0, 10) : key;
}

// The header: the HORIZON slab with the game under it, the round tabs in the middle, the close ring and the status
// chips at the right. Returns its height.
float drawStadiumHeader(const Model& model, bool* open, float width) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const int tab = stadiumTabOf(g.sel);

    // left: slab and game
    float slabW = 0.0f;
    const float slabH = brandMark() ? std::floor(44.0f * s) : drawSlab(dl, p, std::floor(40.0f * s), &slabW);
    if (brandMark()) slabW = drawBrand(dl, p, slabH);
    std::string game = brandMark() ? std::string() : model.gameName;
    if (!model.exeVersion.empty()) game += (game.empty() ? "" : "  \xC2\xB7  ") + model.exeVersion;
    const float gameSize = std::floor(13.0f * s);
    const float leftW = std::min(std::max(slabW, labelWidth(gameSize, game)), width * 0.28f);
    labelText(dl, ImVec2(p.x + 1.0f * s, p.y + slabH + 7.0f * s), gameSize, U(t.muted), game, leftW);

    // right: close ring, chips under it
    const float closeR = 22.0f * s;
    const ImVec2 cc(p.x + width - closeR, p.y + closeR);
    bool closeHov = false;
    if (ringButton("##close", cc, closeR, false, &closeHov)) *open = false;
    const float a = closeR * 0.36f;
    dl->AddLine(ImVec2(cc.x - a, cc.y - a), ImVec2(cc.x + a, cc.y + a), W(1.0f), 2.4f * s);
    dl->AddLine(ImVec2(cc.x - a, cc.y + a), ImVec2(cc.x + a, cc.y - a), W(1.0f), 2.4f * s);
    struct Chip {
        std::string text;
        Rgba colour;
        std::string tip;
    };
    std::vector<Chip> chips;
    if (model.safeMode) chips.push_back({tr("Safe mode"), t.warn, tr("No mods this start.")});
    if (model.runGate) chips.push_back({"Run check", t.warn, "Solo-only modules paused."});
    if (!brandMark()) {
        const int b = model.bridgeState;
        const char* text = b == 3 ? "Launcher connected" : b == 2 ? "Launcher: allow?" : b == 0 ? "Launcher off" : "Launcher not connected";
        chips.push_back({text, b == 3 ? t.accent : b == 2 ? t.warn : t.muted, model.bridgeText.empty() ? std::string("TM Horizon") : "TM Horizon: " + model.bridgeText});
    }
    chips.push_back({tr(model.online ? "Online" : "Offline"), model.online ? t.ok : t.muted, tr("Solo-only modules pause online.")});
    const float chipH = 20.0f * s, chipSize = std::floor(12.0f * s);
    float x = p.x + width;
    float rightW = closeR * 2.0f;
    const float chipY = p.y + closeR * 2.0f + 10.0f * s;
    for (size_t i = chips.size(); i-- > 0;) {
        const float cw = slantChipWidth(chipH, chipSize, chips[i].text, true);
        if (p.x + width - (x - cw) > width * 0.28f) break; // no room: the rest is left out
        x -= cw;
        slantChip(dl, ImVec2(x, chipY), chipH, chipSize, chips[i].text, chips[i].colour, false, true);
        if (ImGui::IsWindowHovered() && ImGui::IsMouseHoveringRect(ImVec2(x, chipY), ImVec2(x + cw, chipY + chipH))) ImGui::SetTooltip("%s", chips[i].tip.c_str());
        x -= 6.0f * s;
        rightW = std::max(rightW, p.x + width - x);
    }

    // middle: the round tabs
    struct Tab {
        int id;
        const char* label;
        const char* icon;
    };
    std::vector<Tab> tabs = {{kTabMods, "Mods", HZ_ICON_PUZZLE_U8},
                             {kTabGeneral, tr("General"), HZ_ICON_SETTINGS_U8},
                             {kTabHotkeys, tr("Hotkeys"), HZ_ICON_KEYBOARD_U8},
                             {kTabLog, tr("Log"), HZ_ICON_SCROLL_TEXT_U8},
                             {kTabAbout, tr("About"), HZ_ICON_INFO_U8}};
    if (!model.otherMods.empty()) tabs.push_back({kTabOther, "Other mods", HZ_ICON_LAYERS_U8});
    if (hostPageOnly(model)) tabs.clear();
    if (!model.hostPage.empty()) tabs.insert(tabs.begin(), Tab{kTabHost, model.hostPage.c_str(), HZ_ICON_SLIDERS_HORIZONTAL_U8});
    const float side = std::max(leftW, rightW) + 16.0f * s;
    const float room = std::max(10.0f, width - side * 2.0f);
    const float n = static_cast<float>(tabs.size());
    const float tabW = std::min(112.0f * s, room / n);
    const float ringR = std::min(28.0f * s, tabW * 0.34f);
    const float labelSize = std::floor(14.0f * s);
    const float colTop = p.y - 12.0f * s;
    const float ringY = p.y + 2.0f * s + ringR;
    const float labelY = ringY + ringR + 9.0f * s;
    const float colBottom = labelY + labelSize + 12.0f * s;
    float tx = std::floor(p.x + (width - tabW * n) * 0.5f);
    ImFont* iconFont = F(f.title);
    for (const Tab& tb : tabs) {
        const bool active = tb.id == tab;
        ImGui::PushID(tb.id);
        ImGui::SetCursorScreenPos(ImVec2(tx, colTop));
        if (ImGui::InvisibleButton("##tab", ImVec2(tabW, colBottom - colTop))) stadiumSelectTab(tb.id, model);
        const bool hov = ImGui::IsItemHovered();
        if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
        ImGui::PopID();
        if (active) dl->AddRectFilled(ImVec2(tx, colTop), ImVec2(tx + tabW, colBottom), W(0.12f));
        else if (hov) dl->AddRectFilled(ImVec2(tx, colTop), ImVec2(tx + tabW, colBottom), W(0.06f));
        const ImVec2 c(tx + tabW * 0.5f, ringY);
        if (active) dl->AddCircleFilled(c, ringR, W(1.0f), 48);
        dl->AddCircle(c, ringR - 1.0f * s, W(active || hov ? 1.0f : 0.9f), 48, 2.0f * s);
        drawGlyphCentred(dl, iconFont, std::floor(ringR * 0.95f), c, active ? U(t.bg, 1.0f) : W(1.0f), tb.icon);
        const float lw = std::min(labelWidth(labelSize, tb.label), tabW - 4.0f * s);
        labelText(dl, ImVec2(std::floor(c.x - lw * 0.5f), labelY), labelSize, U(active ? t.text : t.text2), tb.label, tabW - 4.0f * s);
        tx += tabW;
    }
    const float height = std::max(colBottom, p.y + slabH + 7.0f * s + gameSize) - p.y + 10.0f * s;
    ImGui::SetCursorScreenPos(p);
    ImGui::Dummy(ImVec2(width, height));
    return height;
}

// The mod list of the Mods tab (or the other mods of that tab), w x h.
void drawStadiumList(const Model& model, const Actions& actions, int tab, float w, float h) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImGui::PushStyleVar(ImGuiStyleVar_ItemSpacing, ImVec2(0.0f, 0.0f));
    ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(0.0f, 0.0f));
    const bool shown = ImGui::BeginChild("##stlist", ImVec2(w, h), 0, ImGuiWindowFlags_NoBackground);
    ImGui::PopStyleVar();
    if (shown) {
        ImDrawList* dl = ImGui::GetWindowDrawList();
        const float cw = ImGui::GetContentRegionAvail().x;
        const ImVec2 p = ImGui::GetCursorScreenPos();
        const float size = F(f.label)->FontSize;
        const ck::Look L = look();
        const float hh = ck::drawSectionHeader(L, dl, p, cw, tab == kTabOther ? "Other mods" : "Mods", size);
        if (tab == kTabMods) {
            int on = 0;
            for (const PluginView& pv : model.plugins) on += pv.enabled ? 1 : 0;
            const std::string count = std::to_string(on) + tr(" on");
            drawText(dl, f.small, ImVec2(p.x + cw - textSize(f.small, count).x, p.y + size - F(f.small)->FontSize), U(t.muted), count);
        }
        ImGui::Dummy(ImVec2(cw, hh + 12.0f * s));
        if (tab == kTabOther) {
            for (const OtherModView& o : model.otherMods) otherRow(o);
        } else {
            if (model.plugins.empty()) {
                const std::string msg = model.safeMode ? "Safe mode: no mods." : "No mods.";
                dim(msg, false);
            }
            for (const GroupView& gv : model.groups) groupRow(gv, actions);
            for (const PluginView& pv : model.plugins)
                if (!groupOfPlugin(model, pv.id)) pluginRow(pv, actions);
        }
    }
    ImGui::EndChild();
    ImGui::PopStyleVar();
}

// The footer: the keys in boxes, the version at the right.
void drawStadiumFooter(const Model& model, float height) {
    const float s = scale();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const float width = ImGui::GetContentRegionAvail().x;
    const float boxH = 20.0f * s, keySize = std::floor(11.0f * s), textSz = std::floor(12.0f * s);
    const float cy = p.y + height * 0.5f;
    const std::string right = footerText(model);
    const float rightW = labelWidth(textSz, right);
    labelText(dl, ImVec2(p.x + width - rightW, cy - textSz * 0.5f), textSz, U(t.muted), right);
    struct Hint {
        std::string key, text;
    };
    const std::vector<Hint> hints = {{tr(shortKey(model.menuKey.empty() ? std::string("Ins") : model.menuKey).c_str()), tr("Close")},
                                     {"Esc", tr(g.narrow && g.narrowPage ? "Back" : "Close")},
                                     {tr("Ctrl"), tr("+ Wheel  \xC2\xB7  text size ") + std::to_string(model.contentPct) + "%"}};
    float x = p.x;
    for (const Hint& hnt : hints) {
        const float kw = std::max(26.0f * s, labelWidth(keySize, hnt.key) + 10.0f * s);
        const float tw = labelWidth(textSz, hnt.text);
        if (x + kw + 8.0f * s + tw > p.x + width - rightW - 20.0f * s) break;
        dl->AddRect(ImVec2(x, cy - boxH * 0.5f), ImVec2(x + kw, cy + boxH * 0.5f), W(0.8f), 0.0f, 0, 1.5f * s);
        labelText(dl, ImVec2(std::floor(x + (kw - labelWidth(keySize, hnt.key)) * 0.5f), cy - keySize * 0.5f), keySize, U(t.text), hnt.key);
        x += kw + 8.0f * s;
        labelText(dl, ImVec2(x, cy - textSz * 0.5f), textSz, U(t.text2), hnt.text);
        x += tw + 22.0f * s;
    }
    ImGui::Dummy(ImVec2(width, height));
}

// Stadium's menu inside the window: header, line, the tab's body (centred, at most 1400 px), footer.
void drawStadiumMenu(const Model& model, const Actions& actions, bool* open, float yOffset) {
    const float s = scale();
    const float width = ImGui::GetContentRegionAvail().x;
    if (startsWith(g.sel, "plugin:") || startsWith(g.sel, "group:")) g.lastMod = g.sel;
    drawStadiumHeader(model, open, width);
    {
        const ImVec2 p = ImGui::GetCursorScreenPos();
        ImGui::GetWindowDrawList()->AddRectFilled(p, ImVec2(p.x + width, p.y + std::floor(2.0f * s)), W(0.5f));
        ImGui::Dummy(ImVec2(width, 2.0f * s));
    }
    g_metrics.headerBottom = ImGui::GetCursorScreenPos().y - yOffset;
    g_metrics.headerFrame = ImGui::GetFrameCount();
    ImGui::Dummy(ImVec2(0.0f, 14.0f * s));
    const float footerH = 46.0f * s;
    const float bodyH = std::max(1.0f, ImGui::GetContentRegionAvail().y - footerH - ImGui::GetStyle().ItemSpacing.y);
    const float bodyW = std::min(width, 1400.0f * s);
    ImGui::SetCursorPosX(ImGui::GetCursorPosX() + std::floor((width - bodyW) * 0.5f));
    ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(0.0f, 0.0f));
    const bool shown = ImGui::BeginChild("##stbody", ImVec2(bodyW, bodyH), 0, ImGuiWindowFlags_NoBackground | ImGuiWindowFlags_NoScrollbar);
    ImGui::PopStyleVar();
    if (shown) {
        const int tab = stadiumTabOf(g.sel);
        const float h = ImGui::GetContentRegionAvail().y;
        if (tab == kTabMods || tab == kTabOther) {
            const float listW = 300.0f * s, gap = 36.0f * s;
            const bool narrow = bodyW < listW + gap + kMinPageWidth * s;
            if (narrow != g.narrow) g.narrowPage = false;
            g.narrow = narrow;
            const bool emptyMods = tab == kTabMods && (g.sel == "mods" || (model.plugins.empty() && model.groups.empty()));
            if (!narrow) {
                drawStadiumList(model, actions, tab, listW, h);
                ImGui::SameLine(0.0f, gap);
                if (!emptyMods) drawPage(model, actions, h);
            } else if (!g.narrowPage || emptyMods) {
                g.rowClicked = false;
                drawStadiumList(model, actions, tab, bodyW, h);
                if (g.rowClicked) g.narrowPage = true;
            } else {
                const float backH = 30.0f * s;
                if (button((std::string(HZ_ICON_CHEVRON_LEFT_U8 " ") + tr("Back")).c_str(), ImVec2(0.0f, backH))) g.narrowPage = false;
                ImGui::Dummy(ImVec2(0.0f, 4.0f * s));
                drawPage(model, actions, std::max(1.0f, h - backH - ImGui::GetStyle().ItemSpacing.y - 4.0f * s));
            }
        } else {
            g.narrow = false;
            drawPage(model, actions, h);
        }
    }
    ImGui::EndChild();
    drawStadiumFooter(model, footerH);
}

// ---- first start -------------------------------------------------------------------------------------

// A small drawn preview inside a welcome card (a..b: its rect, s: its scale). kind 0 Stadium, 1 Exchange, 2 fullscreen,
// 3 window, 4 Classic.
void drawWelcomePreview(ImDrawList* dl, ImVec2 a, ImVec2 b, int kind, float s) {
    auto R = [&](float x0, float y0, float x1, float y1, ImU32 c, float r = 0.0f) {
        dl->AddRectFilled(ImVec2(a.x + x0 * s, a.y + y0 * s), ImVec2(x1 < 0 ? b.x + x1 * s : a.x + x1 * s, y1 < 0 ? b.y + y1 * s : a.y + y1 * s), c, r * s);
    };
    if (kind == 0) {
        const Tokens st = previewTokens(kThemeStadium);
        dl->AddRectFilled(a, b, U(hex(0x081013)));
        ck::slantBox(dl, ImVec2(a.x + 12 * s, a.y + 12 * s), ImVec2(a.x + 82 * s, a.y + 28 * s), kStadiumSkew, 0.0f, U(st.accent));
        R(12, 42, -12, 44, W(0.8f));
        R(12, 54, -12, 68, W(0.08f));
        R(12, 72, -12, 86, W(0.18f));
        R(12, 90, -12, 104, W(0.08f));
        dl->AddRectFilled(ImVec2(b.x - 38 * s, a.y + 93 * s), ImVec2(b.x - 16 * s, a.y + 101 * s), U(st.accent));
    } else if (kind == 1) {
        const Tokens ex = previewTokens(kThemeExchange);
        dl->AddRectFilled(a, b, U(hex(0x303030)), 6.0f * s, ImDrawFlags_RoundCornersAll);
        R(0, 0, -0.0001f, 22, U(hex(0x222222)));
        dl->AddRectFilled(ImVec2(a.x, a.y + 22 * s), ImVec2(b.x, a.y + 24 * s), U(ex.accent));
        R(12, 36, 72, 118, U(hex(0x3e3e3e)), 5);
        R(80, 36, -12, 118, U(hex(0x3e3e3e)), 5);
        R(90, 46, -22, 54, U(hex(0x494949)), 3);
        dl->AddRectFilled(ImVec2(b.x - 44 * s, a.y + 66 * s), ImVec2(b.x - 24 * s, a.y + 76 * s), U(ex.accent), 5.0f * s);
    } else if (kind == 4) {
        // Classic: the blue-black card, orange accent, rounded
        const Tokens cl = previewTokens(kThemeClassic);
        dl->AddRectFilled(a, b, U(hex(0x0a0c11)), 10.0f * s);
        R(12, 12, 30, 22, W(0.85f), 2);
        dl->AddRectFilled(ImVec2(a.x + 34 * s, a.y + 12 * s), ImVec2(a.x + 80 * s, a.y + 22 * s), U(cl.accent), 2.0f * s);
        R(12, 34, 72, -12, U(hex(0x10131a)), 8);
        R(17, 41, 67, 55, U(cl.accent, 0.16f), 5);
        dl->AddRectFilled(ImVec2(a.x + 17 * s, a.y + 44 * s), ImVec2(a.x + 19 * s, a.y + 52 * s), U(cl.accent), 1.0f * s);
        R(80, 34, -12, -12, U(hex(0x1b1e24)), 8);
        R(90, 46, -50, 52, W(0.16f), 3);
        R(90, 60, -60, 66, W(0.10f), 3);
        const ImVec2 pa(b.x - 44 * s, a.y + 44 * s), pb(b.x - 22 * s, a.y + 56 * s);
        dl->AddRectFilled(pa, pb, U(cl.accent), 6.0f * s);
        dl->AddCircleFilled(ImVec2(pb.x - 6.0f * s, pa.y + 6.0f * s), 4.0f * s, W(1.0f), 16);
    } else if (kind == 2) {
        dl->AddRectFilled(a, b, U(hex(0x3a5260)));
        dl->AddRectFilled(a, b, U(Rgba{6.0f / 255.0f, 12.0f / 255.0f, 16.0f / 255.0f, 0.7f}));
        R(10, 10, -10, 13, W(0.7f));
        R(10, 22, 70, -10, W(0.12f));
        R(78, 22, -10, -10, W(0.08f));
    } else {
        dl->AddRectFilled(a, b, U(hex(0x3a5260)));
        const ImVec2 wa(a.x + 34 * s, a.y + 18 * s), wb(b.x - 34 * s, b.y - 18 * s);
        dl->AddRectFilled(wa, wb, U(Rgba{8.0f / 255.0f, 16.0f / 255.0f, 20.0f / 255.0f, 0.85f}), tokens().radiusSm * s);
        dl->AddRect(wa, wb, W(0.2f), tokens().radiusSm * s);
        dl->AddRectFilled(ImVec2(a.x + 42 * s, a.y + 26 * s), ImVec2(a.x + 82 * s, b.y - 26 * s), W(0.12f));
        dl->AddRectFilled(ImVec2(a.x + 88 * s, a.y + 26 * s), ImVec2(b.x - 42 * s, b.y - 26 * s), W(0.08f));
    }
}

// One card of the first-start screen.
struct WelcomeCard {
    const char* id;
    int kind; // the preview
    const char* title;
    const char* desc;
};
constexpr WelcomeCard kWelcomeThemes[3] = {{"##wstadium", 0, "Stadium", "Square, slanted, like Trackmania today."},
                                           {"##wexchange", 1, "Exchange", "Rounded, calm, colour of your game."},
                                           {"##wclassic", 4, "Classic", "The first look: dark, orange, rounded."}};
constexpr int kWelcomeThemeIds[3] = {kThemeStadium, kThemeExchange, kThemeClassic};
constexpr WelcomeCard kWelcomeMenus[2] = {{"##wfull", 2, "Fullscreen", "Covers the game, like its own menus."},
                                          {"##wwindow", 3, "Window", "A panel in the middle, the race stays visible."}};
constexpr float kWelcomeCardW = 250.0f;  // a card at scale 1
constexpr float kWelcomeMinCard = 0.6f;  // the smallest card on a small window; below it the cards wrap and scroll

// The height of a card that is cardW wide.
float welcomeCardHeight(const WelcomeCard& c, float cardW) {
    const float s = scale();
    const Fonts& f = fonts();
    const float pad = 12.0f * s;
    const std::vector<std::string> lines = wrapLines(f.small, c.desc, cardW - pad * 2.0f, 2);
    return pad + 130.0f * cardW / kWelcomeCardW + 10.0f * s + std::floor(24.0f * s) * 1.1f + 6.0f * s +
           static_cast<float>(lines.size()) * (F(f.small)->FontSize + 3.0f * s) + pad;
}
float welcomeRowHeight(const WelcomeCard* cards, int n, float cardW) {
    float h = 0.0f;
    for (int i = 0; i < n; ++i) h = std::max(h, welcomeCardHeight(cards[i], cardW));
    return h;
}

// Draws one card, w x h. Returns true when clicked.
bool welcomeCard(const WelcomeCard& c, ImVec2 p, float w, float h, bool selected) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const float ps = w / kWelcomeCardW; // the preview's scale
    const float pad = 12.0f * s, pvH = 130.0f * ps;
    const float titleSize = std::floor(24.0f * s);
    const std::vector<std::string> lines = wrapLines(f.small, c.desc, w - pad * 2.0f, 2);
    const float lh = F(f.small)->FontSize + 3.0f * s;
    ImGui::SetCursorScreenPos(p);
    const bool clicked = ImGui::InvisibleButton(c.id, ImVec2(w, h));
    const bool hov = ImGui::IsItemHovered();
    if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    const float r = t.radius * s;
    dl->AddRectFilled(p, ImVec2(p.x + w, p.y + h), selected ? W(0.10f) : hov ? W(0.07f) : U(Rgba{8.0f / 255.0f, 16.0f / 255.0f, 20.0f / 255.0f, 0.6f}), r);
    if (selected) dl->AddRect(ImVec2(p.x + 1.0f * s, p.y + 1.0f * s), ImVec2(p.x + w - 1.0f * s, p.y + h - 1.0f * s), U(t.accent), r, 0, 2.0f * s);
    const ImVec2 a(p.x + pad, p.y + pad), b(p.x + w - pad, p.y + pad + pvH);
    dl->PushClipRect(a, b, true);
    drawWelcomePreview(dl, a, b, c.kind, ps);
    dl->PopClipRect();
    float y = b.y + 10.0f * s;
    displayText(dl, ImVec2(a.x, y), titleSize, U(t.text), c.title, w - pad * 2.0f);
    y += titleSize * 1.1f + 6.0f * s;
    for (const std::string& l : lines) {
        drawText(dl, f.small, ImVec2(a.x, y), U(t.text2), l);
        y += lh;
    }
    return clicked;
}

// A heading and its cards in rows of cols. Returns the bottom edge; clicked = the index of a clicked card, else -1.
float welcomeSection(const char* title, const WelcomeCard* cards, int n, int selected, ImVec2 p, float cardW, int cols, int* clicked) {
    const float s = scale();
    const float gap = 14.0f * s;
    const float w = cardW * static_cast<float>(cols) + gap * static_cast<float>(cols - 1);
    const float hh = ck::drawSectionHeader(look(), ImGui::GetWindowDrawList(), p, w, title, F(fonts().label)->FontSize * 0.95f);
    const float h = welcomeRowHeight(cards, n, cardW);
    float y = p.y + hh + 14.0f * s;
    *clicked = -1;
    for (int i = 0; i < n; ++i) {
        if (i && i % cols == 0) y += h + gap;
        if (welcomeCard(cards[i], ImVec2(p.x + static_cast<float>(i % cols) * (cardW + gap), y), cardW, h, i == selected)) *clicked = i;
    }
    return y + h;
}

void setRect(float (&r)[4], float x, float y, float w, float h) {
    r[0] = x;
    r[1] = y;
    r[2] = w;
    r[3] = h;
}

// The first-start screen: theme and menu as cards (both switch at once), then Start. Start stands at the bottom of the
// window at every size; the cards above it get smaller on a small window and scroll when even that is not enough.
void drawWelcome(const Model& model, const Actions& actions, bool* open, float eased, ImGuiWindow* glass) {
    (void)open;
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    const ImVec2 d = ImGui::GetIO().DisplaySize;
    ImGui::SetNextWindowPos(ImVec2(0.0f, 0.0f));
    ImGui::SetNextWindowSize(d);
    ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(0.0f, 0.0f));
    ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, 0.0f);
    ImGui::PushStyleVar(ImGuiStyleVar_WindowRounding, 0.0f);
    ImGui::Begin("##horizon_welcome", nullptr,
                 ImGuiWindowFlags_NoTitleBar | ImGuiWindowFlags_NoResize | ImGuiWindowFlags_NoMove | ImGuiWindowFlags_NoSavedSettings |
                     ImGuiWindowFlags_NoCollapse | ImGuiWindowFlags_NoScrollbar | ImGuiWindowFlags_NoScrollWithMouse |
                     ImGuiWindowFlags_NoBackground | ImGuiWindowFlags_NoBringToFrontOnFocus);
    if (glass) coverHud(glass);
    const float padX = std::min(80.0f * s, d.x * 0.06f), padY = std::min(56.0f * s, d.y * 0.06f);
    const float shift = (1.0f - eased) * 12.0f * s;
    // Start's place first: the cards get the room above it
    const float startSize = std::floor(26.0f * s);
    ImFont* df = F(f.display);
    const char* startText = tokens().upperLabels ? "START" : "Start";
    const float stw = df->CalcTextSizeA(startSize, FLT_MAX, 0.0f, startText).x;
    const float bh = std::floor(startSize * 1.15f + 20.0f * s);
    const float bw = std::min(stw + 88.0f * s + bh * t.skew, d.x - padX * 2.0f);
    const ImVec2 bp(d.x - padX - bw, std::max(0.0f, d.y - padY - bh) + shift);
    const float bodyH = std::max(1.0f, bp.y - shift - std::min(30.0f * s, d.y * 0.03f));

    int theme = -1, menu = -1;
    ImGui::SetCursorScreenPos(ImVec2(0.0f, shift));
    const bool shown = ImGui::BeginChild("##welcome_cards", ImVec2(d.x, bodyH), 0, ImGuiWindowFlags_NoBackground);
    ImGui::PopStyleVar(3);
    if (shown) {
        ImDrawList* dl = ImGui::GetWindowDrawList();
        const ImVec2 o = ImGui::GetCursorScreenPos(); // moves with the scrolling
        const float x = o.x + padX, width = d.x - padX * 2.0f;
        float y = o.y + padY;
        y += drawSlab(dl, ImVec2(x, y), std::floor(36.0f * s)) + 12.0f * s;
        const float titleSize = std::floor(46.0f * s);
        displayText(dl, ImVec2(x, y), titleSize, U(t.text), "Welcome");
        y += titleSize * 1.05f + 4.0f * s;
        for (const std::string& l : wrapLines(f.body, "Two choices, then you are in. Both can be changed later in General \xC2\xB7 Display.", width, 3)) {
            drawText(dl, f.body, ImVec2(x, y), U(t.text2), l);
            y += F(f.body)->FontSize;
        }
        y += 30.0f * s;

        // Beside each other or in two rows, whichever leaves the larger cards (beside each other when equal).
        const float full = kWelcomeCardW * s, gap = 14.0f * s, secGap = 64.0f * s, rowGap = 26.0f * s;
        const float headH = F(f.label)->FontSize * 0.95f + 24.0f * s; // a heading with the space under it, a little generous
        const float room = o.y + bodyH - y;
        auto fits = [&](bool beside, float w) {
            const float ht = welcomeRowHeight(kWelcomeThemes, 3, w), hm = welcomeRowHeight(kWelcomeMenus, 2, w);
            return beside ? w * 5.0f + gap * 3.0f + secGap <= width && headH + std::max(ht, hm) <= room
                          : w * 3.0f + gap * 2.0f <= width && headH * 2.0f + ht + rowGap + hm <= room;
        };
        float cardW = 0.0f;
        bool beside = false;
        for (int pct = 100; pct >= static_cast<int>(kWelcomeMinCard * 100.0f + 0.5f) && cardW <= 0.0f; pct -= 2) {
            const float w = std::floor(full * static_cast<float>(pct) / 100.0f);
            if (fits(true, w)) beside = true;
            if (beside || fits(false, w)) cardW = w;
        }
        int cols = 3;
        if (cardW <= 0.0f) { // scrolls: as many cards in a row as fit at the smallest size
            const float least = std::floor(full * kWelcomeMinCard);
            cols = std::max(1, std::min(3, static_cast<int>((width + gap) / (least + gap))));
            cardW = std::max(1.0f, std::min(full, std::floor((width - gap * static_cast<float>(cols - 1)) / static_cast<float>(cols))));
            if (cols == 3) cardW = std::min(cardW, std::floor(full * 0.8f)); // wide but low: less to scroll
        }
        const int curTheme = themeFromSetting(model.theme);
        int sel = 0;
        for (int i = 0; i < 3; ++i)
            if (kWelcomeThemeIds[i] == curTheme) sel = i;
        const float b0 = welcomeSection("Theme", kWelcomeThemes, 3, sel, ImVec2(x, y), cardW, cols, &theme);
        const ImVec2 mp = beside ? ImVec2(x + cardW * 3.0f + gap * 2.0f + secGap, y) : ImVec2(x, b0 + rowGap);
        const float b1 = welcomeSection("Menu", kWelcomeMenus, 2, model.menuFullscreen ? 0 : 1, mp, cardW, std::min(cols, 2), &menu);
        const ImVec2 la = ImGui::GetItemRectMin(), lb = ImGui::GetItemRectMax();
        setRect(g_metrics.lastCard, la.x, la.y, lb.x - la.x, lb.y - la.y);
        ImGui::SetCursorScreenPos(ImVec2(x, std::max(b0, b1)));
        ImGui::Dummy(ImVec2(1.0f, 0.0f));
    }
    ImGui::EndChild();
    if (theme >= 0 && actions.setTheme) actions.setTheme(kWelcomeThemeIds[theme]);
    if (menu >= 0 && actions.setMenuMode) actions.setMenuMode(menu == 0 ? kMenuFullscreen : kMenuWindow);

    setRect(g_metrics.cards, 0.0f, shift, d.x, bodyH);
    setRect(g_metrics.start, bp.x, bp.y, bw, bh);

    // Start
    ImDrawList* dl = ImGui::GetWindowDrawList();
    ImGui::SetCursorScreenPos(bp);
    const bool start = ImGui::InvisibleButton("##start", ImVec2(bw, bh));
    const bool hov = ImGui::IsItemHovered();
    if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    ck::slantBox(dl, bp, ImVec2(bp.x + bw, bp.y + bh), t.skew, t.radiusSm * s, U(hov ? mixRgba(t.accentDeep, t.accent2, 0.3f) : t.accentDeep));
    dl->AddText(df, startSize, ImVec2(std::floor(bp.x + (bw - stw) * 0.5f), std::floor(bp.y + (bh - startSize) * 0.5f)), U(t.accentInk), startText);
    const std::string hint = (model.menuKey.empty() ? std::string("Insert") : model.menuKey) + " opens the menu any time.";
    if (padX + textSize(f.small, hint).x + 12.0f * s <= bp.x) // left out when Start needs the room
        drawText(dl, f.small, ImVec2(padX, bp.y + (bh - F(f.small)->FontSize) * 0.5f), U(t.muted), hint);
    ImGui::End();
    if (start && actions.finishWelcome) actions.finishWelcome();
}

} // namespace

namespace detail {
void widgetUnderMenu(ImGuiWindow* widget) {
    if (widget && g_cover.frame == ImGui::GetFrameCount()) lower(widget);
}
} // namespace detail

void showPluginPage(const std::string& id) {
    g.sel = "plugin:" + id;
    g.narrowPage = true;
}

bool pluginPageShown(const std::string& id) {
    return g.sel == "plugin:" + id;
}

void selectPanelTab(const std::string& pluginId, const std::string& key) {
    g.tabPlugin = pluginId;
    g.tabKey = key;
    g.tabPending = true;
}

void showPage(const char* page) {
    if (!page) return;
    g.sel = page;
    g.narrowPage = std::strcmp(page, "mods") != 0;
}

void drawMenu(const Model& model, const Actions& actions, bool* open) {
    if (!open) return;
    const float s = scale();
    const Tokens& t = tokens();
    ImGuiIO& io = ImGui::GetIO();
    const int frame = ImGui::GetFrameCount();
    if (frame > g.lastFrame + 1 || frame < g.lastFrame) { // just opened (a lower number: a new ImGui context)
        g.openedAt = ImGui::GetTime();
        g.captureHandle = 0;
    }
    g.lastFrame = frame;
    const bool captureAtStart = g.captureHandle > 0;
    g.captureEnded = false;
    const bool popupOpen = ImGui::IsPopupOpen("", ImGuiPopupFlags_AnyPopupId | ImGuiPopupFlags_AnyPopupLevel);
    resolveSelection(model);
    pollCapture(model, actions);

    const float appear = clamp01(static_cast<float>((ImGui::GetTime() - g.openedAt) / 0.14));
    const float eased = 1.0f - (1.0f - appear) * (1.0f - appear);
    ImGui::PushStyleVar(ImGuiStyleVar_Alpha, eased);

    // The glass: the blurred game and the tint. Window menu: in the background draw list, under every window. Fullscreen:
    // a window right under the menu's (coverHud keeps the order). The style alpha does not reach a draw list: faded by hand.
    // A lower menu opacity (General) lightens the tint and the menu's own ground, else the game would stay hidden.
    const int menuOpacity = std::max(50, std::min(100, model.menuOpacity));
    g.menuAlpha = std::min(1.0f, static_cast<float>(menuOpacity) / 94.0f);
    const ImVec2 disp = io.DisplaySize;
    const bool full = model.menuFullscreen || model.welcome;
    const float yOffset = (1.0f - eased) * 12.0f * s;
    // the panel: the whole screen, or the player's share of it (General -> Display) as a centred window
    float pw = disp.x, ph = disp.y;
    ImVec2 pos(0.0f, yOffset);
    if (!full) {
        const float share = menuShare(model.menuSizePct, disp.x, disp.y);
        pw = std::floor(disp.x * share);
        ph = std::floor(disp.y * share);
        pos = ImVec2(std::floor((disp.x - pw) * 0.5f), std::floor((disp.y - ph) * 0.5f + yOffset));
    }
    ImGuiWindow* glass = drawGlass(model, eased, full, pos, ImVec2(pos.x + pw, pos.y + ph), t.radiusLg * s);

    ImVec2 wpos(0.0f, 0.0f), wsize(0.0f, 0.0f);
    if (model.welcome) {
        drawWelcome(model, actions, open, eased, glass);
        wsize = disp;
    } else {
        g_metrics.menuW = pw;
        g_metrics.menuH = ph;
        ImGui::SetNextWindowPos(pos);
        ImGui::SetNextWindowSize(ImVec2(pw, ph));
        ImVec4 panelBg = toVec(t.bg);
        panelBg.w = static_cast<float>(menuOpacity) / 100.0f; // default 94 %: very slightly translucent; text and controls stay opaque
        if (stadium()) panelBg.w = 0.0f;                     // Stadium: the glass is the ground (fullscreen and window)
        ImGui::PushStyleColor(ImGuiCol_WindowBg, panelBg);
        ImGui::PushStyleColor(ImGuiCol_Border, ImVec4(1.0f, 1.0f, 1.0f, stadium() ? 0.18f : 0.08f));
        ImGui::PushStyleVar(ImGuiStyleVar_WindowRounding, full ? 0.0f : t.radiusLg * s);
        ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, full ? 0.0f : 1.0f);
        ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, full ? ImVec2(40.0f * s, (stadium() ? 26.0f : 22.0f) * s) : ImVec2(28.0f * s, 22.0f * s));
        const ImGuiWindowFlags panelFlags = ImGuiWindowFlags_NoTitleBar | ImGuiWindowFlags_NoResize | ImGuiWindowFlags_NoMove |
                                            ImGuiWindowFlags_NoSavedSettings | ImGuiWindowFlags_NoCollapse | ImGuiWindowFlags_NoScrollbar |
                                            ImGuiWindowFlags_NoScrollWithMouse |
                                            ImGuiWindowFlags_NoBringToFrontOnFocus; // popped-out panel windows stay above it
        ImGui::Begin("##horizon_panel", nullptr, panelFlags);
        if (glass) coverHud(glass);
        else if (brandMark()) coverHud(ImGui::GetCurrentWindow()); // the host's switches and texts stay free
        else uncoverHud();
        ImGui::PopStyleVar(3);
        ImGui::PopStyleColor(2);

        if (stadium()) {
            drawStadiumMenu(model, actions, open, yOffset);
        } else {
            // where the header row ends once the fade-in is done (computed: while the alpha is 0 ImGui skips items)
            g_metrics.headerBottom = ImGui::GetCursorScreenPos().y - yOffset + F(fonts().title)->FontSize + F(fonts().small)->FontSize + 6.0f * s;
            g_metrics.headerFrame = frame;
            drawHeader(model, open);
            ImGui::Dummy(ImVec2(0.0f, 12.0f * s));

            const float footerH = 36.0f * s;
            const float contentH = ImGui::GetContentRegionAvail().y - footerH;
            const float contentW = ImGui::GetContentRegionAvail().x;
            const float gap = 24.0f * s;
            const float sideW = 260.0f * s;
            // Narrow (small window): list or page, one at a time; a click on a row opens its page, Back returns.
            const bool narrow = contentW < sideW + gap + kMinPageWidth * s;
            if (narrow != g.narrow) g.narrowPage = false; // start on the list after a layout change
            g.narrow = narrow;
            if (!narrow) {
                drawSidebar(model, actions, sideW, contentH);
                ImGui::SameLine(0.0f, gap);
                drawPage(model, actions, contentH);
            } else if (!g.narrowPage) {
                g.rowClicked = false;
                drawSidebar(model, actions, contentW, contentH);
                if (g.rowClicked) g.narrowPage = true;
            } else {
                const float backH = 30.0f * s;
                ImGui::PushStyleVar(ImGuiStyleVar_FramePadding, ImVec2(10.0f * s, 4.0f * s));
                if (button((std::string(HZ_ICON_CHEVRON_LEFT_U8 " ") + tr("Back")).c_str(), ImVec2(0.0f, backH))) g.narrowPage = false;
                ImGui::PopStyleVar();
                ImGui::Dummy(ImVec2(0.0f, 4.0f * s));
                drawPage(model, actions, std::max(1.0f, contentH - backH - ImGui::GetStyle().ItemSpacing.y - 4.0f * s));
            }
            drawFooter(model, footerH);
        }
        wpos = ImGui::GetWindowPos();
        wsize = ImGui::GetWindowSize();
        ImGui::End();
    }
    ImGui::PopStyleVar(); // alpha

    // Esc (not while a key is being captured): back from a page of the narrow layout, else close
    const bool captureBusy = captureAtStart || g.captureHandle > 0 || g.captureEnded;
    if (!captureBusy && !popupOpen && !ImGui::IsAnyItemActive() && ImGui::IsKeyPressed(ImGuiKey_Escape, false)) {
        if (!model.welcome && g.narrow && g.narrowPage) g.narrowPage = false;
        else *open = false;
    }
    // In the window layout a click on the glass beside it closes. A widget, a popped-out panel, a free plugin window or a
    // plugin's overlay window above it keeps the menu open (they are windows; the glass is not).
    if (!full && !popupOpen && ImGui::IsMouseClicked(ImGuiMouseButton_Left) &&
        !ImGui::IsMouseHoveringRect(wpos, ImVec2(wpos.x + wsize.x, wpos.y + wsize.y), false) && !pointerOverAnyWindow()) {
        *open = false;
    }
}

const MenuMetrics& menuMetrics() { return g_metrics; }

PageRoom::PageRoom(float w, float h) : w0_(g_metrics.pageW), h0_(g_metrics.pageH) {
    g_metrics.pageW = std::max(0.0f, w);
    g_metrics.pageH = std::max(0.0f, h);
}
PageRoom::~PageRoom() {
    g_metrics.pageW = w0_;
    g_metrics.pageH = h0_;
}

float windowTop(float displayH) {
    const float s = scale();
    float top = 56.0f * s; // the top bar (52 px at scale 1) stays clickable
    // and the menu's header row, while the menu is open (drawn this or the last frame)
    if (g_metrics.headerBottom > 0.0f && ImGui::GetFrameCount() - g_metrics.headerFrame <= 1)
        top = std::max(top, g_metrics.headerBottom + 4.0f * s);
    return std::floor(std::min(top, displayH * 0.25f));
}

WinRect fitWindow(float x, float y, float w, float h, float minW, float minH, float displayW, float displayH, int index) {
    const float s = scale();
    const float top = windowTop(displayH);
    const float roomW = std::max(1.0f, displayW), roomH = std::max(1.0f, displayH - top);
    WinRect r;
    r.minW = std::min(minW, roomW);
    r.minH = std::min(minH, roomH);
    r.w = std::floor(std::min(std::max(w, r.minW), roomW));
    r.h = std::floor(std::min(std::max(h, r.minH), roomH));
    const float shift = 24.0f * s * static_cast<float>(index);
    r.x = x >= 0.0f ? x : std::floor((displayW - r.w) * 0.5f + shift);
    r.y = y >= 0.0f ? y : std::floor(top + (roomH - r.h) * 0.35f + shift);
    r.x = std::min(std::max(r.x, 0.0f), std::max(0.0f, displayW - r.w));
    r.y = std::min(std::max(r.y, top), std::max(top, displayH - r.h));
    return r;
}

float menuShare(int menuSizePct, float displayW, float displayH) {
    // small windows (TMUF at 640x480, ESWC at 800x600) get nearly the whole window
    if (displayW < 1000.0f || displayH < 700.0f) return 0.96f;
    return static_cast<float>(std::max(50, std::min(95, menuSizePct))) / 100.0f;
}

float fitScale(float userScale, float displayW, float displayH, int menuSizePct) {
    if (displayW <= 0.0f || displayH <= 0.0f) return userScale;
    const float share = menuShare(menuSizePct, displayW, displayH);
    // the menu at scale 1 wants about kFitWidth x kFitHeight (header, list, a page beside it, footer)
    float fit = std::min(displayW * share / kFitWidth, displayH * share / kFitHeight);
    fit = std::floor(fit * 20.0f) / 20.0f; // steps of 0.05: a window drag does not rebuild the fonts every pixel
    float s = std::min(userScale, fit);
    s = std::max(s, std::min(kMinUiScale, userScale)); // readable minimum; below it the menu scrolls
    return s;
}

// ---- free plugin windows ---------------------------------------------------------------------------

namespace {
struct PluginWin {
    bool open = false;
    bool place = true;       // apply the rect when drawn next
    bool known = false;      // rect loaded from the model once
    float x = -1, y = -1, w = 0, h = 0;
    float saveX = -1, saveY = -1, saveW = 0, saveH = 0;
    ImVec2 screen = ImVec2(0, 0);
};
std::vector<std::pair<std::string, PluginWin>> g_pwins;

PluginWin& pwin(const std::string& id) {
    for (auto& e : g_pwins)
        if (e.first == id) return e.second;
    g_pwins.emplace_back(id, PluginWin());
    return g_pwins.back().second;
}

// The plugin's page without the menu frame: switch, then Settings and one tab per panel.
void drawWindowBody(const PluginView& p, const Actions& actions) {
    const float s = scale();
    if (!p.statusText.empty()) {
        ImGui::PushStyleColor(ImGuiCol_Text, toVec(statusColour(p.status)));
        ImGui::TextUnformatted(p.statusText.c_str());
        ImGui::PopStyleColor();
    }
    if (canToggle(p.status) && actions.setPluginEnabled) {
        bool on = p.enabled;
        if (ImGui::Checkbox("On", &on)) actions.setPluginEnabled(p.id, on);
        if (ImGui::IsItemHovered() && p.restartToSwitch)
            ImGui::SetTooltip("%s", p.restartText.empty() ? "Applies after a restart." : p.restartText.c_str());
    }
    ImGui::Dummy(ImVec2(0.0f, 4.0f * s));
    // ui_metrics reports this window's room, not the menu page's (plugins switch to a compact layout)
    auto page = [&] {
        const ImVec2 a = ImGui::GetContentRegionAvail();
        const PageRoom r(a.x, a.y);
        actions.drawPluginPage(p.id);
    };
    const ck::Look L = look();
    if (p.panels.empty()) {
        if (actions.drawPluginPage) page();
    } else if (ck::beginTabs(L, "##panels")) {
        if (p.hasMenu && ck::tabItem(L, "Settings###settings")) {
            if (actions.drawPluginPage) page();
            ImGui::EndTabItem();
        }
        for (const PanelView& pv : p.panels) {
            const std::string label = pv.label + "###wtab_" + pv.key;
            if (ck::tabItem(L, label.c_str())) {
                ImGui::Spacing();
                if (actions.drawPanelTab) {
                    const ImVec2 a = ImGui::GetContentRegionAvail();
                    const PageRoom r(a.x, a.y);
                    actions.drawPanelTab(p.id, pv.key);
                }
                ImGui::EndTabItem();
            }
        }
        ck::endTabs();
    }
}
} // namespace

void togglePluginWindow(const std::string& pluginId) {
    PluginWin& w = pwin(pluginId);
    w.open = !w.open;
    if (w.open) w.place = true;
}

bool pluginWindowOpen(const std::string& pluginId) {
    for (auto& e : g_pwins)
        if (e.first == pluginId) return e.second.open;
    return false;
}

bool anyPluginWindowOpen() {
    for (auto& e : g_pwins)
        if (e.second.open) return true;
    return false;
}

bool drawPluginWindows(const Model& model, const Actions& actions) {
    const float s = scale();
    const ImVec2 screen = ImGui::GetIO().DisplaySize;
    bool any = false;
    for (auto& e : g_pwins) {
        PluginWin& w = e.second;
        if (!w.open) continue;
        const PluginView* pv = nullptr;
        for (const PluginView& p : model.plugins)
            if (p.id == e.first) pv = &p;
        if (!pv) {
            w.open = false;
            continue;
        }
        if (!w.known) {
            w.known = true;
            if (pv->winX >= 0.0f && pv->winW > 0.0f) {
                w.x = pv->winX;
                w.y = pv->winY;
                w.w = pv->winW;
                w.h = pv->winH;
            }
        }
        if (screen.x != w.screen.x || screen.y != w.screen.y) {
            w.screen = screen;
            w.place = true; // display size changed (Reset): clamp again
        }
        // plugin.json "ui" (logical px) times the UI scale; the saved size wins; clamped below the bar and header
        const WinRect fit = fitWindow(w.x, w.y, w.w > 0.0f ? w.w : pv->prefW * s, w.h > 0.0f ? w.h : pv->prefH * s, pv->minW * s,
                                      pv->minH * s, screen.x, screen.y, static_cast<int>(&e - &g_pwins[0]));
        if (w.place) {
            w.place = false;
            w.x = fit.x;
            w.y = fit.y;
            w.w = fit.w;
            w.h = fit.h;
            ImGui::SetNextWindowPos(ImVec2(fit.x, fit.y), ImGuiCond_Always);
            ImGui::SetNextWindowSize(ImVec2(fit.w, fit.h), ImGuiCond_Always);
        }
        ImVec4 bg = toVec(tokens().bg);
        bg.w = static_cast<float>(std::max(50, std::min(100, model.menuOpacity))) / 100.0f; // General: menu background
        ImGui::PushStyleColor(ImGuiCol_WindowBg, bg);
        ImGui::PushStyleVar(ImGuiStyleVar_WindowRounding, tokens().radius * s);
        ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(18.0f * s, 14.0f * s));
        const std::string title = pv->name + "###hzwin." + e.first;
        bool open = true;
        ImGui::SetNextWindowSizeConstraints(ImVec2(fit.minW, fit.minH), ImVec2(FLT_MAX, FLT_MAX));
        // smaller than its content: scrolls both ways instead of clipping
        const ImGuiWindowFlags wf = ImGuiWindowFlags_NoCollapse | ImGuiWindowFlags_NoSavedSettings | ImGuiWindowFlags_HorizontalScrollbar;
        if (ImGui::Begin(title.c_str(), &open, wf)) {
            ImGui::PushID(e.first.c_str());
            drawWindowBody(*pv, actions);
            ImGui::PopID();
            const ImVec2 pos = ImGui::GetWindowPos(), size = ImGui::GetWindowSize();
            if (!ImGui::IsMouseDown(ImGuiMouseButton_Left) &&
                (std::fabs(pos.x - w.saveX) > 0.5f || std::fabs(pos.y - w.saveY) > 0.5f || std::fabs(size.x - w.saveW) > 0.5f ||
                 std::fabs(size.y - w.saveH) > 0.5f)) {
                w.x = w.saveX = pos.x;
                w.y = w.saveY = pos.y;
                w.w = w.saveW = size.x;
                w.h = w.saveH = size.y;
                if (actions.saveWindow) actions.saveWindow(e.first, pos.x, pos.y, size.x, size.y);
            }
            any = true;
        }
        ImGui::End();
        ImGui::PopStyleVar(2);
        ImGui::PopStyleColor();
        if (!open) w.open = false;
    }
    return any;
}

} // namespace ui
} // namespace horizon
