# OpenTMF

**A Rust-powered, highly moddable, open-source client for TrackMania Nations & United Forever. Original bit-exact physics, multithreaded rendering at 8–10× the FPS, native mods, and split-screen mode across Windows, Android, Linux, and macOS.**

[![Latest release](https://img.shields.io/github/v/release/cheatoskar/OpenTMF?label=download)](https://github.com/cheatoskar/OpenTMF/releases/latest)
![Game](https://img.shields.io/badge/game-TMNF%20%7C%20TMUF-orange)
![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011%20%7C%20Android%209%2B-blue)
![Linux](https://img.shields.io/badge/Linux%20%7C%20macOS-experimental-lightgrey)
[![License](https://img.shields.io/badge/license-GPLv3-green)](LICENSE)

![C15-Speed at sunset: the car in the air over the stadium, rendered by OpenTMF](docs/images/race-stadium.jpg)

OpenTMF is a new client for TrackMania Nations/United Forever, written in Rust. The physics is the original one, bit for bit, through [ForeverValidator](https://github.com/Skycrafter-dev/ForeverValidator); tracks, cars, menus, fonts and sounds are read from the game you have installed. Everything around it is new and open: the renderer, the threading, the platforms it runs on, and a mod interface that was not possible in the original.

**[Download the latest release](https://github.com/cheatoskar/OpenTMF/releases/latest)** · [Install](#install-windows) · [Android](#install-android) · [Mods & Plugins](#mods--plugins) · [Make a mod](CONTRIBUTING.md#make-a-mod) · [Features](#features) · [Compared with the original](#compared-with-the-original) · [Ideas](#ideas-wanted) · [Known gaps](#known-gaps) · [Build](#build-from-source)

> [!IMPORTANT]
> **No game data included.** You need your own install of TrackMania Nations Forever (free) or United Forever.
> OpenTMF never writes into the game folder or `Documents\TrackMania`, and it does not go online with Nadeo.
>
> **No Competition Patch.** OpenTMF does not support the TMNF Competition Patch. Official Nadeo tracks can be played, but replays driven on them in OpenTMF are currently not supported as official records, for example where the patch is required for an upload.

---

## Highlights

| | |
|---|---|
| **Moddable** | Game modes (kart items, portals, collisions, co-op, 3D tracks), native plugins (C++ or any language with a C ABI), scripts and shader packs, each with declared rights. The launcher installs and updates plugins and shader packs; a script is a folder you drop in. The interface headers are MIT, so your mod keeps its own license. |
| **Split-screen** | 2 to 4 players on one PC, each with a keyboard or gamepad: Time Attack, Laps and Rounds with the original rules. |
| **8 to 10 times the frame rate** | ~750 FPS at 1440p on C15-Speed at full settings, over 1000 at 1080p, where the original manages 81 to 97 on the same PC ([details](#compared-with-the-original)). |
| **Multithreaded** | The original engine runs its main loop on one CPU thread. Here physics runs on its own thread at a fixed 100 Hz whatever the frame rate; track loading, sound and lightmaps have theirs. |
| **Light and quick to start** | No installer, about 40 MB to download, main menu in about two seconds (measured on a Ryzen 7 5700X; the very first start prepares shaders and takes longer). |
| **On your phone** | The full game on Android: touch controls, gamepads over USB or Bluetooth, tracks, replays and TMX links open straight from other apps. ~100 FPS on C15-Speed on a Snapdragon 8 Gen 3. |
| **Windows, Android, Linux, macOS** | One code base on Vulkan, Direct3D 12 and Metal. Windows and Android have ready packages. Linux and macOS build in CI and ran in virtual machines; [testers with real hardware are wanted](https://github.com/cheatoskar/OpenTMF/issues/7). |
| **Bit-exact physics** | 208 of the 212 official Nations Forever and StarTrack campaign replays, in all seven environments, finish on their original time to the millisecond. The other four are [replays OpenTMF cannot read or follow yet](https://github.com/cheatoskar/OpenTMF/issues/20). The replays OpenTMF saves are in the original format. |
| **The original game, not a remake** | Menus, HUD, tracks, cars, skins and translations come from your install. Nothing is redrawn. |

![Four players on C15-Speed in split-screen, each with an own car, time and speed](docs/images/split-screen.jpg)

![The original main menu with the 3D globe, loaded from the game's own menu files](docs/images/menu-main.jpg)

![C15-Speed: the last jump over the stadium, flags and evening sky behind it](docs/images/stadium-jump.jpg)

---

## Mods & Plugins

> **Work in progress.** These are the first versions of the mods and plugins. Expect rough edges, and rules, settings and track formats that still change.

Everything here is optional and starts switched off. Tick what you want on the launcher's *Mods* page, for a split-screen race or for your own server; most mods can be combined, each has its own settings. Normal races always run on the untouched original physics, and times driven with a game-mode mod never count as normal records.

### Game modes

Part of OpenTMF, nothing to download. **Preview:** the game modes, the servers and the *OpenTMF* editor are new and still being built out. Rules, settings and track formats may change between versions.

#### Kart Items

![Kart Items: a row of item boxes across a kart circuit at sunset](docs/images/mod-kart.jpg)

- Item boxes on the track, back a few seconds after they were taken
- Eight items: green, triple, red and blue hubcap, banana peel, star, turbo and bomb; the further back you are, the stronger the items
- Five extra items, off by default: shield, brake trap, recoil, winch and fence
- A picture of the item in hand with the key to press, and a tone that warns of what comes at you
- Works on ordinary tracks too: there a row of boxes hangs at every checkpoint
- Single races or a cup of four races with points, start order by the last race and a podium, in split-screen or on a server; alone it is a time trial
- Settings: which items are allowed, how fast the boxes come back
- Use an item: `LB` on a controller, `Q` or `-` on the keyboard

#### Portals

![Portals: a car with the portal gun passing a blue and an orange portal on a wall](docs/images/mod-portals.jpg)

- Shoot two linked portals onto road, walls or ceilings, drive in at one and come out at the other at full speed
- You see through them, and they turn the car the way it has to come out
- Every player has an own pair in own colours; everybody can drive through all of them, or only through their own
- Settings: how far you can shoot (no limit by default), own portals only
- Aim with the right stick or the mouse, shoot with `LB`/`RB` or the mouse buttons, zoom with `C`

#### First Person

![First Person: view from the driver's seat with the portal gun at the side](docs/images/mod-first-person.jpg)

- Camera 3 becomes the view from the driver's seat
- Look around with the right stick or the mouse
- Works on every track and together with the other mods

#### Collisions

![Collisions: two cars bumper to bumper on the way to a jump](docs/images/mod-collisions.jpg)

- Cars touch, push and spin each other, in split-screen and on servers
- They start one after the other and only collide once they have driven apart, so nobody is stuck at the start
- Settings: how hard cars bounce off and how much a hit turns them

#### Co-op

![Co-op: the start of C15-Speed, the road ahead split into a fire field and a water field](docs/images/mod-co-op.jpg)

- Tracks for two: fire and water fields that only one of the two cars may touch
- Pressure plates that open gates for the other player; both have to reach the finish
- Stuck? After a few respawns the way opens by itself (can be changed or turned off)

#### 3D Tracks

![3D Tracks: two cars at the start of a kart circuit loaded from a 3D model](docs/images/mod-3d-tracks.jpg)

- Drive on your own 3D models (`.glb`) instead of tracks made of blocks
- The track workshop places start, finish, checkpoints, item boxes and portals
- Only use models you made yourself or that are freely licensed. The track in the pictures: "Race track/Karting Track based on South Garda" by Mauro3D, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)

### Shader pack: TM Vibrant Shaders

![C15-Speed with TM Vibrant Shaders, look Golden Hour](docs/images/tmvs-golden-hour.jpg)

- Looks from natural to cinematic, each in several quality levels
- Weather, night sky, volumetric light and reflections
- Photo mode, and video export with the chosen look

### Plugins

The TM Horizon family already runs on OpenTMF. The launcher's *Mods* page installs plugins and shader packs from the [TM Horizon](https://github.com/cheatoskar/horizon-client) Hub or from a ZIP file. They list the rights they ask for before you switch them on. In the game, **Insert** opens the OpenTMF menu, where you switch mods and change how they look and work.

| Plugin | What it does |
|---|---|
| WR Hunter | Splits against your best and the TMX record, record ghosts to race against |
| Legacy Randomizer | Random TMX tracks against the clock |
| TMX Browser | Search TMX and play tracks without leaving the game |
| Input Display | Steering, gas and brake on screen |
| Horizon Scripts | Runs small AngelScript mods from a folder |

**Write your own:** a script mod is two text files in a folder. [CONTRIBUTING.md](CONTRIBUTING.md#make-a-mod) shows how to make, test and share one.

---

## Install (Windows)

1. Install TrackMania Nations Forever or United Forever, if you have not already.
2. Download **`opentmf-windows-x64.zip`** from the [latest release](https://github.com/cheatoskar/OpenTMF/releases/latest) and unpack it anywhere (not into the game folder).
3. Start **`OpenTMF.exe`**: the launcher checks that your game and the physics library are found, holds the settings (graphics, FPS limit, sound, keys and gamepad, paths) and starts the game with **Play**. `tmf-client.exe` starts the game directly with the saved settings. Your game is found on its own where its installer put it, in the usual folders on every internal drive, and in Steam; anywhere else, set the path on the launcher's *Paths* page or see [Finding your game](#finding-your-game).

Needs a graphics card with Direct3D 12 or Vulkan. The Visual C++ runtime is included. Windows SmartScreen may warn because the files are not code-signed: *More info → Run anyway*. For the video export, put your own `ffmpeg` on the `PATH` or into the data folder.

---

## Install (Android)

<img src="docs/images/android-race.jpg" alt="OpenTMF on an Android phone: Stadium start with touch buttons for steering, gas, brake, respawn and restart" width="100%">

1. Download **`opentmf.apk`** from [v0.4.0](https://github.com/cheatoskar/OpenTMF/releases/tag/v0.4.0), the newest version with an app (0.4.1 is Windows only, the app follows), and install it (allow "Install unknown apps" for your browser or file manager). Start it once, then close it.
2. Copy your game files to the phone. The easy way: connect the phone by USB with USB debugging on and double-click **`Copy-to-Phone.cmd`** in the unpacked Windows zip. It finds your installs, lets you pick one (or type a path), checks it and copies `Packs` and `GameData` to `Android/data/opentmf.app/files/`. Put `opentmf.apk` next to it or in Downloads and it offers to install the app too. USB tethering is not needed; if `adb` is missing, it asks before downloading Google's platform tools.
3. Start OpenTMF.

Android 9 or newer, Vulkan or OpenGL ES 3. Other ways to copy, the controls and troubleshooting: **[docs/ANDROID.md](docs/ANDROID.md)**.

---

## Features

| | |
|---|---|
| **Environments** | All seven: Stadium, Island, Desert, Rally, Coast, Bay, Snow. The original lightmaps, sky domes and clouds, water, particles, sun shadows, bloom, day, sunset and night moods. |
| **Menus** | The original menus, read from the game's menu files: profiles with statistics, campaigns with medals, race, platform, stunts and puzzle modes, hot seat, options. In the language of your install (`Language=` in `Nadeo.ini`, 16 languages from the game's own translations), English otherwise. |
| **Split-screen** | 2 to 4 players on one PC: Time Attack, Laps and Rounds with the original rules, keyboard or gamepad per player. |
| **Mods** | Game modes, native plugins, scripts and shader packs, see [Mods & Plugins](#mods--plugins). Interface: [docs/plugin-api](docs/plugin-api). |
| **Racing** | Original HUD, ghosts, medals and records, keyboard and gamepad with rebindable keys, the original cameras. |
| **Lists** | Search and sorting in the track and replay lists. |
| **Replays** | Viewer and saving in the original `.Replay.Gbx` format, MediaTracker editor with time line, camera and effect blocks. |
| **Video** | MP4 export from the replay menu with the options of the original dialog: size, frame rate, Video HQ sample grid, motion blur, and the replay's engine sound and music mixed in. |
| **Editors** | Track editor (simple and advanced), car painter, track mod packs. A third track editor, *OpenTMF* (preview), adds the objects of the game modes. |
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
| Online play | Official and community servers | Own servers only, see [docs/SERVER.md](docs/SERVER.md) |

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

## Ideas wanted

With the whole client open, things become possible that the original never allowed. This is where help and ideas are most welcome:

- **More tracks for the [game modes](#game-modes):** co-op puzzles, portal courses, kart circuits. The game-mode interface and the track workshop are there, tracks are what is missing.
- **More items and rules:** what should an item do that none of the thirteen does yet?
- **New kinds of races** beyond the ones above.

One thing stays fixed: normal races always run on the untouched original physics, and times from other modes never count as normal records.

Want to build one of these, or have a better idea? [Open an issue](https://github.com/cheatoskar/OpenTMF/issues/new/choose).

---

## Known gaps

- **No connection to the official servers**, no Nadeo login: online races run on [OpenTMF servers](docs/SERVER.md) you or your friends host. Saved replays carry no signature of the original executable and are not meant for official leaderboards.
- Track editor: at night the lamps of the stadium are too dark, and freshly painted water has fine dark dots at its far edge.
- Portals: a car changes place as a whole, it cannot stand halfway in one yet.
- Servers: tested in local networks; opening the port on the router only against simulated routers.
- Outside Stadium the lighting still differs from the original in places (mainly night scenes and some lamp shadows).
- Tracks the original game never lit (for example downloaded tracks) use OpenTMF's own lightmap; at sunset it is still brighter than the original.
- Some tracks made with TMUnlimiter do not load.
- 112 of the official United race replays, recorded with game version 0.1.9, do not open yet.
- Linux and macOS: physics bit-identical to Windows; the client was tested in a Linux and a macOS virtual machine, not yet on real hardware. The Linux package needs glibc 2.39 (Ubuntu 24.04 or newer). Android: tested on one phone.

Each gap is an [issue](https://github.com/cheatoskar/OpenTMF/issues?q=label%3A%22known+gap%22); reports with screenshots are welcome.

---

## Privacy

No account, no telemetry, no Nadeo servers. OpenTMF goes online for TMX downloads (`tmnf.exchange`, `tmuf.exchange`), the mod pack a track asks for, and the update check on `github.com` when it starts (can be turned off). The Mods page reads the plugin list from `hub.tm-horizon.com`; with a mod switched on, the launcher also checks it for mod updates (can be turned off). A mod with the network right contacts the addresses listed in its rights. Settings, replays and videos stay in its own data folder.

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
| `crates/tmf-plugins`, `cpp/otmf_host`, `docs/plugin-api` | Plugin host and its interface |
| `crates/tmf-shaderpack` | Shader packs |
| `crates/tmf-android`, `third_party/cpal` | Android port, `cpal` with low-latency audio |
| `crates/replay-check`, `crates/corpus-check` | Physics verification |

---

## Contributing

Contributions are more than welcome: mods, code, bug reports, comparisons with the original, and tests on Linux, macOS and other phones. [CONTRIBUTING.md](CONTRIBUTING.md) explains how to start. Security issues: [SECURITY.md](SECURITY.md).

## Acknowledgements

- [ForeverValidator](https://github.com/Skycrafter-dev/ForeverValidator): the original physics, bit for bit.
- [trackmania-internals](https://github.com/cheatoskar/trackmania-internals): addresses, structures, file formats and engine notes of the Forever games (CC BY 4.0). OpenTMF uses it for the TMX API, class and option names, and material and light handling; findings made while building OpenTMF flow back there.
- [TMX](https://tmnf.exchange) for tracks and replays.

## License

GNU General Public License v3.0, see [LICENSE](LICENSE). Third-party components: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md). ForeverValidator is MIT-licensed, © its contributors.

Not affiliated with, endorsed or sponsored by Nadeo or Ubisoft. TrackMania is a trademark of Ubisoft Entertainment; the name is used only to describe compatibility.
