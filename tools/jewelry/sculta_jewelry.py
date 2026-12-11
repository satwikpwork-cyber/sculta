#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Jewelry design report for a Sculta model: stones, carats, metal weight, ring size.

Runs `sculta eval` on a Sculta-Pipe script and measures the result with JewelCraft's
Blender-free gem, alloy and ring-size tables (see jewelcraft/__init__.py).

Naming convention for parts:
  gem_<stone>_<cut>[_label]  a stone, or several identical ones placed with add(..., at=[...]);
                             e.g. gem_diamond_round_center, gem_ruby_oval_side,
                             gem_cubic_zirconia_princess_pave. Separate pieces in one gem
                             part each count as one stone.
  shank*                     the band; its finger hole gives the ring size
                             (override with --ring-part).
  ref_*                      reference geometry: not weighed.
  anything else              metal: weighed with each alloy.

Usage:
  python3 tools/jewelry/sculta_jewelry.py ring.sculta
  python3 tools/jewelry/sculta_jewelry.py ring.sculta --alloy "Yellow Gold 18K" --json
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from collections import defaultdict
from math import pi
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from jewelcraft import gemlib, ringsizelib  # noqa: E402

UNIT_TO_MM = {"m": 1000.0, "cm": 10.0, "mm": 1.0, "um": 0.001, "in": 25.4, "ft": 304.8}
RING_FORMATS = ("US", "UK", "CH", "JP", "HK")
WEIGHTING_DIR = HERE / "jewelcraft" / "weighting"


# Running Sculta
# ---------------------------


def sculta_command(explicit: str | None) -> list[str]:
    if explicit:
        return [explicit] if not explicit.endswith(".mjs") else ["node", explicit]
    env = os.environ.get("SCULTA_BIN")
    if env:
        return [env] if not env.endswith(".mjs") else ["node", env]
    on_path = shutil.which("sculta")
    if on_path:
        return [on_path]
    for build in ("release", "debug"):
        native = HERE.parent.parent / "target" / build / "sculta"
        if native.is_file():
            return [str(native)]
    wasm_cli = HERE.parent.parent / "bin" / "sculta.mjs"
    if wasm_cli.is_file() and shutil.which("node"):
        return ["node", str(wasm_cli)]
    raise SystemExit("sculta not found: pass --sculta, set SCULTA_BIN, or build it with cargo build --release")


def run_sculta(cmd: list[str], script: Path, unit: str | None) -> tuple[dict, str, Path]:
    """Return (eval JSON, model unit, path of a whole-scene .obj export)."""
    tmp = Path(tempfile.mkdtemp(prefix="sculta_jewelry_"))
    obj = tmp / "scene.obj"
    args = [*cmd, "eval", "--json", "--scene", "--out", str(obj)]
    if unit:
        args += ["--unit", unit]
    args.append(str(script))
    res = subprocess.run(args, capture_output=True, text=True, check=False)
    try:
        data = json.loads(res.stdout)
    except json.JSONDecodeError:
        raise SystemExit(f"sculta failed (exit {res.returncode}):\n{res.stdout}{res.stderr}") from None
    if not data.get("ok"):
        raise SystemExit(f"sculta failed:\n{data.get('text') or res.stdout}")
    m = re.search(r"\bunit=(\w+)", data.get("text", ""))
    model_unit = m.group(1) if m else (unit or "m")
    return data, model_unit, obj


# Mesh helpers (plain Python, from the .obj export)
# ---------------------------


