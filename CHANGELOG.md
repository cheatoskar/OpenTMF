# Changelog

## v0.5.0 - 2026-12-29

- Two programs in one download: *Original* is the game with comfort and without any mods, *Mods* is the same game with modes,
  plugins, shader packs, campaigns and servers of your own. A switch in the launcher chooses; settings and records are kept
  apart, and on the first start Mods takes over what you had.
- New launcher: one bar with Play, Tracks, Servers and Settings, large pictures, recently driven tracks and replays, and the
  medals of the game.
- Original lists only servers with normal rules and leaves a server that changes to a game mode.
- Closer to the original: countdown, checkpoint times, "Turbo" and "Free wheeling", pulsing and sliding menus, the header of
  the chosen track, the loading screen.
- Car Football: two teams, one big ball, two goals; alone for practice, in split screen and on servers. Plates in the ground
  fill the tank for the boost, cars jump and fly with it, and they hit each other. Fast cars drive up the walls and
  for a moment along the roof. After a goal the camera follows the ball until the next kick-off. Goals, assists, saves and shots on goal give
  points. A track with a pitch comes with the add-on, and the "OpenTMF" editor places a pitch with one click.
- "OpenTMF" editor: tracks of 64x64 and 128x128 cells on open grass without the stadium, which only OpenTMF can load.
  Blocks may be stacked and built into each other (`F`), and areas are filled, replaced, copied, turned and mirrored (`B`).
- "OpenTMF" editor: objects are shown as in a race, also on the bar and under the pointer, and a red mark says why something cannot
  stand there. Validating and test drives run with all objects of the track. Portals find their room as they do for a shot.
  Number fields follow the arrow keys and the wheel, the wheel sets the height, and an area takes its objects along.
- Moving parts for tracks: sliding, rolling and iris gates, platforms that lift or carry cars, jump plates, and switches that
  ask for speed, cars, checkpoints or time. Placed in the "OpenTMF" editor; an example track is among your own tracks. Older
  versions do not load such tracks.
- Moving parts, 3D tracks and collisions are always part of Mods and no longer have a switch in the launcher. None is on by itself:
  collisions are ticked for split screen or a server. First Person is a camera setting under *Settings*, *Racing*.
- The pages of the launcher slide into one another, and the mouse wheel leads on to the next one at the end of a page.
- The launcher shows plugins before game modes, on the *Mods* page and on the start page, where those of the hub can be installed.
- Cubes to push onto plates or through portals, towers that push away or slow down whoever they see, and areas with more or less gravity.
  Every hit takes life from the car, a bar at the lower right shows how much is left. It survives two hits, a third one soon after sends it back to the last checkpoint. After five seconds without a hit the life slowly comes back.
- Tunnels and openings through one block or several, straight or around a bend, with a gate in them if you like.
- Splits against your own best run, a counter of attempts (both off by default), up to eight opponents at once, replays dropped
  onto the window race along, and a *Tracks* page in the launcher with your best results and medals.
- *Save every attempt* keeps unfinished runs as replays too, up to 1000 for a track (off by default). It is switched on in the
  launcher under *Settings*, *Racing*, in the race menu (Esc) and in the menu on Insert. In split screen it keeps those of every player,
  on servers your own.
- Autosaves have a folder for each track, or all lie in one; a switch in the launcher sorts what is there, in both directions.
- Keys for each player in split screen, set in the game or the launcher; mods are found without a restart.
- While the mouse or the stick turns the view, the car no longer turns it.
- The key of a player on servers is one line to copy.
- Opponents that stand inside the own car are hidden, as in the original; the launcher can switch it off.
- Own building blocks: put a 3D model (`.glb`) into a folder and place it in the "OpenTMF" editor (`O`) anywhere, turned, tilted and
  in any size; the car drives on it. The game's own blocks can be placed freely too. The track file carries the models. Folders inside the folder are folders of the bar.
- MediaTracker and *Edit Replay*: tracks and cameras of a new replay, colour picker, file dialogs and the light of the track as in the original. Ghosts of other replays
  can be imported, and all attempts you kept on a track at once. Hundreds of cars run smoothly there: from 17 on, distant ones are drawn with fewer triangles.
- *Edit Replay* opens campaign replays from an older version of the game too, and the cameras of tracks from that version play.
- Letters that reach to the left, such as "J" and "Y", have their full width in the menus.
- Water as in the original: cars show through the surface, the deep fades to blue, below the water the picture is that of the sea,
  and the cameras *Behind* and *Close* stay above it.
