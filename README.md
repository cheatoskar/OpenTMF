# OpenTMF

**TrackMania Nations Forever and United Forever, rebuilt from the engine up: the original physics, your own game files, eight times the frame rate. On Windows and on your phone.**

[![Latest release](https://img.shields.io/github/v/release/cheatoskar/OpenTMF?label=download)](https://github.com/cheatoskar/OpenTMF/releases/latest)
![Game](https://img.shields.io/badge/game-TMNF%20%7C%20TMUF-orange)
![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011%20%7C%20Android%209%2B-blue)
![Linux](https://img.shields.io/badge/Linux%20%7C%20macOS-builds%2C%20untested-lightgrey)
[![License](https://img.shields.io/badge/license-GPLv3-green)](LICENSE)

![C15-Speed at sunset: the car in the air over the stadium, rendered by OpenTMF](docs/images/race-stadium.jpg)

OpenTMF is a new client for TrackMania Nations/United Forever, written in Rust. The physics is the original one, bit for bit, through [ForeverValidator](https://github.com/Skycrafter-dev/ForeverValidator); tracks, cars, menus, fonts and sounds are read from the game you have installed. What is new is everything around it: a modern instanced renderer on Vulkan, Direct3D 12 or Metal, a physics thread that ticks at a fixed 100 Hz whatever the frame rate, and a port that runs the whole game on an Android phone.

**[Download the latest release](https://github.com/cheatoskar/OpenTMF/releases/latest)** · [Install](#install-windows) · [Android](#install-android) · [Features](#features) · [Compared with the original](#compared-with-the-original) · [Known gaps](#known-gaps) · [Build](#build-from-source)

> [!IMPORTANT]
> **No game data included.** You need your own install of TrackMania Nations Forever (free) or United Forever.
> OpenTMF never writes into the game folder or `Documents\TrackMania`, and it does not go online with Nadeo.

---

## Highlights

| | |
|---|---|
| **~8x the frame rate** | ~750 FPS at 1440p and over 1000 at 1080p on C15-Speed at full settings, where the original manages 81–97 FPS on the same PC (Ryzen 7 5700X, GTX 1080 Ti). |
| **Bit-exact physics** | 133 of 133 test replays finish on their original time to the millisecond. The replays OpenTMF saves are in the original format. |
| **The original game, not a remake** | Menus, HUD, tracks, cars, skins and translations come from your install. Nothing is redrawn or reinterpreted. |
| **In your pocket** | The full game on Android: touch controls, gamepads over USB or Bluetooth, tracks, replays and TMX links open straight from other apps. ~100 FPS on C15-Speed on a Snapdragon 8 Gen 3. |

![The original main menu with the 3D globe, loaded from the game's own menu files](docs/images/menu-main.jpg)

![C15-Speed: the last jump over the stadium, flags and evening sky behind it](docs/images/stadium-jump.jpg)

---

## Install (Windows)

1. Install TrackMania Nations Forever or United Forever, if you have not already.
2. Download **`opentmf-windows-x64.zip`** from the [latest release](https://github.com/cheatoskar/OpenTMF/releases/latest) and unpack it anywhere (not into the game folder).
3. Start **`OpenTMF.exe`**: the launcher checks that your game and the physics library are found, holds the settings (graphics, FPS limit, sound, keys and gamepad, paths) and starts the game with **Play**. `tmf-client.exe` starts the game directly with the saved settings. Your game is found on its own in `Program Files (x86)\TmUnitedForever` or `...\TmNationsForever`; anywhere else, set the path on the launcher's *Paths* page or see [Finding your game](#finding-your-game).

Needs a graphics card with Direct3D 12 or Vulkan. The Visual C++ runtime is included. Windows SmartScreen may warn because the files are not code-signed: *More info → Run anyway*. For the video export, put your own `ffmpeg` on the `PATH` or into the data folder.

---

## Install (Android)

<img src="docs/images/android-race.jpg" alt="OpenTMF on an Android phone: Stadium start with touch buttons for steering, gas, brake, respawn and restart" width="100%">

1. Download **`opentmf.apk`** from the [latest release](https://github.com/cheatoskar/OpenTMF/releases/latest) and install it (allow "Install unknown apps" for your browser or file manager). Start it once, then close it.
2. Copy your game files to the phone. The easy way: connect the phone by USB with USB debugging on and double-click **`Copy-to-Phone.cmd`** in the unpacked Windows zip. It finds your installs, lets you pick one (or type a path), checks it and copies `Packs` and `GameData` to `Android/data/opentmf.app/files/`. Put `opentmf.apk` next to it or in Downloads and it offers to install the app too. USB tethering is not needed; if `adb` is missing, it asks before downloading Google's platform tools.
3. Start OpenTMF.

Android 9 or newer, Vulkan or OpenGL ES 3. Other ways to copy, the controls and troubleshooting: **[docs/ANDROID.md](docs/ANDROID.md)**.

---

## Features

| | |
|---|---|
| **Environments** | All seven: Stadium, Island, Desert, Rally, Coast, Bay, Snow. The original lightmaps, sky domes and clouds, water, particles, sun shadows, bloom, day, sunset and night moods. |
| **Menus** | The original menus, read from the game's menu files: profiles with statistics, campaigns with medals, race, platform, stunts and puzzle modes, hot seat, options. In the language of your install (`Language=` in `Nadeo.ini`, 16 languages from the game's own translations), English otherwise. |
| **Racing** | Original HUD, ghosts, medals and records, keyboard and gamepad with rebindable keys, the original cameras. |
| **Replays** | Viewer and saving in the original `.Replay.Gbx` format, MediaTracker editor with time line, camera and effect blocks. |
| **Video** | MP4 export from the replay menu with the options of the original dialog: size, frame rate, Video HQ sample grid, motion blur, and the replay's engine sound and music mixed in. |
| **Editors** | Track editor (simple and advanced), car painter, track mod packs. |
| **TMX** | `tmtp://` links, track and replay downloads by number or page link, also from the share menu on Android. |
| **Finding the game** | Windows installs, Steam, and on Linux/macOS Wine, Lutris, Bottles, CrossOver and Steam/Proton prefixes. |

---

## Compared with the original

Same PC for both columns: Ryzen 7 5700X, GTX 1080 Ti.

| | Original (`TmForever.exe`) | OpenTMF |
|---|---|---|
| Frame rate, C15-Speed | 81–97 FPS, 1% low 55–64 | ~750 FPS at 1440p, over 1000 at 1080p (benchmark, full settings); somewhat lower in the full client |
| Bottleneck | One CPU thread submitting Direct3D 9 draws | Instanced rendering; physics on its own thread at a fixed 100 Hz |
| Graphics API | Direct3D 9 | Vulkan, Direct3D 12, Metal (wgpu) |
| Physics | Original | Identical (ForeverValidator), checked against real replays |
| Replays | `.Replay.Gbx` | Same format; TMX's replay validator reads them |
| Platforms | Windows (Linux through Wine) | Windows and Android; Linux and macOS build |
| Video export | AVI | H.264/AAC MP4 with sound, motion blur, any resolution |
| TMX "Play" button | Resolved by Nadeo's ManiaLink service | Paste or share the TMX page link instead |
| Online play | Yes | No |

**Benchmark details.** `render-bench` at 2560x1440, MSAA 8x, anisotropic 16x, post effects on, Vulkan, a fixed camera path, median of three runs: ~750 FPS on Stadium (C15-Speed replay), ~670 on Island (IslandA1). The original was measured in the game itself on C15-Speed over 60 s. On the phone (Snapdragon 8 Gen 3, full settings): ~100 FPS on C15-Speed, ~66 on BayA1.

---

## Screenshots

| | |
|---|---|
| ![Island: the start of IslandA1](docs/images/race-island.jpg) | ![Desert: the start of DesertA1](docs/images/race-desert.jpg) |
| ![Rally: the start of RallyA1](docs/images/race-rally.jpg) | ![Coast: the start of CoastA1](docs/images/race-coast.jpg) |
| ![Bay: the start of BayA1](docs/images/race-bay.jpg) | ![Snow: the start of SnowA1](docs/images/race-snow.jpg) |

All images rendered by OpenTMF from a local install. Game content © Nadeo/Ubisoft.

---

## Known gaps

- **No online play**, no Nadeo login. Saved replays carry no signature of the original executable and are not meant for official leaderboards.
- Missing pieces of the original: the colour choice of MediaTracker triangles; the puzzle editor does not save your solution yet.
- Outside Stadium the lighting still differs from the original in places (mainly night scenes and some lamp shadows).
- Tracks the original game never lit (for example downloaded tracks) use OpenTMF's own lightmap; at sunset it is still brighter than the original.
- Linux and macOS: physics bit-identical to Windows; the client was tested in a Linux and a macOS virtual machine, not yet on real hardware. The Linux package needs glibc 2.39 (Ubuntu 24.04 or newer). Android: tested on one phone.

Each gap is an [issue](https://github.com/cheatoskar/OpenTMF/issues?q=label%3A%22known+gap%22); reports with screenshots are welcome.

---

## Privacy

No account, no telemetry, no Nadeo servers. OpenTMF only goes online when you ask it to: TMX downloads (`tmnf.exchange`, `tmuf.exchange`) and the mod pack a track asks for. Settings, replays and videos stay in its own data folder.

---

## Build from source

Rust stable (edition 2024), CMake 3.24+, Ninja, a C++17 compiler, OpenSSL 3 and zlib. Step by step, including the Windows toolchain and the Android APK: **[docs/BUILDING.md](docs/BUILDING.md)**.

```sh
# Physics library (ForeverValidator + C shim)
bash scripts/build-fv.sh --fetch                  # Linux/macOS; output goes to $TMF_FV_DIST
# Windows: scripts\build-fv.ps1, see docs/BUILDING.md

# Client
export TMF_FV_DIST=<physics library folder>
cargo build --release -p tmf-client --features fv

# Video export tool
cargo build --release -p tmf-render --features video,fv --bin render-bench

# Check the physics against a replay from your install
cargo run --release -p replay-check -- "<game folder>/Packs" <replay>.Replay.Gbx
```

Linux also needs `libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev`.

### Finding your game

Order: command line, environment variables, `paths.toml` in the data folder, platform defaults.

| Setting | Variable | Default |
|---|---|---|
| Game `Packs` folder | `TMF_PACKS` (or `TMF_GAME_DIR`) | `Program Files (x86)\TmUnitedForever\Packs`, `...\TmNationsForever\Packs`; on Linux/macOS Wine, Lutris, Bottles, PlayOnLinux, CrossOver and Steam/Proton prefixes |
| Game user folder | `TMF_USER_DIR` | `Documents\TrackMania`, read only |
| Own data (settings, replays, videos) | `TMF_DATA_DIR` | `%LOCALAPPDATA%\tmnf-rust`, XDG data dir, `~/Library/Application Support` |
| Menu language | `TMF_LANG` | `Language=` in the install's `Nadeo.ini`, else English |
| `ffmpeg` | `TMF_FFMPEG` | `PATH` or the data folder |

### Repository layout

| Path | Content |
|---|---|
| `crates/tmf-client` | Game client: window, physics thread, input, camera |
| `crates/tmf-render` | Renderer (wgpu), `render-bench` (benchmark, screenshots, video) |
| `crates/tmf-menu`, `crates/tmf-ui` | Original menus and HUD |
| `crates/tmf-pak`, `crates/tmf-gbx` | Encrypted packs, GBX format |
| `cpp/fv_shim`, `crates/tmf-physics*` | C ABI around ForeverValidator, safe Rust wrapper |
| `crates/tmf-editor*`, `crates/tmf-media` | Track editor, MediaTracker |
| `crates/tmf-video` | Video export |
| `crates/tmf-android`, `third_party/cpal` | Android port, `cpal` with low-latency audio |
| `crates/replay-check`, `crates/corpus-check` | Physics verification |

---

## Contributing

Bug reports, comparisons with the original and pull requests are welcome: [CONTRIBUTING.md](CONTRIBUTING.md). Security issues: [SECURITY.md](SECURITY.md).

## Acknowledgements

- [ForeverValidator](https://github.com/Skycrafter-dev/ForeverValidator): the original physics, bit for bit.
- [trackmania-internals](https://github.com/cheatoskar/trackmania-internals): addresses, structures, file formats and engine notes of the Forever games (CC BY 4.0). OpenTMF uses it for the TMX API, class and option names, and material and light handling; findings made while building OpenTMF flow back there.
- [TMX](https://tmnf.exchange) for tracks and replays.

## License

GNU General Public License v3.0, see [LICENSE](LICENSE). Third-party components: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md). ForeverValidator is MIT-licensed, © its contributors.

Not affiliated with, endorsed or sponsored by Nadeo or Ubisoft. TrackMania is a trademark of Ubisoft Entertainment; the name is used only to describe compatibility.
