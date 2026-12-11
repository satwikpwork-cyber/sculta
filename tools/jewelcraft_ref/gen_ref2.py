import json, sys, math, importlib
from types import SimpleNamespace as NS
exec(open('/tmp/jcref/setup_jc.py').read())
bpy.context.scene.unit_settings.system = "METRIC"; bpy.context.scene.unit_settings.scale_length = 0.001
import bmesh
from mathutils import Vector, Matrix
P = "bl_ext.user_default.jewelcraft"
mesh = importlib.import_module(P + ".lib.mesh")
pam = importlib.import_module(P + ".operators.add_prongs_auto.prongs_auto_mesh")
prongs_mesh = importlib.import_module(P + ".operators.add_prongs.prongs_mesh")

def dump(bm):
    bm.normal_update()
    return {"v": [[round(c, 6) for c in v.co] for v in bm.verts], "f": [[v.index for v in f.verts] for f in bm.faces], "vol": bm.calc_volume(signed=True)}

def side(p):
    bm = bmesh.new()
    x = p["side_x"] / 2; y = p["side_y"] / 2
    coords = ((x, y, x + p["side_z1"]), (x, y, -x), (0.0, y, -x - p["side_z2"]), (-x, y, -x), (-x, y, x + p["side_z1"]))
    vn = [bm.verts.new(co) for co in coords]
    vsouth = [bm.verts.new((a, -b, c)) for a, b, c in coords]
    bm.faces.new(vn); bm.faces.new(vsouth).normal_flip()
    es, _ = mesh.bridge_verts(bm, vn, vsouth)
    if p["bevel_top"]:
        bmesh.ops.bevel(bm, geom=(es[0], es[4]), affect="EDGES", clamp_overlap=False, offset=p["bevel_top"] / 100.0 * p["side_x"], offset_type="OFFSET", segments=p["seg"], profile=0.5)
    if p["bevel_btm"]:
        bmesh.ops.bevel(bm, geom=(es[1], es[3]), affect="EDGES", clamp_overlap=False, offset=p["bevel_btm"] / 100.0 * p["side_x"], offset_type="OFFSET", segments=p["seg"], profile=0.5)
    if p["bevel_wedge"] and p["side_z2"]:
        bmesh.ops.bevel(bm, geom=(es[2],), affect="EDGES", clamp_overlap=False, offset=p["bevel_wedge"], offset_type="PERCENT", segments=p["seg"], profile=0.5)
    if p["bevel_btm"] or p["bevel_top"] or (p["bevel_wedge"] and p["side_z2"]):
        bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=0.0001)
    return dump(bm)

out = {"side": [], "auto": []}
base = dict(side_x=0.75, side_y=2.0, side_z1=0.5, side_z2=0.0, bevel_top=0.0, bevel_btm=50.0, bevel_wedge=0.0, seg=10)
for ch in [{}, {"bevel_btm": 0.0}, {"bevel_top": 30.0, "bevel_btm": 20.0, "seg": 4}, {"side_z2": 0.3, "bevel_wedge": 40.0, "bevel_btm": 25.0, "seg": 3}]:
    p = dict(base); p.update(ch)
    out["side"].append({"p": p, "m": side(p)})

# Auto prongs on a row of round gems along an arc plus a pair of ovals
def scene(gems):
    obs = []
    for cut, size, loc, rot in gems:
        bpy.ops.object.jewelcraft_gem_add(cut=cut, stone="DIAMOND", size=size)
        ob = bpy.context.object
        ob.location = loc; ob.rotation_euler = rot
        obs.append(ob)
    bpy.context.view_layer.update()
    return obs

R = 10.0
arc = []
for i in range(6):
    a = math.radians(-20 + i * 8)
    arc.append(("ROUND", 1.3 + 0.1 * i, (R * math.sin(a), 0.0, R * math.cos(a)), (0.0, a, 0.0)))
cases = {"arc": arc, "pair": [("OVAL", 3.0, (0, 0, 0), (0, 0, 0)), ("OVAL", 3.0, (2.1, 0.2, 0), (0, 0, 0.3))]}
for name, g in cases.items():
    obs = scene(g)
    infos = pam.create_prongs_auto(obs, 0.4, 0.2, 0.6, 0.5, 0.5, 0.3, 0.025)
    meshes = []
    for info in infos:
        bm = prongs_mesh.create_prong(info.size, info.height, info.height, 0.5, 0.0, 32)
        bm.transform(info.matrix)
        meshes.append(dump(bm)); bm.free()
    out["auto"].append({"name": name, "gems": [{"cut": c, "loc": list(ob.matrix_world.translation), "mat": [list(r) for r in ob.matrix_world], "dims": list(ob.dimensions)} for (c, *_), ob in zip(g, obs)], "prongs": meshes})
    for ob in obs: bpy.data.objects.remove(ob)
json.dump(out, open("/tmp/jcref/out/ref2.json", "w"))
print("ok", len(out["side"]), [len(a["prongs"]) for a in out["auto"]])
