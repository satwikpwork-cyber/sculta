"""Render a Sculta jewelry .glb in Blender Cycles with a studio light setup.

Usage:
    blender --background --python render_jewelry.py -- ring.glb ring.png [--size 1024] [--samples 256] [--frame all|gems]
    (or with the bpy wheel: python render_jewelry.py -- ring.glb ring.png)

Sculta writes gems with KHR_materials_ior / transmission / volume / dispersion and metals as
fully metallic PBR. Blender's glTF importer keeps the refractive index and transmission but
drops dispersion, and Cycles has no dispersion input, so this script rebuilds each dispersive
material as three glass lobes (red, green, blue) with the refractive index of each color.
That brings back the colored flashes ("fire") of a diamond.
"""
import json
import math
import struct
import sys

import bpy
from mathutils import Vector


def args():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else sys.argv[1:]
    opts = {"size": 1024, "samples": 256, "frame": "all"}
    pos = []
    i = 0
    while i < len(argv):
        if argv[i] in ("--size", "--samples"):
            opts[argv[i][2:]] = int(argv[i + 1])
            i += 2
        elif argv[i] == "--frame":
            opts["frame"] = argv[i + 1]
            i += 2
        else:
            pos.append(argv[i])
            i += 1
    if len(pos) != 2:
        sys.exit("usage: render_jewelry.py -- in.glb out.png [--size N] [--samples N]")
    return pos[0], pos[1], opts


def glb_materials(path):
    with open(path, "rb") as f:
        data = f.read()
    n = struct.unpack("<I", data[12:16])[0]
    doc = json.loads(data[20:20 + n])
    return {m.get("name", ""): m for m in doc.get("materials", [])}


def dispersive_glass(mat, gl):
    """Replace mat's nodes with R/G/B glass lobes split by refractive index."""
    ext = gl.get("extensions", {})
    ior = ext.get("KHR_materials_ior", {}).get("ior", 1.5)
    disp = ext.get("KHR_materials_dispersion", {}).get("dispersion", 0.0)
    base = gl.get("pbrMetallicRoughness", {}).get("baseColorFactor", [1, 1, 1, 1])
    # glTF: dispersion = 20 / Abbe; Abbe = (nD - 1) / (nF - nC).
    spread = (ior - 1.0) * disp / 20.0 if disp > 0 else 0.0
    iors = (ior - 0.3 * spread, ior, ior + 0.7 * spread)  # ~C (red), D (yellow-green), F (blue)
    nt = mat.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    prev = None
    for k, n_k in enumerate(iors):
        g = nt.nodes.new("ShaderNodeBsdfGlass")
        g.distribution = "SHARP" if hasattr(g, "distribution") and "SHARP" in [
            e.identifier for e in g.bl_rna.properties["distribution"].enum_items] else g.distribution
        g.inputs["Roughness"].default_value = 0.0
        g.inputs["IOR"].default_value = n_k
        c = [0.0, 0.0, 0.0, 1.0]
        c[k] = base[k] * 3.0  # three lobes each carry one channel; x3 keeps energy
        g.inputs["Color"].default_value = c
        if prev is None:
            prev = g.outputs[0]
        else:
            add = nt.nodes.new("ShaderNodeAddShader")
            nt.links.new(prev, add.inputs[0])
            nt.links.new(g.outputs[0], add.inputs[1])
            prev = add.outputs[0]
    # Mix with weights 1/3 each: average of the three lobes.
    scale = nt.nodes.new("ShaderNodeMixShader")
    black = nt.nodes.new("ShaderNodeBsdfTransparent")
    black.inputs["Color"].default_value = (0, 0, 0, 1)
    scale.inputs["Fac"].default_value = 1.0 / 3.0
    nt.links.new(black.outputs[0], scale.inputs[1])
    nt.links.new(prev, scale.inputs[2])
    nt.links.new(scale.outputs[0], out.inputs["Surface"])


