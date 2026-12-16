# Changelog

## v0.1.0 - 2026-12-16 (first public version)

First public source release. Development happened in a private repository; this public repository starts without
that history.

- Physics identical to the original through ForeverValidator (bit-exact on the replay corpus, Windows and Linux).
- Renderer for all seven environments: materials, lightmaps, sky and clouds, water, particles, shadows, bloom, moods.
- Original menus loaded from the game's menu files, original HUD, 3D globe menu background.
- Racing: campaigns with medals and records, ghosts, hot-seat, race/platform/stunts/laps modes.
- Replays in the original format, MediaTracker basics.
- Video export (replay menu, options of the original dialog: size, frame rate, audio, Video HQ sample grid, motion blur)
  through an external ffmpeg; the replay's sound is mixed offline into the MP4.
- Track editor, car painter, TMX `tmtp://` links and downloads, track mod packs.
- Game discovery on Windows, Wine/Lutris/Bottles/CrossOver and Steam/Proton.
- Menus in the language of your install (`Nadeo.ini`), English otherwise.
- Launcher (`OpenTMF.exe`): graphics, FPS limit, sound, keyboard and gamepad bindings, paths; starts the game.
- `Copy-to-Phone.cmd`: finds your installs and copies the game files to the Android app over USB.
- Android: APK with touch controls (movable and resizable, with an optional zone between gas and brake that holds
  both), gamepad support, "Open with"/"Share" for tracks, replays and TMX links.
- Keys follow the bindings of your TrackMania profile unless you change them in OpenTMF; free camera (key 7) as in
  the original.

Known gaps: no online play; puzzle editor missing; lighting differs from the original in places (night scenes,
some shadows); MediaTracker without triangle editor and clip preview; Linux graphics/audio and macOS
untested. See the issue tracker.
