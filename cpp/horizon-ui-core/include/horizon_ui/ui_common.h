// Drawing helpers shared by ui_menu.cpp and ui_bar.cpp (header only, no state).
#pragma once

#include "ui.h"
#include "imgui.h"
// the themed shapes the plugins draw too (buttons, segments, tabs, switches), from the HorizonStyle of the theme
#include "ckui.h"

#include <algorithm>
#include <cfloat>
#include <cstdint>
#include <string>
#include <vector>

namespace horizon {
namespace ui {
namespace detail {

// panels.cpp hands over each widget's window: while the fullscreen menu is open it lies under it (ui_menu.cpp).
void widgetUnderMenu(ImGuiWindow* widget);

// The theme as ckui's look (uiStyle(): the tokens, scaled, with the fonts).
inline ck::Look look() { return ck::look(uiStyle()); }
// Exchange and Classic: the menu is a card with the sidebar, rounded shapes (Stadium: round tabs, bars, square).
inline bool cardTheme() { return cardLayout(tokens().theme); }

inline Rgba hex(unsigned v, float a = 1.0f) {
    return Rgba{static_cast<float>((v >> 16) & 255u) / 255.0f, static_cast<float>((v >> 8) & 255u) / 255.0f,
                static_cast<float>(v & 255u) / 255.0f, a};
}
inline ImVec4 toVec(const Rgba& c, float alpha = -1.0f) {
    return ImVec4(c.r, c.g, c.b, alpha >= 0.0f ? alpha : c.a);
}
// Draw-list colour; follows the style alpha so fade-ins reach hand-drawn shapes too.
inline ImU32 U(const Rgba& c, float alpha = -1.0f) {
    ImVec4 v = toVec(c, alpha);
    v.w *= ImGui::GetStyle().Alpha;
    return ImGui::ColorConvertFloat4ToU32(v);
}
inline ImU32 W(float alpha) { return U(Rgba{1.0f, 1.0f, 1.0f, 1.0f}, alpha); }
inline Rgba lighten(const Rgba& c, float amount) {
    return Rgba{std::min(1.0f, c.r + amount), std::min(1.0f, c.g + amount), std::min(1.0f, c.b + amount), c.a};
}
inline ImFont* F(ImFont* f) { return f ? f : ImGui::GetFont(); }
inline ImVec2 textSize(ImFont* f, const std::string& t) {
    f = F(f);
    return f->CalcTextSizeA(f->FontSize, FLT_MAX, 0.0f, t.c_str());
}
inline void drawText(ImDrawList* dl, ImFont* f, ImVec2 p, ImU32 col, const std::string& t) {
    f = F(f);
    dl->AddText(f, f->FontSize, p, col, t.c_str());
}
inline void drawTextCentred(ImDrawList* dl, ImFont* f, ImVec2 centre, ImU32 col, const std::string& t) {
    const ImVec2 sz = textSize(f, t);
    drawText(dl, f, ImVec2(centre.x - sz.x * 0.5f, centre.y - sz.y * 0.5f), col, t);
}

// Cuts the text to maxW with "..." at the end.
inline std::string ellipsize(ImFont* f, const std::string& text, float maxW) {
    if (textSize(f, text).x <= maxW) return text;
    std::string cut = text;
    while (!cut.empty()) {
        cut.pop_back();
        // do not stop inside a UTF-8 sequence
        while (!cut.empty() && (static_cast<unsigned char>(cut.back()) & 0xC0u) == 0x80u) cut.pop_back();
        if (textSize(f, cut + "...").x <= maxW) return cut + "...";
    }
    return "...";
}

// Greedy word wrap into at most maxLines lines; the last line gets "..." when text was cut.
inline std::vector<std::string> wrapLines(ImFont* f, const std::string& text, float maxW, int maxLines) {
    std::vector<std::string> lines;
    size_t i = 0;
    std::string cur;
    while (i < text.size() && static_cast<int>(lines.size()) < maxLines) {
        size_t j = text.find(' ', i);
        if (j == std::string::npos) j = text.size();
        const std::string word = text.substr(i, j - i);
        i = j + 1;
        if (word.empty()) continue;
        const std::string trial = cur.empty() ? word : cur + " " + word;
        if (cur.empty() || textSize(f, trial).x <= maxW) {
            cur = trial;
            continue;
        }
        lines.push_back(cur);
        cur = word;
        if (static_cast<int>(lines.size()) == maxLines) break;
    }
    if (static_cast<int>(lines.size()) < maxLines) {
        if (!cur.empty()) lines.push_back(cur);
        if (!lines.empty()) lines.back() = ellipsize(f, lines.back(), maxW);
        return lines;
    }
    // cut: the remaining text did not fit
    if (!lines.empty()) {
        std::string last = lines.back();
        // append the rest so ellipsize cuts at the width
        last += " " + cur + (i < text.size() ? " " + text.substr(i) : std::string());
        lines.back() = ellipsize(f, last, maxW);
    }
    return lines;
}

struct AccentColour {
    Rgba main;
    Rgba ink;
};
// One colour of the launcher's accent family, picked from the id.
inline AccentColour accentFor(const std::string& id) {
    static const AccentColour family[6] = {
        {hex(0xff8a45), hex(0x1a0b02)}, {hex(0x4d8dff), hex(0x04122b)}, {hex(0x2ec27e), hex(0x03200f)},
        {hex(0x9d6bff), hex(0x14062e)}, {hex(0xff5468), hex(0x2a0408)}, {hex(0x22c1b0), hex(0x021f1c)}};
    std::uint32_t h = 2166136261u;
    for (unsigned char c : id) {
        h ^= c;
        h *= 16777619u;
    }
    return family[h % 6u];
}

inline std::string initials(const std::string& name) {
    std::string out;
    std::vector<std::string> words;
    std::string w;
    for (unsigned char c : name) {
        if ((c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z')) {
            w.push_back(static_cast<char>(c));
        } else if (!w.empty()) {
            words.push_back(w);
            w.clear();
        }
    }
    if (!w.empty()) words.push_back(w);
    if (words.empty()) return "?";
    if (words.size() == 1) {
        out = words[0].substr(0, 2);
    } else {
        out.push_back(words[0][0]);
        out.push_back(words[1][0]);
    }
    for (char& c : out) {
        if (c >= 'a' && c <= 'z') c = static_cast<char>(c - 'a' + 'A');
    }
    return out;
}

// A picture icon (rounded square) if the host has one for key; true when drawn.
inline bool drawPictureIcon(ImDrawList* dl, ImVec2 centre, float radius, const std::string& key) {
    const unsigned long long tex = iconFor(key);
    if (!tex) return false;
    const ImVec2 a(centre.x - radius, centre.y - radius), b(centre.x + radius, centre.y + radius);
    dl->AddImageRounded(static_cast<ImTextureID>(tex), a, b, ImVec2(0, 0), ImVec2(1, 1), IM_COL32_WHITE, radius * 0.45f);
    return true;
}

inline void drawIcon(ImDrawList* dl, ImVec2 centre, float radius, const std::string& id, const std::string& name,
                     ImFont* font) {
    if (drawPictureIcon(dl, centre, radius, id)) return;
    const AccentColour a = accentFor(id);
    dl->AddCircleFilled(centre, radius, U(a.main), 40);
    dl->AddCircle(centre, radius, W(0.18f), 40, 1.0f);
    drawTextCentred(dl, font, ImVec2(centre.x, centre.y - 0.5f), U(a.ink), initials(name));
}

inline const char* statusLabel(PluginStatus s, bool shortForm) {
    switch (s) {
    case PluginStatus::On: return tr("On");
    case PluginStatus::Off: return tr("Off");
    case PluginStatus::Failed: return tr("Failed");
    case PluginStatus::Blocked: return "Blocked";
    case PluginStatus::NeedsRestart: return tr(shortForm ? "Restart" : "Restart needed");
    case PluginStatus::WrongGame: return "Wrong game";
    }
    return "";
}
inline Rgba statusColour(PluginStatus s) {
    const Tokens& t = tokens();
    switch (s) {
    case PluginStatus::On: return t.ok;
    case PluginStatus::Off: return t.muted;
    case PluginStatus::Failed: return t.bad;
    case PluginStatus::Blocked: return t.warn;
    case PluginStatus::NeedsRestart: return t.warn;
    case PluginStatus::WrongGame: return t.muted;
    }
    return t.muted;
}
inline bool canToggle(PluginStatus s) {
    return s != PluginStatus::Failed && s != PluginStatus::WrongGame;
}

// Pill with a tinted background. Returns its width.
inline float chipWidth(ImFont* f, const std::string& text, bool dot) {
    const float s = scale();
    return textSize(f, text).x + 20.0f * s + (dot ? 12.0f * s : 0.0f);
}
inline float drawChip(ImDrawList* dl, ImVec2 p, float h, ImFont* f, const std::string& text, const Rgba& colour,
                      bool dot) {
    f = F(f);
    return ck::drawChip(look(), dl, p, h, f, f->FontSize, text.c_str(), HorizonColor{colour.r, colour.g, colour.b, colour.a}, dot);
}

// The theme's switch (square in Stadium, a pill in Exchange). t: animation 0..1 (position).
inline void drawSwitch(ImDrawList* dl, ImVec2 p, ImVec2 size, float t, bool usable, bool hovered) {
    ck::drawToggle(look(), dl, p, size, t, usable, hovered);
}

// A button in the theme (ckui): slanted in Stadium, rounded in Exchange. Same id and size rules as ImGui::Button.
inline bool button(const char* label, ImVec2 size = ImVec2(0.0f, 0.0f), bool primary = false) {
    return ck::button(look(), label, size, primary);
}
inline float buttonW(const char* label) { return ck::buttonSize(look(), label).x; }

// A section heading in the theme at the cursor, w wide; advances the cursor.
inline void sectionHeading(const char* text, float w, float size) {
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const float h = ck::drawSectionHeader(look(), ImGui::GetWindowDrawList(), p, w, text, size);
    ImGui::Dummy(ImVec2(w, h));
}

} // namespace detail
} // namespace ui
} // namespace horizon
