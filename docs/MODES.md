# Adding a game mode

For developers and their AI agents. A mode changes the rules of a race: items, football, collisions. If you only want a
widget, a tool or a look, write a [mod](../CONTRIBUTING.md#make-a-mod) instead.

A mode is **one folder and one line**:

```
crates/tmf-client/src/modes/<name>/     your code
crates/tmf-client/src/modes.rs          <name>,        in the list `modes! { … }` at the top
```

[`crates/tmf-client/src/modes/tailwind`](../crates/tmf-client/src/modes/tailwind) is a complete example of 120 lines plus
tests: every checkpoint gives a gust, the item button uses it. It is built for the tests only. Copy it, rename it, and take
`example: true` and `#[cfg(test)]` away. Then try it: `TMF_EXPERIMENT=<name>` switches a mode on in every race.

## The parts

| Part | Trait | Runs |
|---|---|---|
| Rules | `ModeRules` in `crates/tmf-modes/src/ruleset.rs` | 100 times a second, once for all cars |
| Picture, sound, race display | `Face` in `crates/tmf-client/src/modes/face.rs` | every frame |
| Line in the list | `ModeEntry` in `crates/tmf-client/src/modes/registry.rs` | before a race |
| Only if effects are not enough | `Beside` in `crates/tmf-client/src/modes/car.rs` | beside one car's simulation |

Every method has a default; fill in what you need.

- **Rules** get the state of all cars at one tick (`Race`: place, speed, wheels on the ground, checkpoints, `button`) and
  answer with `Effect`s on the cars (push, slow down, spin, respawn, put somewhere). They never touch a car themselves.
- **The face** gets what the rules said (`View`, `Event`) and adds shapes to each view, sounds (`Out::noise`), sentences
  (`Out::say`) and one line on the race display (`status`).
- **The key**: the item button reaches the rules as `PlayerTick::button`, for keyboard, gamepad, split screen and network
  alike. `ModeEntry::button` is what the loading picture says about it. A second key, for jumps, and both keys as they are
  held only reach a `Beside` (`Buttons::stick`); `ModeEntry::jump` names it.
- **Football** is the example for a `Beside`: jumps and thrust act on the own car at once
  (`crates/tmf-modes/src/football/flight.rs`), the rules keep the tank. Every number that decides how it feels is in
  `football/feel.rs` next to it. Its walls with a round foot are said twice (`football/bowl.rs`): as triangles for the cars
  (`tmf_track3d::pieces::arena` puts them beside the track) and as a formula for the ball, so a server needs no physics.
- **Teams on a server**: `crates/tmf-mp/src/lineup.rs` draws who plays the next match and who waits; the rules get the teams
  in `Setup::teams` and say who has won in `ServerMode::result`. The two arenas that come with the game are in
  `crates/tmf-modes/src/football/arena.rs`, and `crates/tmf-mp/src/arena.rs` picks the one that fits the number of players.

## Rules of the rules

- The same input gives the same bits on every computer: no clock, no random numbers of the system (`tmf_modes::rng`), only
  `+ - * /` and `sqrt`, no order that depends on a hash map or a thread.
- Exchanging two players exchanges their results.
- With all modes off nothing runs and the physics stays bit-identical to the original.
- What comes from a file or the network is checked before use and never panics.

## More than a race at one computer

The folder and the line are enough for races alone and in split screen. The rest is opt-in, one entry each; a test names the
one that is missing.

| You want | Add |
|---|---|
| Menu, launcher, server page: title and settings | an `Info` in `crates/tmf-modes/src/catalog.rs`, a field in `options.rs` for each setting |
| An add-on that players switch on | an `Addon` of `Kind::Mode` in `crates/tmf-ui/src/addons.rs`, its picture and texts in the launcher |
| Tracks that ask for it | the name in `MODES`, new objects as text lines, both in `crates/tmf-modes/src/objects.rs` |
| Network races | move the rules to `crates/tmf-modes/src/<name>.rs`; a name at the **end** of `modes!` in `crates/tmf-mp/src/game.rs`; a `Def` in `crates/tmf-mp/src/modes.rs`; `merge` in your `ModeEntry` |
| Something new in the picture that others and recordings see | a field in `View` (`crates/tmf-modes/src/lib.rs`), its `News` in `crates/tmf-mp/src/modes/rules.rs`, its place in `crates/tmf-modes/src/run.rs` |

**At most eight modes in a network game.** Two places have room for eight and older programs refuse more: the list of modes
in a track's offer (`MAX_MODES` in `crates/tmf-mp/src/modes.rs`) and the one byte in the list of servers. The welcome message
of a server shares its eight entries between the switches of the server, which go first, and the modes, which may be cut.
Six are in use. A ninth needs a new protocol version; talk to us before.

Names on the network and in files stay for good, and new fields are left out while they have their default: older programs
have to keep reading what they know. Raise `Def::version` whenever a byte or a rule of the network half changes.

## Check it, without a window

```
cargo test -p tmf-modes -p tmf-mp
cargo test -p tmf-client modes::
```

What your mode is tested for as soon as it is in the list (`crates/tmf-client/src/modes/registry.rs`,
`crates/tmf-mp/src/modes.rs`):

- it is in every table it needs, and the message names the missing one;
- two cars drive the same race twice, once with threads that stumble: not a bit differs;
- picture, race display and restart work without a window, here and under the rules of a server;
- its server half survives 20,000 broken messages.

Write tests of your own for what the mode does; `modes/tailwind/mod.rs` shows how to drive two cars past a checkpoint.
Then the whole: `cargo test --workspace`, and `replay-check <Packs> C15-Speed_4869.Replay.Gbx` still says 48690 ms.
