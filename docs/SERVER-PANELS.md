# Server panels during a race

A server can put small panels at the left or right edge of the players' screens, as known from XASECO servers. **All are off
at first**; without a panel switched on no additional packet goes to the players. Players with 0.4.1 or older take part as
usual and see nothing of them.

## Switching them on

`[panels]` in `server.toml`, *Settings* on the management page or *Advanced* on the launcher's Servers page:

| Switch | Panel |
|---|---|
| `live` | Ranking of the first six: best time of the first, gaps of the others; in Rounds and Cup the points |
| `records` | The six best times on the track, one for each player. Only times the server has driven again itself: needs `packs` and a build with `fv`. Kept in `records.json` |
| `track` | This track and the next one with their author times |
| `vote` | A button to vote for the next track, while `ballots` is on and no vote is running |
| `welcome` | `welcome_text` (at most 5 lines), until 30 seconds after a player's first start |
| `own` | Your own panels from `panels.json` and from programs |

If chat, votes and panels were all off when a player joined, that player sees what is switched on later only after joining
again. Players hide all panels with **P** or in the race menu under *Advanced*; that is remembered. Buttons react only
while the pointer is visible and free, not in the menu and not while the mouse turns the view.

## Your own panels: `panels.json`

The file lies beside `server.toml` and is read again within two seconds of every change, without a restart. A mistake is
named with its place in the log, and the panels so far stay. Example (`panels.example.json`):

```json
[
  {
    "id": "club",
    "at": "left",
    "size": [0.19, 0.13],
    "items": [
      { "kind": "icon", "area": [0.03, 0.06, 0.1, 0.22], "icon": "star", "color": "fc0" },
      { "kind": "text", "area": [0.15, 0.06, 0.81, 0.22], "text": "$fc0Club night$g on Friday" },
      { "kind": "table", "area": [0.04, 0.34, 0.92, 0.36], "rows": [["Season", "3 of 8"], ["Leader", "$0f0Ada"]] },
      { "kind": "bar", "area": [0.04, 0.8, 0.92, 0.1], "value": 0.375, "color": "0af" }
    ]
  },
  {
    "id": "join",
    "at": "left",
    "size": [0.19, 0.036],
    "back": false,
    "items": [
      { "kind": "button", "area": [0, 0, 1, 1], "text": "I will be there", "action": 1, "color": "063c" }
    ]
  }
]
```

- `id`: small letters, digits, `-`, `_`. `at`: `left_top`, `left`, `left_bottom`, `right_top`, `right`, `right_bottom`.
  Several at the same place are stacked; a smaller `order` is nearer to the corner (the server's own: −50 to −10, else 0).
- `size`: width and height as shares of the screen. `area`: left, top, width, height as shares of the panel.
- `back: false` leaves out the dark glass behind it.
- Items (`kind`): `box`, `text` (`align`: `left`, `center`, `right`), `bar` (`value` 0 to 1), `icon` (`clock`, `flag`,
  `cup`, `star`, `person`, `next`, `check`, `cross`), `table` (`rows`; with `players` = seat numbers each player's own
  row is highlighted) and `button` (`action`: a number from 0 to 65535).
- `color`: 3 or 4 hex digits, the fourth is the opacity. Texts may contain the colour codes of the game.

## Panels from a program

On Linux and macOS through the control socket of the server (`control` in the folder of `server.toml`, for the service
`/run/opentmf`), one JSON line for each request; only the server's user can reach it:

```
{"do":"set_panels","from":"helper","panels":[ ... as above ... ],"seconds":60}
{"do":"take_clicks","from":"helper"}
```

`from` is a name of your choice (not `server`; `file` belongs to the file). With `seconds` the panels disappear by
themselves when the program sends nothing more. `take_clicks` returns the clicks since the last time:
`{"is":"clicks","clicks":[{"panel":"join","action":1,"player":3,"id":"<key>","name":"Ada"}]}`. After 120 seconds of silence
the server closes the connection. For scripts: `opentmf-server --tell <folder> panels helper file.json` and
`... clicks helper`. Windows has no such socket; there you use the file and the same requests to `/api` of the management
page (also `take_clicks` with `file`).

## Limits

The server checks them before sending, the game again on arrival; what exceeds them is not shown.

| | At most |
|---|---|
| Panels at once / together | 12 / a quarter of the picture and 24 kB |
| One panel | 22 % of the width, 45 % of the height, 24 items |
| Table / text | 12 rows of 4 texts / 80 characters including colour codes |
| Sources | 4 (file and programs) |
| Sent to one player | 2 messages and 8 kB per second, changed panels only |
| Clicks of one player | 2 per second, 6 for a moment; 64 wait for the program |

Panels stand only in two strips at the edges (left from 20 to 74 %, right from 32 to 74 % of the height) that the race
display leaves free, at 16:9 as at 4:3; what finds no room there is missing. There are no pictures, addresses, files, scripts
or input fields, and nothing is opened. Invisible characters are removed from all texts.
