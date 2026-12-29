# Making a campaign

A campaign is a folder with its tracks and one text file, `campaign.toml`. OpenTMF finds it without a rebuild and shows it in
*Solo* beside the campaigns of the game: the same list, the same track pages, medals, and *Next* after the finish.

```
<data folder>/campaigns/my-campaign/
    campaign.toml
    1-warm-up.Challenge.Gbx
    2-harder.Challenge.Gbx
```

The data folder is `%LOCALAPPDATA%\tmnf-rust` on Windows and `~/.local/share/tmnf-rust` on Linux. A mod can bring campaigns
too: put them into `campaigns/<name>/` inside the mod's own folder. They are gone from the menu when the mod is switched off.

## campaign.toml

```toml
name = "My campaign"
names = { de = "Meine Kampagne" }    # optional, by the two letters of the language
players = 1                          # optional: 2 to 4 for tracks that need several drivers

[play]                               # optional: a normal race without it
modes = ["portal", "machines"]

[play.options.portal]                # optional: settings of the modes
distance = 200

[[track]]
file = "1-warm-up.Challenge.Gbx"
difficulty = "white"

[[track]]
file = "2-harder.Challenge.Gbx"
difficulty = "green"
play = { modes = [] }                # optional: this track is played differently
```

| Key | Meaning |
|---|---|
| `file` | A track inside this folder; subfolders with `/`. Paths that lead out of it are refused. |
| `difficulty` | `white`, `green`, `blue`, `red`, `black`, or `beginner`, `easy`, `medium`, `hard`, `extreme`. White if left out. |
| `modes` | `portal`, `machines`, `items`, `football`, `coop`, `collision`, `firstperson`, `firewater`. No add-on has to be switched on. |
| `options` | `portal`: `distance` (m, 0 = as far as you see), `own_only`. `items`: `allowed`, `box_seconds`, `checkpoints`. `coop`: `help_after`. `collision`: `bounce`, `spin` (percent). |

With `players = 2` or more a track opens the page of the split screen, with so many seats and the modes of the campaign; more
players can be added there, up to four. The time that counts is that of the last one, and only when everybody has finished.

The order of the tracks is the order of the file within each difficulty. *Next* goes through them all, from white to black.

Limits: 200 tracks, 64 KB for the file, names of one line. A file that cannot be read is left out and the reason is printed to
the log; a track that is missing is left out, the rest is played.

## Tracks

- **Medals** are the bronze, silver, gold and author times of the track file. Validate the track in the editor and set them.
- **The picture** on the track's card is the one in the track file. The editor takes it.
- Best times and medals are kept for each campaign on its own. They never count as records of the track.
- What stands on the track besides blocks (gates, lifts, switches, item boxes) is placed in the "OpenTMF" editor.

### Portal tracks

By default a portal sticks to every even surface. A track can name the materials that take one:

```
portal on StadiumCircuit StadiumRoadTurbo
```

`portal area` lines name single places instead. `portal on everywhere` allows portals everywhere again and leaves the areas their look;
with `portal on surfaces` only the areas count.

Surfaces of a named material look the same on the whole track: pale panels with an oval the size of a portal. Everything else keeps the
look of its block and refuses portals. Give the player a panel wherever a portal helps, and nothing where it would skip the
track. Useful to know:

- The opening is 4.4 m wide and 6 m high; one block is 32 m wide and 8 m high.
- A portal at most 2.2 m above the ground in front of it moves down to the ground, so that cars can drive in.
- A car keeps its speed on the way through. 280 m of run-up out of a panel that leans 27 degrees lift it about 70 m above the panel.
- Shut gates, lifts, cubes and towers stop the shots. Gates made of bars do not: shots pass between the bars.
- After a fall into the water the respawn key goes back to the last checkpoint. Put one on every platform.

The campaigns *Portals* and *Portals Co-op* are made like this. Their sources are in
`crates/tmf-client/assets/campaigns/portal/src` and `portal-coop/src`: `<n>.track` lists
the blocks, `<n>.plan` drives the track, `<n>.falls` falls into the water after every checkpoint, `<n>.cheats` tries the ways
around the idea. On a track for two the plan has a part for each car, and `say` and `await` are how they wait for each other. These build the tracks and check all of it (they need the installed game):

```
cargo test -p tmf-client --features fv -- --ignored build_the_tracks_and_drive_the_plans
cargo test -p tmf-client --features fv -- --ignored the_recorded_runs_reach_the_finish every_fall no_way_around the_editor_keeps
```
