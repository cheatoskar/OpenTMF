# Contributing to TMNF-Rust (working title)

Contributions are more than welcome. This project rebuilds the TrackMania Nations/United Forever client in Rust, with
the original physics (ForeverValidator) and the game's own assets loaded from the player's legal installation.

Good ways to start:

- **[Make a mod](#make-a-mod):** no Rust and no build of OpenTMF needed; the smallest one is two text files.
- **Test** on Linux, macOS or a phone we do not have, and tell us GPU, driver and what you saw.
- **Compare** a scene with the original and report what differs.
- **Take an [issue](https://github.com/cheatoskar/OpenTMF/issues)**, or one of the [ideas](README.md#ideas-wanted). For
  larger work such as a new game mode, open an issue first so that we can agree on the approach.

## Ground rules

- **No game data.** Never commit, attach or link files from the game (packs, textures, sounds, meshes, menus,
  tracks, replays made by others, screenshots of the original game) or extracted parts of them. The client reads
  them at runtime from the user's own install.
- **No Competition Patch.** Do not submit anything derived from analysing the TMNF Competition Patch.
- **Behave like the original.** This is about the game itself; mods and separate game modes are free to be different.
  Every visible element and behaviour should match the original game. Say in the
  pull request where your evidence comes from (menu data file and frame, a function in the original executable,
  a shader file and line, or a side-by-side screenshot from your own copy). Changes without evidence are welcome as
  drafts, but please mark them as such.
- **Physics must stay exact.** `replay-check <Packs> C15-Speed_4869.Replay.Gbx` (your own copy of the replay) must
  still report 48690 ms; CI runs the physics tests on every push.
- **No private data** in code, logs, test files or screenshots: player logins, keys, online names, e-mail
  addresses, personal paths.

## Make a mod

There are three kinds. All live in the data folder (`%LOCALAPPDATA%\tmnf-rust` on Windows, `~/.local/share/tmnf-rust` on
Linux), never in the game folder.

| Kind | Good for | You need | Example |
|---|---|---|---|
| Script | Widgets, timers, small helpers | A text editor | [script-hello](docs/plugin-api/examples/script-hello) |
| Shader pack | Colours, haze, screen effects | A text editor, WGSL | [shader-pack](docs/plugin-api/examples/shader-pack) |
| Native plugin | Everything the interface offers | A C++ compiler (or any language with a C ABI) | [native-example](docs/plugin-api/examples/native-example) |

### Script

1. Install and switch on **Horizon Scripts** on the launcher's *Mods* page.
2. Copy `docs/plugin-api/examples/script-hello` to `<data folder>/scripts/hello`.
3. Start the game, press **Insert** and show the widget "Hello" on the Horizon Scripts page.

`info.toml` holds name, version and rights, `main.as` the code (AngelScript). The functions are described in
[scripting.md](https://github.com/cheatoskar/horizon-client/blob/main/docs/scripting.md) of Horizon.

### Shader pack

1. Copy `docs/plugin-api/examples/shader-pack` to `<data folder>/plugins/example-look`. The folder name must be the
   `id` in `plugin.json`.
2. Switch it on on the launcher's *Mods* page and start the game.

`plugin.json` lists the passes, their inputs and the parameters; the game builds the settings page from the parameters.
`looks/*.ini` are presets.

### Native plugin

1. Build the example. In an x64 Native Tools command prompt, from the root of this repository:

   ```bat
   cl /LD /O2 /MT /EHsc /std:c++17 /DOTMF_PLUGIN_BUILD /I cpp\imgui /I docs\plugin-api ^
      docs\plugin-api\examples\native-example\example.cpp ^
      cpp\imgui\imgui.cpp cpp\imgui\imgui_draw.cpp cpp\imgui\imgui_tables.cpp cpp\imgui\imgui_widgets.cpp ^
      /Fe:otmf_example.dll
   ```

2. Put `otmf_example.dll` and the example's `plugin.json` into `<data folder>/plugins/otmf-example`.
3. Switch it on on the launcher's *Mods* page and start the game: it shows a speed widget.

[`opentmf_plugin.h`](docs/plugin-api/opentmf_plugin.h) is the whole interface: car state, events (start, checkpoint,
finish), ghosts, loading tracks, widgets and menu pages with Dear ImGui, settings, HTTP. The headers are MIT licensed, so
a plugin can have any license.

### Rules of the interface

- A mod declares its rights in `plugin.json` (`permissions`); the player sees them before switching it on.
  [`plugin.schema.json`](docs/plugin-api/plugin.schema.json) describes every key.
- Mods cannot change the physics, the time or the inputs of a run, and get no racing line or checkpoint positions. New
  rules, items or collisions need a game-mode interface in the client, which does not exist yet; help is welcome.
- Do not ship files from the game or from other games. Use your own or freely licensed models, textures and sounds.

### When it does not load

The reason is on the launcher's *Mods* page and in the newest `logs/plugins-*.log` of the data folder.

### Share it

- **ZIP:** pack the content of the mod's folder with `plugin.json` at the top level of the ZIP (no folder around it).
  Players install it with *Install ZIP…* on the *Mods* page.
- **Scripts** are shared as their folder, which players copy to `<data folder>/scripts`. The *Mods* page cannot install
  them yet.
- **In the launcher's list:** publish the ZIP as a GitHub release, then open an issue here with the link. The list comes
  from the TM Horizon Hub, which checks each package and its checksum.

## Building and testing

See [BUILDING.md](docs/BUILDING.md). In short:

```
cargo build --release -p tmf-client --features fv
cargo test -p <crate>
cargo test -p <crate> -- --ignored   # tests that need a local game install
```

Keep the code portable: Windows-only APIs only behind `#[cfg(windows)]` with a fallback, no hard-coded install
paths outside the path discovery module.

## Style

- `cargo fmt` and `cargo clippy` clean for the crates you touch.
- Coordinates as in the game: Y up, metres, right-handed, car forward = local +Z.
- Comments in English and only where the code cannot say it itself (why, invariants, format quirks, the source of
  ported behaviour).
- One topic per pull request; describe what you changed, why, and how you checked it.

## Reporting bugs

Use the issue templates. Include your OS, GPU, which game (Nations or United Forever) and, if possible, a track or
replay that shows the problem (only your own files or ones you are allowed to share).

## License

By contributing you agree that your contribution is licensed under the GNU General Public License v3.0 or later,
the license of this project (see [LICENSE](LICENSE)).
