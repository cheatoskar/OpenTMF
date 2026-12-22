# Changelog

## 1.0.6

- First-start screen: Start always stands at the bottom of the window. On a small window (1280x720 on a 1080p monitor,
  1600x900 on a 1440p one) the cards took two rows and pushed Start below the edge; Esc closed the screen, but it came
  back with every press of the menu key, so the menu could not be reached. The cards above Start now get smaller (down to
  60 %) and scroll where that is not enough. A window with room for the full cards beside each other looks as before.
  `MenuMetrics` has three new fields for the tests (`start`, `cards`, `lastCard`).
- The fullscreen menu lies over the race's HUD. Widgets and the windows a plugin draws for the race itself (TMVS' split
  times) were above it at their places: over the mod list, where they took the clicks of its switches, and over the close
  button. Now they are under the menu's glass while it is open, and every click is the menu's. Widgets are moved in layout
  mode. As before: the menu as a window (the HUD is above it and can be dragged), popped-out panels and free plugin
  windows. Nothing to change in a host.
- A new ImGui context (a host that makes a second one) shows the menu at once; it stayed invisible for as long as the old
  one had run.
- Tests: widget, plugin window and free window with the fullscreen menu, the window menu and the menu closed.
- Tests: the first-start screen in 18 window sizes (320x240 to 3840x2160, phones upright and across) and three themes:
  Start inside the window and clickable, the last card reachable.
- Plugin pages: a panel's tab keeps its plain name while the panel is open as a window. The added "(window)" cut the name off on
  pages with many tabs (WR Hunter: "SPLITS..."); the switches at the top of the page already show which windows are open.

## 1.0.5

- Map names in headings: the title font (Barlow Condensed) has no fallback glyphs, so stars, Greek, Cyrillic, kana or
  "fancy" letters of a map name drew as `?`. New in `ckui.h`: `ck::mixedText`, `ck::mixedWidth` and `ck::titleItem` take
  the characters the font lacks from the bold font, with capitals of the same height and on the same baseline, slanted
  and a little bolder next to the italic title font. `ck::drawWidgetTitle` uses it; so do WR Hunter's map headings and
  the map page of TMX Browser.
- The atlas is the one of 1.0.4 (same fonts, same ranges, same size at every scale): the title font with the fallback
  would need about 3000 glyphs at 30 px more. A name the title font has completely is drawn with the same call as
  before, so the desktop previews without such letters are the same pixels.