def read_obj(path: Path) -> dict[str, tuple[list[tuple[float, float, float]], list[list[int]]]]:
    """Return {object name: (vertices, faces)}; faces index into that object's own vertices."""
    verts: list[tuple[float, float, float]] = []
    objects: dict[str, list[list[int]]] = {}
    current = None
    with path.open() as f:
        for line in f:
            if line.startswith("v "):
                x, y, z = line.split()[1:4]
                verts.append((float(x), float(y), float(z)))
            elif line.startswith("o "):
                current = objects.setdefault(line[2:].strip(), [])
            elif line.startswith("f ") and current is not None:
                current.append([int(tok.split("/")[0]) - 1 for tok in line.split()[1:]])
    out = {}
    for name, faces in objects.items():
        remap: dict[int, int] = {}
        local_v = []
        local_f = []
        for face in faces:
            lf = []
            for i in face:
                if i not in remap:
                    remap[i] = len(local_v)
                    local_v.append(verts[i])
                lf.append(remap[i])
            local_f.append(lf)
        out[name] = (local_v, local_f)
    return out


def components(verts: list, faces: list[list[int]]) -> list[list[int]]:
    """Vertex index groups of the separate pieces of a mesh."""
    parent = list(range(len(verts)))

    def find(i: int) -> int:
        while parent[i] != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    for face in faces:
        r0 = find(face[0])
        for i in face[1:]:
            ri = find(i)
            if ri != r0:
                parent[ri] = r0
    groups: dict[int, list[int]] = defaultdict(list)
    for i in range(len(verts)):
        groups[find(i)].append(i)
    return list(groups.values())


def bbox_size(points) -> tuple[float, float, float]:
    xs, ys, zs = zip(*points)
    return (max(xs) - min(xs), max(ys) - min(ys), max(zs) - min(zs))


def section_loops(verts: list, faces: list[list[int]], axis: int, level: float) -> list[list[tuple[float, float]]]:
    """Closed loops where the plane coord[axis] == level cuts the mesh, as 2D points."""
    u, v = [a for a in range(3) if a != axis]
    adjacency: dict[tuple[int, int], list[tuple[int, int]]] = defaultdict(list)
    points: dict[tuple[int, int], tuple[float, float]] = {}

    def crossing(i: int, j: int):
        a, b = verts[i], verts[j]
        da, db = a[axis] - level, b[axis] - level
        if (da < 0) == (db < 0):
            return None
        key = (min(i, j), max(i, j))
        if key not in points:
            t = da / (da - db)
            points[key] = (a[u] + t * (b[u] - a[u]), a[v] + t * (b[v] - a[v]))
        return key

    for face in faces:
        for k in range(1, len(face) - 1):
            tri = (face[0], face[k], face[k + 1])
            hits = [h for h in (crossing(tri[0], tri[1]), crossing(tri[1], tri[2]), crossing(tri[2], tri[0])) if h]
            if len(hits) == 2 and hits[0] != hits[1]:
                adjacency[hits[0]].append(hits[1])
                adjacency[hits[1]].append(hits[0])

    loops = []
    seen = set()
    for start in adjacency:
        if start in seen:
            continue
        loop = [start]
        seen.add(start)
        prev, cur = None, start
        while True:
            nxt = next((n for n in adjacency[cur] if n != prev and n not in seen), None)
            if nxt is None:
                break
            loop.append(nxt)
            seen.add(nxt)
            prev, cur = cur, nxt
        if len(loop) >= 3:
            loops.append([points[k] for k in loop])
    return loops


def polygon_area(pts: list[tuple[float, float]]) -> float:
    return abs(sum(x0 * y1 - x1 * y0 for (x0, y0), (x1, y1) in zip(pts, pts[1:] + pts[:1]))) / 2


def finger_hole_diameter(verts: list, faces: list[list[int]], axis: int | None) -> tuple[float, int] | None:
    """Inner diameter (model units) of the band, cut across its width at mid-height."""
    size = bbox_size(verts)
    if axis is None:
        axis = min(range(3), key=lambda a: size[a])
    lo = min(p[axis] for p in verts)
    level = lo + size[axis] * 0.5 + size[axis] * 1e-6
    loops = section_loops(verts, faces, axis, level)
    if len(loops) < 2:
        return None
    loops.sort(key=polygon_area, reverse=True)
    hole = loops[1]  # largest loop is the outside; the next largest is the finger hole
    w, h = bbox_size([(x, y, 0.0) for x, y in hole])[:2]
    return (w + h) / 2, axis


