// The slim Horizon bar at the top edge of the game window.
#include "horizon_ui/ui.h"
#include "horizon_ui/ui_common.h"

#include "imgui.h"
#include "imgui_internal.h" // BringWindowToDisplayFront
#include "horizon_imgui.h" // HZ_ICON_*

#include <cmath>
#include <cstring>

namespace horizon {
namespace ui {

using namespace detail;

namespace {

struct BarState {
    float slide = 0.0f;       // 0 hidden .. 1 shown
    double hideAt = 0.0;      // keeps the bar open until this time
    bool hovered = false;     // pointer was over the bar last frame
};
BarState g;

const float kSlideSeconds = 0.15f;
const double kLingerSeconds = 0.6;

// Pill button, true when clicked.
bool pillButton(ImDrawList* dl, const char* id, ImVec2 p, float h, ImFont* font, const std::string& label,
                bool primary) {
    const float s = scale();
    const Tokens& t = tokens();
    const std::string lab = ck::caps(look(), label.c_str()); // capitals in Stadium
    const float w = textSize(font, lab).x + 28.0f * s + h * t.skew;
    ImGui::SetCursorScreenPos(p);
    const bool clicked = ImGui::InvisibleButton(id, ImVec2(w, h));
    const bool hov = ImGui::IsItemHovered();
    if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    ImU32 fill = t.theme == kThemeClassic ? W(hov ? 0.14f : 0.07f) : U(hov ? t.buttonHover : t.button); // Classic: as in 0.3
    ImU32 text = U(t.text);
    if (primary) {
        fill = U(hov ? mixRgba(t.accentDeep, t.accent2, 0.35f) : t.accentDeep);
        text = U(t.accentInk);
    }
    // a pill in Exchange, a slanted box in Stadium
    ck::slantBox(dl, p, ImVec2(p.x + w, p.y + h), t.skew, std::min(h * 0.5f, t.radiusPill * s), fill);
    drawTextCentred(dl, font, ImVec2(p.x + w * 0.5f, p.y + h * 0.5f), text, lab);
    return clicked;
}

float buttonWidth(ImFont* font, const std::string& label) {
    return textSize(font, ck::caps(look(), label.c_str())).x + 28.0f * scale() + 32.0f * scale() * tokens().skew;
}

} // namespace

bool barHovered() {
    return g.hovered && g.slide > 0.0f;
}

bool drawBar(const Model& model, const Actions& actions, bool mouseAtTop, bool menuOpen, bool* openMenu) {
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImGuiIO& io = ImGui::GetIO();
    const double now = ImGui::GetTime();

    if (menuOpen) { // the big menu has its own header
        g.slide = 0.0f;
        g.hovered = false;
        g.hideAt = 0.0;
        return false;
    }

    if (mouseAtTop || g.hovered) g.hideAt = now + kLingerSeconds;
    const bool wantShown = now < g.hideAt;
    const float step = io.DeltaTime / kSlideSeconds;
    g.slide = wantShown ? std::min(1.0f, g.slide + step) : std::max(0.0f, g.slide - step);
    if (g.slide <= 0.0f) {
        g.hovered = false;
        return false;
    }
    const float eased = 1.0f - (1.0f - g.slide) * (1.0f - g.slide) * (1.0f - g.slide);

    // geometry
    const float h = 52.0f * s;
    const float pad = 14.0f * s;
    const float gap = 8.0f * s;
    const float iconD = 32.0f * s;
    const float btnH = 32.0f * s;
    ImFont* bf = F(t.upperLabels ? f.label : f.bodyBold);
    const bool hasOnline = model.online;
    std::string menuLabel = std::string(HZ_ICON_MENU_U8 "  ") + tr("Menu");
    std::string logLabel = std::string(HZ_ICON_SCROLL_TEXT_U8 "  ") + tr("Log");
    std::string layoutLabel = std::string(HZ_ICON_LAYOUT_GRID_U8 "  ") + tr("Layout");
    const bool launcher = !brandMark(); // a host with its own mark has its own launcher
    const char* launcherLabel = "TM Horizon  " HZ_ICON_EXTERNAL_LINK_U8;
    const float chipH = 26.0f * s;
    float fixedW = pad + 28.0f * s + 12.0f * s;                       // logo
    float tail = 0.0f;
    size_t maxIcons = 0;
    bool compact = false;
    // Small window (640x480): when the module icons do not all fit, the buttons shrink to their icons
    // (names in the tooltips), so Menu, Layout and Log always stay on screen.
    for (int pass = 0; pass < 2; ++pass) {
        if (pass == 1) {
            if (maxIcons == model.plugins.size()) break;
            compact = true;
            menuLabel = HZ_ICON_MENU_U8;
            logLabel = HZ_ICON_SCROLL_TEXT_U8;
            layoutLabel = HZ_ICON_LAYOUT_GRID_U8;
            launcherLabel = HZ_ICON_EXTERNAL_LINK_U8;
        }
        tail = 12.0f * s + 1.0f * s + 12.0f * s; // separator
        tail += buttonWidth(bf, menuLabel) + gap + buttonWidth(bf, layoutLabel) + gap + buttonWidth(bf, logLabel) + (launcher ? gap + buttonWidth(bf, launcherLabel) : 0.0f);
        if (hasOnline) tail += gap + (compact ? chipH : chipWidth(f.small, "Game: online", true));
        tail += pad;
        maxIcons = model.plugins.size();
        const float room = io.DisplaySize.x - 32.0f * s - fixedW - tail;
        while (maxIcons > 0 && static_cast<float>(maxIcons) * (iconD + gap) - gap > room) --maxIcons;
    }
    const float iconsW = maxIcons > 0 ? static_cast<float>(maxIcons) * (iconD + gap) - gap : 0.0f;
    const float w = fixedW + iconsW + tail;

    const ImVec2 pos(std::floor((io.DisplaySize.x - w) * 0.5f), std::floor(-h * (1.0f - eased)));
    ImGui::SetNextWindowPos(pos);
    ImGui::SetNextWindowSize(ImVec2(w, h));
    ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(0.0f, 0.0f));
    ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, 0.0f);
    const ImGuiWindowFlags flags = ImGuiWindowFlags_NoTitleBar | ImGuiWindowFlags_NoResize | ImGuiWindowFlags_NoMove |
                                   ImGuiWindowFlags_NoSavedSettings | ImGuiWindowFlags_NoFocusOnAppearing |
                                   ImGuiWindowFlags_NoNav | ImGuiWindowFlags_NoScrollbar |
                                   ImGuiWindowFlags_NoScrollWithMouse | ImGuiWindowFlags_NoCollapse |
                                   ImGuiWindowFlags_NoBackground;
    ImGui::Begin("##horizon_bar", nullptr, flags);
    ImGui::PopStyleVar(2);
    // above popped-out modules and free windows: Menu, Layout and Log are never covered
    ImGui::BringWindowToDisplayFront(ImGui::GetCurrentWindow());