- Widgets beside the game's own display: new `panelsSetHudRects(rects, count)` (`panels.h`). The host hands in the areas
  its display uses (`HudRect` in `hud_place.h`, laid out like OpenTMF's `OtmfHudRect`); widgets still at their default
  place move to the nearest free place and back once theirs is free. Widgets the player moved stay, one without room
  stays, small changes move nothing. The place in the settings stays the default place; `panel.<plugin>.<key>.auto`
  notes that the player has not moved it, only for a host that makes the call (an entry without it counts as moved).
  Never called (Horizon Client): places and settings as before.
- Tests: the 34 name glyphs in a title, vertices of a plain name unchanged, run widths, baseline; `placeOffHud`, widgets
  beside an area that changes, comes and goes, moved by the player, after a restart, in layout mode.
- `fonts/SHA256SUMS`: the checksum of `OFL-Noto.txt` was the one of a CRLF checkout; now of the file in git (LF).
  `fonts/.gitattributes` keeps the licences and the list at LF, in a vendored copy too: `sha256sum -c SHA256SUMS` passes.

## 1.0.4

- Player names with "fancy" letters: `fonts/NotoFallback-Subset.ttf` now also has Hebrew, Thai, Devanagari, IPA,
  modifier letters, phonetic extensions (small capitals, modifier letters such as superscript a), all super- and
  subscripts, Latin Extended-C/D, halfwidth katakana and the letters of Latin Extended-A/B that Barlow lacks (kra,
  L with middle dot, G with stroke). Merged into the body, bold and small fonts of every theme. 1834 to 3171 codepoints,
  265 KB to 379 KB. Sources: Noto Sans Hebrew, Thai and Devanagari added (SIL OFL 1.1, `fonts/OFL-Noto.txt`).
  Chosen from a sample of 223 in-game nicknames of TMX replays (TMNF and TMUF): 147 have characters past ASCII; Cyrillic
  96, Latin-1 80, Greek 52, Thai 38, Hebrew 36, Devanagari 28 names. With 1.0.4, 219 of the 223 draw without `?`; the
  other four have kanji or Hangul (several MB of glyphs, left out).
- Letters outside the Basic Multilingual Plane (mathematical bold, script, fraktur, double-struck A-Z and digits,
  squared and negative circled letters, regional indicators) cannot be drawn with the 16-bit characters of this Dear
  ImGui build (`IMGUI_USE_WCHAR32` would change the ImGui layout every plugin shares). `ck::stripCodes` now turns them
  into their plain letter (new `ck::plainLetter`).
- `ck::stripCodes` follows the game's rules: a colour is 1 to 3 hex digits (before: always 3 characters), `$l[link]`,
  `$h[..]`, `$p[..]` drop the link target, and a code never cuts a UTF-8 character in half (before: `$` before a
  multi-byte letter left broken bytes that drew as `?`).
- The atlas keeps the 1.0.3 limits; the new glyphs are packed after all others, so the desktop draws the same pixels as
  with 1.0.3 (all UI previews compared). Stadium without system fonts, Alpha8: scale 1.0 2048 x 2048, 1.25 1024 x 2048,
  1.67 and 2.0 2048 x 2048, 2.5 2048 x 4096 (2823 of 4096 rows used).
- Tests: 34 name glyphs (15 before) in body, bold and small; `ck::stripCodes` cases.

## 1.0.3

- Smaller font atlas at high scale (phones): from scale 1.25 the fonts are rasterised with one sample per pixel
  (oversampling 1 x 1 instead of 2 x 2). At that size the extra samples are not visible, and they made the atlas four
  times larger. Same glyphs as 1.0.2, player names included. Stadium theme without system fonts, Alpha8:

  | Scale | 1.0.2 | 1.0.3 |
  |---|---|---|
  | 1.0 (desktop 1080p) | 2048 x 2048, 4 MB | unchanged, the same bytes |
  | 1.2 (desktop 1440p) | 2048 x 4096, 8 MB | unchanged |
  | 1.25 (phone, 1080p) | 2048 x 4096, 8 MB | 1024 x 2048, 2 MB |
  | 1.67 (phone, 1440p) | 2048 x 4096, 8 MB | 2048 x 2048, 4 MB |
  | 1.8 (desktop 2160p) | 4096 x 4096, 16 MB | 2048 x 2048, 4 MB |
  | 2.5 (phone, 2160p) | 4096 x 8192, 32 MB | 2048 x 4096, 8 MB |

  Below 1.25 nothing changes: the Horizon Client at 1080p and 1440p draws the same pixels as with 1.0.2.
- `tests/ui_core_tests.cpp` builds the atlas at these scales, prints size, glyph count and a hash of the pixels, and
  fails when an atlas is larger than 2048 x 2048 at scale 1 or 2048 x 4096 above, or a name glyph is missing.

## 1.0.2

- Player names: the fonts now take Latin Extended-B, Vietnamese and the rest of what Barlow has (before: Latin-1 and
  a few punctuation signs, so "?" for letters like the stroked l or D). Greek, Cyrillic, symbols (stars, suits, arrows)
  and kana come from the new `fonts/NotoFallback-Subset.ttf`, merged behind the body, bold and small fonts of every
  theme. The Exchange and Classic themes (Segoe UI) get Greek and Cyrillic from the system font as well.
  Atlas in the Stadium theme at scale 1: 1024 x 2048 before, 2048 x 2048 now (2 MB to 4 MB as one byte per pixel).
  Without the file nothing breaks: those glyphs stay missing.
- New `ui::setProductLabel(label)` / `productLabel()`: the host's name in the footer ("Horizon Client 0.3.1") and
  the first row of About. Default `Horizon Client`.
- Hosts that supply bundled fonts through `setBundledFontReader` add `NotoFallback-Subset.ttf` (Horizon: RCDATA 126).
- `fonts/OFL-Noto.txt`, `tools/make_fallback_font.py`; font tests in `tests/ui_core_tests.cpp`.

## 1.0.1

- `ui::setProductName`; MIT licence file; `tools/vendor.py` works across drives.

## 1.0.0

- The plugin UI frame moved out of the host into `ui-core/`.
