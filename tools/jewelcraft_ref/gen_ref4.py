import json, math, importlib
exec(open('/tmp/jcref/setup_jc.py').read())
import bmesh
bpy.context.scene.unit_settings.system = "METRIC"; bpy.context.scene.unit_settings.scale_length = 0.001
from types import SimpleNamespace as NS
df = importlib.import_module("bl_ext.user_default.jewelcraft.operators.distribute_on_curve.distribute_func")
mp = importlib.import_module("bl_ext.user_default.jewelcraft.operators.add_microprong")
Op = mp.OBJECT_OT_microprong_cutter_add

class Ctx:
    space_data = NS(local_view=None)
    def __getattr__(self, k):
        return getattr(bpy.context, k)

def props(cls):
    d = {}
    for k, v in cls.__annotations__.items():
        if hasattr(v, "keywords"):
            d[k] = v.keywords.get("default", 0.0)
    return d

out = []
def mesh_summary(o):
    dg = bpy.context.evaluated_depsgraph_get()
    oe = o.evaluated_get(dg)
    me = oe.to_mesh()
    bm = bmesh.new(); bm.from_mesh(me); bm.transform(o.matrix_world)
    vol = bm.calc_volume(signed=False)
    vs = [v.co.copy() for v in bm.verts]
    bm.free(); oe.to_mesh_clear()
    lo = [min(v[i] for v in vs) for i in range(3)]; hi = [max(v[i] for v in vs) for i in range(3)]
    c = [sum(v[i] for v in vs) / len(vs) for i in range(3)]
    return {"name": o.name, "vol": vol, "lo": lo, "hi": hi, "c": c, "nv": len(vs)}

def run(name, curve_fn, sizes, dist_kw, mp_kw):
    for o in list(bpy.data.objects): bpy.data.objects.remove(o)
    cu = curve_fn()
    bpy.ops.object.jewelcraft_gem_add(cut="ROUND", stone="DIAMOND", size=1.0)
    g = bpy.context.object
    for o in bpy.context.selected_objects: o.select_set(False)
    cu.select_set(True); g.select_set(True); bpy.context.view_layer.objects.active = cu
    wm = bpy.context.window_manager.jewelcraft.sizes
    wm.clear()
    for q, s in sizes:
        it = wm.add(); it.qty = q; it.size = s
    ns = NS(is_distribute=True, rot_x=0.0, rot_z=0.0, loc_z=0.0, start=0.0, end=100.0, use_absolute_offset=False, spacing=0.2, is_invoked=True, report=print)
    for k, v in dist_kw.items(): setattr(ns, k, v)
    ns.execute = lambda ctx: df.execute(ns, ctx)
    df.invoke(ns, bpy.context, NS(ctrl=True))
    bpy.context.view_layer.update()
    gems = [o for o in bpy.data.objects if "gem" in o]
    for o in bpy.data.objects: o.select_set(False)
    for o in gems: o.select_set(True)
    gems.sort(key=lambda o: -o.constraints[0].offset)
    bpy.context.view_layer.objects.active = gems[0]  # first along the path, as Sculta takes it
    m = NS(**props(Op)); m.report = print
    for k, v in mp_kw.items(): setattr(m, k, v)
    m.execute = lambda c: Op.execute(m, c)
    m.set_channel = lambda c, s, e: Op.set_channel(m, c, s, e)
    m.get_curve = Op.get_curve
    before = set(bpy.data.objects)
    Op.invoke(m, Ctx(), None)
    bpy.context.view_layer.update()
    new = [o for o in bpy.data.objects if o not in before]
    rec = {"name": name, "sizes": sizes, "dist": dist_kw, "mp": mp_kw,
           "gems": [{"m": [list(r) for r in o.matrix_world]} for o in gems],
           "between": [], "side": [], "channel": None}
    for o in new:
        if "Channel" in o.name:
            rec["channel"] = mesh_summary(o)
        elif o.constraints:
            rec["between"].append({"m": [list(r) for r in o.matrix_world], **mesh_summary(o)})
        else:
            rec["side"].append(mesh_summary(o))
    out.append(rec)

def size_curve(d=17.35):
    def f():
        bpy.ops.curve.jewelcraft_size_curve_add(diameter=d)
        return bpy.context.object
    return f
def open_path():
    bpy.ops.curve.primitive_bezier_curve_add()
    o = bpy.context.object; o.scale = (6, 6, 6)
    bpy.ops.object.transform_apply(scale=True)
    return o

r90 = math.radians(90)
run("ring_open", size_curve(), [(7, 1.3)], dict(rot_x=r90, start=0.0, end=30.0), dict(rot_x=r90))
run("ring_closed", size_curve(), [(18, 1.5)], dict(rot_x=r90), dict(rot_x=r90, channel_diameter=0.6, channel_loc_z=-0.2))
run("open_grad", open_path, [(2, 1.2), (2, 1.5), (1, 2.0)], dict(use_absolute_offset=True, spacing=0.2, start=10.0), dict(between_loc_z=-0.1))
json.dump(out, open("/tmp/jcref/out/ref4.json", "w"))
print("ok", [(o["name"], len(o["gems"]), len(o["between"]), len(o["side"]), o["channel"] and o["channel"]["nv"]) for o in out])
