# The OpenTMF track editor

![The OpenTMF editor: a round gate and the plate that opens it, joined by a line, with two more gates behind](images/editor-opentmf.jpg)

*Simple* and *Advanced* work as in the original. The third editor, *OpenTMF*, is a preview and adds:

- **Areas** (`B`): mark blocks, then fill, replace, copy, move, turn, mirror or empty them.
- **Free placing** (`F`): blocks may be stacked and built into each other. The game's own blocks can be placed freely too.
- **Own building blocks** (`O`): put a 3D model (`.glb`) into a folder and place it in any size and direction; the car drives on it, and the track file carries it.
- **Tunnels and openings**, cut through one block or several, straight or around a bend, with a gate in them if you like.
- **Objects** (`P`): item boxes, portals and their surfaces, gates, platforms, switches, plates, a football pitch. A line joins things that work together, such as a plate and its gate. They look as they do in a race, and a red mark says why something cannot stand there.
- **Larger maps:** 64x64 and 128x128 cells on open ground without the stadium.
- **Validating and test drives** run with everything on the track.

Gates, platforms and the other moving parts are always among the *Objects*. Item boxes, portals, meeting points and the football pitch
appear once their game mode is switched on on the launcher's *Mods* page.

The larger maps only load in OpenTMF, and the additions only work there.

## Tracks built by an AI agent (beta)

`opentmf-map-mcp` in the download is an MCP server for coding agents such as Claude Code: the agent searches blocks, builds a track, drives it, looks at pictures of it and checks it for shortcuts. Stadium only for now. It starts only when your agent starts it, and has no network connection of its own. It builds normal tracks for the original game and tracks with the objects of OpenTMF. Setup: in the launcher under *Settings*, *Map-MCP*, or [docs/MAP-MCP.md](MAP-MCP.md).