# Report
# ---------------------------


def load_alloys(names: list[str] | None, density: float | None) -> list[tuple[str, float]]:
    if density is not None:
        return [("Custom", density)]
    lists = {}
    for path in sorted(WEIGHTING_DIR.glob("*.json")):
        for m in json.loads(path.read_text(encoding="utf-8")):
            lists.setdefault(m["name"].lower(), (m["name"], m["density"]))
    if not names:
        precious = json.loads((WEIGHTING_DIR / "Precious.json").read_text(encoding="utf-8"))
        return [(m["name"], m["density"]) for m in precious]
    out = []
    for n in names:
        hit = lists.get(n.lower())
        if hit is None:
            raise SystemExit(f"Unknown alloy {n!r}. Known: {', '.join(v[0] for v in lists.values())}")
        out.append(hit)
    return out


def parse_gem_name(name: str) -> tuple[str, str] | None:
    """gem_<stone>_<cut>[_label] -> (STONE, CUT) keys of gemlib, longest names first."""
    if not name.lower().startswith("gem_"):
        return None
    rest = name[4:].upper()
    for stone in sorted(gemlib.STONES, key=len, reverse=True):
        if rest == stone or rest.startswith(stone + "_"):
            tail = rest[len(stone) + 1:]
            for cut in sorted(gemlib.CUTS, key=len, reverse=True):
                if tail == cut or tail.startswith(cut + "_"):
                    return stone, cut
            return stone, tail.split("_")[0] or "?"
    return rest.split("_")[0], "?"


def build_report(data: dict, unit: str, obj: Path, args) -> dict:
    to_mm = UNIT_TO_MM.get(unit, 1.0)
    meshes = read_obj(obj)
    parts = data["parts"]
    warnings = list(data.get("warnings", []))

    gems: dict[tuple, int] = defaultdict(int)
    metal_mm3 = 0.0
    metal_parts = []
    for name, inv in sorted(parts.items()):
        if name.startswith("ref_"):
            continue
        gem = parse_gem_name(name)
        if gem is None:
            metal_mm3 += inv["volume"] * to_mm**3
            metal_parts.append(name)
            continue
        stone, cut = gem
        if stone not in gemlib.STONES or cut not in gemlib.CUTS:
            warnings.append(f"{name}: unknown stone or cut ({stone.lower()}, {cut.lower()}); carats not counted")
        verts, faces = meshes.get(name, ([], []))
        pieces = components(verts, faces) if verts else []
        if not pieces:
            warnings.append(f"{name}: no geometry exported")
            continue
        for piece in pieces:
            dims = bbox_size([verts[i] for i in piece])
            size = tuple(sorted((round(d * to_mm, 2) for d in dims), reverse=True))
            gems[(stone, cut, size)] += 1

    stones = []
    for (stone, cut, size), count in sorted(gems.items(), key=lambda kv: (-kv[0][2][0], kv[0][0], kv[0][1])):
        ct = gemlib.ct_calc(stone, cut, size)
        stones.append({
            "stone": gemlib.STONES[stone].name if stone in gemlib.STONES else stone.title(),
            "cut": gemlib.CUTS[cut].name if cut in gemlib.CUTS else cut.title(),
            "size_mm": list(size),
            "count": count,
            "ct_each": ct,
            "ct_total": round(ct * count, 3),
        })

    alloys = load_alloys(args.alloy, args.density)
    report = {
        "unit": unit,
        "stones": stones,
        "stone_count": sum(s["count"] for s in stones),
        "diamond_count": sum(s["count"] for s in stones if s["stone"] == "Diamond"),
        "ct_total": round(sum(s["ct_total"] for s in stones), 3),
        "diamond_ct_total": round(sum(s["ct_total"] for s in stones if s["stone"] == "Diamond"), 3),
        "metal": {
            "parts": metal_parts,
            "volume_mm3": round(metal_mm3, 2),
            "weight_g": {n: round(metal_mm3 * d / 1000, 2) for n, d in alloys},
        },
        "ring_size": None,
        "warnings": warnings,
    }

    ring_part = args.ring_part or next((n for n in sorted(parts) if n.lower().startswith("shank")), None)
    if ring_part:
        if ring_part not in meshes:
            warnings.append(f"ring part {ring_part!r} not found")
        else:
            axis = "xyz".index(args.ring_axis) if args.ring_axis else None
            found = finger_hole_diameter(*meshes[ring_part], axis)
            if found is None:
                warnings.append(f"{ring_part}: no finger hole found across its width")
            else:
                dia_model, used_axis = found
                dia = round(dia_model * to_mm, 2)
                cir = dia * pi
                sizes = {"diameter_mm": dia, "circumference_mm": round(cir, 2)}
                for fmt in RING_FORMATS:
                    sizes[fmt] = ringsizelib.to_size_fmt(cir, fmt)
                report["ring_size"] = {"part": ring_part, "axis": "xyz"[used_axis], **sizes}
    return report


