import json, math, importlib
exec(open('/tmp/jcref/setup_jc.py').read())
bpy.context.scene.unit_settings.system = "METRIC"; bpy.context.scene.unit_settings.scale_length = 0.001
sp = importlib.import_module("bl_ext.user_default.jewelcraft.lib.spacing")
bpy.context.scene.jewelcraft.spacing_snap_to_surface = False
out = []
def run(name, gems, locked, radius, steps=3000):
    for o in list(bpy.data.objects): bpy.data.objects.remove(o)
    obs = []
    for (x, y, size) in gems:
        bpy.ops.object.jewelcraft_gem_add(cut="ROUND", stone="DIAMOND", size=size)
        o = bpy.context.object; o.location = (x, y, 0.0); obs.append(o)
    bpy.context.view_layer.update()
    info = {o: sp._Gem(o, max(o.dimensions.xy) / 2.0, 0.2, o in [obs[i] for i in locked]) for o in obs}
    sel = {obs[i] for i in locked}
    for _ in range(steps):
        sp._apply_spacing(info, sel, radius, 0.7, 0.03, 0.5, 1 / 60)
        bpy.context.view_layer.update()
    out.append({"name": name, "gems": gems, "locked": locked, "radius": radius,
                "final": [list(o.matrix_world.translation) for o in obs]})
run("row", [(0, 0, 1.5), (1.6, 0, 1.5), (3.3, 0, 1.5), (4.75, 0, 1.5), (6.6, 0, 1.5), (8.0, 0, 1.5)], [0], 20.0)
run("cluster", [(0, 0, 2.0), (1.7, 0.2, 1.3), (-1.2, 1.3, 1.3), (0.3, 1.8, 1.0), (-0.9, -1.4, 1.3), (1.0, -1.5, 1.0), (2.5, 1.5, 1.0)], [0], 6.0)
json.dump(out, open("/tmp/jcref/out/ref6.json", "w"))
for o in out: print(o["name"], [[round(v, 3) for v in p[:2]] for p in o["final"]])
