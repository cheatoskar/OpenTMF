# Contributing to TMNF-Rust (working title)

Thanks for your interest. This project rebuilds the TrackMania Nations/United Forever client in Rust, with the
original physics (ForeverValidator) and the game's own assets loaded from the player's legal installation.

## Ground rules

- **No game data.** Never commit, attach or link files from the game (packs, textures, sounds, meshes, menus,
  tracks, replays made by others, screenshots of the original game) or extracted parts of them. The client reads
  them at runtime from the user's own install.
- **No Competition Patch.** Do not submit anything derived from analysing the TMNF Competition Patch.
- **Behave like the original.** Every visible element and behaviour should match the original game. Say in the
  pull request where your evidence comes from (menu data file and frame, a function in the original executable,
  a shader file and line, or a side-by-side screenshot from your own copy). Changes without evidence are welcome as
  drafts, but please mark them as such.
- **Physics must stay exact.** `replay-check <Packs> C15-Speed_4869.Replay.Gbx` (your own copy of the replay) must
  still report 48690 ms; CI runs the physics tests on every push.
- **No private data** in code, logs, test files or screenshots: player logins, keys, online names, e-mail
  addresses, personal paths.

## Building and testing

See [BUILDING.md](BUILDING.md). In short:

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