def studio(scene, center, radius):
    world = bpy.data.worlds.new("studio")
    scene.world = world
    world.use_nodes = True
    nt = world.node_tree
    bg = nt.nodes["Background"]
    # Light studio tent: bright overhead, darker band at the horizon. Diamonds only look
    # brilliant when there is bright surroundings to reflect, with some dark for contrast.
    coord = nt.nodes.new("ShaderNodeTexCoord")
    sep = nt.nodes.new("ShaderNodeSeparateXYZ")
    ramp = nt.nodes.new("ShaderNodeValToRGB")
    els = ramp.color_ramp.elements
    els[0].position = 0.0
    els[0].color = (0.25, 0.25, 0.26, 1)
    els[1].position = 1.0
    els[1].color = (1.0, 1.0, 1.0, 1)
    mid = els.new(0.5)
    mid.color = (0.03, 0.03, 0.035, 1)
    up = els.new(0.62)
    up.color = (0.6, 0.6, 0.62, 1)
    nt.links.new(coord.outputs["Generated"], sep.inputs[0])
    nt.links.new(sep.outputs["Z"], ramp.inputs[0])
    nt.links.new(ramp.outputs[0], bg.inputs["Color"])
    bg.inputs["Strength"].default_value = 1.2
    # The camera sees a plain soft grey backdrop instead of the lighting tent.
    lp = nt.nodes.new("ShaderNodeLightPath")
    cam_bg = nt.nodes.new("ShaderNodeBackground")
    cam_bg.inputs["Color"].default_value = (0.82, 0.82, 0.84, 1)
    mix = nt.nodes.new("ShaderNodeMixShader")
    out = nt.nodes["World Output"]
    nt.links.new(lp.outputs["Is Camera Ray"], mix.inputs[0])
    nt.links.new(bg.outputs[0], mix.inputs[1])
    nt.links.new(cam_bg.outputs[0], mix.inputs[2])
    nt.links.new(mix.outputs[0], out.inputs["Surface"])

    def area(name, loc, size, power, shape="RECTANGLE"):
        d = bpy.data.lights.new(name, "AREA")
        d.shape = shape
        d.size = size
        d.size_y = size * 0.35
        d.energy = power
        o = bpy.data.objects.new(name, d)
        scene.collection.objects.link(o)
        o.location = center + Vector(loc) * radius
        o.rotation_euler = (center - o.location).to_track_quat("-Z", "Y").to_euler()

    r2 = radius * radius
    area("key", (1.6, -2.2, 2.6), radius * 2.0, 20000 * r2)
    area("fill", (-2.4, -1.4, 1.4), radius * 2.5, 6000 * r2)
    area("top", (0.0, 0.3, 3.5), radius * 1.5, 16000 * r2)
    area("rim", (-0.6, 2.8, 1.2), radius * 1.2, 12000 * r2)
    # Small hard lights make the bright pin-point flashes on facets.
    for i in range(6):
        a = i * math.tau / 6
        d = bpy.data.lights.new(f"spark{i}", "POINT")
        d.energy = 600 * r2
        d.shadow_soft_size = radius * 0.02
        o = bpy.data.objects.new(f"spark{i}", d)
        scene.collection.objects.link(o)
        o.location = center + Vector((math.cos(a) * 2.5, math.sin(a) * 2.5, 2.2)) * radius


def main():
    glb, png, opts = args()
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=glb)
    gl = glb_materials(glb)
    for m in bpy.data.materials:
        g = gl.get(m.name)
        if g and g.get("extensions", {}).get("KHR_materials_dispersion"):
            dispersive_glass(m, g)

    objs = [o for o in bpy.context.scene.objects if o.type == "MESH"]
    if opts["frame"] == "gems":
        # Close-up: frame only the parts made of a transmissive (gem) material.
        gem_names = {n for n, g in gl.items()
                     if g.get("extensions", {}).get("KHR_materials_transmission")}
        gems = [o for o in objs if any(s.material and s.material.name in gem_names
                                       for s in o.material_slots)]
        objs = gems or objs
    lo = Vector((1e9, 1e9, 1e9))
    hi = -lo
    for o in objs:
        for c in o.bound_box:
            w = o.matrix_world @ Vector(c)
            lo = Vector(map(min, lo, w))
            hi = Vector(map(max, hi, w))
    center = (lo + hi) / 2
    radius = max((hi - lo).length / 2, 1e-6)

    scene = bpy.context.scene
    studio(scene, center, radius)
    cam_d = bpy.data.cameras.new("cam")
    cam_d.lens = 85
    cam = bpy.data.objects.new("cam", cam_d)
    scene.collection.objects.link(cam)
    scene.camera = cam
    view = Vector((0.45, -1.0, 0.8)).normalized()
    fov = 2 * math.atan(cam_d.sensor_width / (2 * cam_d.lens))
    cam.location = center + view * (radius / math.sin(fov / 2)) * 1.05
    cam.rotation_euler = (center - cam.location).to_track_quat("-Z", "Y").to_euler()
    cam_d.clip_start = radius * 0.01
    cam_d.clip_end = radius * 100

    scene.render.engine = "CYCLES"
    cy = scene.cycles
    cy.device = "CPU"
    cy.samples = opts["samples"]
    cy.use_denoising = True
    cy.max_bounces = 32
    cy.transmission_bounces = 24
    cy.glossy_bounces = 16
    cy.transparent_max_bounces = 16
    cy.caustics_reflective = True
    cy.caustics_refractive = True
    cy.blur_glossy = 0.5
    # Khronos PBR Neutral keeps metal and gem colors true (AgX washes gold out).
    try:
        scene.view_settings.view_transform = "Khronos PBR Neutral"
    except TypeError:
        scene.view_settings.view_transform = "Standard"
    scene.render.resolution_x = opts["size"]
    scene.render.resolution_y = opts["size"]
    scene.render.filepath = png
    bpy.ops.render.render(write_still=True)
    print("wrote", png)


main()
