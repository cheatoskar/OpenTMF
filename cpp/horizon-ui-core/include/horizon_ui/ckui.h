// Client mods and the host menu: the theme's look (host->style(), ABI 1.8 themes), its shapes (buttons, segments, tabs,
// switches, headings), time formatting and settings rows. Header only. Include imgui.h first.
#pragma once

#include <algorithm>
#include <cmath>
#include <cstdarg>
#include <cstddef>
#include <cstdio>
#include <initializer_list>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

#include "horizon_plugin.h"
#ifdef IMGUI_VERSION
#include "imgui_internal.h" // ItemSize/ItemAdd/ButtonBehavior (themed buttons), ImGuiTabBar (themed tabs)
#endif

namespace ck {

// ---------------------------------------------------------------- times
// "0:24.54" (minutes:seconds.hundredths), "1:02:03.45" past an hour; "-:--.--" unknown.
inline std::string fmtTime(int ms) {
    if (ms < 0) return "-:--.--";
    const int cs = (ms / 10) % 100, s = (ms / 1000) % 60, m = (ms / 60000) % 60, h = ms / 3600000;
    char b[32];
    if (h > 0) snprintf(b, sizeof(b), "%d:%02d:%02d.%02d", h, m, s, cs);
    else snprintf(b, sizeof(b), "%d:%02d.%02d", m, s, cs);
    return b;
}
// "+0.12", "-1.05", "+1:02.30"; "" unknown (INT_MIN).
inline std::string fmtDelta(int ms) {
    if (ms == -2147483647 - 1) return "";
    const char sign = ms < 0 ? '-' : '+';
    const int a = ms < 0 ? -ms : ms;
    char b[32];
    if (a >= 60000) snprintf(b, sizeof(b), "%c%d:%02d.%02d", sign, a / 60000, (a / 1000) % 60, (a / 10) % 100);
    else snprintf(b, sizeof(b), "%c%d.%02d", sign, a / 1000, (a / 10) % 100);
    return b;
}
constexpr int kNoDelta = -2147483647 - 1;

// ---------------------------------------------------------------- the look (themes, ABI 1.8)
// The host's theme with every field filled, so plugin code never checks sizes itself:
//   - host 1.8 and later: its style as it is (Stadium, Exchange or Classic, switched live: read it every frame);
//   - an older host: its 1.7 fields and what follows from them (upright, rounded like its menu; legacy = true);
//   - Classic (1.9) is that older look again: legacy = true too, with the host's tokens;
//   - no style at all (tests, a host without style()): the Stadium values.
struct Look {
    uint32_t theme = HORIZON_THEME_STADIUM;
    bool legacy = false;   // an older host without themes, or the Classic theme (the same look)
    bool upper = true;     // labels, tabs and buttons in capitals
    float scale = 1.0f;
    float skew = 0.0f;     // x shift per px of height (Stadium tan 14 deg), 0 upright
    float radiusSm = 0, radius = 0, radiusLg = 0, radiusPill = 0, radiusWidget = 0; // scaled px
    HorizonColor accent{}, accent2{}, accent3{}, accentDeep{}, accentInk{}, accentGround{};
    HorizonColor ok{}, warn{}, bad{};
    HorizonColor bg{}, bg2{}, surface{}, surface2{}, surface3{};
    HorizonColor field{}, fieldBorder{}, line{}, row{}, rowSelected{}, button{}, buttonHover{}, headerBand{};
    HorizonColor text{}, text2{}, muted{};
    HorizonColor widgetBg{}, widgetGhost{}, widgetYou{}, ahead{}, behind{};
    void* fontBody = nullptr;
    void* fontTitle = nullptr;
    void* fontMono = nullptr;
    void* fontLabel = nullptr; // falls back to fontBody
    void* fontBold = nullptr;  // falls back to fontBody
    void* fontSmall = nullptr; // falls back to fontBody
    void* fontDisplay = nullptr; // big titles (ABI 1.9); falls back to fontTitle
    HorizonColor menuTint{};     // over the blurred game behind a menu (ABI 1.9)
};
inline HorizonColor hcol(float r, float g, float b, float a) { return HorizonColor{r, g, b, a}; }
inline bool exchange_(uint32_t theme) { return theme == HORIZON_THEME_EXCHANGE; }
inline HorizonColor hcolA(const HorizonColor& c, float a) { return HorizonColor{c.r, c.g, c.b, a}; }
inline HorizonColor hcolMix(const HorizonColor& a, const HorizonColor& b, float t) {
    return HorizonColor{a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, a.a + (b.a - a.a) * t};
}
inline Look look(const HorizonStyle* s) {
    Look L;
    if (!s) {
        // Stadium at scale 1 (the default theme of the host)
        auto h = [](uint32_t v, float a) { return hcol(((v >> 16) & 255u) / 255.0f, ((v >> 8) & 255u) / 255.0f, (v & 255u) / 255.0f, a); };
        L.skew = 0.2493f;
        L.accent = h(0x40e894, 1); L.accent2 = h(0x74f0b2, 1); L.accent3 = h(0xa6f6ce, 1); L.accentDeep = L.accent;
        L.accentInk = h(0x06120d, 1); L.accentGround = hcolA(L.accent, 0.16f);
        L.ok = h(0x3ddc84, 1); L.warn = h(0xf2c14e, 1); L.bad = h(0xff5d5d, 1);
        L.bg = h(0x081013, 0.97f); L.bg2 = h(0x151d20, 1); L.surface = h(0x151d20, 1); L.surface2 = h(0x1b2427, 1); L.surface3 = h(0x222c2f, 1);
        L.field = hcol(1, 1, 1, 0.07f); L.fieldBorder = hcol(1, 1, 1, 0); L.line = hcol(1, 1, 1, 0.08f);
        L.row = hcol(1, 1, 1, 0.055f); L.rowSelected = hcol(1, 1, 1, 0.14f); L.button = hcol(1, 1, 1, 0.10f); L.buttonHover = hcol(1, 1, 1, 0.16f);
        L.headerBand = h(0x0d2148, 1);
        L.text = h(0xeef6f2, 1); L.text2 = h(0xcfdcd6, 1); L.muted = h(0xa9bdb5, 1);
        L.widgetBg = hcol(21 / 255.0f, 29 / 255.0f, 32 / 255.0f, 0.45f); // as the host's Stadium (see-through, 2026-11-27) L.widgetGhost = hcol(57 / 255.0f, 135 / 255.0f, 229 / 255.0f, 0.35f);
        L.widgetYou = hcol(230 / 255.0f, 110 / 255.0f, 40 / 255.0f, 0.45f); L.ahead = h(0x7ab8ff, 1); L.behind = h(0xff7a6b, 1);
        L.menuTint = hcol(6 / 255.0f, 12 / 255.0f, 16 / 255.0f, 0.62f);
        return L;
    }
    L.scale = s->scale > 0.0f ? s->scale : 1.0f;
    L.accent = s->accent; L.accent2 = s->accent2; L.accent3 = s->accent3; L.accentInk = s->accent_ink;
    L.ok = s->ok; L.warn = s->warn; L.bad = s->bad;
    L.bg = s->bg; L.bg2 = s->bg2; L.surface = s->surface; L.text = s->text; L.text2 = s->text2; L.muted = s->muted;
    L.radiusSm = s->radius_sm; L.radius = s->radius; L.radiusLg = s->radius_lg;
    L.fontBody = s->font_body; L.fontTitle = s->font_title; L.fontMono = s->font_mono;
    if (HORIZON_STYLE_HAS(s, font_small)) {
        L.theme = s->theme;
        L.upper = (s->style_flags & HORIZON_STYLE_UPPER_LABELS) != 0;
        L.skew = s->skew;
        L.radiusPill = s->radius_pill; L.radiusWidget = s->radius_widget;
        L.accentDeep = s->accent_deep; L.accentGround = s->accent_ground;
        L.surface2 = s->surface2; L.surface3 = s->surface3; L.field = s->field; L.fieldBorder = s->field_border; L.line = s->line;
        L.row = s->row; L.rowSelected = s->row_selected; L.button = s->button; L.buttonHover = s->button_hover; L.headerBand = s->header_band;
        L.widgetBg = s->widget_bg; L.widgetGhost = s->widget_ghost; L.widgetYou = s->widget_you; L.ahead = s->ahead; L.behind = s->behind;
        L.fontLabel = s->font_label; L.fontBold = s->font_bold; L.fontSmall = s->font_small;
        // Classic (ABI 1.9) is the look hosts had before themes: plugins draw it as they do for such a host (legacy),
        // with the host's own tokens
        L.legacy = L.theme == HORIZON_THEME_CLASSIC;
        if (HORIZON_STYLE_HAS(s, font_display)) {
            L.fontDisplay = s->font_display;
            L.menuTint = s->menu_tint;
        } else {
            L.menuTint = exchange_(L.theme) ? hcol(20 / 255.0f, 20 / 255.0f, 20 / 255.0f, 0.60f) : hcol(6 / 255.0f, 12 / 255.0f, 16 / 255.0f, 0.62f);
        }
    } else {
        // an older host: its own (orange, rounded) look, the theme fields made from it
        L.theme = HORIZON_THEME_STADIUM;
        L.legacy = true;
        L.upper = false;
        L.skew = 0.0f;
        L.radiusPill = s->radius_sm; L.radiusWidget = 0.0f;
        L.accentDeep = s->accent; L.accentGround = hcolA(s->accent, 0.16f);
        L.surface2 = hcolMix(s->surface, hcol(1, 1, 1, 1), 0.06f); L.surface3 = hcolMix(s->surface, hcol(1, 1, 1, 1), 0.12f);
        L.field = hcol(1, 1, 1, 0.07f); L.fieldBorder = hcol(1, 1, 1, 0); L.line = hcol(1, 1, 1, 0.08f);
        L.row = hcol(1, 1, 1, 0); L.rowSelected = hcolA(s->accent, 0.16f);
        L.button = hcol(0.165f, 0.184f, 0.220f, 1); L.buttonHover = hcol(0.216f, 0.235f, 0.278f, 1); L.headerBand = hcol(0, 0, 0, 0);
        L.widgetBg = hcol(6 / 255.0f, 8 / 255.0f, 12 / 255.0f, 150 / 255.0f); L.widgetGhost = hcol(0.30f, 0.60f, 1.0f, 0.20f);
        L.widgetYou = hcolA(s->accent, 0.30f); L.ahead = hcol(0.30f, 0.60f, 1.0f, 1); L.behind = s->bad;
        L.menuTint = hcol(0, 0, 0, 0.55f);
    }
    if (!L.fontLabel) L.fontLabel = L.fontBody;
    if (!L.fontBold) L.fontBold = L.fontBody;
    if (!L.fontSmall) L.fontSmall = L.fontBody;
    if (!L.fontDisplay) L.fontDisplay = L.fontTitle;
    return L;
}
inline Look look(const HorizonHostApi* host) { return look(host && host->style ? host->style() : nullptr); }
inline bool exchange(const Look& L) { return L.theme == HORIZON_THEME_EXCHANGE; }
// A cycler's next choice: dir -1 back, +1 on, wrapping round at both ends. n <= 0: sel unchanged.
inline int cycleIndex(int sel, int n, int dir) {
    if (n <= 0) return sel;
    if (sel < 0 || sel >= n) return dir < 0 ? n - 1 : 0;
    return ((sel + dir) % n + n) % n;
}
// "Settings" -> "SETTINGS" when the theme wants capitals; the "##id" part stays as it is.
inline std::string caps(const Look& L, const char* s) {
    std::string out = s ? s : "";
    if (!L.upper) return out;
    const size_t id = out.find("##");
    for (size_t i = 0; i < out.size() && i < id; i++)
        if (out[i] >= 'a' && out[i] <= 'z') out[i] = static_cast<char>(out[i] - 32);
    return out;
}

// ---------------------------------------------------------------- colours
#ifdef IMGUI_VERSION
struct Palette {
    ImVec4 accent, accent2, accent3, ok, warn, bad, text, text2, muted, bg, bg2, surface;
    ImVec4 aheadGain, aheadLose, behindGain, behindLose, gold;
    // ABI 1.8 (filled from the look for older hosts too)
    ImVec4 accentDeep, accentInk, accentGround, surface2, surface3, field, line, row, rowSelected, button, buttonHover;
    ImVec4 widgetBg, widgetGhost, widgetYou;
};
inline ImVec4 v4(const HorizonColor& c, float a = -1.0f) { return ImVec4(c.r, c.g, c.b, a >= 0.0f ? a : c.a); }
inline ImVec4 mix(const ImVec4& a, const ImVec4& b, float t) {
    return ImVec4(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.z + (b.z - a.z) * t, a.w + (b.w - a.w) * t);
}
inline Palette palette(const Look& L) {
    Palette p;
    p.accent = v4(L.accent); p.accent2 = v4(L.accent2); p.accent3 = v4(L.accent3);
    p.ok = v4(L.ok); p.warn = v4(L.warn); p.bad = v4(L.bad);
    p.text = v4(L.text); p.text2 = v4(L.text2); p.muted = v4(L.muted);
    p.bg = v4(L.bg); p.bg2 = v4(L.bg2); p.surface = v4(L.surface);
    p.accentDeep = v4(L.accentDeep); p.accentInk = v4(L.accentInk); p.accentGround = v4(L.accentGround);
    p.surface2 = v4(L.surface2); p.surface3 = v4(L.surface3); p.field = v4(L.field); p.line = v4(L.line);
    p.row = v4(L.row); p.rowSelected = v4(L.rowSelected); p.button = v4(L.button); p.buttonHover = v4(L.buttonHover);
    p.widgetBg = v4(L.widgetBg); p.widgetGhost = v4(L.widgetGhost); p.widgetYou = v4(L.widgetYou);
    // LiveSplit's four states in TrackMania's split colours: blue = faster, red = slower
    p.aheadGain = v4(L.ahead);
    p.aheadLose = mix(p.aheadGain, p.text, 0.45f);
    p.behindLose = v4(L.behind);
    p.behindGain = mix(p.behindLose, p.text, 0.45f);
    p.gold = ImVec4(1.0f, 0.80f, 0.25f, 1.0f);
    return p;
}
inline Palette palette(const HorizonHostApi* host) { return palette(look(host)); }
// Colour of a split delta: ahead/behind, and gaining/losing against the previous split's delta.
inline ImVec4 deltaColour(const Palette& p, int delta, int prevDelta, bool gold) {
    if (gold) return p.gold;
    if (delta == kNoDelta) return p.muted;
    const bool ahead = delta <= 0;
    const bool gaining = prevDelta == kNoDelta ? ahead : delta <= prevDelta;
    if (ahead) return gaining ? p.aheadGain : p.aheadLose;
    return gaining ? p.behindGain : p.behindLose;
}
inline ImU32 u32(const ImVec4& c, float alphaMul = 1.0f) {
    return ImGui::ColorConvertFloat4ToU32(ImVec4(c.x, c.y, c.z, c.w * alphaMul));
}
enum FontId { kFontBody = 0, kFontTitle = 1, kFontMono = 2, kFontLabel = 3, kFontBold = 4, kFontSmall = 5, kFontDisplay = 6 };
inline ImFont* font(const Look& L, int which) {
    void* f = which == kFontTitle ? L.fontTitle : which == kFontMono ? L.fontMono : which == kFontLabel ? L.fontLabel
            : which == kFontBold ? L.fontBold : which == kFontSmall ? L.fontSmall : which == kFontDisplay ? L.fontDisplay : L.fontBody;
    return f ? static_cast<ImFont*>(f) : ImGui::GetFont();
}
inline ImFont* font(const HorizonHostApi* host, int which) { return font(look(host), which); } // FontId
inline float uiScale(const HorizonHostApi* host) {
    const HorizonStyle* s = host && host->style ? host->style() : nullptr;
    return s && s->scale > 0.0f ? s->scale : 1.0f;
}
// Text at a draw-list position in a given font size (scaled from the font's own).
inline void text(ImDrawList* dl, ImFont* f, float size, ImVec2 p, ImU32 col, const std::string& t) {
    dl->AddText(f, size, p, col, t.c_str());
}
inline ImVec2 textSize(ImFont* f, float size, const std::string& t) { return f->CalcTextSizeA(size, 1e9f, 0.0f, t.c_str()); }

// Names in a font without the fallback glyphs (title, label, display: with them the atlas would grow by megabytes per
// font). The characters the font lacks come from the bold font, which has them (1.0.4), with capitals as high as f's
// (mixedSize) and on the same baseline. A text the font has completely is one plain AddText / CalcTextSizeA, exactly as before 1.0.5.
struct MixedRun {
    ImFont* font;
    const char* begin;
    const char* end;
};
// The next run of t..end in one font. A character neither font has stays with f (its "?").
inline MixedRun mixedRun(ImFont* f, ImFont* fallback, const char* t, const char* end) {
    MixedRun r{f, t, t};
    while (r.end < end) {
        unsigned int cp = 0;
        const int n = ImTextCharFromUtf8(&cp, r.end, end);
        const bool other = fallback && fallback != f && cp >= 0x20 && cp <= IM_UNICODE_CODEPOINT_MAX && !f->FindGlyphNoFallback(static_cast<ImWchar>(cp)) &&
                           fallback->FindGlyphNoFallback(static_cast<ImWchar>(cp));
        ImFont* use = other ? fallback : f;
        if (r.end == r.begin) r.font = use;
        else if (use != r.font) break;
        r.end += n > 0 ? n : 1;
    }
    if (r.end > end) r.end = end;
    return r;
}
// The bold font's size next to f at size: the fallback glyphs are small for their font size (Noto's line height leaves room
// for Thai and Devanagari), so its Zhe is made as high as f's H.
inline float mixedSize(ImFont* f, ImFont* fallback, float size) {
    const ImFontGlyph* h = f->FindGlyphNoFallback('H');
    const ImFontGlyph* zh = fallback->FindGlyphNoFallback(static_cast<ImWchar>(0x0416));
    if (!h || !zh || zh->Y1 <= zh->Y0) return size;
    const float k = ((h->Y1 - h->Y0) / f->FontSize) / ((zh->Y1 - zh->Y0) / fallback->FontSize);
    return size * std::min(std::max(k, 1.0f), 1.7f);
}
// True when f draws all of t by itself (or nobody can draw the rest).
inline bool mixedPlain(const Look& L, ImFont* f, const char* t) {
    const char* end = t + std::strlen(t);
    const MixedRun r = mixedRun(f, font(L, kFontBold), t, end);
    return r.end == end && r.font == f;
}
inline float mixedWidth(const Look& L, ImFont* f, float size, const char* t) {
    if (mixedPlain(L, f, t)) return f->CalcTextSizeA(size, 1e9f, 0.0f, t).x;
    float w = 0.0f;
    for (const char *c = t, *end = t + std::strlen(t); c < end;) {
        const MixedRun r = mixedRun(f, font(L, kFontBold), c, end);
        w += r.font->CalcTextSizeA(r.font == f ? size : mixedSize(f, r.font, size), 1e9f, 0.0f, r.begin, r.end).x;
        c = r.end;
    }
    return w;
}
// shear, bold: for the characters of the bold font only, so they suit an italic, heavier title font: x shift per px above
// the baseline, and the offset of a second copy (0: none).
inline void mixedText(const Look& L, ImDrawList* dl, ImFont* f, float size, ImVec2 p, ImU32 c, const char* t, float shear = 0.0f, float bold = 0.0f) {
    if (mixedPlain(L, f, t)) {
        dl->AddText(f, size, p, c, t);
        return;
    }
    const float baseline = f->Ascent * size / f->FontSize;
    float x = p.x;
    for (const char *s = t, *end = t + std::strlen(t); s < end;) {
        const MixedRun r = mixedRun(f, font(L, kFontBold), s, end);
        const float rs = r.font == f ? size : mixedSize(f, r.font, size);
        if (r.font == f) {
            dl->AddText(f, size, ImVec2(x, p.y), c, r.begin, r.end);
        } else {
            const int v0 = dl->VtxBuffer.Size;
            const ImVec2 at(x, p.y + baseline - r.font->Ascent * rs / r.font->FontSize);
            dl->AddText(r.font, rs, at, c, r.begin, r.end);
            if (bold > 0.0f) dl->AddText(r.font, rs, ImVec2(at.x + bold, at.y), c, r.begin, r.end);
            if (shear != 0.0f)
                for (int i = v0; i < dl->VtxBuffer.Size; i++) dl->VtxBuffer[i].pos.x += (p.y + baseline - dl->VtxBuffer[i].pos.y) * shear;
        }
        x += r.font->CalcTextSizeA(rs, 1e9f, 0.0f, r.begin, r.end).x;
        s = r.end;
    }
}
// How the bold font's characters are drawn next to Stadium's title font (Barlow Condensed ExtraBold Italic).
inline float titleShear(const Look& L) { return L.legacy || L.skew <= 0.0f ? 0.0f : 0.2f; }
inline float titleBold(const Look& L) { return L.legacy || L.skew <= 0.0f ? 0.0f : 0.6f * L.scale; }
// A name as an ImGui item in the title font (a page heading).
inline void titleItem(const Look& L, const char* t) {
    ImFont* f = font(L, kFontTitle);
    ImGui::PushFont(f);
    if (mixedPlain(L, f, t)) {
        ImGui::TextUnformatted(t);
    } else {
        const float size = ImGui::GetFontSize();
        const ImGuiWindow* w = ImGui::GetCurrentWindow();
        const ImVec2 at(w->DC.CursorPos.x, w->DC.CursorPos.y + w->DC.CurrLineTextBaseOffset); // where TextUnformatted draws
        const ImVec2 sz(std::floor(mixedWidth(L, f, size, t) + 0.99999f), size);
        ImGui::ItemSize(sz, 0.0f);
        if (ImGui::ItemAdd(ImRect(at, ImVec2(at.x + sz.x, at.y + sz.y)), 0)) mixedText(L, ImGui::GetWindowDrawList(), f, size, at, ImGui::GetColorU32(ImGuiCol_Text), t, titleShear(L), titleBold(L));
    }
    ImGui::PopFont();
}
// A muted one-line hint.
inline void hint(const Palette& p, const char* s) {
    ImGui::PushStyleColor(ImGuiCol_Text, p.muted);
    ImGui::TextWrapped("%s", s);
    ImGui::PopStyleColor();
}
// Section label in the accent colour.
inline void section(const Palette& p, const char* s) {
    ImGui::Dummy(ImVec2(0, 2));
    ImGui::PushStyleColor(ImGuiCol_Text, p.accent2);
    ImGui::TextUnformatted(s);
    ImGui::PopStyleColor();
}

// ---------------------------------------------------------------- themed shapes (host menu and plugins alike)
// Colours of the draw list follow the style alpha (fade-ins, BeginDisabled).
inline ImU32 col(const HorizonColor& c, float alphaMul = 1.0f) { return ImGui::GetColorU32(ImVec4(c.r, c.g, c.b, c.a * alphaMul)); }
inline ImU32 col(const ImVec4& c, float alphaMul = 1.0f) { return ImGui::GetColorU32(ImVec4(c.x, c.y, c.z, c.w * alphaMul)); }

// A box in the theme's shape inside the rect a..b: Stadium a parallelogram leaning right (top edge from a.x + h*skew to
// b.x, bottom edge from a.x to b.x - h*skew), else a rectangle with the given rounding. fill/border 0: not drawn.
inline void slantBox(ImDrawList* dl, ImVec2 a, ImVec2 b, float skew, float rounding, ImU32 fill, ImU32 border = 0, float thick = 1.0f,
                     ImDrawFlags corners = 0) {
    if (skew <= 0.0f) {
        if (fill & IM_COL32_A_MASK) dl->AddRectFilled(a, b, fill, rounding, corners);
        if (border & IM_COL32_A_MASK) dl->AddRect(a, b, border, rounding, corners, thick);
        return;
    }
    const float k = (b.y - a.y) * skew;
    const ImVec2 p[4] = {ImVec2(a.x + k, a.y), ImVec2(b.x, a.y), ImVec2(b.x - k, b.y), ImVec2(a.x, b.y)};
    if (fill & IM_COL32_A_MASK) dl->AddConvexPolyFilled(p, 4, fill);
    if (border & IM_COL32_A_MASK) dl->AddPolyline(p, 4, border, ImDrawFlags_Closed, thick);
}
// Extra width a slanted box of height h needs so its text keeps the padding.
inline float slantRoom(const Look& L, float h) { return h * L.skew; }

// Text with extra room between the letters (Stadium labels).
inline float spacedWidth(ImFont* f, float size, const char* t, float spacing) {
    const char* end = ImGui::FindRenderedTextEnd(t);
    float w = f->CalcTextSizeA(size, 1e9f, 0.0f, t, end).x;
    if (spacing > 0.0f) {
        int n = 0;
        for (const char* c = t; c < end; c++)
            if ((static_cast<unsigned char>(*c) & 0xC0u) != 0x80u) n++;
        if (n > 1) w += spacing * static_cast<float>(n - 1);
    }
    return w;
}
inline void spacedText(ImDrawList* dl, ImFont* f, float size, ImVec2 p, ImU32 c, const char* t, float spacing) {
    const char* end = ImGui::FindRenderedTextEnd(t);
    if (spacing <= 0.0f) {
        dl->AddText(f, size, p, c, t, end);
        return;
    }
    // The string in one AddText (ImGui places the glyphs at their exact advances), then each glyph's quad moved right by
    // its index times the spacing. Drawn letter by letter, every AddText cut its own start to a whole pixel and the gaps
    // came out uneven ("MO DS"). When a glyph was clipped away (no quad), the text stays as drawn, without the spacing.
    const int v0 = dl->VtxBuffer.Size;
    dl->AddText(f, size, p, c, t, end);
    const int added = dl->VtxBuffer.Size - v0;
    int visible = 0;
    for (const char* s = t; s < end;) {
        unsigned int cp = 0;
        s += ImTextCharFromUtf8(&cp, s, end);
        const ImFontGlyph* g = f->FindGlyph(static_cast<ImWchar>(cp));
        if (g && g->Visible) visible++;
    }
    if (added != visible * 4) return;
    int quad = 0, index = 0;
    for (const char* s = t; s < end; index++) {
        unsigned int cp = 0;
        s += ImTextCharFromUtf8(&cp, s, end);
        const ImFontGlyph* g = f->FindGlyph(static_cast<ImWchar>(cp));
        if (!g || !g->Visible) continue;
        for (int k = 0; k < 4; k++) dl->VtxBuffer[v0 + quad * 4 + k].pos.x += spacing * static_cast<float>(index);
        quad++;
    }
}
// The label font's size in the current window (its window font scale: a resized widget).
inline float labelPx(const Look& L) {
    ImFont* f = font(L, kFontLabel);
    const ImGuiWindow* w = ImGui::GetCurrentWindowRead();
    return f->FontSize * (w ? w->FontWindowScale : 1.0f);
}
inline float labelSpacing(const Look& L, float size) { return L.upper ? size * 0.045f : 0.0f; }

// A switch. t: animation 0..1 (position). Stadium: a square outline with a square knob, filled with the accent when on;
// Exchange (and older hosts): a pill with a round knob.
inline void drawToggle(const Look& L, ImDrawList* dl, ImVec2 p, ImVec2 size, float t, bool usable, bool hovered) {
    const ImVec2 q(p.x + size.x, p.y + size.y);
    const HorizonColor onC = hovered ? L.accent2 : L.accent;
    if (!exchange(L) && !L.legacy) {
        const float th = std::max(1.0f, 1.5f * L.scale);
        const HorizonColor frame = usable ? hcolMix(hcol(1, 1, 1, hovered ? 0.55f : 0.38f), onC, t) : hcol(1, 1, 1, 0.16f);
        if (usable && t > 0.0f) dl->AddRectFilled(p, q, col(hcolA(onC, t)));
        dl->AddRect(p, q, col(frame), 0.0f, 0, th);
        const float in = 3.0f * L.scale + th * 0.5f;
        const float k = size.y - in * 2.0f;
        const float x = p.x + in + (size.x - in * 2.0f - k) * t;
        const HorizonColor knob = !usable ? hcol(1, 1, 1, 0.22f) : t > 0.5f ? L.accentInk : hcol(1, 1, 1, hovered ? 0.95f : 0.78f);
        dl->AddRectFilled(ImVec2(x, p.y + in), ImVec2(x + k, p.y + in + k), col(knob));
        return;
    }
    const float r = size.y * 0.5f;
    const HorizonColor off = exchange(L) ? hcol(0.40f, 0.40f, 0.40f, 1) : hcol(0.26f, 0.29f, 0.34f, 1); // Exchange: shows on #3e3e3e
    HorizonColor track = usable ? hcolMix(off, onC, t) : hcolMix(off, hcol(0, 0, 0, 1), 0.35f);
    if (usable && hovered && t < 0.5f) track = hcolMix(track, hcol(1, 1, 1, 1), 0.06f);
    dl->AddRectFilled(p, q, col(track), r);
    const float knobR = r - 3.0f * L.scale;
    const float x0 = p.x + r, x1 = q.x - r;
    dl->AddCircleFilled(ImVec2(x0 + (x1 - x0) * t, p.y + r), knobR, usable ? IM_COL32(255, 255, 255, 255) : IM_COL32(115, 122, 135, 255), 24);
}
// The switch as an item at the cursor with its own hit area and animation. Returns true when clicked (and usable).
inline bool toggle(const Look& L, const char* id, ImVec2 size, bool on, bool usable = true, bool* hoveredOut = nullptr) {
    const ImVec2 pos = ImGui::GetCursorScreenPos();
    const bool clicked = ImGui::InvisibleButton(id, size);
    const bool hov = ImGui::IsItemHovered();
    float& anim = *ImGui::GetStateStorage()->GetFloatRef(ImGui::GetItemID(), on ? 1.0f : 0.0f);
    const float target = on ? 1.0f : 0.0f;
    const float step = ImGui::GetIO().DeltaTime / 0.12f;
    if (anim < target) anim = anim + step > target ? target : anim + step;
    if (anim > target) anim = anim - step < target ? target : anim - step;
    drawToggle(L, ImGui::GetWindowDrawList(), pos, size, anim, usable, hov && usable);
    if (hov && usable) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    if (hoveredOut) *hoveredOut = hov;
    return clicked && usable;
}

// A pill/chip with a tinted ground. Returns its width.
inline float chipWidth(const Look& L, ImFont* f, float size, const char* text, bool dot) {
    return f->CalcTextSizeA(size, 1e9f, 0.0f, text).x + 20.0f * L.scale + (dot ? 12.0f * L.scale : 0.0f);
}
inline float drawChip(const Look& L, ImDrawList* dl, ImVec2 p, float h, ImFont* f, float size, const char* text, const HorizonColor& c, bool dot) {
    const float w = chipWidth(L, f, size, text, dot);
    const float r = std::min(h * 0.5f, L.radiusPill);
    dl->AddRectFilled(p, ImVec2(p.x + w, p.y + h), col(hcolA(c, 0.15f)), r);
    dl->AddRect(p, ImVec2(p.x + w, p.y + h), col(hcolA(c, 0.28f)), r, 0, 1.0f);
    float x = p.x + 10.0f * L.scale;
    if (dot) {
        const float d = 3.0f * L.scale;
        if (L.radiusPill <= 0.0f) dl->AddRectFilled(ImVec2(x, p.y + h * 0.5f - d), ImVec2(x + d * 2.0f, p.y + h * 0.5f + d), col(c));
        else dl->AddCircleFilled(ImVec2(x + d, p.y + h * 0.5f), d, col(c), 12);
        x += 12.0f * L.scale;
    }
    const ImVec2 ts = f->CalcTextSizeA(size, 1e9f, 0.0f, text);
    dl->AddText(f, size, ImVec2(x, p.y + (h - ts.y) * 0.5f), col(c), text);
    return w;
}

// Size of a themed button for a label (size.x/y 0: fit / frame height).
inline ImVec2 buttonSize(const Look& L, const char* label, ImVec2 size = ImVec2(0, 0)) {
    const ImGuiStyle& st = ImGui::GetStyle();
    ImFont* f = font(L, kFontLabel);
    const float fs = labelPx(L);
    const std::string shown = caps(L, label);
    const float h = size.y > 0.0f ? size.y : ImGui::GetFrameHeight();
    float w = size.x;
    if (w == 0.0f) w = spacedWidth(f, fs, shown.c_str(), labelSpacing(L, fs)) + st.FramePadding.x * 2.0f + slantRoom(L, h);
    else if (w < 0.0f) w = std::max(4.0f, ImGui::GetContentRegionAvail().x + w);
    return ImVec2(w, h);
}
// A button in the theme, an ImGui item like ImGui::Button (same id, size rules, ButtonRepeat, BeginDisabled):
// Stadium a slanted box with the label in capitals (label font), Exchange a rounded box. Plain buttons take
// ImGuiCol_Button* (so a pushed colour still works); primary: filled with accent_deep, text accent_ink.
inline bool button(const Look& L, const char* label, ImVec2 size = ImVec2(0, 0), bool primary = false) {
    ImGuiWindow* window = ImGui::GetCurrentWindow();
    if (window->SkipItems) return false;
    const ImGuiStyle& st = ImGui::GetStyle();
    const ImGuiID id = window->GetID(label);
    const ImVec2 sz = buttonSize(L, label, size);
    const ImVec2 pos = window->DC.CursorPos;
    const ImRect bb(pos, ImVec2(pos.x + sz.x, pos.y + sz.y));
    ImGui::ItemSize(sz, st.FramePadding.y);
    if (!ImGui::ItemAdd(bb, id)) return false;
    bool hovered = false, held = false;
    const bool pressed = ImGui::ButtonBehavior(bb, id, &hovered, &held, 0);
    ImU32 fill, text;
    if (primary) {
        const HorizonColor f = held ? hcolMix(L.accentDeep, hcol(0, 0, 0, 1), 0.12f) : hovered ? hcolMix(L.accentDeep, L.accent2, 0.35f) : L.accentDeep;
        fill = col(f);
        text = col(L.accentInk);
    } else {
        fill = ImGui::GetColorU32(held && hovered ? ImGuiCol_ButtonActive : hovered ? ImGuiCol_ButtonHovered : ImGuiCol_Button);
        text = ImGui::GetColorU32(ImGuiCol_Text);
    }
    const ImU32 border = (!primary && st.FrameBorderSize > 0.0f) ? ImGui::GetColorU32(ImGuiCol_Border) : 0;
    slantBox(window->DrawList, bb.Min, bb.Max, L.skew, st.FrameRounding, fill, border, st.FrameBorderSize);
    ImFont* f = font(L, kFontLabel);
    const float fs = labelPx(L);
    const std::string shown = caps(L, label);
    const float sp = labelSpacing(L, fs);
    const float tw = spacedWidth(f, fs, shown.c_str(), sp);
    const float th = f->CalcTextSizeA(fs, 1e9f, 0.0f, "Ag").y;
    ImGui::PushClipRect(bb.Min, bb.Max, true);
    spacedText(window->DrawList, f, fs, ImVec2(std::floor(bb.Min.x + std::max(st.FramePadding.x * 0.5f, (sz.x - tw) * 0.5f)), std::floor(bb.Min.y + (sz.y - th) * 0.5f)),
               text, shown.c_str(), sp);
    ImGui::PopClipRect();
    if (hovered) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    return pressed;
}

// Choices as one control (a radio group) at the cursor, h high. Returns the (new) selection. Stadium: a slanted box
// per choice, the picked one in the accent; Exchange: a sunken strip with the picked one filled (accent_deep).
inline int segmented(const Look& L, const char* id, const char* const* labels, int n, int sel, float h, const char* const* tips = nullptr,
                     float padAt1 = 16.0f) {
    if (n <= 0) return sel;
    ImFont* f = font(L, kFontLabel);
    const float fs = labelPx(L);
    const float s = L.scale;
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const bool slanted = L.skew > 0.0f;
    const float pad = slanted ? 0.0f : 3.0f * s;  // inset of the segments in the strip
    const float gap = slanted ? 3.0f * s : 0.0f;   // between slanted boxes
    const float sp = labelSpacing(L, fs);
    float wd[12];
    std::string shown[12];
    float total = pad * 2.0f;
    const int m = n < 12 ? n : 12;
    for (int i = 0; i < m; ++i) {
        shown[i] = caps(L, labels[i]);
        wd[i] = spacedWidth(f, fs, shown[i].c_str(), sp) + padAt1 * 2.0f * s + slantRoom(L, h - pad * 2.0f);
        total += wd[i] + (i ? gap : 0.0f);
    }
    if (!slanted) {
        const float r = L.radiusSm + 2.0f * s;
        dl->AddRectFilled(p, ImVec2(p.x + total, p.y + h), col(L.field), r);
        if (L.fieldBorder.a > 0.0f) dl->AddRect(p, ImVec2(p.x + total, p.y + h), col(L.fieldBorder), r, 0, 1.0f);
    }
    float x = p.x + pad;
    int result = sel;
    ImGui::PushID(id);
    for (int i = 0; i < m; ++i) {
        const ImVec2 q(x, p.y + pad);
        const ImVec2 sz(wd[i], h - 2.0f * pad);
        ImGui::SetCursorScreenPos(q);
        ImGui::PushID(i);
        if (ImGui::InvisibleButton("##seg", sz)) result = i;
        ImGui::PopID();
        const bool hov = ImGui::IsItemHovered();
        if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
        if (hov && tips && tips[i]) {
            ImGui::BeginTooltip();
            ImGui::PushTextWrapPos(300.0f * s);
            ImGui::TextUnformatted(tips[i]);
            ImGui::PopTextWrapPos();
            ImGui::EndTooltip();
        }
        const ImVec2 b(q.x + sz.x, q.y + sz.y);
        const float r = L.radiusSm;
        ImU32 tc;
        if (i == sel) {
            slantBox(dl, q, b, L.skew, r, col(hov ? hcolMix(L.accentDeep, L.accent2, 0.25f) : L.accentDeep));
            tc = col(L.accentInk);
        } else {
            const HorizonColor ground = slanted ? (hov ? L.buttonHover : L.button) : (hov ? hcol(1, 1, 1, 0.07f) : hcol(0, 0, 0, 0));
            slantBox(dl, q, b, L.skew, r, col(ground));
            tc = col(hov ? L.text : L.text2);
        }
        const float tw = spacedWidth(f, fs, shown[i].c_str(), sp);
        const float th = f->CalcTextSizeA(fs, 1e9f, 0.0f, "Ag").y;
        spacedText(dl, f, fs, ImVec2(std::floor(q.x + (sz.x - tw) * 0.5f), std::floor(q.y + (sz.y - th) * 0.5f)), tc, shown[i].c_str(), sp);
        x += sz.x + gap;
    }
    ImGui::PopID();
    ImGui::SetCursorScreenPos(p);
    ImGui::Dummy(ImVec2(total, h));
    return result;
}
// A choice of a few as one control: Stadium "<| VALUE |>" (white triangles, the value in capitals between them),
// Exchange a rounded field with < and > at its ends. A click on an arrow steps back or on (wrapping round), a click
// on the value steps on. Returns the (new) selection. w: the whole control's width, h its height (0: frame height).
// text: shown instead of labels[sel] (a value that is not one of the list); valueClicked: a click on the value is
// reported there instead of stepping on (the caller opens its own list).
inline int cycler(const Look& L, const char* id, const char* const* labels, int n, int sel, float w, float h = 0.0f, bool enabled = true,
                  const char* text = nullptr, bool* valueClicked = nullptr) {
    if (h <= 0.0f) h = ImGui::GetFrameHeight();
    const float s = L.scale;
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const bool ex = exchange(L) || L.legacy;
    const float arrowW = std::floor(h * (ex ? 0.95f : 0.8f));
    int result = sel;
    ImGui::PushID(id);
    if (!enabled) ImGui::BeginDisabled();
    bool hov[3] = {false, false, false};
    const float xs[3] = {p.x, p.x + arrowW, p.x + w - arrowW};
    const float ws[3] = {arrowW, w - arrowW * 2.0f, arrowW};
    const int dirs[3] = {-1, 1, 1};
    for (int i = 0; i < 3; i++) {
        ImGui::SetCursorScreenPos(ImVec2(xs[i], p.y));
        ImGui::PushID(i);
        if (ImGui::InvisibleButton("##cy", ImVec2(ws[i] > 1.0f ? ws[i] : 1.0f, h)) && n > 0) {
            if (i == 1 && valueClicked) *valueClicked = true;
            else result = cycleIndex(sel, n, dirs[i]);
        }
        ImGui::PopID();
        hov[i] = ImGui::IsItemHovered();
        if (hov[i] && enabled) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    }
    if (!enabled) ImGui::EndDisabled();
    const bool any = hov[0] || hov[1] || hov[2];
    const HorizonColor base = enabled ? L.text : L.muted;
    if (ex) {
        const float r = L.radiusSm;
        dl->AddRectFilled(p, ImVec2(p.x + w, p.y + h), col(any && enabled ? L.surface2 : L.field), r);
        if (L.fieldBorder.a > 0.0f) dl->AddRect(p, ImVec2(p.x + w, p.y + h), col(L.fieldBorder), r, 0, 1.0f);
        for (int side = 0; side < 2; side++) {
            const float cx = side ? p.x + w - arrowW * 0.5f : p.x + arrowW * 0.5f, cy = p.y + h * 0.5f;
            const float k = std::floor(h * 0.16f);
            const float d = side ? 1.0f : -1.0f;
            const HorizonColor c = hov[side ? 2 : 0] && enabled ? L.accent2 : hcolMix(base, hcol(0, 0, 0, 1), enabled ? 0.0f : 0.2f);
            dl->AddLine(ImVec2(cx - d * k * 0.5f, cy - k), ImVec2(cx + d * k * 0.5f, cy), col(c), 1.8f * s);
            dl->AddLine(ImVec2(cx + d * k * 0.5f, cy), ImVec2(cx - d * k * 0.5f, cy + k), col(c), 1.8f * s);
        }
    } else {
        if (any && enabled) dl->AddRectFilled(p, ImVec2(p.x + w, p.y + h), col(hcol(1, 1, 1, 0.06f)));
        for (int side = 0; side < 2; side++) {
            const float tw = 8.0f * s, th = 6.0f * s;
            const float cy = p.y + h * 0.5f;
            const float x0 = side ? p.x + w - arrowW * 0.5f - tw * 0.5f : p.x + arrowW * 0.5f - tw * 0.5f;
            const HorizonColor c = !enabled ? hcolA(L.muted, 0.6f) : hov[side ? 2 : 0] ? L.accent : L.text;
            if (side) dl->AddTriangleFilled(ImVec2(x0, cy - th), ImVec2(x0 + tw, cy), ImVec2(x0, cy + th), col(c));
            else dl->AddTriangleFilled(ImVec2(x0 + tw, cy - th), ImVec2(x0, cy), ImVec2(x0 + tw, cy + th), col(c));
        }
    }
    // the value between the arrows
    const char* raw = text ? text : sel >= 0 && sel < n ? labels[sel] : "-";
    ImFont* f = ex ? font(L, kFontBody) : font(L, kFontLabel);
    const float fs = ex ? f->FontSize * (ImGui::GetCurrentWindowRead() ? ImGui::GetCurrentWindowRead()->FontWindowScale : 1.0f) : labelPx(L);
    std::string shown = ex ? std::string(raw) : caps(L, raw);
    const float sp = ex ? 0.0f : labelSpacing(L, fs);
    const float room = w - arrowW * 2.0f - 4.0f * s;
    while (shown.size() > 2 && spacedWidth(f, fs, shown.c_str(), sp) > room) {
        shown.pop_back();
        while (!shown.empty() && (static_cast<unsigned char>(shown.back()) & 0xC0u) == 0x80u) shown.pop_back();
    }
    const float tw = spacedWidth(f, fs, shown.c_str(), sp);
    const float th = f->CalcTextSizeA(fs, 1e9f, 0.0f, "Ag").y;
    spacedText(dl, f, fs, ImVec2(std::floor(p.x + (w - tw) * 0.5f), std::floor(p.y + (h - th) * 0.5f)), col(base), shown.c_str(), sp);
    ImGui::PopID();
    ImGui::SetCursorScreenPos(p);
    ImGui::Dummy(ImVec2(w, h));
    return result;
}

// A slider in the theme: Stadium a thin white line with a white bar as the grab, Exchange a rounded track filled with the
// accent and a round knob; the value as text right of it (never under the grab). Drag or click to set; returns true when
// the value changed. step > 0 rounds to it (ints). w: the whole control including the value text.
inline bool slider(const Look& L, const char* id, float* v, float mn, float mx, const char* fmt, float w, float step = 0.0f, bool enabled = true,
                   bool* activeOut = nullptr) {
    const float s = L.scale;
    const float h = ImGui::GetFrameHeight();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    char text[48];
    if (step >= 1.0f) snprintf(text, sizeof(text), fmt ? fmt : "%d", static_cast<int>(std::floor(*v + 0.5f)));
    else snprintf(text, sizeof(text), fmt ? fmt : "%.2f", *v);
    ImFont* f = ImGui::GetFont();
    const float fs = ImGui::GetFontSize();
    char widest[48];
    if (step >= 1.0f) snprintf(widest, sizeof(widest), fmt ? fmt : "%d", static_cast<int>(std::fabs(mx) > std::fabs(mn) ? mx : mn));
    else snprintf(widest, sizeof(widest), fmt ? fmt : "%.2f", std::fabs(mx) > std::fabs(mn) ? mx : mn);
    const float valueW = f->CalcTextSizeA(fs, 1e9f, 0.0f, widest).x + 4.0f * s;
    const float gap = 14.0f * s;
    const float knob = exchange(L) || L.legacy ? 7.0f * s : 4.0f * s; // half the grab's width
    const float x0 = p.x + knob, x1 = p.x + std::max(w - valueW - gap, knob * 4.0f) - knob;
    ImGui::PushID(id);
    if (!enabled) ImGui::BeginDisabled();
    ImGui::SetCursorScreenPos(p);
    ImGui::InvisibleButton("##sl", ImVec2(x1 + knob - p.x, h));
    const bool hov = ImGui::IsItemHovered(), active = ImGui::IsItemActive();
    if (activeOut) *activeOut = active;
    bool changed = false;
    if (active && x1 > x0) {
        float t = (ImGui::GetIO().MousePos.x - x0) / (x1 - x0);
        t = t < 0.0f ? 0.0f : (t > 1.0f ? 1.0f : t);
        float nv = mn + (mx - mn) * t;
        if (step > 0.0f) nv = mn + std::floor((nv - mn) / step + 0.5f) * step;
        if (nv != *v) {
            *v = nv;
            changed = true;
        }
    }
    if ((hov || active) && enabled) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    if (!enabled) ImGui::EndDisabled();
    const float t = mx > mn ? std::min(1.0f, std::max(0.0f, (*v - mn) / (mx - mn))) : 0.0f;
    const float gx = x0 + (x1 - x0) * t;
    const float cy = std::floor(p.y + h * 0.5f);
    const HorizonColor fill = enabled ? (exchange(L) || L.legacy ? (hov || active ? L.accent2 : L.accent) : L.text) : L.muted;
    if (exchange(L) || L.legacy) {
        const float th = std::floor(4.0f * s + 0.5f);
        dl->AddRectFilled(ImVec2(x0, cy - th * 0.5f), ImVec2(x1, cy + th * 0.5f), col(hcol(1, 1, 1, 0.16f)), th * 0.5f);
        dl->AddRectFilled(ImVec2(x0, cy - th * 0.5f), ImVec2(gx, cy + th * 0.5f), col(fill), th * 0.5f);
        dl->AddCircleFilled(ImVec2(gx, cy), knob, col(enabled ? hcol(1, 1, 1, 1) : L.muted), 20);
    } else {
        const float th = std::floor(4.0f * s + 0.5f);
        dl->AddRectFilled(ImVec2(x0, cy - th * 0.5f), ImVec2(x1, cy + th * 0.5f), col(hcol(1, 1, 1, 0.25f)));
        dl->AddRectFilled(ImVec2(x0, cy - th * 0.5f), ImVec2(gx, cy + th * 0.5f), col(fill));
        const float gh = std::floor(9.0f * s + 0.5f);
        dl->AddRectFilled(ImVec2(gx - knob, cy - gh), ImVec2(gx + knob, cy + gh), col(enabled ? (hov || active ? L.accent : hcol(1, 1, 1, 1)) : L.muted));
    }
    const float tw = f->CalcTextSizeA(fs, 1e9f, 0.0f, text).x;
    dl->AddText(f, fs, ImVec2(p.x + w - tw, cy - fs * 0.5f), col(enabled ? L.text : L.muted), text);
    ImGui::PopID();
    ImGui::SetCursorScreenPos(p);
    ImGui::Dummy(ImVec2(w, h));
    return changed;
}
inline bool sliderInt(const Look& L, const char* id, int* v, int mn, int mx, const char* fmt, float w, int step = 1, bool enabled = true,
                      bool* activeOut = nullptr) {
    float f = static_cast<float>(*v);
    const bool c = slider(L, id, &f, static_cast<float>(mn), static_cast<float>(mx), fmt, w, static_cast<float>(step < 1 ? 1 : step), enabled, activeOut);
    const int nv = static_cast<int>(std::floor(f + 0.5f));
    if (c && nv != *v) {
        *v = nv;
        return true;
    }
    return false;
}

// A check box in the theme: a small switch (square in Stadium, a pill in Exchange) with its label after it.
inline bool checkbox(const Look& L, const char* label, bool* v, bool enabled = true) {
    const float s = L.scale;
    const ImVec2 sw = exchange(L) || L.legacy ? ImVec2(30.0f * s, 16.0f * s) : ImVec2(32.0f * s, 16.0f * s);
    const float h = ImGui::GetFrameHeight();
    const ImVec2 p = ImGui::GetCursorScreenPos();
    const char* end = ImGui::FindRenderedTextEnd(label);
    const float tw = ImGui::CalcTextSize(label, end).x;
    ImGui::PushID(label);
    if (!enabled) ImGui::BeginDisabled();
    const bool clicked = ImGui::InvisibleButton("##cb", ImVec2(sw.x + 8.0f * s + tw, h));
    const bool hov = ImGui::IsItemHovered();
    if (!enabled) ImGui::EndDisabled();
    float& anim = *ImGui::GetStateStorage()->GetFloatRef(ImGui::GetItemID(), *v ? 1.0f : 0.0f);
    const float target = *v ? 1.0f : 0.0f;
    const float stepA = ImGui::GetIO().DeltaTime / 0.12f;
    if (anim < target) anim = anim + stepA > target ? target : anim + stepA;
    if (anim > target) anim = anim - stepA < target ? target : anim - stepA;
    ImDrawList* dl = ImGui::GetWindowDrawList();
    drawToggle(L, dl, ImVec2(p.x, std::floor(p.y + (h - sw.y) * 0.5f)), sw, anim, enabled, hov && enabled);
    dl->AddText(ImVec2(p.x + sw.x + 8.0f * s, p.y + (h - ImGui::GetFontSize()) * 0.5f), col(enabled ? L.text : L.muted), label, end);
    if (hov && enabled) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    ImGui::PopID();
    if (clicked && enabled) {
        *v = !*v;
        return true;
    }
    return false;
}
inline float checkboxWidth(const Look& L, const char* label) {
    return (exchange(L) || L.legacy ? 30.0f : 32.0f) * L.scale + 8.0f * L.scale + ImGui::CalcTextSize(label, nullptr, true).x;
}

inline float segmentedWidth(const Look& L, const char* const* labels, int n, float h, float padAt1 = 16.0f) {
    ImFont* f = font(L, kFontLabel);
    const float fs = labelPx(L);
    const bool slanted = L.skew > 0.0f;
    const float pad = slanted ? 0.0f : 3.0f * L.scale, gap = slanted ? 3.0f * L.scale : 0.0f;
    float total = pad * 2.0f;
    for (int i = 0; i < n && i < 12; ++i)
        total += spacedWidth(f, fs, caps(L, labels[i]).c_str(), labelSpacing(L, fs)) + padAt1 * 2.0f * L.scale + slantRoom(L, h - pad * 2.0f) + (i ? gap : 0.0f);
    return total;
}

// A section heading at (p), w wide, advancing nothing (the caller places it). Stadium: capitals in the label font,
// letter-spaced, a 2 px white underline over the whole width; Exchange: the label font in text2 over a hairline.
// Returns the height it takes.
inline float drawSectionHeader(const Look& L, ImDrawList* dl, ImVec2 p, float w, const char* text, float size, const HorizonColor* colour = nullptr) {
    ImFont* f = font(L, kFontLabel);
    const std::string shown = caps(L, text);
    const float sp = labelSpacing(L, size);
    const float th = f->CalcTextSizeA(size, 1e9f, 0.0f, "Ag").y;
    if (L.legacy) {
        spacedText(dl, f, size, p, col(colour ? *colour : L.muted), shown.c_str(), 1.2f * L.scale);
        return th;
    }
    if (exchange(L)) {
        spacedText(dl, f, size, p, col(colour ? *colour : L.text2), shown.c_str(), 0.0f);
        const float y = std::floor(p.y + th + 4.0f * L.scale) + 0.5f;
        dl->AddLine(ImVec2(p.x, y), ImVec2(p.x + w, y), col(L.line), 1.0f);
        return th + 5.0f * L.scale;
    }
    spacedText(dl, f, size, p, col(colour ? *colour : L.text), shown.c_str(), sp);
    const float y = std::floor(p.y + th + 4.0f * L.scale);
    const float t = std::max(1.0f, std::floor(2.0f * L.scale + 0.5f));
    dl->AddRectFilled(ImVec2(p.x, y), ImVec2(p.x + w, y + t), col(hcol(1, 1, 1, 0.85f)));
    return th + 4.0f * L.scale + t;
}

// Tab bars in the theme. Stadium: the open tab a slanted box in the accent (text accent_ink), labels in capitals;
// Exchange: a strip (surface2) with a 3 px accent line under the open tab. ImGui draws the tabs; their own frames are
// made transparent and these shapes go under them, placed from the last frame's layout.
inline bool beginTabs(const Look& L, const char* id, ImGuiTabBarFlags flags = 0) {
    ImGui::PushStyleColor(ImGuiCol_Tab, ImVec4(0, 0, 0, 0));
    ImGui::PushStyleColor(ImGuiCol_TabHovered, ImVec4(0, 0, 0, 0));
    ImGui::PushStyleColor(ImGuiCol_TabSelected, ImVec4(0, 0, 0, 0));
    ImGui::PushStyleColor(ImGuiCol_TabDimmed, ImVec4(0, 0, 0, 0));
    ImGui::PushStyleColor(ImGuiCol_TabDimmedSelected, ImVec4(0, 0, 0, 0));
    ImGui::PushStyleColor(ImGuiCol_TabSelectedOverline, ImVec4(0, 0, 0, 0));
    ImGui::PushStyleColor(ImGuiCol_TabDimmedSelectedOverline, ImVec4(0, 0, 0, 0));
    const ImVec2 start = ImGui::GetCursorScreenPos();
    const float avail = ImGui::GetContentRegionAvail().x;
    if (!ImGui::BeginTabBar(id, flags)) {
        ImGui::PopStyleColor(7);
        return false;
    }
    ImGuiContext& g = *ImGui::GetCurrentContext();
    ImGuiTabBar* tb = g.CurrentTabBar;
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const float y0 = tb->BarRect.Min.y, y1 = tb->BarRect.Max.y;
    const float s = L.scale;
    if (exchange(L) || L.legacy) {
        dl->AddRectFilled(ImVec2(start.x, y0), ImVec2(start.x + avail, y1), col(exchange(L) ? L.surface2 : L.button), L.radiusSm,
                          ImDrawFlags_RoundCornersTop);
    } else {
        dl->AddRectFilled(ImVec2(start.x, y1 - 1.0f), ImVec2(start.x + avail, y1), col(L.line));
    }
    for (int i = 0; i < tb->Tabs.Size; i++) {
        const ImGuiTabItem& tab = tb->Tabs[i];
        if (tab.LastFrameVisible < g.FrameCount - 1) continue;
        const float x0 = std::floor(tb->BarRect.Min.x + tab.Offset - tb->ScrollingAnim);
        const float x1 = std::floor(x0 + tab.Width);
        const bool open = tab.ID == tb->VisibleTabId;
        const bool hov = tab.ID == g.HoveredIdPreviousFrame;
        if (exchange(L) || L.legacy) {
            if (hov && !open) dl->AddRectFilled(ImVec2(x0, y0), ImVec2(x1, y1), col(exchange(L) ? L.surface3 : L.buttonHover), L.radiusSm, ImDrawFlags_RoundCornersTop);
            if (open) {
                if (L.legacy) dl->AddRectFilled(ImVec2(x0, y0), ImVec2(x1, y1), col(L.accentGround), L.radiusSm, ImDrawFlags_RoundCornersTop);
                dl->AddRectFilled(ImVec2(x0, y1 - std::floor(3.0f * s + 0.5f)), ImVec2(x1, y1), col(L.accent));
            }
        } else {
            if (open) slantBox(dl, ImVec2(x0, y0), ImVec2(x1, y1 - 1.0f), L.skew, 0.0f, col(L.accentDeep));
            else if (hov) slantBox(dl, ImVec2(x0, y0), ImVec2(x1, y1 - 1.0f), L.skew, 0.0f, col(L.button));
        }
    }
    return true;
}
// A tab of beginTabs. Give the label an id part ("Settings###settings") so it stays the same when the capitals change.
inline bool tabItem(const Look& L, const char* label, bool* open = nullptr, ImGuiTabItemFlags flags = 0) {
    ImGuiTabBar* tb = ImGui::GetCurrentContext()->CurrentTabBar;
    std::string shown = caps(L, label);
    if (std::string(label).find("##") == std::string::npos) shown += std::string("###") + label; // the same id in both themes
    const bool visible = tb && tb->VisibleTabId == ImGui::GetID(shown.c_str());
    const HorizonColor tc = visible ? (exchange(L) || L.legacy ? L.text : L.accentInk) : L.text2;
    ImGui::PushStyleColor(ImGuiCol_Text, v4(tc));
    ImGui::PushFont(font(L, kFontLabel));
    const bool r = ImGui::BeginTabItem(shown.c_str(), open, flags);
    ImGui::PopFont();
    ImGui::PopStyleColor();
    return r;
}
inline void endTabs() {
    ImGui::EndTabBar();
    ImGui::PopStyleColor(7);
}

// The title of an in-race widget at p, w wide (the widget's line width). Stadium: the title font (italic 800) in
// capitals; Exchange: bold capitals ~15 px with a 2 px accent line under the whole line. Returns its height.
inline float drawWidgetTitle(const Look& L, ImDrawList* dl, ImVec2 p, float w, const char* text, float stadiumSize, ImU32 textCol) {
    std::string up = text ? text : "";
    for (char& c : up)
        if (c >= 'a' && c <= 'z') c = static_cast<char>(c - 32);
    if (exchange(L)) {
        ImFont* f = font(L, kFontBold);
        const float size = std::floor(15.0f * L.scale + 0.5f);
        const float th = f->CalcTextSizeA(size, 1e9f, 0.0f, "Ag").y;
        dl->AddText(f, size, p, textCol, up.c_str());
        const float y = std::floor(p.y + th + 3.0f * L.scale);
        const float t = std::max(1.0f, std::floor(2.0f * L.scale + 0.5f));
        dl->AddRectFilled(ImVec2(p.x, y), ImVec2(p.x + w, y + t), col(L.accent));
        return th + 3.0f * L.scale + t + 3.0f * L.scale;
    }
    ImFont* f = font(L, kFontTitle);
    mixedText(L, dl, f, stadiumSize, p, textCol, up.c_str(), titleShear(L), titleBold(L));
    return std::ceil(stadiumSize * 1.15f);
}
#endif

// ---------------------------------------------------------------- host helpers
inline bool abiAtLeast(const HorizonHostApi* h, uint32_t minor) { return h && h->abi_minor >= minor; }
inline std::string getString(const HorizonHostApi* h, const char* key, const char* fallback) {
    char buf[2048];
    const int32_t n = h->get_string(h->plugin, key, fallback, buf, sizeof(buf));
    return std::string(buf, n > 0 ? static_cast<size_t>(n) : 0);
}
inline void toast(const HorizonHostApi* h, uint32_t kind, const char* title, const char* text = "", uint32_t icon = 0) {
    if (!abiAtLeast(h, 3) || !h->notify) return;
    HorizonToast t = {};
    t.size = sizeof(t);
    t.kind = kind;
    t.title = title;
    t.text = text;
    t.icon = icon;
    h->notify(h->plugin, &t);
}
// Site code of the running game for the bridge (docs/client-bridge.md).
// Nations or United Forever (HORIZON_VARIANT_*). Hosts before ABI 1.11 have no variant: then the game id decides
// (TMLoader's exe is TMNF's build, so United under TMLoader reads as Nations there).
inline uint32_t gameVariant(const HorizonHostApi* h) {
    const HorizonGameInfo* g = h && h->game_info ? h->game_info() : nullptr;
    if (!g) return HORIZON_VARIANT_UNKNOWN;
    const size_t end = offsetof(HorizonGameInfo, variant) + sizeof(g->variant);
    if (g->size >= end && g->variant != HORIZON_VARIANT_UNKNOWN) return g->variant;
    if (g->game == HORIZON_GAME_TMUF) return HORIZON_VARIANT_UNITED;
    if (g->game == HORIZON_GAME_TMNF) return HORIZON_VARIANT_NATIONS;
    return HORIZON_VARIANT_UNKNOWN;
}
// The exchanges to look a map up on, the game's own first: United Forever plays TMNF-X maps too (TMUF-X does not
// list them: separate sites), so a UID not on TMUF-X is tried on TMNF-X.
inline std::vector<std::string> lookupSites(const std::string& gameSite) {
    if (gameSite == "tmuf") return {"tmuf", "tmnf"};
    if (gameSite.empty()) return {};
    return {gameSite};
}
inline const char* siteCode(const HorizonHostApi* h) {
    const HorizonGameInfo* g = h && h->game_info ? h->game_info() : nullptr;
    if (g && g->game == HORIZON_GAME_TMNF && gameVariant(h) == HORIZON_VARIANT_UNITED) return "tmuf"; // United under TMLoader
    switch (g ? g->game : 0u) {
    case HORIZON_GAME_ESWC: return "tmn";
    case HORIZON_GAME_SUNRISE: return "tms";
    case HORIZON_GAME_ORIGINAL: return "tmo";
    case HORIZON_GAME_TMNF: return "tmnf";
    case HORIZON_GAME_TMUF: return "tmuf";
    case 0x20u: return gameVariant(h) == HORIZON_VARIANT_UNITED ? "tmuf" : "tmnf"; // OpenTMF (OTMF_GAME_OPENTMF): the packs it reads
    default: return "";
    }
}
inline bool isForever(const HorizonHostApi* h) {
    const HorizonGameInfo* g = h && h->game_info ? h->game_info() : nullptr;
    return g && (g->game & HORIZON_GAME_FOREVER) != 0;
}

#ifdef IMGUI_VERSION
// ---------------------------------------------------------------- room (ABI 1.4 ui_metrics)
// Width of the place the plugin is drawn in right now: the host's page_w (menu page, popped-out window or
// free window, set right before each draw call), never more than ImGui's content region (the ground truth).
inline float roomWidth(const HorizonHostApi* h) {
    float avail = ImGui::GetContentRegionAvail().x;
    if (abiAtLeast(h, 4) && h->ui_metrics) {
        const HorizonUiMetrics* m = h->ui_metrics();
        if (m && m->size >= sizeof(HorizonUiMetrics) && m->page_w > 0.0f && m->page_w < avail) avail = m->page_w;
    }
    return avail;
}
// The compact layout: narrower than 560 px at UI scale 1 (a pop-out, a 640x480 game window).
inline bool narrow(const HorizonHostApi* h, float below = 560.0f) { return roomWidth(h) < below * uiScale(h); }
// SameLine() when an item w pixels wide still fits after the last item, else the next item starts a new line.
inline void sameLineIfFits(float w) {
    const float right = ImGui::GetWindowPos().x + ImGui::GetWindowContentRegionMax().x;
    if (ImGui::GetItemRectMax().x + ImGui::GetStyle().ItemSpacing.x + w <= right) ImGui::SameLine();
}
inline float checkboxWidth(const char* label) {
    return ImGui::GetFrameHeight() + ImGui::GetStyle().ItemInnerSpacing.x + ImGui::CalcTextSize(label, nullptr, true).x;
}
inline float buttonWidth(const char* label) { return ImGui::CalcTextSize(label, nullptr, true).x + ImGui::GetStyle().FramePadding.x * 2.0f; }

// ---------------------------------------------------------------- settings pages
// One calm layout for module pages: a column up to 640 px (at scale 1) wide, rows of the same height with the label
// (and at most one dim status line) on the left, the control on the right edge, a thin divider between rows.
// Sections are small muted capitals, live numbers are a row of stat tiles. All rows are drawn into the window draw list
// and place their control with the cursor, so any ImGui widget can sit in a row (see rowBegin / rowControl / rowEnd).
//
//   ck::sectionHeading(host, "Smoothing");
//   if (ck::switchRow(host, "Pin thread", &on, "Keeps the game thread on performance cores.", "no hybrid CPU")) save();
//   if (ck::comboRow(host, "V-Sync", &v, names, 3)) save();
//   if (ck::stepperRow(host, "FPS limit", &fps, 0, 1000, 10, "Waits after Present.", nullptr, "fps")) save();
//   ck::statTiles(host, {{"FPS", "144"}, {"1 % low", "98"}});
struct RowState {
    ImVec2 origin;
    float width = 0, height = 0;
    float pad = 0;     // inset of label and control inside the row (Stadium: the row is a bar)
    float gap = 0;     // room under the row (Stadium: 3 px between bars)
    bool open = false;
    bool bar = false;  // Stadium: the row is a translucent bar, no divider
};
inline RowState& rowState() {
    static RowState r;
    return r;
}
// The column the rows fill: Exchange (and older hosts) up to 640 px at scale 1, Stadium up to 860 px (its rows are
// bars across the page). maxAtScale1 > 0: that width instead.
inline float columnWidth(const HorizonHostApi* h, float maxAtScale1 = -1.0f) {
    const float w = roomWidth(h);
    if (maxAtScale1 <= 0.0f) {
        const Look L = look(h);
        maxAtScale1 = exchange(L) || L.legacy ? 640.0f : 860.0f;
    }
    const float m = maxAtScale1 * uiScale(h);
    return w < m ? w : m;
}
// Height of a plain row, and of one with a status line.
inline float rowHeight(const HorizonHostApi* h, bool status) {
    const float s = uiScale(h);
    const float frame = ImGui::GetFrameHeight();
    (void)status; // every row has the same height, with or without a status line
    return frame + 12.0f * s;
}
// The "i" mark after a label; the tooltip comes with the hover.
inline void infoMark(const Palette& p, ImDrawList* dl, ImVec2 c, float r, bool hot) {
    dl->AddCircle(c, r, u32(p.muted, hot ? 1.0f : 0.7f), 20, 1.2f);
    const float f = r * 1.25f;
    ImFont* fo = ImGui::GetFont();
    const ImVec2 sz = fo->CalcTextSizeA(f, 1e9f, 0.0f, "i");
    dl->AddText(fo, f, ImVec2(c.x - sz.x * 0.5f, c.y - sz.y * 0.5f), u32(p.muted, hot ? 1.0f : 0.85f), "i");
}
inline void tipBoxScaled(float scale, const char* tip) {
    ImGui::BeginTooltip();
    ImGui::PushTextWrapPos(300.0f * scale);
    ImGui::TextUnformatted(tip);
    ImGui::PopTextWrapPos();
    ImGui::EndTooltip();
}
inline void tipBox(const HorizonHostApi* h, const char* tip) { tipBoxScaled(uiScale(h), tip); }
// Starts a row in the look L, width w (the host menu calls this one; plugins rowBegin below): draws the row (Stadium a
// translucent bar, brighter under the pointer), the label (+ info mark with the help tooltip, + one dim status line).
// Pair with rowEndL / rowEnd.
inline void rowBeginL(const Look& L, float width, float height, const char* label, const char* help = nullptr, const char* status = nullptr,
                      bool enabled = true) {
    const Palette p = palette(L);
    const float s = L.scale;
    RowState& r = rowState();
    r.origin = ImGui::GetCursorScreenPos();
    r.width = width;
    r.height = height;
    r.bar = !exchange(L) && !L.legacy;
    r.pad = r.bar ? 16.0f * s : 0.0f;
    r.gap = r.bar ? 3.0f * s : 0.0f;
    r.open = true;
    ImGui::PushID(label);
    ImDrawList* dl = ImGui::GetWindowDrawList();
    if (r.bar) {
        const ImVec2 b(r.origin.x + r.width, r.origin.y + r.height);
        const bool hot = enabled && ImGui::IsWindowHovered(ImGuiHoveredFlags_AllowWhenBlockedByActiveItem | ImGuiHoveredFlags_ChildWindows) &&
                         ImGui::IsMouseHoveringRect(r.origin, b);
        dl->AddRectFilled(r.origin, b, col(hot ? L.rowSelected : L.row));
    }
    ImFont* fo = ImGui::GetFont();
    const float fs = ImGui::GetFontSize();
    const float smallSz = fs * 0.85f;
    const bool st = status && *status;
    const float blockH = fs + (st ? smallSz + 2.0f * s : 0.0f);
    const float x = r.origin.x + r.pad;
    const float y = r.origin.y + (r.height - blockH) * 0.5f;
    const ImVec4 tc = enabled ? p.text : p.muted;
    dl->AddText(fo, fs, ImVec2(x, y), u32(tc), label, ImGui::FindRenderedTextEnd(label));
    const float lw = fo->CalcTextSizeA(fs, 1e9f, 0.0f, label, ImGui::FindRenderedTextEnd(label)).x;
    if (st) {
        // status text never runs under the control: wrap its length to the left part of the column
        const float maxW = r.width * 0.62f;
        std::string t = status;
        while (t.size() > 3 && fo->CalcTextSizeA(smallSz, 1e9f, 0.0f, t.c_str()).x > maxW) t.resize(t.size() - 4), t += "...";
        dl->AddText(fo, smallSz, ImVec2(x, y + fs + 2.0f * s), u32(p.muted), t.c_str());
    }
    if (help && *help) {
        const float ir = 6.0f * s;
        const ImVec2 c(x + lw + 10.0f * s + ir, y + fs * 0.5f);
        ImGui::SetCursorScreenPos(ImVec2(c.x - ir - 4.0f * s, c.y - ir - 4.0f * s));
        ImGui::InvisibleButton("##info", ImVec2(ir * 2 + 8.0f * s, ir * 2 + 8.0f * s));
        const bool hot = ImGui::IsItemHovered(ImGuiHoveredFlags_AllowWhenDisabled);
        infoMark(p, dl, c, ir, hot);
        if (hot) tipBoxScaled(s, help);
    }
}
inline void rowBegin(const HorizonHostApi* h, const char* label, const char* help = nullptr, const char* status = nullptr,
                     bool enabled = true) {
    rowBeginL(look(h), columnWidth(h), rowHeight(h, status && *status), label, help, status, enabled);
}
// Puts the cursor where a control w x ht pixels goes: right edge of the row (inside its padding), vertically centred.
inline void rowControl(float w, float ht) {
    const RowState& r = rowState();
    ImGui::SetCursorScreenPos(ImVec2(r.origin.x + r.width - r.pad - w, r.origin.y + (r.height - ht) * 0.5f));
}
// The room a control may take in the current row (its right part).
inline float rowControlRoom() {
    const RowState& r = rowState();
    return (r.width - r.pad * 2.0f) * 0.55f;
}
inline void rowEndL(const Look& L, bool divider = true) {
    RowState& r = rowState();
    if (divider && !r.bar) {
        ImGui::GetWindowDrawList()->AddLine(ImVec2(r.origin.x, r.origin.y + r.height - 0.5f), ImVec2(r.origin.x + r.width, r.origin.y + r.height - 0.5f),
                                            col(L.line));
    }
    ImGui::PopID();
    // the Dummy adds one item spacing below itself: start it that much higher so the next row follows right at the divider
    ImGui::SetCursorScreenPos(ImVec2(r.origin.x, r.origin.y + r.height + r.gap - ImGui::GetStyle().ItemSpacing.y));
    ImGui::Dummy(ImVec2(r.width, 0.0f));
    r.open = false;
}
inline void rowEnd(const HorizonHostApi* h, bool divider = true) { rowEndL(look(h), divider); }
// A section heading with room above, in the theme (drawSectionHeader): Stadium capitals with a white underline,
// Exchange the label font over a hairline; an older host small muted capitals.
inline void sectionHeading(const HorizonHostApi* h, const char* text, bool first = false) {
    const Look L = look(h);
    const float s = uiScale(h);
    ImGui::Dummy(ImVec2(0, (first ? 6.0f : 10.0f) * s));
    const ImVec2 o = ImGui::GetCursorScreenPos();
    std::string up = text;
    if (L.legacy)
        for (char& c : up)
            if (c >= 'a' && c <= 'z') c = static_cast<char>(c - 32);
    const float fs = ImGui::GetFontSize() * (L.legacy ? 0.78f : exchange(L) ? 0.95f : 0.92f);
    const float hh = drawSectionHeader(L, ImGui::GetWindowDrawList(), o, columnWidth(h), up.c_str(), fs);
    ImGui::Dummy(ImVec2(columnWidth(h), hh + 4.0f * s));
}
// A muted wrapped note inside the column.
inline void note(const HorizonHostApi* h, const char* fmt, ...) {
    char b[512];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(b, sizeof(b), fmt, ap);
    va_end(ap);
    const Palette p = palette(h);
    ImGui::PushStyleColor(ImGuiCol_Text, p.muted);
    ImGui::PushTextWrapPos(ImGui::GetCursorPosX() + columnWidth(h));
    ImGui::TextUnformatted(b);
    ImGui::PopTextWrapPos();
    ImGui::PopStyleColor();
}
// The host's pill switch. Returns true when clicked.
inline bool switchControl(const HorizonHostApi* h, const char* id, bool on, bool usable = true) {
    const Palette p = palette(h);
    const float s = uiScale(h);
    const Look L = look(h);
    const ImVec2 size = !exchange(L) && !L.legacy ? ImVec2(44.0f * s, 22.0f * s) : ImVec2(42.0f * s, 24.0f * s);
    rowControl(size.x, size.y);
    (void)p;
    return toggle(L, id, size, on, usable);
}
// label ......... [switch]. Returns true when it was flipped (v already updated).
inline bool switchRow(const HorizonHostApi* h, const char* label, bool* v, const char* help = nullptr, const char* status = nullptr,
                      bool enabled = true) {
    rowBegin(h, label, help, status, enabled);
    const bool c = switchControl(h, "##sw", *v, enabled);
    if (c) *v = !*v;
    rowEnd(h);
    return c;
}
// Same for an int 0/1 setting.
inline bool switchRowInt(const HorizonHostApi* h, const char* label, int* v, const char* help = nullptr, const char* status = nullptr,
                         bool enabled = true) {
    bool b = *v != 0;
    const bool c = switchRow(h, label, &b, help, status, enabled);
    if (c) *v = b ? 1 : 0;
    return c;
}
// A choice from a list. Up to 8 entries: a cycler ("<| VALUE |>"), longer lists: a dropdown. Classic (and an older
// host): always the dropdown, as that look had it.
inline bool comboRow(const HorizonHostApi* h, const char* label, int* v, const char* const* items, int n, const char* help = nullptr,
                     const char* status = nullptr, bool enabled = true, float widthAt1 = 180.0f) {
    const Look L = look(h);
    rowBegin(h, label, help, status, enabled);
    bool changed = false;
    if (n <= 8 && !L.legacy) {
        float w = std::max(widthAt1, 220.0f) * uiScale(h);
        if (w > rowControlRoom()) w = rowControlRoom();
        rowControl(w, ImGui::GetFrameHeight());
        const int picked = cycler(L, "##cycle", items, n, *v, w, 0.0f, enabled);
        changed = picked != *v;
        *v = picked;
    } else {
        const float w = widthAt1 * uiScale(h);
        rowControl(w, ImGui::GetFrameHeight());
        ImGui::BeginDisabled(!enabled);
        ImGui::SetNextItemWidth(w);
        if (ImGui::BeginCombo("##combo", *v >= 0 && *v < n ? items[*v] : "?")) {
            for (int i = 0; i < n; i++)
                if (ImGui::Selectable(items[i], i == *v) && i != *v) {
                    *v = i;
                    changed = true;
                }
            ImGui::EndCombo();
        }
        ImGui::EndDisabled();
    }
    rowEnd(h);
    return changed;
}
// Combo whose current text is given (a value that is not in a list, e.g. "Unknown"); the caller draws the list.
inline bool comboRowBegin(const HorizonHostApi* h, const char* label, const char* current, const char* help = nullptr,
                          const char* status = nullptr, bool enabled = true, float widthAt1 = 180.0f) {
    rowBegin(h, label, help, status, enabled);
    const float w = widthAt1 * uiScale(h);
    rowControl(w, ImGui::GetFrameHeight());
    ImGui::BeginDisabled(!enabled);
    ImGui::SetNextItemWidth(w);
    const bool open = ImGui::BeginCombo("##combo", current);
    if (!open) ImGui::EndDisabled();
    if (!open) rowEnd(h);
    return open;
}
inline void comboRowEnd(const HorizonHostApi* h) {
    ImGui::EndCombo();
    ImGui::EndDisabled();
    rowEnd(h);
}
// [ - | value unit | + ] as one control. Returns true when the value changed (clamped to min..max).
inline bool stepperRow(const HorizonHostApi* h, const char* label, int* v, int mn, int mx, int step, const char* help = nullptr,
                       const char* status = nullptr, const char* unit = nullptr, bool enabled = true) {
    const Palette p = palette(h);
    const float s = uiScale(h);
    rowBegin(h, label, help, status, enabled);
    const float fh = ImGui::GetFrameHeight();
    const float w = 168.0f * s;
    rowControl(w, fh);
    const ImVec2 pos = ImGui::GetCursorScreenPos();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    dl->AddRectFilled(pos, ImVec2(pos.x + w, pos.y + fh), u32(p.field), ImGui::GetStyle().FrameRounding);
    if (ImGui::GetStyle().FrameBorderSize > 0.0f)
        dl->AddRect(pos, ImVec2(pos.x + w, pos.y + fh), ImGui::GetColorU32(ImGuiCol_Border), ImGui::GetStyle().FrameRounding);
    bool changed = false;
    const float bw = fh;
    ImGui::BeginDisabled(!enabled);
    for (int side = 0; side < 2; side++) {
        const ImVec2 a(side ? pos.x + w - bw : pos.x, pos.y);
        ImGui::SetCursorScreenPos(a);
        ImGui::PushItemFlag(ImGuiItemFlags_ButtonRepeat, true);
        const bool hit = ImGui::InvisibleButton(side ? "##plus" : "##minus", ImVec2(bw, fh));
        ImGui::PopItemFlag();
        const bool hov = ImGui::IsItemHovered();
        if (hov) dl->AddRectFilled(a, ImVec2(a.x + bw, a.y + fh), u32(ImVec4(1, 1, 1, 0.08f)), ImGui::GetStyle().FrameRounding);
        const ImVec2 c(a.x + bw * 0.5f, a.y + fh * 0.5f);
        const float k = 5.0f * s;
        const ImU32 col = u32(enabled ? p.text : p.muted);
        dl->AddLine(ImVec2(c.x - k, c.y), ImVec2(c.x + k, c.y), col, 1.6f * s);
        if (side) dl->AddLine(ImVec2(c.x, c.y - k), ImVec2(c.x, c.y + k), col, 1.6f * s);
        if (hit) {
            int nv = *v + (side ? step : -step);
            if (nv < mn) nv = mn;
            if (nv > mx) nv = mx;
            if (nv != *v) {
                *v = nv;
                changed = true;
            }
        }
    }
    ImGui::EndDisabled();
    char b[48];
    if (unit && *unit) snprintf(b, sizeof(b), "%d %s", *v, unit);
    else snprintf(b, sizeof(b), "%d", *v);
    ImFont* fo = ImGui::GetFont();
    const float fs = ImGui::GetFontSize();
    const ImVec2 ts = fo->CalcTextSizeA(fs, 1e9f, 0.0f, b);
    dl->AddText(fo, fs, ImVec2(pos.x + (w - ts.x) * 0.5f, pos.y + (fh - ts.y) * 0.5f), u32(enabled ? p.text : p.muted), b);
    rowEnd(h);
    return changed;
}
// The slider of Classic (and an older host): ImGui's own, the value in the frame.
inline bool legacySlider(const HorizonHostApi* h, float widthAt1, bool enabled, bool isInt, int* vi, float* vf, float mn, float mx, const char* format) {
    float w = widthAt1 * uiScale(h);
    const float room = columnWidth(h) * 0.6f;
    if (w > room) w = room;
    rowControl(w, ImGui::GetFrameHeight());
    ImGui::BeginDisabled(!enabled);
    ImGui::SetNextItemWidth(w);
    const bool c = isInt ? ImGui::SliderInt("##slider", vi, static_cast<int>(mn), static_cast<int>(mx), format)
                         : ImGui::SliderFloat("##slider", vf, mn, mx, format);
    ImGui::EndDisabled();
    return c;
}
inline bool sliderRow(const HorizonHostApi* h, const char* label, int* v, int mn, int mx, const char* format, const char* help = nullptr,
                      const char* status = nullptr, bool enabled = true, float widthAt1 = 220.0f) {
    rowBegin(h, label, help, status, enabled);
    if (look(h).legacy) {
        const bool c = legacySlider(h, widthAt1, enabled, true, v, nullptr, static_cast<float>(mn), static_cast<float>(mx), format);
        rowEnd(h);
        return c;
    }
    float w = (widthAt1 + 50.0f) * uiScale(h); // the track plus the value text
    if (w > rowControlRoom()) w = rowControlRoom();
    rowControl(w, ImGui::GetFrameHeight());
    const bool c = sliderInt(look(h), "##slider", v, mn, mx, format, w, 1, enabled);
    rowEnd(h);
    return c;
}
inline bool sliderFloatRow(const HorizonHostApi* h, const char* label, float* v, float mn, float mx, const char* format, const char* help = nullptr,
                           const char* status = nullptr, bool enabled = true, float widthAt1 = 220.0f) {
    rowBegin(h, label, help, status, enabled);
    if (look(h).legacy) {
        const bool c = legacySlider(h, widthAt1, enabled, false, nullptr, v, mn, mx, format);
        rowEnd(h);
        return c;
    }
    float w = (widthAt1 + 50.0f) * uiScale(h);
    if (w > rowControlRoom()) w = rowControlRoom();
    rowControl(w, ImGui::GetFrameHeight());
    const bool c = slider(look(h), "##slider", v, mn, mx, format, w, 0.0f, enabled);
    rowEnd(h);
    return c;
}
// label ......... value text on the right (read only).
inline void valueRow(const HorizonHostApi* h, const char* label, const char* value, const char* help = nullptr, const char* status = nullptr) {
    const Palette p = palette(h);
    rowBegin(h, label, help, status);
    std::string t = value;
    const float maxW = columnWidth(h) * 0.6f;
    while (t.size() > 3 && ImGui::CalcTextSize(t.c_str()).x > maxW) t.resize(t.size() - 4), t += "...";
    const float w = ImGui::CalcTextSize(t.c_str()).x;
    rowControl(w, ImGui::GetFontSize());
    ImGui::PushStyleColor(ImGuiCol_Text, p.text2);
    ImGui::TextUnformatted(t.c_str());
    ImGui::PopStyleColor();
    rowEnd(h);
}
inline bool textRow(const HorizonHostApi* h, const char* label, char* buf, size_t size, const char* help = nullptr,
                    const char* status = nullptr, bool enabled = true, float widthAt1 = 220.0f) {
    rowBegin(h, label, help, status, enabled);
    const float w = widthAt1 * uiScale(h);
    rowControl(w, ImGui::GetFrameHeight());
    ImGui::BeginDisabled(!enabled);
    ImGui::SetNextItemWidth(w);
    const bool c = ImGui::InputText("##text", buf, size);
    ImGui::EndDisabled();
    rowEnd(h);
    return c;
}
// label ......... [Button]; the button is as high as the other controls.
inline bool buttonRow(const HorizonHostApi* h, const char* label, const char* button, const char* help = nullptr,
                      const char* status = nullptr, bool enabled = true) {
    rowBegin(h, label, help, status, enabled);
    const Look L = look(h);
    const float w = buttonSize(L, button).x + 8.0f * uiScale(h);
    rowControl(w, ImGui::GetFrameHeight());
    ImGui::BeginDisabled(!enabled);
    const bool c = ck::button(L, button, ImVec2(w, 0));
    ImGui::EndDisabled();
    rowEnd(h);
    return c;
}
// A row of 2..4 choices as one segmented control (a radio group). Returns true when another one was picked.
inline bool segmentedRow(const HorizonHostApi* h, const char* label, int* v, const char* const* items, int n, const char* const* tips = nullptr,
                         const char* help = nullptr, const char* status = nullptr) {
    const Look L = look(h);
    rowBegin(h, label, help, status);
    const float fh = ImGui::GetFrameHeight();
    const float total = segmentedWidth(L, items, n, fh, 12.0f);
    rowControl(total, fh);
    const int picked = segmented(L, "##seg", items, n, *v, fh, tips, 12.0f);
    const bool changed = picked != *v;
    *v = picked;
    rowEnd(h);
    return changed;
}
struct Stat {
    const char* label;
    std::string value;
};
// A row of tiles: big value, smallSz muted label under it. Fills the column.
inline void statTiles(const HorizonHostApi* h, const Stat* st, int n) {
    if (n <= 0) return;
    const Palette p = palette(h);
    const float s = uiScale(h);
    const float W = columnWidth(h);
    const float gap = 8.0f * s;
    const float tw = (W - gap * (n - 1)) / static_cast<float>(n);
    const float fs = ImGui::GetFontSize();
    const float th = fs * 1.25f + fs * 0.82f + 18.0f * s;
    const ImVec2 o = ImGui::GetCursorScreenPos();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    ImFont* fo = ImGui::GetFont();
    for (int i = 0; i < n; i++) {
        const ImVec2 a(o.x + (tw + gap) * static_cast<float>(i), o.y);
        dl->AddRectFilled(a, ImVec2(a.x + tw, a.y + th), u32(p.row.w > 0.0f ? p.row : ImVec4(1, 1, 1, 0.05f)),
                          ImGui::GetStyle().ChildRounding > 0.0f ? ImGui::GetStyle().FrameRounding + 2.0f * s : 0.0f);
        const float vs = fs * 1.25f;
        ImVec2 vz = fo->CalcTextSizeA(vs, 1e9f, 0.0f, st[i].value.c_str());
        dl->AddText(fo, vs, ImVec2(a.x + 12.0f * s, a.y + 8.0f * s), u32(p.text), st[i].value.c_str());
        dl->AddText(fo, fs * 0.82f, ImVec2(a.x + 12.0f * s, a.y + 8.0f * s + vz.y + 1.0f * s), u32(p.muted), st[i].label);
    }
    ImGui::Dummy(ImVec2(W, th));
}
inline void statTiles(const HorizonHostApi* h, std::initializer_list<Stat> l) { statTiles(h, l.begin(), static_cast<int>(l.size())); }
#endif
// URL query value escaping (RFC 3986 unreserved kept).
inline std::string urlEscape(const std::string& s) {
    static const char* hex = "0123456789ABCDEF";
    std::string o;
    for (unsigned char c : s) {
        if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.' || c == '~') o += static_cast<char>(c);
        else {
            o += '%';
            o += hex[c >> 4];
            o += hex[c & 15];
        }
    }
    return o;
}
// The plain letter (or digit) behind a "fancy" character outside the Basic Multilingual Plane, 0 for any other.
// Dear ImGui here has 16-bit characters (no IMGUI_USE_WCHAR32: that would change the ImGui layout plugins share), so
// it can only draw these as "?". Player names use them a lot: Mathematical Alphanumeric Symbols (bold, script, fraktur,
// double-struck... A-Z, a-z, Greek, 0-9) and the parenthesized, squared and negative letters and regional indicators of
// Enclosed Alphanumeric Supplement. The same as Unicode's compatibility mapping (NFKC) where it has one.
inline unsigned plainLetter(unsigned cp) {
    if (cp >= 0x1D400 && cp <= 0x1D6A3) {
        const unsigned i = (cp - 0x1D400) % 52;
        return i < 26 ? 'A' + i : 'a' + (i - 26);
    }
    if (cp == 0x1D6A4) return 0x0131; // dotless i
    if (cp == 0x1D6A5) return 0x0237; // dotless j
    if (cp >= 0x1D6A8 && cp <= 0x1D7C9) {
        static const unsigned short kGreek[58] = {
            0x0391, 0x0392, 0x0393, 0x0394, 0x0395, 0x0396, 0x0397, 0x0398, 0x0399, 0x039A, 0x039B, 0x039C, 0x039D, 0x039E, 0x039F,
            0x03A0, 0x03A1, 0x0398, 0x03A3, 0x03A4, 0x03A5, 0x03A6, 0x03A7, 0x03A8, 0x03A9, 0x2207, 0x03B1, 0x03B2, 0x03B3, 0x03B4,
            0x03B5, 0x03B6, 0x03B7, 0x03B8, 0x03B9, 0x03BA, 0x03BB, 0x03BC, 0x03BD, 0x03BE, 0x03BF, 0x03C0, 0x03C1, 0x03C2, 0x03C3,
            0x03C4, 0x03C5, 0x03C6, 0x03C7, 0x03C8, 0x03C9, 0x2202, 0x03B5, 0x03B8, 0x03BA, 0x03C6, 0x03C1, 0x03C0};
        return kGreek[(cp - 0x1D6A8) % 58];
    }
    if (cp >= 0x1D7CE && cp <= 0x1D7FF) return '0' + (cp - 0x1D7CE) % 10;
    if (cp >= 0x1F100 && cp <= 0x1F10A) return cp == 0x1F100 ? '0' : '0' + (cp - 0x1F101); // 0. 0, 1, .. 9,
    const unsigned letters[] = {0x1F110, 0x1F130, 0x1F150, 0x1F170, 0x1F1E6}; // (A) [A] negative circled / squared, regional
    for (unsigned first : letters)
        if (cp >= first && cp < first + 26) return 'A' + (cp - first);
    return 0;
}

// Nadeo formatting codes removed ("$o$fffName" -> "Name"), the same rules as the game: $$ is a $, $ + 1..3 hex digits a
// colour, $l / $h / $p with an optional [link] (the link is not shown), any other character after $ one code. Keeps the
// UTF-8 whole (a code never cuts a character in half: that drew as "?"), and turns the characters plainLetter knows
// into their letter. Bytes that are not UTF-8 stay as they are.
inline std::string stripCodes(const std::string& in) {
    auto hex = [](char h) { return (h >= '0' && h <= '9') || (h >= 'a' && h <= 'f') || (h >= 'A' && h <= 'F'); };
    // length of the UTF-8 sequence at i (1 for ASCII and for bytes that do not start a whole sequence)
    auto seqLen = [&in](size_t i) -> size_t {
        const unsigned char b = static_cast<unsigned char>(in[i]);
        const size_t n = b >= 0xF0 && b <= 0xF4 ? 4 : b >= 0xE0 ? 3 : b >= 0xC2 && b < 0xE0 ? 2 : 1;
        if (n == 1 || i + n > in.size()) return 1;
        for (size_t k = 1; k < n; k++)
            if ((static_cast<unsigned char>(in[i + k]) & 0xC0u) != 0x80u) return 1;
        return n;
    };
    std::string out;
    out.reserve(in.size());
    const size_t n = in.size();
    for (size_t i = 0; i < n;) {
        if (in[i] != '$') {
            const size_t len = seqLen(i);
            unsigned plain = 0;
            if (len == 4) {
                const unsigned cp = (static_cast<unsigned>(in[i] & 0x07) << 18) | (static_cast<unsigned>(in[i + 1] & 0x3F) << 12) |
                                    (static_cast<unsigned>(in[i + 2] & 0x3F) << 6) | static_cast<unsigned>(in[i + 3] & 0x3F);
                plain = plainLetter(cp);
            }
            if (plain < 0x80 && plain) {
                out += static_cast<char>(plain);
            } else if (plain) { // Greek, dotless i/j, nabla, partial differential: two or three bytes
                if (plain < 0x800) {
                    out += static_cast<char>(0xC0 | (plain >> 6));
                } else {
                    out += static_cast<char>(0xE0 | (plain >> 12));
                    out += static_cast<char>(0x80 | ((plain >> 6) & 0x3F));
                }
                out += static_cast<char>(0x80 | (plain & 0x3F));
            } else {
                out.append(in, i, len);
            }
            i += len;
            continue;
        }
        if (i + 1 >= n) break; // a $ at the very end
        const char d = in[i + 1];
        if (d == '$') {
            out += '$';
            i += 2;
        } else if (hex(d)) {
            size_t k = 1;
            while (k < 3 && i + 1 + k < n && hex(in[i + 1 + k])) k++;
            i += 1 + k;
        } else if ((d == 'l' || d == 'L' || d == 'h' || d == 'H' || d == 'p' || d == 'P') && i + 2 < n && in[i + 2] == '[') {
            const size_t close = in.find(']', i + 3);
            i = close == std::string::npos ? n : close + 1;
        } else {
            i += 1 + seqLen(i + 1); // one code, a whole character
        }
    }
    return out;
}

} // namespace ck
