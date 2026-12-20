# Changelog

## v0.3.1 - 2026-12-18

- Animated LED boards and the animated menu planet no longer need ffmpeg: OpenTMF decodes the game's Bink videos
  itself (a port of FFmpeg's Bink decoder, LGPL-2.1-or-later), so they also play on Android. All 35 videos of the
  game decode byte-identical to FFmpeg.
- Own lightmap baker at night (tracks without a game lightmap): soft shadows of block lamps, only the lamps the
  game uses for lighting, and moonlight on the ground, as in the original. The bake is split into short GPU jobs so
  weaker graphics chips do not reset; on Android it bakes at 2k only, in the background.

## v0.3.0 - 2026-12-18

- Improved look (new switch in the graphics settings and the launcher, on by default on PC, off on Android; switch
  off keeps the original look pixel-identical): soft sun shadows with penumbra, floodlight shadows at night, light
  shafts, glow of neon borders and lamps, ambient occlusion, subtle grading and haze, the TM Vibrant Shaders night
  sky (stars, milky way) and a depth order against flickering overlapping blocks. Parts follow TM Vibrant Shaders
  (MIT).
- Original look: car windows show glass instead of black in Desert, Bay, Island and Coast; car light glows only with
  the lights on (sunset and night); block lamps light the car paint; checkpoint lead time in the original blue.
- Solo > Puzzle opens the puzzle editor: test runs with the puzzle's medal times, records saved per track.
- Animated LED boards (C12 arrows, arrow boards at dirt transitions) and the animated menu planet from the game's
  Bink videos, when an ffmpeg is installed.
- Replay after the finish: the track's end-race cameras follow the car as in the original instead of pointing at
  the ground; their trigger zones now work in every environment.
- Video export: frames are accumulated and converted on the GPU (2-8x faster), hardware encoders (NVENC, QSV, AMF,
  VideoToolbox) with automatic fallback, and the TM Vibrant Shaders settings as extra rows of the game's video
  dialog: preset, format (H.264/HEVC/AV1), quality, 10 bit, motion blur shutter angle, HDR blending, output folder.
  The video uses the game's graphics settings.
- Lightmaps: the own baker for tracks without a game lightmap now matches the game's lightmaps (sun cone, shadow
  strength, sky light). The game's own lightmap keeps priority where it exists.
- GPUs without bindless textures (some Android devices, virtual machines) now show every material texture.
- Linux: the physics library builds with clang where GCC fails, sound falls back to PipeWire/PulseAudio; Linux x64
  and macOS arm64 packages are built for each release (not yet tested on real hardware).
- Fixes: shared libraries are found again with Cargo 1.100; Rally cell height in the editor catalogue.

## v0.2.0 - 2026-12-17

From this version on, OpenTMF updates itself: the launcher (Windows) and the app (Android) check this repository's
latest release, verify `SHA256SUMS.txt` and install the update on request (Windows with backup and rollback). v0.1.0
has no updater, so this one update has to be downloaded by hand.

- Update check and direct update in the launcher and the Android app (only github.com, only this repository).
- Puzzle editor (inventory slots, fixed map blocks, refusal messages, start camera); MediaTracker full-window clip
  preview.
- Performance: depth prepass in Stadium, cheaper lens flares, water refraction only where water reads it. Every PC
  scene now above 500 FPS at 1440p with MSAA 8, pixel-identical to before. Android: far fewer draw calls (Bay, Island
  and Coast above 60 FPS on a Snapdragon 8 Gen 3 at native resolution), FPS limit 30/40/60/90/120/unlimited on the
  touch layout page (default 60), app idles in the background, screen stays on during races and replays.
- Own best ghost drawn like the original (white glass, no skin, fades out near the car); medal ghosts drive with
  their own skins chosen per track as in the original; opponent name tags and the in-race opponent list dialog.
- The game's own mouse cursor, race menu bar with sliders, sound muted and rendering slowed while the window is in
  the background, as in the original.
- Lighting: sun through openings comes from the shadow map, round start-light glows, Stadium hall floor without
  bright wedges.
- Start camera of Desert, Snow and Rally cars as in the original; free camera (key 7) spawns above the map as in the
  original; the car settles smoothly at "Go" instead of the camera jumping.
- Car rear and front light flares were missing with a profile skin.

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
