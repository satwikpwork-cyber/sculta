import json, math, importlib
exec(open('/tmp/jcref/setup_jc.py').read())
bpy.context.scene.unit_settings.system = "METRIC"; bpy.context.scene.unit_settings.scale_length = 0.001
out = {}
for o in list(bpy.data.objects): bpy.data.objects.remove(o)
# Face mesh: a warped grid plus a triangle and a pentagon, faces in arbitrary winding.
verts = [(0,0,0),(3,0,0.4),(6,0,0),(0,3,0.5),(3,3,1.2),(6,3,0.3),(0,6,0),(3,6,0.6),(6,6,0),
         (8,1,1),(10,2,2),(9,4,1.5), (12,0,0),(14,0.5,0.2),(14.5,2.5,1),(13,4,1.5),(11.5,2.2,0.6)]
faces = [(0,1,4,3),(1,2,5,4),(3,4,7,6),(5,4,7,8),(9,10,11),(12,13,14,15,16)]
me = bpy.data.meshes.new("F"); me.from_pydata(verts, [], faces); me.update()
fo = bpy.data.objects.new("F", me); bpy.context.scene.collection.objects.link(fo)
bpy.ops.object.jewelcraft_gem_add(cut="OVAL", stone="DIAMOND", size=1.0)
g = bpy.context.object
g.location = (0.0, 0.0, 0.0)
for o in bpy.context.selected_objects: o.select_set(False)
g.select_set(True); bpy.context.view_layer.objects.active = g
bpy.ops.object.jewelcraft_instance_face("EXEC_DEFAULT", use_coll_move=True, collection_name="GemColl")
df = [o for o in bpy.data.objects if o.modifiers and o.modifiers[0].type == "NODES"][0]
df.data.clear_geometry(); df.data.from_pydata(verts, [], faces); df.data.update()
df.location = (0, 0, 0)
bpy.context.view_layer.update()
dg = bpy.context.evaluated_depsgraph_get()
mats = []
for inst in dg.object_instances:
    if inst.is_instance and inst.instance_object.name == g.name:
        mats.append([list(r) for r in inst.matrix_world])
out["verts"] = verts; out["faces"] = faces; out["gem_dims"] = list(g.dimensions); out["instances"] = mats
json.dump(out, open("/tmp/jcref/out/ref5.json", "w"))
print("ok", len(mats))
