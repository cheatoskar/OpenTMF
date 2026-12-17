"""Summaries for scripts/ci/checks.sh output.

  python3 report.py summary <out-dir>                 -> <out>/report.json, <out>/report.md (stdlib only)
  python3 report.py compare <a-out> <b-out> <dest>    -> pixel diff and contact sheet of shots/ (needs Pillow, numpy)
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path


def read_tsv(p: Path) -> list[list[str]]:
    if not p.exists():
        return []
    return [line.rstrip("\n").split("\t") for line in p.read_text(encoding="utf-8", errors="replace").splitlines() if line]


def grep(p: Path, pattern: str) -> list[str]:
    if not p.exists():
        return []
    rx = re.compile(pattern)
    return [m.group(0) for line in p.read_text(encoding="utf-8", errors="replace").splitlines() if (m := rx.search(line))]


def summary(out: Path) -> None:
    checks = [{"name": r[0], "exit": r[1], "seconds": int(r[2]) if len(r) > 2 and r[2].isdigit() else None}
              for r in read_tsv(out / "results.tsv")]
    physics = [{"track": r[0], "ms": r[1], "reference_ms": r[2] if len(r) > 2 else "-", "subtick": r[3] if len(r) > 3 else ""}
               for r in read_tsv(out / "physics" / "finish.tsv")]
    fps = {}
    for log in sorted((out / "logs").glob("fps-*.log")) + [out / "logs" / "client-fps.log"]:
        fps[log.stem] = grep(log, r"(FPS [0-9].*|FPS average.*|Adapter: .*|Graphics in effect.*)")
    adapters = sorted({a for log in (out / "logs").glob("rb-*.log") for a in grep(log, r"Adapter: .*")})
    shots = sorted(p.name for p in (out / "shots").glob("*") if p.is_file())
    data = {"checks": checks, "physics": physics, "fps": fps, "adapters": adapters, "shots": shots}
    (out / "report.json").write_text(json.dumps(data, indent=2), encoding="utf-8")

    ok = sum(1 for c in checks if c["exit"] == "0")
    md = [f"# Check report ({ok}/{len(checks)} checks exit 0)", "", "Adapters: " + ", ".join(adapters or ["-"]), "",
          "## Checks", "", "| check | exit | s |", "|---|---|---|"]
    md += [f"| {c['name']} | {c['exit']} | {c['seconds']} |" for c in checks]
    md += ["", "## Physics (finish time ms)", "", "| track | OptimizedCpu | Reference | sub-tick |", "|---|---|---|---|"]
    md += [f"| {p['track']} | {p['ms']} | {p['reference_ms']} | {p['subtick']} |" for p in physics]
    md += ["", "## FPS", ""]
    for k, v in fps.items():
        md.append(f"- {k}: " + " / ".join(v))
    md += ["", f"## Shots ({len(shots)})", ""] + [f"- {s}" for s in shots]
    (out / "report.md").write_text("\n".join(md) + "\n", encoding="utf-8")
    print("\n".join(md[:3]))


def compare(a: Path, b: Path, dest: Path) -> None:
    import numpy as np
    from PIL import Image, ImageDraw

    dest.mkdir(parents=True, exist_ok=True)
    rows = []
    names = sorted({p.name for p in (a / "shots").glob("*.png")} | {p.name for p in (b / "shots").glob("*.png")})
    tiles = []
    for n in names:
        pa, pb = a / "shots" / n, b / "shots" / n
        if not (pa.exists() and pb.exists()):
            rows.append((n, "missing in " + ("A" if not pa.exists() else "B"), "", "", ""))
            continue
        ia, ib = Image.open(pa).convert("RGB"), Image.open(pb).convert("RGB")
        if ia.size != ib.size:
            rows.append((n, f"size {ia.size} vs {ib.size}", "", "", ""))
            ib = ib.resize(ia.size)
        xa, xb = np.asarray(ia, dtype=np.int16), np.asarray(ib, dtype=np.int16)
        d = np.abs(xa - xb).max(axis=2)
        mad = float(np.abs(xa - xb).mean())
        rows.append((n, "ok", f"{mad:.2f}", f"{(d > 16).mean() * 100:.2f}", f"{int(d.max())}"))
        heat = Image.fromarray(np.clip(d * 4, 0, 255).astype(np.uint8)).convert("RGB")
        tiles.append((n, ia, ib, heat, mad))
    md = ["| shot | state | MAD (0-255) | px > 16 (%) | max |", "|---|---|---|---|---|"]
    md += [f"| {r[0]} | {r[1]} | {r[2]} | {r[3]} | {r[4]} |" for r in rows]
    (dest / "pixeldiff.md").write_text("\n".join(md) + "\n", encoding="utf-8")
    tw, th = 384, 216
    for start in range(0, len(tiles), 12):
        part = tiles[start:start + 12]
        sheet = Image.new("RGB", (tw * 3, (th + 18) * len(part)), (20, 20, 20))
        draw = ImageDraw.Draw(sheet)
        for i, (n, ia, ib, heat, mad) in enumerate(part):
            y = i * (th + 18)
            for j, im in enumerate((ia, ib, heat)):
                sheet.paste(im.resize((tw, th)), (j * tw, y + 18))
            draw.text((4, y + 3), f"{n}  A | B | diff x4   MAD {mad:.2f}", fill=(255, 255, 255))
        sheet.save(dest / f"contact-{start // 12:02d}.jpg", quality=88)
    print("\n".join(md))


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "summary":
        summary(Path(sys.argv[2]))
    elif len(sys.argv) == 5 and sys.argv[1] == "compare":
        compare(Path(sys.argv[2]), Path(sys.argv[3]), Path(sys.argv[4]))
    else:
        print(__doc__)
        sys.exit(2)