- A replay or track that cannot be opened is told with the message of the original, in the list of the editor too.
- Two OpenTMF windows with an editor open at the same time no longer mix up their tracks.
- A video of a replay no longer waits for ever when the track holds a block that cannot be shown.
- Questions before something is lost: saving over another track of the same name, closing the window with an unsaved track or clip.
- Changing the track while the light of the last one is still being computed no longer crashes the game on some graphics cards.
- *Solo > Puzzle*: the run, record and medal no longer get lost after certain races.
- Settings: a file that cannot be read is kept as `settings.toml.old`, and the game and the launcher no longer undo each other's changes.
- MediaTracker: *Shoot video*, *Screenshot* and the switch for player names work: a clip with its cameras, effects and sounds becomes an MP4.
- Beta: `opentmf-map-mcp`, an MCP server with which a coding agent builds, drives, views and checks Stadium tracks, with the objects
  and own blocks of OpenTMF too; set up in the launcher under *Settings*, *Map-MCP* ([docs/MAP-MCP.md](docs/MAP-MCP.md)).
- Campaigns of your own: a folder with tracks and a `campaign.toml` appears in *Solo* beside those of the game, for normal races
  and for every mode, with its own best times and medals ([docs/CAMPAIGNS.md](docs/CAMPAIGNS.md)).
- The campaign "Portals": thirteen tracks from easy to hard, over water, up towers, through gates, on ferries and through closed halls.
  Both portal campaigns appear in *Solo* once the add-on is on.
- The campaign "Portals Co-op": two tracks that only two drivers can finish together. They open the split screen page by themselves.
  Campaigns of your own can ask for several players too (`players`).
- Track editor: *Portals are allowed* everywhere, on chosen blocks or kinds of blocks, or only on portal surfaces.
- Surfaces for portals: a track says where drivers may place portals, for a material or for a piece of wall, ceiling or ground, with
  pale, dark or unobtrusive plates. The "OpenTMF" editor places them with a click, and other things that work together, such as a plate
  and its gate, are joined by a line there.
- Portals: a car on its way through one is half here and half there, in the picture and for what it touches.
  Through a portal one sees the other portals, and through those once more. Portals can be placed through portals, also through those of others.
  A restart removes the own portals, a respawn at a checkpoint leaves them, and before the start signal nobody can place any.
  A shot past the edge of a cube, gate, lift or tower counts by what it hits, also where the portal then stands partly behind it.
  On portal tracks recorded runs drive along as opponents, with the portals they had.
- The springs of the car turn the driver's helmet, as in the original, and a turbo lifts the nose of the car.
- Servers: a public list for those who want to be in it, comment, players and tracks before joining, a race can be started
  again for all, a management page with an overview, short commands on the machine.
- Servers can show panels at the edge of the screen: ranking, server records, the next track, a button to vote, a welcome
  and own ones from a file or a program. All off by default; `P` hides them.
- A vote on a server passes with at least two yes and a third of the players voting; then there is a minute without votes.
- The mod menu (Insert) and its bar appear only while an add-on or a mod is switched on; a switch on the launcher's
  Mods page keeps it in the plain game too.
- While no mod is on, the main menu is that of the original, and the launcher's start page shows no mods and only the
  news of the plain game.
- A list of all keys in the launcher and in the menu on Insert; the loading picture shows the keys of the added modes.
- Computed light: no more short bright strokes on platforms and other blocks. The light of tracks is computed once again.
- Floodlights, the sun and lamps glow as in the original. At night the glass of the stadium roof has its colour, and thin grids
  near the car cast whole shadows instead of dots.
- Cars: the sun leaves a small highlight as in the original instead of brightening half of the wheels and the paint, and the
  light from the ground below is a little stronger.
- Rear lights no longer shine through walls, and they fade in and out as in the original. The sun flashes on car windows.
- Haze in the distance depends on depth as in the original; buildings at the edge of the picture were too pale.
- Improved visuals: soft shadows no longer leave a pattern of small squares on the tyres and the car.
- Improved visuals: the glow of the blue strips at the edge of the track no longer goes on and off at night.
- TM Vibrant Shaders 2.3.1 with RealisticClouds and EvenBlockLight.
- Less memory and faster loading on tracks with much grass.
- For developers: a game mode is one folder and one line, with an example and tests it gets by itself ([docs/MODES.md](docs/MODES.md)).

## v0.4.2 - 2026-12-24

- Kart Items: a new set with pictures and 3D models: green, triple, red and blue hubcap, banana peel, star, turbo and bomb.
  Shield, brake trap, recoil, winch and fence are extra items, off by default. The item field shows the key to press, and a
  tone warns of what comes at you, faster the closer it is. Players with 0.4.1 can still join; the bomb is then not dealt.
- Cup: choose the tracks in a browser with folders, search, sorting and preview pictures; change their order, remove them.
- Fire and Water: the wrong colour slows you down instead of throwing you back.
- Main menu: a middle part with news and add-ons.
- One menu on Insert, called "OpenTMF", in the look of the launcher; the looks of TM Horizon can still be chosen.
- Split screen with two players at one keyboard: keys for cameras 1, 2 and 3, on 1 2 3 for the left and 8 9 0 for the right half.
- Launcher: a short start animation, new start page, new symbols of the add-ons, mods in three groups (OpenTMF, Horizon, external), hosting in steps, "Latest replays" with the
  right track names.
