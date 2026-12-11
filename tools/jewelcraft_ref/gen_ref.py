import json, sys, math
from types import SimpleNamespace as NS
exec(open('/tmp/jcref/setup_jc.py').read())
from mathutils import Vector
P = "bl_ext.user_default.jewelcraft"
import importlib; gemlib = importlib.import_module(P + ".lib.gemlib")
import importlib
cutter_mesh = importlib.import_module(P + ".operators.add_cutter.cutter_mesh")
cutter_presets = importlib.import_module(P + ".operators.add_cutter.cutter_presets")
prongs_mesh = importlib.import_module(P + ".operators.add_prongs.prongs_mesh")
prongs_presets = importlib.import_module(P + ".operators.add_prongs.prongs_presets")
import bmesh

def dims_of(cut, size):
    bpy.ops.object.jewelcraft_gem_add(cut=cut, stone="DIAMOND", size=size)
    ob = bpy.context.object
    bpy.context.view_layer.update()
    d = ob.dimensions.copy()
    bpy.data.objects.remove(ob)
    return d

def dump(bm):
    bm.normal_update()
    vol = bm.calc_volume(signed=True)
    return {"v": [[round(c, 6) for c in v.co] for v in bm.verts],
            "f": [[v.index for v in f.verts] for f in bm.faces], "vol": vol}

def cutter_ns(cut, d):
    ns = NS(cut=cut, shape=gemlib.CUTS[cut].shape, handle_dim=NS(), girdle_dim=NS(), hole_dim=NS(), mul_1=1.0, mul_2=1.0, mul_3=1.0)
    cutter_presets.init_presets(ns, d)
    return ns

out = {"cutters": {}, "prongs": {}}
for cut in gemlib.CUTS:
    d = dims_of(cut, 2.0)
    out.setdefault("dims", {})[cut] = list(d)
    variants = {"default": {}}
    variants["no_hole"] = {"use_hole": False}
    variants["no_handle"] = {"use_handle": False}
    variants["seat"] = {"seat_depth": 0.3}
    if cut not in ("CUSHION",):
        variants["curve_seat"] = {"use_curve_seat": True}
    for vn, ch in variants.items():
        ns = cutter_ns(cut, d)
        for k, v in ch.items():
            setattr(ns, k, v)
        if ch.get("use_hole") is False:
            ns.hole_dim.z1, ns.culet_z = ns.culet_z, ns.hole_dim.z1
            ns.hole_dim.y, ns.culet_size = ns.culet_size, ns.hole_dim.y
        if ch.get("use_handle") is False:
            ns.girdle_dim.z1, ns.table_z = ns.table_z, ns.girdle_dim.z1
        bm = cutter_mesh.get(ns, d, d)
        out["cutters"][f"{cut}/{vn}"] = dump(bm)
        bm.free()
    ns = NS()
    prongs_presets.init_presets(ns, d, cut, gemlib.CUTS[cut].shape)
    bm = prongs_mesh.get(ns, round(d.y, 2))
    rec = dump(bm); rec["params"] = {k: getattr(ns, k) for k in vars(ns)}
    out["prongs"][cut] = rec
    bm.free()
json.dump(out, open("/tmp/jcref/out/ref.json", "w"))
print("ok", len(out["cutters"]), len(out["prongs"]))
