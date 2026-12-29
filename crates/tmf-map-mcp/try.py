"""Talks to the server as an agent would: python try.py <opentmf-map-mcp binary> <empty work folder> [<tmf-client binary>]

A track with everything is in tests/whole.rs."""
import base64
import json
import pathlib
import subprocess
import sys

TRACK = """name MCP Straight
medals 40000 30000 20000 12000
block StadiumRoadMainStartLine 16 1 4 N
block StadiumRoadMain 16 1 5 N to 16 1 8
block StadiumRoadMainCheckpoint 16 1 9 N
block StadiumRoadMain 16 1 10 N to 16 1 13
block StadiumRoadMainFinishLine 16 1 14 N
"""
BROKEN = """name Broken
block StadiumRoadMainStartLine 16 1 4 N
block StadiumRoadMan 16 1 5 N
block StadiumRoadMain 16 1 4 N
block StadiumRoadMain 16 1 40 N
wall 3
text itembox nowhere
"""

server, folder = sys.argv[1], pathlib.Path(sys.argv[2])
p = subprocess.Popen([server, str(folder)] + [a for c in sys.argv[3:] for a in ("--client", c)], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
bad = []


def raw(data):
    p.stdin.write(data + b"\n")
    p.stdin.flush()
    return json.loads(p.stdout.readline())


def ask(method, **params):
    return raw(json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode())


def call(tool, want_error=False, holds="", **args):
    r = ask("tools/call", name=tool, arguments=args)["result"]
    text = "\n".join(c["text"] for c in r["content"] if c["type"] == "text")
    ok = r["isError"] == want_error and holds in text
    print(f"--- {tool} {'ok' if ok else 'WRONG'}\n{text[:1500]}")
    if not ok:
        bad.append(tool)
    return r


print(ask("initialize", protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "try", "version": "0"}))
p.stdin.write(b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
print([t["name"] for t in ask("tools/list")["result"]["tools"]])
for topic in ["recipe", "objects", "own", "plan"]:
    call("recipe_help", topic=topic, holds="PLAN" if topic == "plan" else topic.upper())
call("search_blocks", query="roadmain line", holds="StadiumRoadMainStartLine")
call("search_blocks", query="roadmain gtcurve3", direction="S", holds="[2, 0, 2] +x StadiumRoadMainClip; [0, 0, 0] -z")
call("check_track", recipe=TRACK.replace("16 1 9 N", "16 0 9 N"), holds="below the ground")
call("check_track", recipe=BROKEN, holds="line 6")
call("check_track", recipe=TRACK, holds="the original game and OpenTMF")
call("check_track", recipe=TRACK + "text needs portal\n", holds="OpenTMF only")
call("check_track", recipe=TRACK + "model ../x 1 2 3\n", holds="plain name")
call("check_track", recipe=TRACK + "model none 1 2 3\n", holds="no none.glb")
call("build_track", recipe=TRACK, file="straight", holds="SAVED")
assert b"opentmf-mode" not in (folder / "straight.Challenge.Gbx").read_bytes()
call("drive_track", file="straight", plan="to 528 470", holds="FINISHED")
call("drive_track", file="straight", plan="to 528 200\nto 900 200\nstop", trace=0, holds="FAILED at line")
r = call("view_track", file="straight", eye=[440, 60, 60], target=[528, 8, 260])
if not r["isError"]:
    (folder / "straight.png").write_bytes(base64.b64decode(r["content"][0]["data"]))
for name in ["../out", "C:/out", "a:b", "nul", "", "x/y", "..", "a.b"]:
    call("build_track", want_error=True, recipe=TRACK, file=name)
call("prove_track", file="straight", plan="to 528 470", holds="NOT PROVEN")
call("drive_track", want_error=True, file="missing", plan="")
call("drive_track", want_error=True, file="straight", plan="fly 3")
call("view_track", want_error=True, file="straight", eye=[1, 2], target=[0, 0, 0], style="shapes")
call("view_track", want_error=True, file="straight", eye=[1, 2], target=[0, 0, 0])
for data in [b"{", b"[]", b"7", b'"x"' * 600000, b'{"id":1,"method":"none"}']:
    code = raw(data)["error"]["code"]
    print("refused", code)
assert ask("ping")["result"] == {}
p.stdin.close()
assert p.wait(10) == 0
print("WRONG:" if bad else "all as wanted", *bad)
sys.exit(bool(bad))