- Servers: the menu on Escape and the race display of the original, chat and votes.
- The camera inside loops stays until the loop is done and also changes in split screen, hot seat and on servers (#24).
- "OK" closes the message on the cup page, and Ctrl+Z and Ctrl+Y in the editor follow the letters on the keyboard.

## v0.4.1 - 2026-12-23

Windows only; the Android app stays at 0.4.0 for now. The game modes, the servers and the "OpenTMF" editor are a preview.

- Game modes as add-ons, all switched off by default: Kart Items, Portals, First Person, Collisions, Co-op and 3D Tracks.
  They can be combined, each has its own settings, and times driven with them never count as normal records.
- Kart Items: item boxes on the track or in a row at every checkpoint, twelve items, and a cup over four races with
  points, start order by the last race, a choice of the next track after each race, and a podium.
- Portals: two linked portals per player with a portal gun, crosshair and zoom (`C`).
- 3D Tracks: race on own `.glb` models; a workshop places start, finish, checkpoints, item boxes and portals.
- Servers: the launcher hosts, joins and manages game servers. Players are recognised by a key, connections are
  encrypted, and no central server is involved. Hosting takes three steps; the launcher says whether friends on the
  internet can get in, and opens the port on the router when you click it (UPnP, NAT-PMP).
- Online menu: "Play Online" lists the OpenTMF servers of the home network and your favourites, with search, filter by game
  mode, details of a server, joining and creating.
- Insert opens a page with add-ons, improved visuals and shader packs during a race.
- Music, signs and texture packs that a track names by address are downloaded and shown. Can be turned off.
- The camera changes in loops and at other places where the author of a track set one (#24). Own `.ogg` files in the
  `Music` folder of the data folder play in random order during races (#23).
- Track editor: a third editor, "OpenTMF", places objects of the game modes on block tracks; "Simple" and "Advanced"
  stay as in the original.
- Improved visuals (formerly "Improved look") are off by default and reworked: soft shadows without moving edges, clouds,
  lamp light and light shafts, no grey veil, and no flicker where blocks are built into each other.
- Block floors that the game's own lightmap shows twice as bright as their neighbours are evened out.
- The mirror image of water is read as in the original, without black dots; water painted in the editor mirrors too.
- Own lightmaps at 8k are computed several times faster.
- Original look: shadows of the car from block lamps at night (#9), a finer sun shadow outside Stadium (#11), ripples of
  the sea (#12).
- The puzzle editor keeps the solution and offers "Modify Track" (#19). MediaTracker triangles have colour and opacity
  per corner (#4).
- The launcher finds the game where its installer put it and in the usual folders on every internal drive.
- Fixes: position of the moon (#10); glow of the car lights on custom cars (#15); ghosts from replays drive with their own
  skin (#17); loading could stand still when an overlay such as RivaTuner was running; the menu's trail colour bar was
  stepped; track names with `<`, `>`, quotes or numbered characters were shown wrongly; Linux and macOS: the editor could crash on closing (#21).

## v0.4.0 - 2026-12-22

- Mods: native plugins and shader packs, on Windows, Linux and Android. The launcher's Mods page installs them from the
  TM Horizon Hub (signed index) or a ZIP file, shows the rights each mod asks for, updates enabled mods (can be turned
  off) and asks first when an update wants new rights. New mods start switched off. In the game, Insert opens the plugin
  menu; on Android a button in the touch bar does. The interface is documented in `docs/plugin-api`.
- TM Vibrant Shaders 2.3 as a mod: its effect chain ported to this renderer, with the whole menu, all looks, weather,
  photo mode (F6) and video export with the chosen look. With the mod off, it does not touch the image.
- Split-screen for 2 to 4 players on one PC: Time Attack, Laps and Rounds with the rules of the original, a scoreboard,
  and a free choice of keyboard or gamepad per player. Camera 7 fills the window with the free camera, camera 1
  to 3 bring the views of the players back; with three players the fourth view shows the free camera. It flies on the
  keys no player uses and turns with the right mouse button held.
- Hot seat as in the original: setup page, player cards, take-over, scoreboard, ghosts of the other players, and the
  official track series.
- Search and sorting in the track and replay lists.
- Stadium grass blades as in the original: fine and translucent, coloured by the lit ground behind them, so they run
  out into the lawn without the hard edge about 19 m ahead of the camera.
- Improved look: the glow of lamps and neon borders is weaker, and car paint no longer glows.
- Fixes: the race menu has the button spacing of the original, and in split-screen its dark, blurred background;
  checkpoint times were shown up to one hundredth late; windows over the race were too dark; night light on
  Island was violet; dots in the soft shadows of the improved look close to the camera; replays of some early game versions
  load; names of old track files are readable; Android: with three-button navigation, the button bar no longer lies over
  the right edge of the game and takes the touches there; the launcher no longer redraws all the time, which kept the
  GPU busy while it was open.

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
