import json, math, importlib
exec(open('/tmp/jcref/setup_jc.py').read())
bpy.context.scene.unit_settings.system = "METRIC"; bpy.context.scene.unit_settings.scale_length = 0.001
from types import SimpleNamespace as NS
df = importlib.import_module("bl_ext.user_default.jewelcraft.operators.distribute_on_curve.distribute_func")
out = []
def run(name, curve_fn, sizes, **kw):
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
    for k, v in kw.items(): setattr(ns, k, v)
    ns.execute = lambda ctx: df.execute(ns, ctx)
    df.invoke(ns, bpy.context, NS(ctrl=True))
    bpy.context.view_layer.update()
    gems = sorted([o for o in bpy.data.objects if "gem" in o], key=lambda o: -o.constraints[0].offset)
    out.append({"name": name, "kw": kw, "sizes": sizes, "length": 100.0 / ns.base_unit,
                "gems": [{"m": [list(r) for r in o.matrix_world], "dims": list(o.dimensions)} for o in gems]})

def size_curve(d=17.35):
    def f():
        bpy.ops.curve.jewelcraft_size_curve_add(diameter=d)
        return bpy.context.object
    return f
def open_path():
    bpy.ops.curve.primitive_bezier_curve_add()
    return bpy.context.object

run("ring_pct", size_curve(), [(12, 1.5)], rot_x=math.radians(90))
run("ring_abs", size_curve(), [(5, 1.5), (4, 1.2), (3, 1.0)], use_absolute_offset=True, spacing=0.15, rot_x=math.radians(90), start=10.0)
run("ring_tilt_loc", size_curve(), [(6, 1.3)], rot_x=math.radians(80), rot_z=math.radians(15), loc_z=0.4, start=5.0, end=40.0)
run("open_pct", open_path, [(5, 0.3)])
json.dump(out, open("/tmp/jcref/out/ref3.json", "w"))
print("ok", [(o["name"], len(o["gems"]), round(o["length"], 3)) for o in out])