    ImDrawList* dl = ImGui::GetWindowDrawList();
    const float r = t.radius * s;
    const ImVec2 br(pos.x + w, pos.y + h);
    dl->AddRectFilled(pos, br, U(t.bar), r, ImDrawFlags_RoundCornersBottom);
    dl->AddRect(pos, br, W(0.07f), r, ImDrawFlags_RoundCornersBottom, 1.0f);
    const float line = std::floor((exchangeShapes(t.theme) ? 3.0f : 2.0f) * s + 0.5f);
    dl->AddRectFilled(ImVec2(pos.x + r, br.y - line), ImVec2(br.x - r, br.y), U(t.accent));

    const float midY = pos.y + h * 0.5f;
    float x = pos.x + pad;
    // logo mark
    {
        const float d = 28.0f * s;
        if (brandMark()) {
            brandMark()(dl, ImVec2(x, midY - d * 0.5f), d);
        } else if (const unsigned long long mark = logoMark()) {
            dl->AddImageRounded(static_cast<ImTextureID>(mark), ImVec2(x, midY - d * 0.5f), ImVec2(x + d, midY + d * 0.5f), ImVec2(0, 0),
                                ImVec2(1, 1), IM_COL32_WHITE, 7.0f * s);
        } else {
            dl->AddRectFilled(ImVec2(x, midY - d * 0.5f), ImVec2(x + d, midY + d * 0.5f), U(t.accent), 8.0f * s);
            drawTextCentred(dl, f.bodyBold, ImVec2(x + d * 0.5f, midY - 0.5f), U(t.accentInk), "H");
        }
        x += d + 12.0f * s;
    }
    // plugin icons
    for (size_t i = 0; i < maxIcons; ++i) {
        const PluginView& p = model.plugins[i];
        ImGui::PushID(p.id.c_str());
        const ImVec2 tl(x, midY - iconD * 0.5f);
        ImGui::SetCursorScreenPos(tl);
        const bool clicked = ImGui::InvisibleButton("##icon", ImVec2(iconD, iconD));
        const bool hov = ImGui::IsItemHovered();
        const ImVec2 c(tl.x + iconD * 0.5f, tl.y + iconD * 0.5f);
        if (hov) {
            dl->AddCircle(c, iconD * 0.5f + 3.0f * s, U(t.accent, 0.9f), 32, 1.5f * s);
            ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
        }
        drawIcon(dl, c, iconD * 0.5f, p.id, p.name, f.bodyBold);
        if (p.status == PluginStatus::Off || p.status == PluginStatus::WrongGame || p.status == PluginStatus::Failed) {
            dl->AddCircleFilled(c, iconD * 0.5f, U(t.bg2, 0.45f), 32); // dimmed when not running
        }
        Rgba dot = t.muted;
        switch (p.status) {
        case PluginStatus::On: dot = t.ok; break;
        case PluginStatus::Failed: dot = t.bad; break;
        case PluginStatus::Blocked:
        case PluginStatus::NeedsRestart: dot = t.warn; break;
        default: break;
        }
        const ImVec2 dc(tl.x + iconD - 4.0f * s, tl.y + iconD - 4.0f * s);
        dl->AddCircleFilled(dc, 6.0f * s, U(t.bg2), 16);
        dl->AddCircleFilled(dc, 4.5f * s, U(dot), 16);

        if (clicked) togglePluginWindow(p.id); // free window with the plugin's page; on/off is a switch inside it
        if (hov && ImGui::IsMouseClicked(ImGuiMouseButton_Right)) {
            showPluginPage(p.id);
            if (openMenu) *openMenu = true;
        }
        if (hov) {
            std::string tip = p.name + ": " + statusLabel(p.status, false);
            if (!p.statusText.empty() && p.status != PluginStatus::NeedsRestart) tip += "\n" + p.statusText;
            tip += "\nLinksklick: Fenster \xC2\xB7 Rechtsklick: Einstellungen";
            ImGui::SetTooltip("%s", tip.c_str());
        }
        ImGui::PopID();
        x += iconD + gap;
    }
    if (maxIcons > 0) x -= gap;
    // separator
    x += 12.0f * s;
    dl->AddLine(ImVec2(x, midY - 12.0f * s), ImVec2(x, midY + 12.0f * s), W(0.12f), 1.0f);
    x += 1.0f * s + 12.0f * s;

