# Mods and plugins

Everything here is optional and unfinished, and nothing changes a race until you choose it. This page says what each game mode, shader pack and plugin
does, its keys, its settings and its limits.

**Game modes, with a switch in the launcher:** [Kart Items](#kart-items) · [Portals](#portals) · [Car Football](#car-football) ·
[Co-op](#co-op) · [Fire and Water](#fire-and-water)

**Always part of Mods:** [Moving Parts](#moving-parts) · [Collisions](#collisions) · [3D Tracks](#3d-tracks) ·
[First Person](#first-person), a camera setting

**Shader pack:** [TM Vibrant Shaders](#tm-vibrant-shaders)

**Plugins:** [WR Hunter](#wr-hunter) · [Legacy Randomizer](#legacy-randomizer) · [TMX Browser](#tmx-browser) ·
[Input Display](#input-display) · [Horizon Scripts](#horizon-scripts)

---

## Before you start

All of this is a preview: rules, settings and track formats may still change between versions.

![The launcher in Mods, every mode switched off](images/launcher-mods.jpg)

**Plugins and shader packs** come first on the launcher's *Mods* page, those of the TM Horizon hub before those from elsewhere.
The start page shows them too, with a switch or *Install*.

**Switching a game mode on.** Kart Items, Portals, Co-op and Car Football are off at first. Add one under *Game modes* on the
launcher's *Mods* page; that puts its choices into the game. Then:

| Where | How |
|---|---|
| Alone | Choose a track, tick the mode in the window *Add-ons* and press Start |
| Split screen | *Party Play > Split screen*, field *Add-ons* |
| Server | When the game is set up, on the launcher's *Servers* page or in the game. The server decides for everybody |
| Track | A track built for a mode switches it on by itself, even when the mode was not added |

**Always there.** These have no switch in the launcher and change no race by themselves:

| Part | When it is on |
|---|---|
| Moving Parts | On tracks that have them |
| Collisions | When ticked for split screen or on a server. Kart Cup, the server template Portal Co-op and Car Football bring them along |
| 3D Tracks | On tracks made of a 3D model, under *Editors > 3D Tracks* |
| First Person | When switched on under *Settings*, *Racing* in the launcher, or in the menu on Insert |

| Mode | Alone | Split-screen | Server |
|---|---|---|---|
| [Kart Items](#kart-items) | Yes | Yes | Yes |
| [Portals](#portals) | Yes | Yes | Yes |
| [Car Football](#car-football) | Practice | Yes | Yes |
| [Moving Parts](#moving-parts) | Yes | Yes | Yes |
| [Co-op](#co-op) | All gates open | Yes | Yes, except Time Attack |
| [Fire and Water](#fire-and-water) | No | Yes | No |
| [Collisions](#collisions) | No | Yes | Yes |
| [First Person](#first-person) | Yes | Yes | Yes |
| [3D Tracks](#3d-tracks) | Yes | Yes | Yes |

Most modes can be combined. Tracks of your own: [CAMPAIGNS.md](CAMPAIGNS.md), new modes: [MODES.md](MODES.md).

**Records.** Races with a game mode never count as records. The exception is First Person, which only changes the view. With no
mode chosen, the original physics runs untouched.

**Keys.** The keys below are the defaults. They can be changed for each player and each gamepad, in the game and in the launcher.
If you gave a default key another job, the mode takes the next free one; the loading picture shows the key that counts. "Left
half" and "right half" are two players at one keyboard, one on `W A S D`, one on the arrow keys. **Insert** opens the OpenTMF
menu, which also has a list of all keys.

---

## Kart Items

![Kart Items: a row of item boxes across a kart circuit at sunset](images/mod-kart.jpg)

Item boxes stand on the track. Driving through one puts an item into your empty hand, for or against the others. Single races, or
a cup over several races with points and a podium.

**How it works**

1. You drive through a box. It disappears and returns after a few seconds.
2. You get one item. The further back you are, the more it helps you to catch up.
3. The race display shows a picture of the item and the key that uses it.
4. A tone warns you of what comes at you; it gets faster the closer it is.
5. On a track without boxes of its own, a row of boxes hangs at the checkpoints.

| Item | Effect |
|---|---|
| Green Hubcap | Rolls straight on and bounces off walls |
| Triple Hubcap | Three green hubcaps at once |
| Red Hubcap | Chases the car ahead of you |
| Blue Hubcap | Rolls to the leader |
| Banana Peel | Lies behind you; who hits it spins |
| Star | For seven seconds faster, and nothing can hit you |
| Turbo | A strong push |
| Bomb | Blows up ahead of you and hits everybody near it, you too |
| *Extra:* Shield | Stops the next hit, for ten seconds |
| *Extra:* Brake Trap | Lies behind you and slows whoever drives over it |
| *Extra:* Recoil | Shoots back and pushes you on |
| *Extra:* Winch | Pulls you to the car ahead |
| *Extra:* Fence | A wide trap across the road behind you |

**Controls**

| Player | Use the item |
|---|---|
| Keyboard | `Q` |
| Shared keyboard, left half | `Q` |
| Shared keyboard, right half | `Num 1` or the key left of the right Shift key |
| Controller | `LB` |

**Settings**

| Setting | Choices | Default |
|---|---|---|
| Which items | each one on or off | the first eight on, the five extra items off |
| Box returns after | 2, 5, 10, 20, 30 s (server: 1 to 60) | 5 s |
| Item boxes at | every, every second, every third checkpoint (server: up to every 20th); only on tracks without boxes | every checkpoint |

**Where it runs:** alone, in split screen, on servers. The *OpenTMF* track editor places boxes and rows of them.

**Limits**

- A track can narrow down which items its boxes give.
- On a server without the game's files, projectiles fly straight on over block tracks, and the program of the player who shot
  says where a wall ends them. See [SERVER.md](SERVER.md#good-to-know).

---

## Portals

![Portals: a car with the portal gun passing a blue and an orange portal on a wall](images/mod-portals.jpg)

Every player places two linked portals on road, walls or ceilings. What drives in at one comes out at the other, at full speed.

**How it works**

1. The crosshair shows where a portal would go, and both portals in your colours: a half is filled while that portal stands. It
   turns pale where none fits.
2. You place the first and the second portal. Placing one again moves it.
   Before the start signal none can be placed. A restart removes your portals, a respawn at a checkpoint leaves them.
3. A shot also goes through an open pair, yours or somebody else's: aim through the opening at the place behind it. The way counts
   as a whole for the distance, and it goes through two portals at most.
4. You see through the pair. A car on its way through is half here and half there, in the picture and for what it touches.
5. The car keeps its speed and is turned the way it has to come out.
6. A portal in the floor also swallows a car that stands still or lies on its roof or side.
7. On a portal track your best run and other recorded runs can drive along as opponents. The portals of the first one and of your
   best run show as pale rings from when they were placed. Your car passes through them, and `O` hides them too.

The opening is 4.4 m wide and 6 m high. A portal low above the ground moves down to it, so that cars can drive in.

**Controls**

| | Keyboard and mouse | Controller |
|---|---|---|
| Aim | Mouse | Right stick |
| First portal | Left button | `LB` |
| Second portal | Right button | `RB` |
| Three times closer while held | `C` | |

At a shared keyboard the mouse belongs to the player on `W A S D`, and `C` does not zoom; the other player needs a controller to aim.

**Settings**

| Setting | Choices | Default |
|---|---|---|
| Reach | unlimited, 50, 100, 200 m (server: any value up to 1000 m) | unlimited |
| Only own portals | on, off. On: you go only through your own portals and those of the track | off |

**Where it runs:** alone, in split screen, on servers. Everybody has an own pair.

### Surfaces for portals

By default a portal sticks to every even surface. A track can say where portals may go: on a material, or on a piece of wall,
ceiling or ground. These surfaces are shown with pale, dark or unobtrusive plates; everything else refuses portals. The *OpenTMF*
editor places them with a click. Under *Objects*, *Portals are allowed* chooses between *Everywhere*, *On blocks* (click a block, or one
of its kind for all of them) and *On portal surfaces*. Blocks that are built later are not included. The lines behind it are described in [CAMPAIGNS.md](CAMPAIGNS.md#portal-tracks).

### The campaign "Portals"

Thirteen tracks, from easy to hard, in *Solo* beside the campaigns of the game, with medals and best times of its own. The mode
does not have to be added first.

| Track | Difficulty | What it is about |
|---|---|---|
| 1 First Pair | White | The first pair, across a canal |
| 2 Islands | White | From platform to platform over the water |
| 3 Corner | White | A long jump whose run-up lies in another direction |
| 4 Upswing | White | Speed into height, out of a leaning surface |
| 5 Freefall | White | A fall gives the speed |
| 6 Locks | White | Doors that open by a plate, one of them only for a few seconds |
| 7 Ferry | White | Moving platforms |
| 8 Summit | White | A fall, an upswing and a door that does not wait |
| 9 Run-up | White | Laps between two walls, then a ramp and one long jump over the water |
| 10 Carousel | Green | Round and round between two walls until the speed is enough |
| 11 Glimpse | Green | Round doors in tunnels: a portal goes through while they are open |
| 12 Lock | Blue | Closed halls, a cube on a plate, and a door that asks for speed |
| 13 Cover | Blue | Towers that throw cars back and send them to the checkpoint after three hits, and a cube to hide behind |

After a fall into the water the respawn key brings you back to the last checkpoint.

### The campaign "Portals Co-op"

Two tracks for two drivers, next to *Portals* in *Solo*. A click on a track opens the page of the split screen with two seats;
choose who drives and with what, and start. Nobody gets to the finish alone, and it counts when both are there. Everybody has
a pair of portals and drives through those of the other one too.

| Track | Difficulty | What it is about |
|---|---|---|
| 1 Hand over | Green | Hold a door or a window for the other one, and pass a cube through the wall |
| 2 Launch | Blue | One gathers speed, the other one sets the portal for the jump in time |

Portals are aimed with the mouse or the right stick. Two on one keyboard share one mouse, so one of the two needs a gamepad. The
tracks can be played on a server too, with the game *Co-op*.

You can make campaigns of your own:
[CAMPAIGNS.md](CAMPAIGNS.md).

**Limits**

- On a track with portals of its own, players place none.
- Shut gates, lifts and cubes stop the shots; gates made of bars do not.
- A player can place six portals in quick succession, after that three a second.

---

## Moving Parts

![Moving Parts: a car rolls over a plate, the iris gate ahead opens](images/mod-moving-parts.jpg)

Tracks with things that move: gates, platforms, jump plates, cubes and towers, and the switches that control them.

**How it works.** Plates, switches and meeting points switch one of 64 channels. Gates, platforms, towers and other switches listen to a
channel. A builder joins the two; the editor draws a line between things that work together.

| Part | What it does |
|---|---|
| Gate | Opens to the sides (sliding), upwards (rolling) or like an iris. Half open is half free, and it never closes on a car |
| Platform | Lifts or carries cars, on a channel or by the clock |
| Jump plate | Throws the car up or forward |
| Switch | Asks for up to six conditions: speed, number of cars, a checkpoint, race time, a beat, another channel. It holds while they are met, stays on, or stays on for some seconds |
| Cube | Is pushed over a level field, counts like a car on plates and switches, and fits through a portal |
| Tower | Sees cars in its range, warns, then pushes or slows them. A push lifts the car off its wheels for a moment, so it moves a standing car as well. One that slows takes one and a half times its strength from the speed, down to 29 km/h at the lowest. Every hit takes life, shown by a bar at the lower right: a car survives two hits, a third one soon after sends it back to the last checkpoint. After five seconds without a hit the life comes back, after two hits all of it in twelve. The line on the ground shows where the tower sees. A channel can switch it off |
| Gravity | An area, or the whole track, with weaker, stronger or tilted gravity |

A gate can also have its conditions on itself, without a switch, and can be fitted into an opening cut into a building block.

**Controls:** none of its own.

**Settings:** none for players. The track says how its parts work.

**Where it runs:** alone, in split screen, and on servers that allow moving parts. There is nothing to switch on: a track that
has moving parts brings them. An example track with one of everything is among your own tracks.

**Limits**

- Versions before 0.5 do not load such tracks.
- For each track: 64 gates, 64 switches, 32 platforms (23 beside cubes or towers), 32 jump plates, 4 cubes, 16 towers, 16 gravity
  areas.
- On a server the other players see a cube move a moment later than the one who pushes it.

---

## Car Football

![Car Football: a car in the air hits the big ball, two cars of the other team and their goal behind it](images/mod-football.jpg)

Two teams push one big ball into the goal of the others. It needs a track with a pitch. In split screen players 1 and 3 are blue, 2 and
4 orange; a server draws the teams anew for every match, as equal as the points so far say.

**How it works**

1. The ball drops in the middle and the match begins.
2. Holding the boost empties the tank. Plates in the ground fill it: small ones a little, the six large ones all of it.
3. Jump, jump again in the air, lift the nose and boost: the car flies to a high ball. Cars hit each other.
4. Fast cars drive up the walls and for a moment along the roof.
5. After a goal the camera follows the ball, and the clock stands until the next kick-off.
6. When the time is up the team with more goals wins. After a draw the next goal wins.

A car on its roof gets up by itself, or at once with a jump. Points: goal 10, assist 5, save 5, shot on goal 2, with a table at
the end.

**Controls**

| | Keyboard | Left half | Right half | Controller |
|---|---|---|---|---|
| Boost while held | `Q` | `Q` | `Num 1` or the key left of the right Shift key | `LB` |
| Jump, again in the air | `E` | `Space` | `Num 2` or the key left of that one | `RB` |
| Nose up or down in the air | Brake, Accelerate | the same | the same | Left stick |
| Turn in the air | Steering | the same | the same | Left stick |

With the jump key held after the second jump, steering rolls the car.

**Settings**

| Setting | Choices | Default |
|---|---|---|
| Match lasts | 3, 5, 10 minutes or without end (server: up to 60) | 5 minutes |
| Goals to win | unlimited, 1, 3, 5, 10 (server: up to 50) | unlimited |
| Arena (servers only) | by the number of players, small, large | by the number of players |

**Where it runs:** alone for practice, in split screen, on servers. Two arenas come with it: a small one for up to 3 against 3 and a
large one for 5 against 5. In the *OpenTMF* editor one click places a pitch on level ground.

**Limits**

- Only on tracks with a pitch.
- On a server at most 5 against 5 play a match. The others wait for the next one; who has waited longest is in first.

---

## Co-op

![Co-op: the start of C15-Speed, the road ahead split into a fire field and a water field](images/mod-co-op.jpg)

Tracks that are only solved together: some ways open when another player helps. The race counts when all have finished.

**How it works**

- A **plate** opens gates while a car stands on it, or for good. It can ask for several cars.
- A **meeting point** waits until everybody is there.
- A **gate** never closes on a car. Who has driven through one need not do it again after a respawn, up to the next checkpoint.
- Who gets stuck is let through after some respawns.

**Controls:** none of its own.

**Settings**

| Setting | Choices | Default |
|---|---|---|
| Way opens after | 1, 3, 5, 10 respawns without getting on, or never (server: up to 100) | 3 |
| Fire and water | on, off, see [below](#fire-and-water) | off |

**Where it runs:** split screen, and servers except in Time Attack. The *OpenTMF* editor has the tools to build such tracks.

**Limits:** alone, a track that needs a second player can be driven too, but all its gates are open.

---

## Fire and Water

A setting of [Co-op](#co-op) for ordinary tracks. Straight pieces of road are divided lengthwise into a fire half and a water half, and
everybody has to keep to their own.

**How it works**

1. OpenTMF looks for straight, flat pieces of Stadium road and paints fields on one or two blocks at a time. Between fields there
   is room to change sides.
2. Players 1 and 3 are fire, 2 and 4 are water.
3. On the wrong half the car slows down. Brushing it for a moment is no fault, and neither is the time just after a respawn.
4. All have to reach the finish.

**Controls and settings:** no keys. One switch in the settings of Co-op, off by default.

**Where it runs:** split screen only.

**Limits:** a track without straight Stadium road gets no fields.

---

## Collisions

![Collisions: two cars bumper to bumper on the way to a jump](images/mod-collisions.jpg)

Cars touch, push and turn each other instead of driving through one another.

**How it works.** The cars start on places of their own. Two cars begin to collide once they have driven apart after the start, so
nobody is stuck there. From then on a hit pushes both cars and turns them.

**Controls:** none of its own.

**Settings**

| Setting | Choices | Default |
|---|---|---|
| Bounce | none, normal, strong (server: 0 to 100 %) | normal (25 %) |
| Spin | none, normal, strong (server: 0 to 100 %) | normal (35 %) |

**Where it runs:** split screen and servers. Off until you tick it: in split screen in the field *Add-ons*, on a server when the
game is set up. Nothing has to be added in the launcher.

**Limits:** it needs a second car, so it does nothing alone.

---

## First Person

![First Person: view from the driver's seat with the portal gun at the side](images/mod-first-person.jpg)

Camera 3 becomes the view from the driver's seat, and you can turn your head.

**How it works.** Off at first. Switch it on in the launcher under *Settings*, *Racing* (*First person as camera 3*) or in the
OpenTMF menu (Insert). It is then on in every race until you switch it off. When you let go, the view returns to the front. It
changes only what you see, so records count.

**Controls**

| | Keyboard and mouse | Controller |
|---|---|---|
| Switch to the seat | `3` | Press the right stick to go through the cameras |
| Look around | Mouse | Right stick |

**Settings:** none.

**Where it runs:** alone, in split screen, on servers, together with every other mode.

**Limits:** at a shared keyboard the mouse belongs to the player on `W A S D`; the other one needs a controller to look around.

---

## 3D Tracks

![3D Tracks: two cars at the start of a kart circuit loaded from a 3D model](images/mod-3d-tracks.jpg)

Turns a 3D model (`.glb`) into a race track, instead of a track made of blocks. The card is always in the *Editors* menu of Mods.

**How it works**

1. In the game open *Editors > 3D Tracks* and import a model.
2. Set its size and what its surfaces drive like.
3. Place start, checkpoints and finish, and if you like item boxes and portals.
4. Race it, or share it as one `.otm3d` file, which others import the same way.

**Controls in the workshop**

| Key | Action |
|---|---|
| `W A S D` or arrow keys | Move |
| Right mouse button | Turn the view |
| `Alt` and left mouse button | Drag the track |
| Mouse wheel | Zoom |
| `Esc` | Back |

**Settings**

| Setting | Choices | Default |
|---|---|---|
| Players | 1 to 4, for races started in 3D Tracks | |
| For each track | Scale, surfaces, laps, which items come out of its boxes, whether cars hit each other | |

**Where it runs:** alone, in split screen for up to four players and in a cup, and on servers that allow 3D tracks.

**Limits**

- Best time and ghost are kept apart from the records of the game.
- Only use models you made yourself or that are freely licensed. The track in the picture: "Race track/Karting Track based on South
  Garda" by Mauro3D, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

To put single models on a normal block track, use the own building blocks of the [track editor](EDITOR.md) instead.

---

## Installing plugins and shader packs

The packages below are not part of OpenTMF. The launcher's *Mods* page installs them from the
[TM Horizon](https://github.com/cheatoskar/horizon-client) Hub or from a ZIP file. It shows the rights each one asks for, and asks
again when an update wants new ones. New mods start switched off. In the game, **Insert** opens the OpenTMF menu with their pages and settings.

Plugins cannot change the physics, the time or the inputs of a run.

---

## TM Vibrant Shaders

![C15-Speed with TM Vibrant Shaders, look Golden Hour](images/tmvs-golden-hour.jpg)

A shader pack that changes light, sky, weather and colours. Source:
[TM-Vibrant-Shaders](https://github.com/cheatoskar/TM-Vibrant-Shaders) (MIT).

**How it works.** Its chain of effects is ported to this renderer and works on the finished picture together with depth and material
data: long shadows, light from lamps and neon borders, haze and light shafts, clouds and night sky, rain, snow and wet roads with
reflections, depth of field and motion blur. A *look* is a set of values for all of them. With the pack off, it does not touch the image.

**Photo mode** (in a race or replay of one player)

| Key | Action |
|---|---|
| `F6` | Photo mode on or off |
| `Shift+F6` | Compare with and without the look |
| `F12` | Take the picture |
| Middle mouse button | Focus on this point; with `Ctrl` focus off |
| `Ctrl` + wheel | Blur of the background |
| `Shift` + wheel | Zoom; `Shift` + middle button: zoom off |
| `Ctrl+Shift` + wheel | Move the dividing line of the comparison |
| `Esc` | Leave |

**Settings:** the looks, quality levels and every single effect are on its page in the OpenTMF menu. The video export uses the chosen look.

**Where it runs:** races, replays and video export.

**Limits:** it costs frame rate. Photo mode does not work in split screen. *Improved visuals* of OpenTMF pause while it is on.

---

## WR Hunter

Split times at every checkpoint against your best run and a target, usually the record on TMX.

**How it works**

1. When a track is loaded, the plugin asks TMX for its record and the replay of it.
2. At each checkpoint it shows the difference to your best and to the target: blue is faster, red slower, gold a best sector.
3. For each track it keeps your best, gold sectors, sum of best, runs, resets and the last 100 finished runs.
4. Records can be loaded as ghosts to race against.

**Controls:** no keys needed; page and widgets are in the OpenTMF menu.

**Settings**

| Setting | Default |
|---|---|
| Layout: compact or detailed | Compact |
| Sum of best | on |
| Runs and resets | on |
| Message after a new personal best | on |
| Compare with: personal best only, TMX record, race ghost, replay file | TMX record |

**Where it runs:** alone and online. **Rights:** interface, reading the race, game control (for the ghosts), network (`tmnf.exchange`,
`tmuf.exchange`).

**Limits:** tracks that are not on TMX have no record to compare with. It shows times only, no driving line.

---

## Legacy Randomizer

A challenge on random tracks from TMX: reach the goal medal, get the next track. Source:
[legacy-randomizer](https://github.com/cheatoskar/legacy-randomizer) (MIT).

**How it works**

1. Set filters and rules on its page and press *Start run*.
2. The first track is downloaded and started; the next one is fetched in the background.
3. With the goal medal (or a better one) the next track comes. You can skip a track you cannot do.
4. When the time runs out or you press *Stop*, the results are shown and go into the history.

| Mode | Rule |
|---|---|
| Challenge | As many goal medals as you can before the time runs out |
| Survival | Medals add time, skips cost time, the run ends at 0 |
| Free play | No clock |

**Controls:** `Ctrl+F9` skip, `Ctrl+F10` gold skip, `Ctrl+F11` show or hide its display.

**Settings:** goal (default: author medal), free skips (default: one), time limit, and filters for author time, environment, difficulty,
mood, routes and style. It only offers environments your install has.

**Where it runs:** alone only; not in hot seat, split screen or online.

**Limits:** no Platform, Stunts or Puzzle tracks. TMX is asked slowly on purpose, so the next track can take a moment. It also loads a
community list of tracks with doubtful records from a public spreadsheet, once per start.

---

## TMX Browser

Search [TMX](https://tmnf.exchange) and play tracks without leaving the game.

**How it works**

1. Search by name, author, style, difficulty, length or awards, or press *Random*.
2. The results are cards with pictures, 20 a page. A click shows the details.
3. *Play* downloads the track and starts it, *Save* only keeps it, and *Favourite* puts it on a list of your own.

**Controls:** mouse, on its page in the OpenTMF menu.

**Settings:** no page of its own; the last search and the size of the cards are remembered.

**Where it runs:** the search works everywhere. *Play* starts a track when you are not in an online race. **Rights:** interface, game control,
network (the TMX sites).

**Limits:** tracks made with TMUnlimiter are left out. Requests go out one at a time, at least a second apart.

---

## Input Display

Shows steering, gas, brake and speed on screen, also for the car in a replay.

**How it works.** It reads what the car gets as input and draws it in one of five styles: Arrows, Controller, Bars, Wheel, Minimal. Analog
values are shown as they are.

**Controls:** no keys. Move the widget with *Edit layout* in the OpenTMF menu.

**Settings**

| Setting | Default |
|---|---|
| Style | Arrows |
| Size | 1.0x (0.6x to 2.0x) |
| Key at (Arrows: how far a stick lights a key) | 0.20 |
| Speed | on |
| mph instead of km/h | off |
| Graph of the last three seconds (Bars) | off |
| Gear | on |
| RPM (Wheel) | on |

**Where it runs:** alone and online. **Rights:** interface and reading the race, no network.

**Limits:** it only shows inputs and cannot change them.

---

## Horizon Scripts

Runs small mods written in AngelScript from a folder: clocks, widgets, small helpers.

**How it works**

1. A script is a folder in `<data folder>/scripts` with `info.toml` (name, version, rights) and `main.as` (the code).
2. The plugin finds it while the game runs, and loads it again when you save a file.
3. Its page in the OpenTMF menu lists the scripts, with problems and what they print.

**Controls and settings:** each script brings its own.

**Where it runs:** alone and online. **Rights:** interface, reading the race, game control.

**Limits:** scripts read the race but do not change it. The launcher's *Mods* page cannot install single scripts yet; copy their folder.

To write one: [CONTRIBUTING.md](../CONTRIBUTING.md#make-a-mod) and the
[scripting guide](https://github.com/cheatoskar/horizon-client/blob/main/docs/scripting.md).
