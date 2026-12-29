# Tracks built by an AI agent (beta)

`opentmf-map-mcp` is a server for the Model Context Protocol (MCP). A coding agent, for example Claude Code, uses it to build
tracks for the Stadium, normal ones for the original game as well as tracks with the objects of OpenTMF: it searches blocks, writes a track as text, saves it as a track file, drives it, looks at it and
checks it for falls and shortcuts. Driving and pictures come from the game itself, which runs without a window meanwhile.

You need OpenTMF, your own installation of TrackMania Nations or United Forever, and an agent that supports MCP.

## Setup

1. Create an empty folder for the tracks, for example `C:\Tracks`.
2. Tell your agent about the server. It lies beside `tmf-client-mods` in the OpenTMF folder and has to stay there.

The launcher has both texts below ready with the paths of your installation: Settings, "Map-MCP". It only copies them;
it changes no settings of other programs.

Claude Code:

```
claude mcp add opentmf-map -- "C:\OpenTMF\opentmf-map-mcp.exe" "C:\Tracks"
```

Agents that are configured with a JSON file:

```json
{
  "mcpServers": {
    "opentmf-map": {
      "command": "C:\\OpenTMF\\opentmf-map-mcp.exe",
      "args": ["C:\\Tracks"]
    }
  }
}
```

On Linux and macOS the program is called `opentmf-map-mcp`. If the game is not found, add `--packs <its Packs folder>`.

3. Ask for a track, for example: "Build a Stadium track of about 40 seconds with a loop and two checkpoints, drive it and
   show me pictures."

To play a finished track, copy its `.Challenge.Gbx` into the `Tracks\Challenges` folder of your TrackMania documents.

## Tools

| Tool | What it does |
|---|---|
| `recipe_help` | Explains the text formats of tracks, objects, own blocks and drives |
| `search_blocks` | Finds blocks by name, folder or purpose, with size and connections |
| `check_track` | Names mistakes by line: overlaps, missing start or finish, open ends |
| `build_track` | Saves the track file and its text; a track that was not built here is never replaced |
| `drive_track` | Drives a plan with one to four cars and says where and why it failed; pictures at any time of the drive |
| `view_track` | Pictures from a free camera or the cameras of a race |
| `prove_track` | Drives the track, the falls and the known shortcuts, and sets the medals |

Portals, gates, platforms, switches, cubes, own models (`.glb` in the same folder) and tunnels can be used. Tracks with them only
work in OpenTMF; every report says so.

## What it may do

- It reads and writes in the folder you give it, and reads the data of your TrackMania installation. Paths that lead out of the folder are refused.
- It opens no network connection. Your agent is a different matter: pictures and texts of the track go to it.
- It uses none of your settings, profiles or records.

## Limits

- Stadium only.
- Pictures have neutral light without the shadows the editor computes, and show no smoke or skid marks. Saved tracks have no preview picture.
- Tracks on which cars must touch each other are driven by one car only.
- A track may have up to 5000 blocks and 2000 own blocks, a model up to 16 MB, a drive up to 10 minutes.
- The first picture takes the longest, because the game loads first.
