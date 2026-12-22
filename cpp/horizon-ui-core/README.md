# horizon-ui-core

The plugin UI frame of TM Horizon as a library of its own: the menu shell (tile grid, plugin pages, hotkeys, log,
about), the Horizon bar, toasts, panels and widgets (slots, snapping, layout mode, anchors, per-widget options), the
three themes (Stadium, Exchange, Classic), the scale rule and the font setup (Barlow + Lucide icons). Horizon Client
builds its menu from exactly this code, and OpenTMF uses the same files, so a plugin looks and sizes the same in both.

C++17 and Dear ImGui 1.91.5 only: no Direct3D, no Win32, no game code. Builds for Windows x86 (Horizon's `build.cmd`)
and x64, Linux and Android arm64 (CMake). MIT licence (`LICENSE`); the fonts keep their own licences (see below).

## Where it lives and why

I keep it as the folder `ui-core/` of the horizon-client repo, released with tags `ui-core-vX.Y.Z`
(first: `ui-core-v1.0.0`; `1.0.1` adds `setProductName`; `1.0.2` player-name glyphs and `setProductLabel`; `1.0.3` a smaller atlas at high scale; `1.0.4` the "fancy" letters of nicknames; `1.0.5` the same letters in headings; `1.0.6` Start always inside the window, the fullscreen menu over the widgets; see `CHANGELOG.md`), and not as a repo of its own:

- Horizon Client is the only place it is developed and tested today: the previews (`tests\ui_preview_standalone.cmd`,
  `tests\plugin_preview.cmd`), the host test with real screenshots and the plugin previews all run against it. A second
  repo would need its own copy of those or would be tested less.
- One change to the menu and the ABI header (`include/horizon_plugin.h`, whose `HorizonStyle` it fills) is one commit.
  With two repos the two would drift, and Horizon would need a submodule or a vendored copy of its own UI.
- OpenTMF takes a tagged state with `tools/vendor.py` (below) and records the commit. That is the same work for them
  either way.

If OpenTMF later changes the UI as often as I do, a repo of its own (with Horizon vendoring it back) is the better
split; the folder is built so that move is a `git subtree split` without code changes.

## Build

```
cmake -S ui-core -B build/ui-core -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build build/ui-core
ctest --test-dir build/ui-core
```

Target `horizon::ui_core` (static). It needs Dear ImGui 1.91.5: a target named `imgui` from the parent project, else
`HORIZON_UI_IMGUI_DIR` (default: `../third_party/imgui` here, `third_party/imgui` in a vendored copy). The ABI headers
come from `HORIZON_UI_ABI_INCLUDE` (default `../include` here, `abi/` in a vendored copy). Android:
`-DCMAKE_TOOLCHAIN_FILE=<ndk>/build/cmake/android.toolchain.cmake -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-26`.

`tests/ui_core_tests.cpp` checks the scale rule, anchors, fonts without any system font, and a headless frame with the
menu, the bar, a toast and a widget of a fake plugin. Horizon's own build compiles the same sources with
`/W4 /WX` for Windows x86.

## What the host gives it

The library draws; the host owns the window, the renderer backend, the settings file and the plugins.

| Hook | What | Horizon |
|---|---|---|
| `ui::setBundledFontReader(fn)` | bytes of a bundled font by file name (`lucide-subset.ttf`, `NotoFallback-Subset.ttf`, `Barlow-*.ttf`, `BarlowCondensed-*.ttf`) | RCDATA 120-126 of host.dll |
| `ui::setFontFolder(path)`, `ui::setIconFontFile(path)` | the same files from a folder when there is no reader | previews: `ui-core/fonts/` |
| `ui::setSystemFontResolver(fn)` | full path of a system font (`segoeui.ttf`, `seguisb.ttf`, `segoeuib.ttf`, `bahnschrift.ttf`, `consola.ttf`) or "" | default: `%WINDIR%\Fonts`; elsewhere none |
| `ui::setProductName(name)` | the name in the menu's logo slab, title line and section label; capitals as shown, nullptr/"" = `HORIZON` | not called (default) |
| `ui::setProductLabel(label)` | the host's name in the footer ("<label> <version>") and the first row of About; as it should read ("OpenTMF"); nullptr/"" = `Horizon Client`. The version is `Model::hostVersion` | not called (default) |
| `ui::setPanelHost(PanelHost)` | panel owners (opaque `PanelOwner*`), settings get/set, log, game state, layout mode, host flags, the guarded call into a plugin's draw function | `src/host/panels_glue.cpp` (SEH + ImGui stack repair) |
| `ui::panelsSetHudRects(rects, count)` | the areas the game's own display uses, in window pixels (`HudRect` = `OtmfHudRect`): widgets at their default place move beside them, moved ones stay | not called: every widget as before |
| `ui::Model`, `ui::Actions` | what the menu shows and what its buttons do, every frame | `src/host/overlay.cpp` |
| `Model::blurTex` | the blurred game behind the menu (optional) | `src/host/ui/ui_blur.cpp`, Direct3D 9 |

Without system fonts (Linux, Android) only the Stadium theme is complete (Barlow is bundled; its mono slot uses Dear
ImGui's own font). Exchange and Classic are made of Windows fonts: there every slot ends at Dear ImGui's own font,
which works but looks wrong. A host off Windows either offers only Stadium or maps the Windows names to look-alikes in
its resolver (Selawik for Segoe UI, Inconsolata for Consolas, a condensed sans for Bahnschrift).

## Scale rule (`horizon_ui/scale.h`)

```
base    = clamp(H / 1080, 1, 2)        H = height of the monitor the game is on (not the window)
content = ui.content_scale (80..125), 0 = auto: 90 at H >= 1440, else 100
user    = base x content / 100
scale   = fitScale(user, window w, window h, share)
          share: 95 % with the menu fullscreen, else ui.menu_size (60/70/80/90; auto 85, 80 at H >= 1440);
          windows under 1000x700 get 96 %. The menu needs 880 x 560 at scale 1; the scale goes down in steps of
          0.05 until it fits, never below min(0.8, user).
```

`ui::displayScale(monitorH, windowW, windowH, contentSetting, menuSizeSetting, menuFullscreen)` does all of it.
`scale` is what goes into `HorizonStyle.scale`, `ui_metrics.scale` and the fonts' size.

## Settings keys (`horizon_ui/host_keys.h`)

The keys the UI reads and writes in the host's settings file, with their values. A host keeps these names, so a setup
copied between Horizon and OpenTMF looks the same: `ui.theme`, `ui.content_scale`, `ui.menu_size`, `ui.menu_mode`,
`ui.blur`, `ui.background`, `ui.icon_alt`, `ui.welcomeDone`, `ui.welcomeVersion`, `widgets.opacity`, `menu.opacity`,
`bar`, `toasts.dnd`, `toasts.hold`, and per plugin `plugin.<id>.enabled`, `panel.<id>.<key>` (+ `.bg`, `.video`,
`.photo`), `pwin.<id>`, `hotkey.<owner>.<action>`.

## Fonts (`fonts/`)

- Barlow Regular, Medium, SemiBold and Barlow Condensed Bold, ExtraBold Italic: SIL OFL 1.1 (`OFL-Barlow.txt`),
  unchanged from google/fonts, hashes in `SHA256SUMS`.
- `NotoFallback-Subset.ttf`: the glyphs of player names that Barlow lacks (Greek, Cyrillic, Latin Extended-A/B/C/D and
  additional, IPA, modifier letters, small capitals and phonetic letters, super/subscripts, Hebrew, Thai, Devanagari,
  arrows, geometric shapes, symbols such as stars and suits, dingbats, hiragana and katakana, fullwidth and halfwidth
  forms), 3171 codepoints, 379 KB. A subset of Noto Sans, Noto Sans Symbols, Noto Sans Symbols 2, Noto Sans JP, Noto
  Sans Hebrew, Noto Sans Thai and Noto Sans Devanagari (SIL OFL 1.1, `OFL-Noto.txt`), made by
  `tools/make_fallback_font.py` and merged behind the body, bold and small fonts of every theme (not the titles and
  labels). The blocks come from a sample of 223 in-game nicknames of TMX replays. No kanji, Hangul or Arabic (several MB);
  those still show `?`. No shaping: Thai and Devanagari marks sit next to their letter, Hebrew runs left to right. A host
  without the file loses only these glyphs.
- Letters outside the Basic Multilingual Plane (mathematical bold/script/fraktur A-Z, squared and negative circled
  letters, regional indicators) cannot be drawn: Dear ImGui here has 16-bit characters. `ck::stripCodes` (`ckui.h`), which
  every name passes through, turns them into their plain letter (`ck::plainLetter`).
- Atlas size (Stadium, no system fonts, one byte per pixel): 2048 x 2048 at scale 1, 1024 x 2048 at 1.25, 2048 x 2048 at
  1.67, 2048 x 4096 at 2.5. From scale 1.25 the glyphs have one sample per pixel instead of 2 x 2; `tests/ui_core_tests.cpp`
  prints the sizes and fails above 2048 x 4096.
- `lucide-subset.ttf`: a subset of Lucide 1.62.0 made by `tools/make_icon_font.py` (repo root), ISC
  (`LICENSE-Lucide.txt`). The codepoints are the `HZ_ICON_*` of `include/horizon_imgui.h`.

A host that ships the library ships these files with their licence texts.

## Vendoring

```
python -I ui-core/tools/vendor.py <dest> [--with-imgui]
```

`include/horizon_ui/otmf_icons.h` (the `OTMF_ICON_*` names OpenTMF uses, same values as `HZ_ICON_*`) is generated by
`python -I ui-core/tools/gen_otmf_icons.py` from the list in `include/horizon_imgui.h`; `--check` fails when it is out of date
(run by ctest and `tests\run_tests.cmd`), and `vendor.py` refuses to copy a stale one.

Copies the library, the two ABI headers (`abi/`) and the fonts to `<dest>` and writes `VENDORED.txt` with the commit
and tag. Change things here, not in the copy.

## Not in it

The Direct3D 9 parts (blur, ImGui backend), the window procedure and input gating, plugin loading, the game adapters,
the TM Horizon bridge and the setup import/export stay in Horizon Client. They are the host's job.
