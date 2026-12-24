// Tokens, fonts and the ImGui style of the Horizon menu, per theme (ui_theme.h).
// MSVC: sscanf/fopen/getenv are fine here (no _s variants: the library builds with gcc and clang too)
#if defined(_MSC_VER) && !defined(_CRT_SECURE_NO_WARNINGS)
#define _CRT_SECURE_NO_WARNINGS
#endif
#include "horizon_ui/ui.h"

#include "horizon_ui/ui_icons.h"

#include "imgui.h"

#include <cstdio>
#include <cstdlib>
#include <initializer_list>
#include <map>
#include <new>
#include <string>
#include <utility>
#include <vector>

namespace horizon {
namespace ui {

namespace {
std::vector<std::pair<std::string, unsigned long long>> g_icons;
unsigned long long g_wordmark = 0, g_mark = 0;
float g_wordmarkAspect = 1.0f;
} // namespace

void setIcon(const std::string& key, unsigned long long texture) {
    for (auto& kv : g_icons)
        if (kv.first == key) {
            kv.second = texture;
            return;
        }
    g_icons.emplace_back(key, texture);
}
unsigned long long iconFor(const std::string& key) {
    for (const auto& kv : g_icons)
        if (kv.first == key) return kv.second;
    return 0;
}
void setLogo(unsigned long long wordmark, float aspect, unsigned long long mark) {
    g_wordmark = wordmark;
    g_wordmarkAspect = aspect;
    g_mark = mark;
}
unsigned long long logoWordmark(float* aspect) {
    if (aspect) *aspect = g_wordmarkAspect;
    return g_wordmark;
}
unsigned long long logoMark() { return g_mark; }

namespace {
MarkFn g_brandMark = nullptr;
std::string g_brandFooter;
} // namespace

void setBrand(MarkFn mark, const char* footer) {
    g_brandMark = mark;
    g_brandFooter = footer ? footer : "";
}
MarkFn brandMark() { return g_brandMark; }
const char* brandFooter() { return g_brandFooter.c_str(); }

namespace {
std::map<std::string, std::string> g_texts;
} // namespace
void setText(const char* id, const char* text) { g_texts[id] = text; }
const char* tr(const char* id) {
    const auto it = g_texts.find(id);
    return it == g_texts.end() ? id : it->second.c_str();
}

namespace {

Fonts g_fonts;
float g_scale = 1.0f;
int g_theme = kThemeStadium;
unsigned g_game = 0;
int g_background = kBackgroundMedium; // General -> Display -> Background: the alpha of menuTint
Tokens g_tokens = themeTokens(kThemeStadium, 0);
HorizonStyle g_hstyle = {};
std::string g_iconFile;  // fallback for the standalone UI preview (no host.dll, so no resource)
std::string g_iconBytes; // owns the file's bytes: the atlas does not copy them
std::string g_fontFolder; // the previews: ui-core\fonts\ (no host.dll resources)
std::map<std::string, std::string> g_fontBytes; // owns bundled font files read from g_fontFolder
BundledFontReader g_bundledReader = nullptr;   // the platform layer's bundled fonts (Horizon: host.dll resources)

// What Barlow has (ImGui skips codepoints a font lacks, so a range may be wider than the font): Latin up to Latin
// Extended-B, spacing modifiers, Vietnamese, general punctuation, super/subscripts, currency, a few letterlike signs,
// fractions and the maths signs. Greek and Cyrillic are not here on purpose: Barlow has four Greek letters, and mixing
// them with the fallback's looks worse than the fallback's whole alphabet.
const ImWchar kBundledRanges[] = {0x0020, 0x024F, 0x02C6, 0x02DD, 0x1E80, 0x1EFF, 0x2010, 0x2044, 0x2070, 0x209F,
                                  0x20A0, 0x20CF, 0x2113, 0x2113, 0x2122, 0x2122, 0x2126, 0x2126, 0x212E, 0x212E,
                                  0x215B, 0x215E, 0x2202, 0x2265, 0};
// The same for a system font (Segoe UI and others have Greek and Cyrillic).
const ImWchar kSystemRanges[] = {0x0020, 0x024F, 0x02C6, 0x02DD, 0x0370, 0x052F, 0x1E00, 0x1EFF, 0x2010, 0x2044,
                                 0x2070, 0x209F, 0x20A0, 0x20CF, 0x2122, 0x2122, 0x2190, 0x2193, 0};
// NotoFallback-Subset.ttf (tools/make_fallback_font.py, same list): player names with Greek, Cyrillic, Latin
// additional, symbols (stars, suits, arrows, dingbats), kana and fullwidth Latin. Codepoints the first font has win.
const ImWchar kFallbackRanges[] = {0x0370, 0x052F, 0x1E00, 0x1EFF, 0x2000, 0x206F, 0x20A0, 0x20CF, 0x2100, 0x214F,
                                   0x2190, 0x21FF, 0x25A0, 0x25FF, 0x2600, 0x26FF, 0x2700, 0x27BF, 0x3000, 0x30FF,
                                   0x31F0, 0x31FF, 0xFF01, 0xFF5E, 0};
// 1.0.4, from the same file: the "fancy" letters of nicknames, after a sample of 223 in-game nicknames of TMX replays
// (Hebrew, Thai and Devanagari are each in about one name of six) and the blocks such names are made of: Latin
// Extended-A/B (only what Barlow lacks: the first font wins), IPA, modifier letters, phonetic extensions (small
// capitals, modifier letters), super/subscripts, Latin Extended-C/D, halfwidth katakana. Not in it: kanji and Hangul
// (several MB of glyphs; 4 of the 223 names). Merged after all fonts (mergeFallbackExtra), so the glyphs of 1.0.3 keep
// their place in the atlas and the desktop draws the same pixels.
const ImWchar kFallbackRangesExtra[] = {0x0100, 0x02FF, 0x0590, 0x05FF, 0x0900, 0x097F, 0x0E00, 0x0E7F, 0x1D00, 0x1DBF,
                                        0x2070, 0x209F, 0x2C60, 0x2C7F, 0xA720, 0xA7FF, 0xFF61, 0xFF9F, 0};
const char* const kFallbackFile = "NotoFallback-Subset.ttf";

#ifdef _WIN32
bool fileExists(const std::string& path) {
    std::FILE* f = std::fopen(path.c_str(), "rb");
    if (!f) return false;
    std::fclose(f);
    return true;
}
#endif

bool readWholeFile(const std::string& path, std::string& out) {
    out.clear();
    std::FILE* f = std::fopen(path.c_str(), "rb");
    if (!f) return false;
    if (std::fseek(f, 0, SEEK_END) == 0) {
        const long n = std::ftell(f);
        if (n > 0 && n < (8l << 20) && std::fseek(f, 0, SEEK_SET) == 0) {
            out.resize(static_cast<size_t>(n));
            if (std::fread(&out[0], 1, out.size(), f) != out.size()) out.clear();
        }
    }
    std::fclose(f);
    return !out.empty();
}

// Default system fonts: the Windows font folder, nothing elsewhere (the host sets a resolver).
std::string defaultSystemFont(const char* file) {
#ifdef _WIN32
    const char* win = std::getenv("SystemRoot");
    if (!win || !*win) win = std::getenv("WINDIR");
    const std::string path = std::string(win && *win ? win : "C:\\Windows") + "\\Fonts\\" + file;
    return fileExists(path) ? path : std::string();
#else
    (void)file;
    return std::string();
#endif
}
SystemFontResolver g_systemResolver = &defaultSystemFont;

// A font that ships with the host: the reader's bytes, or the same file from the font folder (previews).
bool bundledData(const char* file, const void** data, int* size) {
    if (g_bundledReader && g_bundledReader(file, data, size) && *data && *size > 0) return true;
    if (g_fontFolder.empty()) return false;
    std::string& bytes = g_fontBytes[file];
    if (bytes.empty() && !readWholeFile(g_fontFolder + file, bytes)) return false;
    *data = bytes.data();
    *size = static_cast<int>(bytes.size());
    return true;
}

void mergeIcons(float px);
void mergeFallback(float px);

// Samples per pixel (each axis) for the text and icon glyphs. 2 below scale 1.25, 1 from there: at that size the extra
// samples are not visible, and 2 x 2 makes the atlas four times larger (phones at scale 2.5: 4096 x 8192 instead of
// 2048 x 4096). Below the threshold the atlas stays byte for byte as in 1.0.2 (desktop 1080p and 1440p).
const float kOneSampleFromScale = 1.25f;
int g_oversample = 2; // set by addFonts from the scale

ImFontConfig textConfig() {
    ImFontConfig cfg;
    cfg.OversampleH = g_oversample;
    cfg.OversampleV = g_oversample;
    return cfg;
}

// A system font (Windows: C:\Windows\Fonts) at the given pixel size; nullptr when the host has none.
ImFont* addSystem(const char* file, float px) {
    const std::string path = g_systemResolver ? g_systemResolver(file) : std::string();
    if (path.empty()) return nullptr;
    ImFontConfig cfg = textConfig();
    ImFont* f = ImGui::GetIO().Fonts->AddFontFromFileTTF(path.c_str(), px, &cfg, kSystemRanges);
    if (f) mergeIcons(px);
    return f;
}

// A font that ships with the host (ui-core/fonts); nullptr when the host does not have it.
ImFont* addBundled(const char* file, float px) {
    const void* data = nullptr;
    int size = 0;
    if (!bundledData(file, &data, &size)) return nullptr;
    ImFontConfig cfg = textConfig();
    cfg.FontDataOwnedByAtlas = false; // the resource (or g_fontBytes) outlives the atlas
    ImFont* f = ImGui::GetIO().Fonts->AddFontFromMemoryTTF(const_cast<void*>(data), size, px, &cfg, kBundledRanges);
    if (f) mergeIcons(px);
    return f;
}

// The Lucide subset (the reader's lucide-subset.ttf, else the file set by setIconFontFile); empty when neither exists.
bool iconFontData(const void** data, int* size) {
    if (g_bundledReader && g_bundledReader("lucide-subset.ttf", data, size) && *data && *size > 0) return true;
    if (g_iconBytes.empty() && !g_iconFile.empty()) readWholeFile(g_iconFile, g_iconBytes);
    if (g_iconBytes.empty()) return false;
    *data = g_iconBytes.data();
    *size = static_cast<int>(g_iconBytes.size());
    return true;
}

// Merges the icons into the font added last, at its pixel size (no-op without the icon font).
void mergeIcons(float px) {
    const void* data = nullptr;
    int size = 0;
    if (!iconFontData(&data, &size)) return;
    ImFontConfig cfg;
    cfg.MergeMode = true;
    cfg.FontDataOwnedByAtlas = false;
    cfg.PixelSnapH = true;
    cfg.GlyphMinAdvanceX = px;
    cfg.GlyphOffset.y = static_cast<float>(static_cast<int>(px * 0.28f + 0.5f)); // lowers the icons onto the text's centre line (tuned in the UI preview)
    cfg.OversampleH = g_oversample;
    cfg.OversampleV = g_oversample;
    ImGui::GetIO().Fonts->AddFontFromMemoryTTF(const_cast<void*>(data), size, px, &cfg,
                                               reinterpret_cast<const ImWchar*>(kIconRanges));
}

// Merges the fallback font (glyphs for player names) into the font added last; no-op when the host does not have it.
// One sample per pixel: these glyphs are rare, and 2x2 would make the atlas four times larger for them.
void mergeFallback(float px) {
    const void* data = nullptr;
    int size = 0;
    if (!bundledData(kFallbackFile, &data, &size)) return;
    ImFontConfig cfg;
    cfg.MergeMode = true;
    cfg.FontDataOwnedByAtlas = false;
    cfg.OversampleH = 1;
    cfg.OversampleV = 1;
    ImGui::GetIO().Fonts->AddFontFromMemoryTTF(const_cast<void*>(data), size, px, &cfg, kFallbackRanges);
}

// The slots that got the fallback, with their pixel size: mergeFallbackExtra adds the 1.0.4 ranges to them at the end.
std::vector<std::pair<ImFont*, float>> g_nameSlots;

// Merges kFallbackRangesExtra into the name slots, after every other font. ImGui packs the atlas in the order the fonts
// were added, so everything before keeps its place (an atlas that moves draws slightly different pixels: other UVs).
void mergeFallbackExtra() {
    const void* data = nullptr;
    int size = 0;
    if (!bundledData(kFallbackFile, &data, &size)) return;
    for (const auto& slot : g_nameSlots) {
        ImFontConfig cfg;
        cfg.MergeMode = true;
        cfg.DstFont = slot.first; // not the font added last (ImFontConfig allows it; reloadFonts maps DstFont too)
        cfg.FontDataOwnedByAtlas = false;
        cfg.OversampleH = 1;
        cfg.OversampleV = 1;
        ImGui::GetIO().Fonts->AddFontFromMemoryTTF(const_cast<void*>(data), size, slot.second, &cfg, kFallbackRangesExtra);
    }
}

// One font slot: the first source that exists. Every slot adds exactly one font (the last resort is ImGui's own), so
// both themes have the same number of fonts in the same order and reloadFonts keeps the ImFont objects.
// names: the slot shows player names (body, bodyBold, small), so the fallback glyphs go in too. Not the titles, labels and
// display: every font with the fallback adds about 2 MB to the atlas; a map name there borrows its missing characters from
// bodyBold when it is drawn (ck::mixedText).
ImFont* addFirst(std::initializer_list<ImFont* (*)(float)> tries, float px, bool names = false) {
    for (auto t : tries)
        if (ImFont* f = t(px)) {
            if (names) {
                mergeFallback(px);
                g_nameSlots.emplace_back(f, px);
            }
            return f;
        }
    ImFontConfig cfg;
    cfg.SizePixels = px;
    ImFont* f = ImGui::GetIO().Fonts->AddFontDefault(&cfg);
    mergeIcons(px);
    if (names) {
        mergeFallback(px);
        g_nameSlots.emplace_back(f, px);
    }
    return f;
}

ImVec4 col(const Rgba& c, float alpha = -1.0f) {
    return ImVec4(c.r, c.g, c.b, alpha >= 0.0f ? alpha : c.a);
}
HorizonColor hc(const Rgba& c) { return HorizonColor{c.r, c.g, c.b, c.a}; }

} // namespace

const Tokens& tokens() {
    return g_tokens;
}

int theme() {
    return g_theme;
}

bool setTheme(int t, unsigned game) {
    t = themeFromSetting(t);
    if (t == g_theme && game == g_game) return false;
    const Tokens before = g_tokens;
    g_theme = t;
    g_game = game;
    g_tokens = themeTokens(t, game);
    g_tokens.menuTint.a = backgroundAlpha(g_background);
    // the game only matters to Exchange: a new game under Stadium changes nothing
    return before.theme != g_tokens.theme || before.accent.r != g_tokens.accent.r || before.accent.g != g_tokens.accent.g ||
           before.accent.b != g_tokens.accent.b;
}

Tokens previewTokens(int t) { return themeTokens(t, g_game); }

int background() { return g_background; }

void setBackground(int level) {
    g_background = backgroundFromSetting(level);
    g_tokens.menuTint.a = backgroundAlpha(g_background);
    if (g_hstyle.size != 0) g_hstyle.menu_tint.a = g_tokens.menuTint.a; // HorizonStyle.menu_tint follows at once
}

const Fonts& fonts() {
    return g_fonts;
}

float scale() {
    return g_scale;
}

void setBundledFontReader(BundledFontReader reader) {
    g_bundledReader = reader;
}

void setSystemFontResolver(SystemFontResolver resolver) {
    g_systemResolver = resolver;
}

void setIconFontFile(const std::string& path) {
    g_iconFile = path;
}

namespace {
std::string g_productName = "HORIZON";
} // namespace

void setProductName(const char* name) { g_productName = (name && *name) ? name : "HORIZON"; }
const char* productName() { return g_productName.c_str(); }

namespace {
std::string g_productLabel = "Horizon Client";
} // namespace

void setProductLabel(const char* label) { g_productLabel = (label && *label) ? label : "Horizon Client"; }
const char* productLabel() { return g_productLabel.c_str(); }

void setFontFolder(const std::string& path) {
    g_fontFolder = path;
    if (!g_fontFolder.empty() && g_fontFolder.back() != '\\' && g_fontFolder.back() != '/') g_fontFolder += '\\';
}

namespace {

void addFonts(float scale) {
    g_scale = scale < 0.5f ? 0.5f : scale;
    const float s = g_scale;
    g_oversample = s >= kOneSampleFromScale ? 1 : 2;
    g_nameSlots.clear();
    // the slots, always in this order: body, bodyBold, title, small, mono, label, display
    if (g_theme == kThemeClassic) {
        // the fonts of 0.3: Segoe UI, the titles in Bahnschrift (the closest Windows font to Barlow Condensed)
        g_fonts.body = addFirst({[](float px) { return addSystem("segoeui.ttf", px); }}, 16.0f * s, true);
        g_fonts.bodyBold = addFirst({[](float px) { return addSystem("seguisb.ttf", px); }, [](float px) { return addSystem("segoeui.ttf", px); }},
                                    16.0f * s, true);
        g_fonts.title = addFirst({[](float px) { return addSystem("bahnschrift.ttf", px); }, [](float px) { return addSystem("seguisb.ttf", px); }},
                                 28.0f * s);
        g_fonts.small = addFirst({[](float px) { return addSystem("segoeui.ttf", px); }}, 13.0f * s, true);
        g_fonts.mono = addFirst({[](float px) { return addSystem("consola.ttf", px); }}, 14.0f * s);
        g_fonts.label = addFirst({[](float px) { return addSystem("segoeui.ttf", px); }}, 16.0f * s); // buttons and tabs: the body font
        g_fonts.display = addFirst({[](float px) { return addSystem("bahnschrift.ttf", px); }, [](float px) { return addSystem("seguisb.ttf", px); }},
                                   30.0f * s);
    } else if (g_theme == kThemeHost) {
        const auto text = [](float px) { return addBundled(hostTheme().font, px); };
        const auto bold = [](float px) { return addBundled(hostTheme().fontBold, px); };
        g_fonts.body = addFirst({text}, 16.0f * s, true);
        g_fonts.bodyBold = addFirst({bold}, 16.0f * s, true);
        g_fonts.title = addFirst({bold}, 26.0f * s);
        g_fonts.small = addFirst({text}, 13.5f * s, true);
        g_fonts.mono = addFirst({[](float px) { return addSystem("consola.ttf", px); }}, 14.0f * s);
        g_fonts.label = addFirst({bold}, 15.0f * s);
        g_fonts.display = addFirst({bold}, 30.0f * s);
    } else if (g_theme == kThemeExchange) {
        g_fonts.body = addFirst({[](float px) { return addSystem("segoeui.ttf", px); }}, 16.0f * s, true);
        g_fonts.bodyBold = addFirst({[](float px) { return addSystem("seguisb.ttf", px); }, [](float px) { return addSystem("segoeui.ttf", px); }},
                                    16.0f * s, true);
        g_fonts.title = addFirst({[](float px) { return addSystem("segoeuib.ttf", px); }, [](float px) { return addSystem("seguisb.ttf", px); }},
                                 26.0f * s);
        g_fonts.small = addFirst({[](float px) { return addSystem("segoeui.ttf", px); }}, 13.0f * s, true);
        g_fonts.mono = addFirst({[](float px) { return addSystem("consola.ttf", px); }}, 14.0f * s);
        g_fonts.label = addFirst({[](float px) { return addSystem("seguisb.ttf", px); }, [](float px) { return addSystem("segoeui.ttf", px); }},
                                 15.0f * s);
        g_fonts.display = addFirst({[](float px) { return addSystem("segoeuib.ttf", px); }, [](float px) { return addSystem("seguisb.ttf", px); }},
                                   30.0f * s);
    } else {
        g_fonts.body = addFirst({[](float px) { return addBundled("Barlow-Regular.ttf", px); },
                                 [](float px) { return addSystem("segoeui.ttf", px); }},
                                16.0f * s, true);
        g_fonts.bodyBold = addFirst({[](float px) { return addBundled("Barlow-SemiBold.ttf", px); },
                                     [](float px) { return addSystem("seguisb.ttf", px); }},
                                    16.0f * s, true);
        g_fonts.title = addFirst({[](float px) { return addBundled("BarlowCondensed-ExtraBoldItalic.ttf", px); },
                                  [](float px) { return addSystem("bahnschrift.ttf", px); }, [](float px) { return addSystem("seguisb.ttf", px); }},
                                 30.0f * s);
        g_fonts.small = addFirst({[](float px) { return addBundled("Barlow-Medium.ttf", px); },
                                  [](float px) { return addSystem("segoeui.ttf", px); }},
                                 13.5f * s, true);
        g_fonts.mono = addFirst({[](float px) { return addSystem("consola.ttf", px); }}, 14.0f * s);
        g_fonts.label = addFirst({[](float px) { return addBundled("BarlowCondensed-Bold.ttf", px); },
                                  [](float px) { return addSystem("bahnschrift.ttf", px); }, [](float px) { return addSystem("seguisb.ttf", px); }},
                                 17.0f * s);
        g_fonts.display = addFirst({[](float px) { return addBundled("BarlowCondensed-ExtraBoldItalic.ttf", px); },
                                    [](float px) { return addSystem("bahnschrift.ttf", px); }, [](float px) { return addSystem("seguisb.ttf", px); }},
                                   44.0f * s);
    }
    mergeFallbackExtra();
    ImGui::GetIO().FontDefault = g_fonts.body;
}

} // namespace

void loadFonts(float scale) {
    addFonts(scale);
}

void reloadFonts(float scale) {
    ImGuiIO& io = ImGui::GetIO();
    ImFontAtlas* atlas = io.Fonts;
    // keep the old ImFont objects: plugins may hold them (HorizonStyle::font_*), and io.FontDefault points at one
    ImVector<ImFont*> keep = atlas->Fonts;
    atlas->ClearInputData();
    atlas->ClearTexData();
    atlas->Fonts.clear(); // the objects stay alive in keep
    addFonts(scale);      // new fonts (this theme's), g_fonts points at them
    for (int i = 0; i < atlas->Fonts.Size; ++i) {
        ImFont* fresh = atlas->Fonts[i];
        if (i >= keep.Size) break; // more fonts than before: the extra ones are new objects
        ImFont* old = keep[i];
        old->~ImFont();
        new (old) ImFont(); // an empty font, filled by Build below
        for (ImFontConfig& c : atlas->ConfigData)
            if (c.DstFont == fresh) c.DstFont = old;
        atlas->Fonts[i] = old;
        ImFont** slots[] = {&g_fonts.body, &g_fonts.bodyBold, &g_fonts.title, &g_fonts.small, &g_fonts.mono, &g_fonts.label, &g_fonts.display,
                            &io.FontDefault};
        for (ImFont** s : slots)
            if (*s == fresh) *s = old;
        IM_DELETE(fresh);
    }
    // fewer fonts than before: the leftovers stay allocated (never freed while plugins may point at them)
    atlas->Build();
}

void applyStyle(float s) {
    g_scale = s < 0.5f ? 0.5f : s;
    s = g_scale;
    const Tokens& t = tokens();
    const bool exchange = exchangeShapes(t.theme);
    const bool classic = t.theme == kThemeClassic; // the ImGui style of 0.3, as it was
    const Rgba& title = exchange && t.header.a > 0.0f ? t.header : t.bg2;
    ImGuiStyle& st = ImGui::GetStyle();
    st = ImGuiStyle();

    // spacing scale 4 / 8 / 12 / 16 / 24 / 32
    st.WindowPadding = ImVec2(16.0f * s, 16.0f * s);
    st.FramePadding = ImVec2(12.0f * s, 8.0f * s);
    st.CellPadding = ImVec2(12.0f * s, 8.0f * s);
    st.ItemSpacing = ImVec2(12.0f * s, 8.0f * s);
    st.ItemInnerSpacing = ImVec2(8.0f * s, 4.0f * s);
    st.TouchExtraPadding = ImVec2(0.0f, 0.0f);
    st.IndentSpacing = 24.0f * s;
    st.ScrollbarSize = 12.0f * s;
    st.GrabMinSize = (classic ? 14.0f : exchange ? 10.0f : 6.0f) * s; // a slim grab: the value text in the middle stays readable

    st.WindowBorderSize = 1.0f;
    st.ChildBorderSize = 0.0f;
    st.PopupBorderSize = 1.0f;
    st.FrameBorderSize = exchange ? 1.0f : 0.0f; // Exchange: fields and buttons with a #585858 edge
    st.TabBorderSize = 0.0f;
    st.TabBarBorderSize = 0.0f; // the themed tab bars draw their own line or strip (ckui beginTabs)

    st.WindowRounding = t.radiusLg * s;
    st.ChildRounding = t.radius * s;
    st.FrameRounding = t.radiusSm * s;
    st.PopupRounding = t.radiusSm * s;
    st.ScrollbarRounding = exchange || classic ? 12.0f * s : 0.0f;
    st.GrabRounding = t.radiusSm * s;
    st.TabRounding = t.radiusSm * s;

    st.WindowTitleAlign = ImVec2(0.0f, 0.5f);
    st.ButtonTextAlign = ImVec2(0.5f, 0.5f);
    st.SeparatorTextBorderSize = 1.0f;

    ImVec4* c = st.Colors;
    c[ImGuiCol_Text] = col(t.text);
    c[ImGuiCol_TextDisabled] = col(t.muted);
    c[ImGuiCol_WindowBg] = col(t.bg);
    c[ImGuiCol_ChildBg] = ImVec4(0.0f, 0.0f, 0.0f, 0.0f);
    c[ImGuiCol_PopupBg] = col(t.bg2, 0.98f);
    c[ImGuiCol_Border] = exchange ? col(t.fieldBorder) : col(t.line);
    c[ImGuiCol_BorderShadow] = ImVec4(0.0f, 0.0f, 0.0f, 0.0f);
    c[ImGuiCol_FrameBg] = col(t.field);
    c[ImGuiCol_FrameBgHovered] = exchange ? col(t.surface2) : ImVec4(1.0f, 1.0f, 1.0f, 0.11f); // Classic: these two as well
    c[ImGuiCol_FrameBgActive] = exchange ? col(t.surface3) : ImVec4(1.0f, 1.0f, 1.0f, 0.15f);
    c[ImGuiCol_TitleBg] = col(title);
    c[ImGuiCol_TitleBgActive] = col(title);
    c[ImGuiCol_TitleBgCollapsed] = col(title, 0.8f);
    c[ImGuiCol_MenuBarBg] = col(t.bg2);
    c[ImGuiCol_ScrollbarBg] = ImVec4(0.0f, 0.0f, 0.0f, 0.0f);
    c[ImGuiCol_ScrollbarGrab] = ImVec4(1.0f, 1.0f, 1.0f, 0.14f);
    c[ImGuiCol_ScrollbarGrabHovered] = ImVec4(1.0f, 1.0f, 1.0f, 0.24f);
    c[ImGuiCol_ScrollbarGrabActive] = col(t.accent2, 0.85f);
    c[ImGuiCol_CheckMark] = col(classic ? t.accent2 : t.accent);
    c[ImGuiCol_SliderGrab] = col(t.accent);
    c[ImGuiCol_SliderGrabActive] = col(t.accent2);
    c[ImGuiCol_Button] = col(t.button);
    c[ImGuiCol_ButtonHovered] = col(t.buttonHover);
    c[ImGuiCol_ButtonActive] = col(t.buttonActive);
    c[ImGuiCol_Header] = col(t.accentGround);
    c[ImGuiCol_HeaderHovered] = exchange ? col(t.surface3) : classic ? col(t.accent, 0.28f) : col(t.rowHover);
    c[ImGuiCol_HeaderActive] = col(t.accent, 0.40f);
    c[ImGuiCol_Separator] = col(t.line);
    c[ImGuiCol_SeparatorHovered] = col(t.accent2, 0.6f);
    c[ImGuiCol_SeparatorActive] = col(t.accent2);
    c[ImGuiCol_ResizeGrip] = ImVec4(1.0f, 1.0f, 1.0f, 0.08f);
    c[ImGuiCol_ResizeGripHovered] = col(t.accent2, 0.6f);
    c[ImGuiCol_ResizeGripActive] = col(t.accent2);
    // plain ImGui tab bars (plugins that do not use ckui's): close to the themed ones
    c[ImGuiCol_TabHovered] = exchange ? col(t.surface3) : classic ? col(t.accent, 0.4f) : col(t.button);
    c[ImGuiCol_Tab] = exchange ? col(t.surface2) : classic ? col(t.button) : ImVec4(0.0f, 0.0f, 0.0f, 0.0f);
    c[ImGuiCol_TabSelected] = exchange ? col(t.surface3) : classic ? col(t.accent, 0.3f) : col(t.accentDeep, 0.85f);
    c[ImGuiCol_TabSelectedOverline] = col(t.accent);
    c[ImGuiCol_TabDimmed] = col(t.bg2);
    c[ImGuiCol_TabDimmedSelected] = col(t.surface);
    c[ImGuiCol_TabDimmedSelectedOverline] = col(t.accent, 0.5f);
    c[ImGuiCol_PlotLines] = col(t.accent2);
    c[ImGuiCol_PlotLinesHovered] = col(t.accent3);
    c[ImGuiCol_PlotHistogram] = col(t.accent);
    c[ImGuiCol_PlotHistogramHovered] = col(t.accent3);
    c[ImGuiCol_TableHeaderBg] = col(classic ? t.bg2 : t.surface2);
    c[ImGuiCol_TableBorderStrong] = col(t.line);
    c[ImGuiCol_TableBorderLight] = ImVec4(1.0f, 1.0f, 1.0f, 0.05f);
    c[ImGuiCol_TableRowBg] = ImVec4(0.0f, 0.0f, 0.0f, 0.0f);
    c[ImGuiCol_TableRowBgAlt] = ImVec4(1.0f, 1.0f, 1.0f, 0.025f);
    c[ImGuiCol_TextLink] = col(t.accent2);
    c[ImGuiCol_TextSelectedBg] = col(t.accent, 0.35f);
    c[ImGuiCol_DragDropTarget] = col(t.accent3);
    c[ImGuiCol_NavCursor] = col(t.accent2, 0.8f);
    c[ImGuiCol_NavWindowingHighlight] = ImVec4(1.0f, 1.0f, 1.0f, 0.5f);
    c[ImGuiCol_NavWindowingDimBg] = ImVec4(0.0f, 0.0f, 0.0f, 0.5f);
    c[ImGuiCol_ModalWindowDimBg] = ImVec4(0.0f, 0.0f, 0.0f, 0.55f);
    fillHorizonStyle(g_hstyle);
}

void fillHorizonStyle(HorizonStyle& o) {
    const Tokens& t = tokens();
    const float s = scale();
    o = HorizonStyle{};
    o.size = sizeof(HorizonStyle);
    o.accent = hc(t.accent);
    o.accent2 = hc(t.accent2);
    o.accent3 = hc(t.accent3);
    o.accent_ink = hc(t.accentInk);
    o.ok = hc(t.ok);
    o.warn = hc(t.warn);
    o.bad = hc(t.bad);
    o.bg = hc(t.bg);
    o.bg2 = hc(t.bg2);
    o.surface = hc(t.surface);
    o.card = hc(t.card); // ABI 1.10
    o.text = hc(t.text);
    o.text2 = hc(t.text2);
    o.muted = hc(t.muted);
    o.radius_sm = t.radiusSm * s;
    o.radius = t.radius * s;
    o.radius_lg = t.radiusLg * s;
    o.scale = s;
    o.font_body = g_fonts.body;
    o.font_title = g_fonts.title;
    o.font_mono = g_fonts.mono;
    o.theme = exchangeShapes(t.theme) ? HORIZON_THEME_EXCHANGE : t.theme == kThemeClassic ? HORIZON_THEME_CLASSIC : HORIZON_THEME_STADIUM;
    o.style_flags = t.upperLabels ? HORIZON_STYLE_UPPER_LABELS : 0u;
    o.accent_deep = hc(t.accentDeep);
    o.accent_ground = hc(t.accentGround);
    o.surface2 = hc(t.surface2);
    o.surface3 = hc(t.surface3);
    o.field = hc(t.field);
    o.field_border = hc(t.fieldBorder);
    o.line = hc(t.line);
    o.row = hc(t.row);
    o.row_selected = hc(t.rowSelected);
    o.button = hc(t.button);
    o.button_hover = hc(t.buttonHover);
    o.header_band = hc(t.headerBand);
    o.widget_bg = hc(t.widgetBg);
    o.widget_ghost = hc(t.widgetGhost);
    o.widget_you = hc(t.widgetYou);
    o.ahead = hc(t.ahead);
    o.behind = hc(t.behind);
    o.radius_pill = t.radiusPill * s;
    o.radius_widget = t.radiusWidget * s;
    o.skew = t.skew;
    o.font_label = g_fonts.label;
    o.font_bold = g_fonts.bodyBold;
    o.font_small = g_fonts.small;
    o.menu_tint = hc(t.menuTint);
    o.font_display = g_fonts.display;
    // menu_flags and menu_blur are the host's, set every frame (overlay.cpp)
}

const HorizonStyle* uiStyle() {
    // the scale or fonts may have changed since applyStyle (a plugin preview loads fonts later)
    if (g_hstyle.size == 0 || g_hstyle.font_body != g_fonts.body || g_hstyle.scale != g_scale) fillHorizonStyle(g_hstyle);
    return &g_hstyle;
}

} // namespace ui
} // namespace horizon