def print_report(r: dict) -> None:
    print("Stones")
    if not r["stones"]:
        print("  (no parts named gem_<stone>_<cut>)")
    for s in r["stones"]:
        size = " x ".join(f"{d:g}" for d in s["size_mm"])
        print(f"  {s['count']:>3} x {s['stone']} {s['cut']} {size} mm  {s['ct_each']:.3f} ct each  {s['ct_total']:.3f} ct")
    print(f"  Total: {r['stone_count']} stones, {r['ct_total']:.3f} ct"
          f" (diamonds: {r['diamond_count']}, {r['diamond_ct_total']:.3f} ct)")
    print()
    m = r["metal"]
    print(f"Metal  {m['volume_mm3']:.2f} mm3  ({', '.join(m['parts']) or 'no metal parts'})")
    for name, g in m["weight_g"].items():
        print(f"  {name:<20} {g:.2f} g")
    print()
    rs = r["ring_size"]
    if rs:
        print(f"Ring size  ({rs['part']}, across {rs['axis']})")
        print(f"  Diameter {rs['diameter_mm']:.2f} mm, circumference {rs['circumference_mm']:.2f} mm")
        print("  " + ", ".join(f"{f} {rs[f] if rs[f] is not None else '-'}" for f in RING_FORMATS))
    for w in r["warnings"]:
        print(f"warning: {w}", file=sys.stderr)


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("script", type=Path, help="Sculta-Pipe script")
    p.add_argument("--alloy", action="append", help="alloy to weigh with (repeatable; default: the Precious list)")
    p.add_argument("--density", type=float, help="custom metal density in g/cm3, instead of --alloy")
    p.add_argument("--ring-part", help="part whose finger hole sets the ring size (default: first shank* part)")
    p.add_argument("--ring-axis", choices=("x", "y", "z"), help="finger axis (default: the band's thinnest direction)")
    p.add_argument("--unit", choices=sorted(UNIT_TO_MM), help="model unit, if the script has no units(...)")
    p.add_argument("--sculta", help="sculta binary or bin/sculta.mjs (default: SCULTA_BIN, PATH, this repo)")
    p.add_argument("--json", action="store_true", help="print the report as JSON")
    args = p.parse_args(argv)

    data, unit, obj = run_sculta(sculta_command(args.sculta), args.script, args.unit)
    try:
        report = build_report(data, unit, obj, args)
    finally:
        shutil.rmtree(obj.parent, ignore_errors=True)
    if args.json:
        print(json.dumps(report, indent=2, ensure_ascii=False))
    else:
        print_report(report)
    return 0


if __name__ == "__main__":
    sys.exit(main())