    const float by = midY - btnH * 0.5f;
    if (pillButton(dl, "##menu", ImVec2(x, by), btnH, bf, menuLabel, true) && openMenu) *openMenu = true;
    if (compact && ImGui::IsItemHovered()) ImGui::SetTooltip("Menu");
    x += buttonWidth(bf, menuLabel) + gap;
    if (pillButton(dl, "##layout", ImVec2(x, by), btnH, bf, layoutLabel, false) && model.layoutAllowed && actions.toggleLayout) actions.toggleLayout();
    if (ImGui::IsItemHovered()) {
        std::string tip = "Edit layout";
        if (!model.layoutKey.empty()) tip += " (" + model.layoutKey + ")";
        if (!model.layoutAllowed) tip += "\n" + model.layoutWhy;
        ImGui::SetTooltip("%s", tip.c_str());
    }
    x += buttonWidth(bf, layoutLabel) + gap;
    if (pillButton(dl, "##log", ImVec2(x, by), btnH, bf, logLabel, false)) {
        showPage("log");
        if (openMenu) *openMenu = true;
    }
    if (compact && ImGui::IsItemHovered()) ImGui::SetTooltip("Log");
    x += buttonWidth(bf, logLabel) + gap;
    if (launcher) {
        if (pillButton(dl, "##launcher", ImVec2(x, by), btnH, bf, launcherLabel, false) && actions.openLauncher) {
            actions.openLauncher();
        }
        if (compact && ImGui::IsItemHovered()) ImGui::SetTooltip("TM Horizon");
        x += buttonWidth(bf, launcherLabel) + gap;
    }
    if (hasOnline) {
        if (compact) { // a green dot, the text in the tooltip
            const ImVec2 c(x + chipH * 0.5f, midY);
            dl->AddCircleFilled(c, chipH * 0.5f, W(0.06f), 24);
            dl->AddCircleFilled(c, 4.0f * s, U(t.ok), 16);
            if (ImGui::IsWindowHovered() && ImGui::IsMouseHoveringRect(ImVec2(x, midY - chipH * 0.5f), ImVec2(x + chipH, midY + chipH * 0.5f)))
                ImGui::SetTooltip("Game: online");
        } else {
            drawChip(dl, ImVec2(x, midY - chipH * 0.5f), chipH, f.small, "Game: online", t.ok, true);
        }
    }

    ImGui::End();

    g.hovered = ImGui::IsMouseHoveringRect(pos, br, false);
    return true;
}

} // namespace ui
} // namespace horizon
