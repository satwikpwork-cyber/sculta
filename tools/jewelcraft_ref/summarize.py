"""Shrink the Blender dumps (ref.json, ref2.json) into the test fixture
crates/sculta-core/tests/data/jewelcraft_settings_ref.json (vertex count, volume, bbox, centroid)."""
import json, sys

src = sys.argv[1] if len(sys.argv) > 1 else "/tmp/jcref/out"
dst = sys.argv[2] if len(sys.argv) > 2 else "crates/sculta-core/tests/data/jewelcraft_settings_ref.json"
r1 = json.load(open(f"{src}/ref.json"))
r2 = json.load(open(f"{src}/ref2.json"))


def summ(m):
    v = m["v"]
    n = len(v)
    lo = [min(p[k] for p in v) for k in range(3)]
    hi = [max(p[k] for p in v) for k in range(3)]
    c = [sum(p[k] for p in v) / n for k in range(3)]
    return {"nv": n, "vol": round(m["vol"], 6), "lo": [round(x, 5) for x in lo], "hi": [round(x, 5) for x in hi], "centroid": [round(x, 5) for x in c]}


out = {
    "source": "JewelCraft 3.0.1 run in Blender 5.0.1 (bpy) by tools/jewelcraft_ref/*.py",
    "dims": r1["dims"],
    "cutters": {k: summ(m) for k, m in r1["cutters"].items()},
    "prongs": {k: summ(m) for k, m in r1["prongs"].items()},
    "side": [{"p": c["p"], **summ(c["m"])} for c in r2["side"]],
    "auto": [],
}
for a in r2["auto"]:
    allv = {"v": [p for m in a["prongs"] for p in m["v"]], "vol": sum(m["vol"] for m in a["prongs"])}
    gems = [{"cut": g["cut"], "mat": [[round(x, 7) for x in r] for r in g["mat"]], "dims": [round(x, 7) for x in g["dims"]]} for g in a["gems"]]
    out["auto"].append({"name": a["name"], "gems": gems, **summ(allv)})
open(dst, "w").write(json.dumps(out, indent=0, separators=(",", ":")))
