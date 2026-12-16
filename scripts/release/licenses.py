"""License summary and notice collection for all third-party crates.

Usage:
  cargo metadata --format-version 1 --locked > meta.json
  python scripts/release/licenses.py meta.json table.md [notices-dir]

table.md: Markdown table "license expression | crates | count".
notices-dir (optional): writes THIRD-PARTY-CRATES.txt with every crate's own license/notice files (verbatim) and
Apache-2.0.txt once; Apache-2.0 boilerplate files of individual crates are replaced by a reference to it.
Only crates reachable from the workspace through normal/build dependencies (any target) are included.
"""
import json
import re
import sys
from collections import defaultdict
from pathlib import Path

meta = json.load(open(sys.argv[1], encoding="utf-8"))
ws = set(meta["workspace_members"])
pkgs = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

seen = set()
stack = list(ws)
while stack:
    pid = stack.pop()
    if pid in seen:
        continue
    seen.add(pid)
    for d in nodes[pid]["deps"]:
        if {k["kind"] for k in d["dep_kinds"]} - {"dev"}:
            stack.append(d["pkg"])

shipped = sorted((pkgs[i] for i in seen if i not in ws), key=lambda p: (p["name"], p["version"]))

by_lic = defaultdict(list)
for p in shipped:
    lic = p.get("license") or ("license-file: " + str(p.get("license_file")))
    by_lic[lic].append(f'{p["name"]} {p["version"]}')

with open(sys.argv[2], "w", encoding="utf-8", newline="\n") as out:
    out.write(f"Third-party crates (normal and build dependencies, all targets): {len(shipped)}\n\n")
    out.write("| License expression | Crates | Count |\n|---|---|---|\n")
    for lic, names in sorted(by_lic.items(), key=lambda kv: (-len(kv[1]), kv[0])):
        out.write(f"| `{lic}` | {', '.join(names)} | {len(names)} |\n")

for n, k in sorted(((len(v), k) for k, v in by_lic.items()), reverse=True):
    print(f"{n:4d}  {k}")

if len(sys.argv) > 3:
    notices = Path(sys.argv[3])
    notices.mkdir(parents=True, exist_ok=True)
    name_rx = re.compile(r"^(licen[cs]e|copying|notice|copyright|unlicense|ofl|ufl)", re.I)
    apache_rx = re.compile(r"Apache License\s+Version 2\.0, January 2004", re.I)
    apache_text = None
    missing = []
    with open(notices / "THIRD-PARTY-CRATES.txt", "w", encoding="utf-8", newline="\n") as out:
        out.write("License and notice files of the Rust crates compiled into this software.\n"
                  "Apache-2.0 license texts are identical boilerplate and are given once in Apache-2.0.txt.\n\n")
        for p in shipped:
            root = Path(p["manifest_path"]).parent
            files = sorted(f for f in root.rglob("*") if f.is_file() and name_rx.match(f.name)
                           and len(f.relative_to(root).parts) <= 2 and f.suffix.lower() not in {".rs", ".ttf"})
            lic = p.get("license") or "see files"
            out.write(f"{'=' * 78}\n{p['name']} {p['version']} ({lic})\n{'=' * 78}\n")
            if not files:
                missing.append(f"{p['name']} {p['version']}")
                out.write("(no license file in the published crate; license expression above applies)\n\n")
                continue
            for f in files:
                text = f.read_text(encoding="utf-8", errors="replace")
                if apache_rx.search(text):
                    apache_text = apache_text or text
                    out.write(f"[{f.relative_to(root).as_posix()}: Apache License 2.0, see Apache-2.0.txt]\n\n")
                else:
                    out.write(f"[{f.relative_to(root).as_posix()}]\n{text.strip()}\n\n")
    if apache_text:
        (notices / "Apache-2.0.txt").write_text(apache_text, encoding="utf-8", newline="\n")
    print(f"notices: {len(shipped)} crates, {len(missing)} without license file")
