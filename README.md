# OpenTMF

**TrackMania Nations & United Forever in a new engine: made to look, drive and time like the original, at 8 to 10 times the frame rate. Open source, written in Rust, for Windows and Android, with experimental packages for Linux and macOS.**

[![Latest release](https://img.shields.io/github/v/release/cheatoskar/OpenTMF?label=download)](https://github.com/cheatoskar/OpenTMF/releases/latest)
![Game](https://img.shields.io/badge/game-TMNF%20%7C%20TMUF-orange)
![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011%20%7C%20Android%209%2B-blue)
![Linux](https://img.shields.io/badge/Linux%20%7C%20macOS-experimental-lightgrey)
[![License](https://img.shields.io/badge/license-GPLv3-green)](LICENSE)

![C15-Speed at sunset: the car in the air beside the grandstand, rendered by OpenTMF](docs/images/race-stadium.jpg)

OpenTMF comes as two programs in one download, and the launcher switches between them:

| | |
|---|---|
| **Original** | The game as you know it, plus comfort: search in the track lists, splits against your own best, saved attempts, split-screen, free keys. No mods inside. |
| **Mods** | The same game with game modes, plugins, shader packs, campaigns and servers of your own. Settings and records are kept apart from Original. |

![The launcher in Original: Play, the tracks driven last and their medals (sample data)](docs/images/launcher-original.jpg)

A fresh install starts as **Original**. OpenTMF is a replacement for the original game client, and the aim is the same game: the original physics bit for bit, through [ForeverValidator](https://github.com/Skycrafter-dev/ForeverValidator), and the original tracks, cars, menus, fonts and sounds, read from the game you have installed. What is new is underneath: a renderer for current graphics cards, physics on its own thread, and support for more than Windows. It is not finished; what still differs from the original is listed under [Known gaps](#known-gaps).

**[Download v0.5.0 (pre-release)](https://github.com/cheatoskar/OpenTMF/releases/tag/v0.5.0)** · [Latest stable version](https://github.com/cheatoskar/OpenTMF/releases/latest) · [Install](#install-windows) · [Android](#install-android) · [Compared with the original](#compared-with-the-original) · [Features](#features) · [Records and ghosts](#records-and-ghosts) · [Known gaps](#known-gaps) · [Optional extras](#optional-extras) · [Build](#build-from-source)

> [!IMPORTANT]
> **No game data included.** You need your own install of TrackMania Nations Forever (free) or United Forever.
> OpenTMF never writes into the game folder or `Documents\TrackMania`, and it does not go online with Nadeo.
>
> **No Competition Patch.** OpenTMF does not support the TMNF Competition Patch. Official Nadeo tracks can be played, but replays driven on them in OpenTMF are currently not supported as official records, for example where the patch is required for an upload.

---

## Highlights

| | |
|---|---|
| **The original game, not a remake** | Menus, HUD, tracks, cars, skins and translations come from your install. Nothing is redrawn. |
| **Bit-exact physics** | All 380 replays that come with the campaigns of Nations, United and StarTrack open and finish on their original time to the millisecond. 263 are driven again from their inputs, 113 are shown from their recording because they are older than the current physics or hold no inputs, and four leave their recording by a rounding step and [follow it from there](https://github.com/cheatoskar/OpenTMF/issues/20). The replays OpenTMF saves are in the original format. |
| **8 to 10 times the frame rate** | ~750 FPS at 1440p on C15-Speed at full settings, over 1000 at 1080p, where the original manages 81 to 97 on the same PC ([details](#compared-with-the-original)). |
| **Multithreaded** | The original engine runs its main loop on one CPU thread. Here physics runs on its own thread at a fixed 100 Hz whatever the frame rate; track loading, sound and lightmaps have theirs. |
| **Quick to start** | No installer. The main menu is there in about two seconds (measured on a Ryzen 7 5700X; the very first start prepares shaders and takes longer). |
| **Windows, Android, Linux, macOS** | One code base on Vulkan, Direct3D 12 and Metal. Windows is the main platform, and the Android app plays the same game. Linux and macOS are experimental: their packages are built in CI and ran in virtual machines; [testers with real hardware are wanted](https://github.com/cheatoskar/OpenTMF/issues/7). |
| **On your phone** | The full game on Android: touch controls, gamepads over USB or Bluetooth, tracks, replays and TMX links open straight from other apps. ~100 FPS on C15-Speed on a Snapdragon 8 Gen 3. |

![The original main menu with the 3D globe, loaded from the game's own menu files](docs/images/menu-main.jpg)

![C15-Speed: the car on a banked wall in the evening sun](docs/images/stadium-wall.jpg)

---

## Install (Windows)

1. Install TrackMania Nations Forever or United Forever, if you have not already.
2. Download **`opentmf-windows-x64.zip`** from the [v0.5.0 pre-release](https://github.com/cheatoskar/OpenTMF/releases/tag/v0.5.0) and unpack it anywhere (not into the game folder).
3. Start **`OpenTMF.exe`**: the launcher checks that your game and the physics library are found, holds the settings (graphics, FPS limit, sound, keys and gamepad, paths) and starts the game with **Play**. The switch at the top right chooses between *Original* and *Mods*. Without the launcher, `tmf-client.exe` starts Original and `tmf-client-mods.exe` starts Mods. Your game is found on its own where its installer put it, in the usual folders on every internal drive, and in Steam; anywhere else, set the path on the launcher's *Paths* page or see [Finding your game](#finding-your-game).

Needs a graphics card with Direct3D 12 or Vulkan. The Visual C++ runtime is included. Windows SmartScreen may warn because the files are not code-signed: *More info → Run anyway*. For the video export, put your own `ffmpeg` on the `PATH` or into the data folder.

---

## Install (Android)

<img src="docs/images/android-race.jpg" alt="OpenTMF on an Android phone: Stadium start with touch buttons for steering, gas, brake, respawn and restart" width="100%">

1. Download **`opentmf.apk`** from the [v0.5.0 pre-release](https://github.com/cheatoskar/OpenTMF/releases/tag/v0.5.0) and install it (allow "Install unknown apps" for your browser or file manager). Start it once, then close it.
2. Copy your game files to the phone. The easy way: connect the phone by USB with USB debugging on and double-click **`Copy-to-Phone.cmd`** in the unpacked Windows zip. It finds your installs, lets you pick one (or type a path), checks it and copies `Packs` and `GameData` to `Android/data/opentmf.app/files/`. Put `opentmf.apk` next to it or in Downloads and it offers to install the app too. USB tethering is not needed; if `adb` is missing, it asks before downloading Google's platform tools.
3. Start OpenTMF.

Android 9 or newer, Vulkan or OpenGL ES 3. Other ways to copy, the controls and troubleshooting: **[docs/ANDROID.md](docs/ANDROID.md)**.

---

## Install (Linux and macOS, experimental)

Both build in CI and ran in a virtual machine, not yet on real hardware. Download **`opentmf-linux-x64.tar.gz`** (Intel/AMD) or **`opentmf-macos-arm64.tar.gz`** (Apple Silicon) from the [v0.5.0 pre-release](https://github.com/cheatoskar/OpenTMF/releases/tag/v0.5.0) and unpack it anywhere, or [build from source](#build-from-source). The Linux package needs glibc 2.39 (Ubuntu 24.04 or newer). Your game is looked for in Wine, Lutris, Bottles, CrossOver and Steam/Proton prefixes, see [Finding your game](#finding-your-game). [Reports from real hardware](https://github.com/cheatoskar/OpenTMF/issues/7) are welcome.

---

## Features

| | |
|---|---|
| **Environments** | All seven: Stadium, Island, Desert, Rally, Coast, Bay, Snow. The original lightmaps, sky domes and clouds, water, particles, sun shadows, bloom, day, sunset and night moods. |
| **Menus** | The original menus, read from the game's menu files: profiles with statistics, campaigns with medals, race, platform, stunts and puzzle modes, hot seat, options. In the language of your install (`Language=` in `Nadeo.ini`, 16 languages from the game's own translations), English otherwise. |
| **Split-screen** | 2 to 4 players on one PC: Time Attack, Laps and Rounds with the original rules, keyboard or gamepad and own keys per player. |
| **Racing** | Original HUD, ghosts, medals and records, keyboard and gamepad with rebindable keys, the original cameras. More: [Records and ghosts](#records-and-ghosts). |
| **Lists** | Search and sorting in the track and replay lists. |
| **Replays** | Viewer and saving in the original `.Replay.Gbx` format, MediaTracker editor with time line, camera and effect blocks. |
| **Video** | MP4 export from the replay menu with the options of the original dialog: size, frame rate, Video HQ sample grid, motion blur, and the replay's engine sound and music mixed in. |
| **Editors** | Track editor (simple and advanced), car painter, track mod packs. Beta: a coding agent such as Claude Code builds Stadium tracks for you, set up in the launcher under *Settings*, *Map-MCP* ([guide](docs/MAP-MCP.md)). |
| **TMX** | `tmtp://` links, track and replay downloads by number or page link, also from the share menu on Android. |
| **Friends** | Own servers for up to 32 players, no account: [docs/SERVER.md](docs/SERVER.md). |
| **Finding the game** | Windows installs, Steam, and on Linux/macOS Wine, Lutris, Bottles, CrossOver and Steam/Proton prefixes. |

---

## Compared with the original

| | Original (`TmForever.exe`) | OpenTMF |
|---|---|---|
| **Physics** | Original | Identical (ForeverValidator), checked against real replays; on its own thread at a fixed 100 Hz |
| **Graphics** | Direct3D 9, one CPU thread submits the draws | Vulkan, Direct3D 12 or Metal, instanced rendering. The original look; improved visuals and shader packs only in Mods. Outside Stadium the light still differs in places |
| **Frame rate, C15-Speed** | 81–97 FPS, 1% low 55–64 | ~750 FPS at 1440p, over 1000 at 1080p (benchmark, full settings); somewhat lower in the full client |
| **Menus** | Original | The same menus, read from your install, with search and sorting in the lists; a launcher for settings, mods and servers |
| **Replays and ghosts** | `.Replay.Gbx`; four opponents at once | Same format, TMX's replay validator reads them; up to eight opponents at once, splits against your own best, every attempt kept if you like. |
| **Official records** | Replays count for official leaderboards | No: saved replays carry no signature of the original executable |
| **Competition Patch** | Available for TMNF | Not supported |
| **Editor** | Simple and Advanced, puzzle editor, car painter | The same; Mods has a third one with own 3D models, free placing, areas, larger maps and moving parts. These additions only work in OpenTMF |
| **MediaTracker and video** | MediaTracker, AVI export | MediaTracker with time line, camera and effect blocks; ghosts of other replays, or all attempts on a track at once; videos and screenshots of a clip. H.264/AAC MP4 with sound, motion blur, any resolution |
| **Split-screen** | No split-screen race for several players at one PC | 2 to 4 players: Time Attack, Laps and Rounds |
| **Online and servers** | Official servers, community servers, player accounts | OpenTMF servers only, up to 32 players, no account. No connection to Nadeo or to servers of the original |
| **Input** | Keyboard, gamepad | Keyboard, gamepad, touch on Android; own keys for each player and each gamepad |
| **Mods** | Track mods and skins; others only by changing the running game | Track mods and skins too; everything else in a program of its own, through an open interface with declared rights |
| **Platforms** | Windows (Linux through Wine) | Windows, Android; Linux and macOS experimental |
| **TMX** | "Play" button through Nadeo's ManiaLink service | Paste or share the page link, `tmtp://` links, or the [TMX Browser](docs/MODS.md#tmx-browser) in the game. Some tracks made with TMUnlimiter do not load |

Frame rates: same PC for both columns, Ryzen 7 5700X, GTX 1080 Ti.

**Benchmark details.** `render-bench` at 2560x1440, MSAA 8x, anisotropic 16x, post effects on, Vulkan, a fixed camera path, median of three runs: ~750 FPS on Stadium (C15-Speed replay), ~670 on Island (IslandA1). The original was measured in the game itself on C15-Speed over 60 s. On the phone (Snapdragon 8 Gen 3, full settings): ~100 FPS on C15-Speed, ~66 on BayA1.

---

## Screenshots

![Sixteen moments from replays in all seven environments: Coast, Desert, Island, Bay, Snow, Rally and Stadium](docs/images/gallery.jpg)

All images rendered by OpenTMF from a local install: replays of the game seen from a free camera, with motion blur as in the video export and paint jobs that come with the game. Game content © Nadeo/Ubisoft.

---

## Records and ghosts

- **Up to eight opponents** at once, chosen before the start. A replay dropped onto the window races along. `O` shows or hides them.
- **Splits against your own best run** at every checkpoint, also when opponents run along (off by default; the original compares with the first opponent).
- **A counter of attempts** under the track name (off by default).
- **Save every attempt**, unfinished ones too, up to 1000 for a track (off by default). In split-screen each player's, on servers your own; not in Car Football.
- **Autosaves** in a folder for each track, or all in one; switching sorts the files that are there.
- **The *Tracks* page** of the launcher lists every track with your best time and medal.

Splits, attempts and autosaves are set in the launcher under *Settings*, *Racing*. Counting attempts works in races alone, not on servers or in split-screen. Attempts with a game mode, in split-screen or on a server carry "(Mod)" in their name and no valid time, in split-screen also the seat ("P2"). Replays go into OpenTMF's own data folder, never into that of TrackMania.

---

## Known gaps

- **No connection to the official servers**, no Nadeo login: online races run on [OpenTMF servers](docs/SERVER.md) you or your friends host. Saved replays carry no signature of the original executable and are not meant for official leaderboards.
- No support for the Competition Patch.
- Servers are a preview, and so are all [optional extras](#optional-extras).
- Android: tested on one phone.
- MediaTracker: all cars have the standard paint, in its videos too, and only the car of the replay is heard.
- Track editor: freshly painted water has fine dark dots at its far edge.
- Servers: tested in local networks; opening the port on the router only against simulated routers.
- Outside Stadium the lighting still differs from the original in places (mainly night scenes and some lamp shadows).
- Tracks the original game never lit (for example downloaded tracks) use OpenTMF's own lightmap; at sunset it is still brighter than the original.
- Some tracks made with TMUnlimiter do not load.
- Highlands cannot be driven yet. Its campaign and tracks are not listed.
- Linux and macOS are experimental: physics bit-identical to Windows; the client was tested in a Linux and a macOS virtual machine, not yet on real hardware. The Linux package needs glibc 2.39 (Ubuntu 24.04 or newer).

Most gaps have an [issue](https://github.com/cheatoskar/OpenTMF/issues?q=label%3A%22known+gap%22); reports with screenshots are welcome.

---

## Optional extras

Everything here belongs to **Mods**, a program of its own with its own settings and records. Original does not contain it, does not list servers with game modes, and leaves a server that changes to one. In Mods everything is off until you switch it on, and times driven with a game mode never count as records.

> **Unfinished.** These are first versions. Rules, settings and track formats still change.

![Portals: the car comes out of the orange portal while its rear is still going into the blue one](docs/images/portals.jpg)

- **[Mods and plugins](docs/MODS.md):** game modes, plugins and the shader pack TM Vibrant Shaders, with pictures, keys and settings.
- **[The *OpenTMF* track editor](docs/EDITOR.md):** a third editor beside *Simple* and *Advanced*.
- **[Campaigns of your own](docs/CAMPAIGNS.md)** from a folder with tracks.
- **[Make a mod](CONTRIBUTING.md#make-a-mod).** Ideas are welcome as an [issue](https://github.com/cheatoskar/OpenTMF/issues/new/choose).

---

## Privacy

No account, no telemetry, no Nadeo servers. OpenTMF goes online for TMX downloads (`tmnf.exchange`, `tmuf.exchange`), the music, signs and texture packs a track names by address (can be turned off), and the update check on `github.com` when it starts (can be turned off). The launcher's Mods page reads the plugin list from `hub.tm-horizon.com`; with a mod switched on, the launcher also checks it for mod updates (can be turned off). A mod with the network right contacts the addresses listed in its rights. *Play Online* asks the public list of servers, if one is set, and the servers you open or join. Settings, replays and videos stay in its own data folder.

---

## Build from source

Rust stable (edition 2024), CMake 3.24+, Ninja, a C++17 compiler, OpenSSL 3 and zlib. Step by step, including the Windows toolchain and the Android APK: **[docs/BUILDING.md](docs/BUILDING.md)**.

```sh
# Physics library (ForeverValidator + C shim)
bash scripts/build-fv.sh --fetch                  # Linux/macOS; output goes to $TMF_FV_DIST
# Windows: scripts\build-fv.ps1, see docs/BUILDING.md

# Client: Original, then Mods. Two calls, for cargo joins the features of what it builds together.
export TMF_FV_DIST=<physics library folder>
cargo build --release -p tmf-client --features fv
cargo build --release -p tmf-client-mods --features fv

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
| `crates/tmf-client` | Game client: window, physics thread, input, camera (Original) |
| `crates/tmf-client-mods` | The same source with the mods |
| `crates/tmf-launcher` | Launcher |
| `crates/tmf-render` | Renderer (wgpu), `render-bench` (benchmark, screenshots, video) |
| `crates/tmf-menu`, `crates/tmf-ui` | Original menus and HUD |
| `crates/tmf-pak`, `crates/tmf-gbx` | Encrypted packs, GBX format |
| `cpp/fv_shim`, `crates/tmf-physics*` | C ABI around ForeverValidator, safe Rust wrapper |
| `crates/tmf-editor*`, `crates/tmf-media` | Track editor, MediaTracker |
| `crates/tmf-video` | Video export |
| `crates/tmf-plugins`, `cpp/otmf_host`, `docs/plugin-api` | Plugin host and its interface |
| `crates/tmf-shaderpack` | Shader packs |
| `crates/tmf-android`, `third_party/cpal` | Android port, `cpal` with low-latency audio |
| `crates/replay-check`, `crates/corpus-check` | Physics verification |

---

## Contributing

Contributions are more than welcome, above all comparisons with the original, bug reports, code, and tests on Linux, macOS and other phones. [CONTRIBUTING.md](CONTRIBUTING.md) explains how to start. Security issues: [SECURITY.md](SECURITY.md).

## Acknowledgements

- [ForeverValidator](https://github.com/Skycrafter-dev/ForeverValidator): the original physics, bit for bit.
- [trackmania-internals](https://github.com/cheatoskar/trackmania-internals): addresses, structures, file formats and engine notes of the Forever games (CC BY 4.0). OpenTMF uses it for the TMX API, class and option names, and material and light handling; findings made while building OpenTMF flow back there.
- [TMX](https://tmnf.exchange) for tracks and replays.

## License

GNU General Public License v3.0, see [LICENSE](LICENSE). Third-party components: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md). ForeverValidator is MIT-licensed, © its contributors.

Not affiliated with, endorsed or sponsored by Nadeo or Ubisoft. TrackMania is a trademark of Ubisoft Entertainment; the name is used only to describe compatibility.
