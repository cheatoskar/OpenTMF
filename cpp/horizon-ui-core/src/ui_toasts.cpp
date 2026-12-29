// Toasts in the TM Horizon look: a stack of cards in the top-right corner, below where the bar
// appears, or upwards from the bottom-right one. Drawn on the foreground draw list, no window, no input (click-through for the game).
#include "horizon_ui/ui_common.h"

#include "horizon_imgui.h"

namespace horizon {
namespace ui {

using namespace detail;

namespace {

const Rgba& kindColour(unsigned kind) {
    const Tokens& t = tokens();
    switch (kind) {
    case 1: return t.ok;
    case 2: return t.warn;
    case 3: return t.bad;
    default: return t.accent;
    }
}

unsigned kindIcon(unsigned kind) {
    switch (kind) {
    case 1: return HZ_ICON_CHECK;
    case 2: return HZ_ICON_TRIANGLE_ALERT;
    case 3: return HZ_ICON_CIRCLE_ALERT;
    default: return HZ_ICON_INFO;
    }
}

std::string utf8Of(unsigned cp) {
    std::string s;
    if (cp < 0x80) {
        s += static_cast<char>(cp);
    } else if (cp < 0x800) {
        s += static_cast<char>(0xC0 | (cp >> 6));
        s += static_cast<char>(0x80 | (cp & 0x3F));
    } else if (cp < 0x10000) {
        s += static_cast<char>(0xE0 | (cp >> 12));
        s += static_cast<char>(0x80 | ((cp >> 6) & 0x3F));
        s += static_cast<char>(0x80 | (cp & 0x3F));
    } else {
        s += static_cast<char>(0xF0 | (cp >> 18));
        s += static_cast<char>(0x80 | ((cp >> 12) & 0x3F));
        s += static_cast<char>(0x80 | ((cp >> 6) & 0x3F));
        s += static_cast<char>(0x80 | (cp & 0x3F));
    }
    return s;
}

} // namespace

void drawToasts(const std::vector<ToastView>& toasts, bool atBottom) {
    if (toasts.empty()) return;
    const float s = scale();
    const Fonts& f = fonts();
    const Tokens& t = tokens();
    ImDrawList* dl = ImGui::GetForegroundDrawList();
    const ImVec2 display = ImGui::GetIO().DisplaySize;
    const float width = 340.0f * s, pad = 14.0f * s, gap = 10.0f * s;
    float y = atBottom ? display.y - 18.0f * s : 64.0f * s; // the top: below the bar
    const bool exchange = exchangeShapes(t.theme);
    const bool classic = t.theme == kThemeClassic; // the toast of 0.3: a dark rounded card, the title as written
    for (const ToastView& v : toasts) {
        const float a = v.alpha;
        if (a <= 0.0f) continue;
        // the in-race widget look: Stadium the italic 800 title font in capitals, Exchange bold capitals ~15 px with a
        // 2 px accent line under them; both on the widget box (dark, translucent; square / 4 px corners)
        ImFont* titleFont = F(exchange || classic ? f.bodyBold : f.title);
        const float titleSz = classic ? titleFont->FontSize : std::floor((exchange ? 15.0f : 20.0f) * s + 0.5f);
        ImFont* textFont = F(f.small);
        const float textW = width - pad * 2.0f - 26.0f * s;
        std::string upTitle = v.title;
        for (char& c : upTitle)
            if (c >= 'a' && c <= 'z' && !classic) c = static_cast<char>(c - 32);
        std::string title = upTitle;
        if (titleFont->CalcTextSizeA(titleSz, FLT_MAX, 0.0f, title.c_str()).x > textW) {
            // cut to the width at the title's size (not inside a UTF-8 sequence)
            std::string cut = upTitle;
            while (cut.size() > 1 && titleFont->CalcTextSizeA(titleSz, FLT_MAX, 0.0f, (cut + "...").c_str()).x > textW) {
                cut.pop_back();
                while (!cut.empty() && (static_cast<unsigned char>(cut.back()) & 0xC0u) == 0x80u) cut.pop_back();
            }
            title = cut + "...";
        }
        const std::string text = v.text.empty() ? std::string() : ellipsize(textFont, v.text, textW);
        const std::string owner = v.owner.empty() ? std::string() : ellipsize(textFont, v.owner, textW);
        const float titleH = classic ? titleSz : std::ceil(titleSz * 1.1f);
        const float lineH = exchange ? std::max(1.0f, std::floor(2.0f * s + 0.5f)) : 0.0f;
        float h = pad * 2.0f + titleH + (exchange ? 3.0f * s + lineH + 3.0f * s : 0.0f);
        if (!text.empty()) h += 3.0f * s + textFont->FontSize;
        if (!owner.empty()) h += 3.0f * s + textFont->FontSize;
        const float slide = (1.0f - a) * 24.0f * s;
        const ImVec2 p0(display.x - width - 18.0f * s + slide, atBottom ? y - h : y);
        const ImVec2 p1(p0.x + width, p0.y + h);
        const float r = (classic ? t.radius : t.radiusWidget) * s;
        // the same for every kind (no coloured edge, no badge); a little more opaque than a widget, it is read at once
        if (classic) {
            dl->AddRectFilled(p0, p1, U(t.bg2, 0.96f * a), r);
            dl->AddRect(p0, p1, IM_COL32(255, 255, 255, static_cast<int>(22 * a)), r, 0, 1.0f * s);
        } else {
            dl->AddRectFilled(p0, p1, U(t.widgetBg, std::max(t.widgetBg.a, 0.86f) * a), r);
        }
        // a small icon in the text colour; only an error tints it
        const unsigned icon = v.icon ? v.icon : kindIcon(v.kind);
        const ImVec2 ic(p0.x + pad + 8.0f * s, p0.y + pad + titleH * 0.5f);
        drawTextCentred(dl, F(f.small), ic, U(v.kind == 3 ? kindColour(3) : t.muted, a), utf8Of(icon));
        float x = p0.x + pad + 26.0f * s, ty = p0.y + pad;
        dl->AddText(titleFont, titleSz, ImVec2(x, ty + (titleH - titleSz) * 0.5f), U(t.text, a), title.c_str());
        ty += titleH;
        if (exchange) {
            ty += 3.0f * s;
            dl->AddRectFilled(ImVec2(x, ty), ImVec2(p1.x - pad, ty + lineH), U(t.accent, a));
            ty += lineH + 3.0f * s;
        }
        ty += 3.0f * s;
        if (!text.empty()) {
            drawText(dl, textFont, ImVec2(x, ty), U(t.text2, a), text);
            ty += textFont->FontSize + 3.0f * s;
        }
        if (!owner.empty()) drawText(dl, textFont, ImVec2(x, ty), U(t.muted, a), owner);
        y += (atBottom ? -(h + gap) : h + gap) * (0.4f + 0.6f * a);
    }
}

} // namespace ui
} // namespace horizon
