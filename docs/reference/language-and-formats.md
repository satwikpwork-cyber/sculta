# Language, units, and formats reference

Authoritative specification for Sculta's two modeling dialects, semantic selectors, progressive topic extensions, unit system, and import/export formats (`v0.4.6`). For the exact live compiled prompt text, run `sculta spec` or `npx sculta-3d spec`.

## Coordinate system and evaluation rules

- **Axes**: Right-handed Z-up internally. `glTF` (`.glb`) export automatically converts to Y-up (`[x, z, -y]`).
- **Default unit**: `1.0` equals one meter (`Unit::Meter`) unless overridden by `units("...")`, `--unit`, JS `{ unit }`, or HTTP `unit`.
- **Export target**: The last assigned or modified part exports by default unless a specific `part` or multi-part `scene` export/render (`scene: true` / `--scene` for `.glb`, `.blend`, `.obj`, `.3mf`, `.stl`, `.step`, `.png`, or `.svg`) is requested.
- **Variables & scope**: Scalar variables persist across stateful `eval` calls (such as MCP sessions) and roll back with `tx`. Mesh variables prefixed with `_` (for example `_tmp = ...`) stay local to the script and do not pollute `scene.parts` or `scene: true` exports. Use `del("name")` to delete a named part from `scene.parts`.
- **Transactional rollback**: Every `eval_script` call pushes an undo snapshot before execution and restores geometry, scalar variables, and `Scene.unit` if any statement fails or violates strict invariants.

## Dialects

| Dialect | CLI `--dialect` values | Structure | Formal grammar |
| --- | --- | --- | --- |
| `Sculta-Pipe` (default) | `pipe`, `sculta-pipe`, `a`, `default` | Expression pipeline: `name = prim \| op \| op` with multi-line `\|`, macros (`def name(p1, p2=default) = expr`), list comprehensions (`[expr for i in range(n)]`, 1/2/3-arg `range`), arithmetic (`+ - * / % sqrt sin cos tan asin acos atan atan2 abs deg rad floor ceil round min max clamp pow rand pi`, see [Expression maths](#expression-maths)), keyword arguments, and coordinate lists `at=[(x,y,z), ...]`. | `grammar/sculta_pipe.gbnf` (`spec --gbnf`) |
| `Sculta-DSL` (compact) | `compact`, `dsl`, `sculta-dsl`, `b` | Line-oriented imperative statements (`new`, `add`, `sub`, `int`, `bev`, `shl`, `ext`, `ins`, `subdiv`, `mov`, `rot`, `scl`, `z0`, `mir`, `del`, `ckpt`, `rb`, `undo`, `units`). | Built-in EBNF (`spec --dialect compact`) |

## Expression maths

Every expression in `Sculta-Pipe` can use these, inside `at=[...]` comprehensions as well as in scalar assignments.

| Name | Meaning | Error |
| --- | --- | --- |
| `a % b` | Floored remainder, as in Python: the result has the sign of `b`, so `-1 % 3` is `2`. Binds like `*` and `/`. | `b` is `0` |
| `floor(x)`, `ceil(x)` | Largest whole number not above `x`, smallest not below it. | - |
| `round(x)` | Nearest whole number; halves go away from zero (`round(2.5)` is `3`, `round(-2.5)` is `-3`). | - |
| `min(a, b, ...)`, `max(a, b, ...)` | Smallest or largest of two or more numbers. Bare `min` and `max` are still selector keywords, as in `align(z, min)`. | Fewer than two numbers |
| `clamp(x, lo, hi)` | `x` held inside `[lo, hi]`. | `lo > hi` |
| `pow(base, exp)` | `base` raised to `exp`. | A result that is not finite, such as `pow(-8, 1/3)` |
| `rand(i, seed=0)` | A number in `[0, 1)` fixed by `i` and `seed`. It has no state, so the same whole-number arguments give the same number on every run, platform and call order; use the loop index and a literal seed, as in `rand(i, 7)`. | `i` or `seed` is not a whole number from `-2^32` to `2^32` |

A zero result is always `0`, never `-0`, and a result that is not finite is an error.
`sin`, `cos`, `atan2` and `pow` come from the platform maths library and can differ in the last bit between native and WASM.
`floor`, `ceil`, `round` and `%` of such a value can therefore differ between the two when it sits exactly on a boundary, as in any language that uses the platform library.
`rand` takes whole numbers so that passing such a value straight in fails with an error on at least one of the two instead of moving a part; a whole number computed from it, for example with `round` or a subtraction, can still differ.
`rand` is SplitMix64 over the IEEE-754 bits of both arguments, with `-0` taken as `0`: `(mix(bits(i) ^ mix(bits(seed))) >> 11) / 2^53`.

```text
tiles  = box(0.9, 0.9, 0.1, at=[(i % 3, floor(i / 3), 0) for i in range(12)])
apples = sphere(0.04, at=[(0.3 * rand(i, 1), 0.2 * rand(i, 2), 0.04) for i in range(21)])
```

## Core `Sculta-Pipe` primitives

| Primitive | Signature | Notes |
| --- | --- | --- |
| `box` | `box(sx, sy, sz, at=, z0=)` | Centered at origin unless `at` or `z0` is given. |
| `cyl` | `cyl(r, h, segs=32, axis=z, at=, z0=)` | `segs=6` places vertices at `k * 60` degrees. |
| `cone` | `cone(r0, r1, h, segs=32)` | Tapered frustum or cone when `r1=0`. |
| `sphere` | `sphere(r, segs=32, rings=)` | Closed watertight UV/polyhedral sphere. `segs` sets the longitude sectors and `rings` the latitude bands (default `max(segs/2, 12)`, range 3-48), so `sphere(r, segs=6, rings=4)` gives a low-poly ball. |
| `torus` | `torus(R, r, segs=32, rings=)` | Major radius `R`, minor tube radius `r`. `segs` sets the segments around the ring (range 3-96) and `rings` the segments around the tube (default `max(segs/2, 12)`, range 3-48), so `torus(R, r, segs=6, rings=4)` gives a low-poly ring. |
| `revolve` | `revolve([(r, z), ...], segs=32)` | Lathe profile around Z; auto-closes to `r = 0`. `segs` ranges 3-128, so a low count gives a faceted solid (`segs=5` is five-sided). |
| `arc_tube` | `arc_tube(center=(x, y, z), rx=, rz=, start=-90, end=90, r=0.08)` | Swept tube along an XZ elliptical arc (degrees). |
| `tube` | `tube([(x, y, z), ...], r=0.08)` | Circular tube along a 3D polyline or `bezier()`/`nurbs()` path. |
| `extrude2d` | `extrude2d([(x, y), ...], z0, z1, holes=)` | Watertight 2D polygon extrusion with optional inner hole loops. |
| `pipe` | `pipe(ro, ri, h)` | Hollow cylinder (outer radius `ro`, inner radius `ri`); `segs=32`, range 3-128. |
| `gear` | `gear(teeth, module=1.0, h=1.0, pressure_angle=20, bore=0)` | Involute spur gear (tooth 0 on `+X`; meshing pair at center distance `m*(z1+z2)/2` with gear 2 rotated `180/z2` degrees when `z2` is even, `0` degrees when `z2` is odd). |
| `loft` | `loft([(z, [(x, y), ...]), ...])` | Lofted solid between planar cross-sections at heights `z`. |
| `thread` | `thread(r0, r1, pitch, turns)` | Helical screw thread solid (`r0`/`r_minor`, `r1`/`r_major`). |
| `sweep` | `sweep(profile2d, path3d, scale_end=1.0, twist=0.0, closed=false)` | Parallel-transport 3D rail sweep with optional taper and twist. |
| `text3d` | `text3d("TEXT", height=0.5, depth=0.1)` | Watertight 3D extruded vector text (`size=` alias supported). |

## Core `Sculta-Pipe` operators and queries

| Category | Operators |
| --- | --- |
| Booleans | `add(b, at=)`, `cut(b, at=)`, `intersect(b)` (`at` accepts `(x,y,z)` or `[(x,y,z), ...]`) |
| Patterns and symmetry | `mirror(x\|y\|z)`, `array(n, step)` / `pattern_linear(n, step)`, `radial(n, r=, axis=z)` / `pattern_radial(n, r=, axis=z)` |
| Topology modifiers | `shell(t, open_top=true)`, `subsurf(levels=1, crease=false)`, `bevel(edges, w, segs=1)`, `extrude(faces, d)`, `inset(faces, amt, depth=0)` |
| Transforms and placement | `move(x, y, z)`, `rot(rx, ry, rz)`, `scale(sx, sy, sz)`, `align(x\|y\|z, min\|center\|max, val)`, `on(base, gap=0)`, `align_z0(z)` |
| Materials | `mat(name, color=(r, g, b[, a]), metallic=0.0, roughness=0.5, alpha=1.0, emissive=(r, g, b), emissive_strength=1.0, transmission=0.0, ior=1.5, dispersion=0.0, thickness=0.0, double_sided=false, faces=, metal=, stone=)`, `color(r, g, b[, a], alpha=)` (display sRGB converted to linear RGB in glTF `.glb` export) |
| Export pivots & smoothing | `pivot("origin"\|"center"\|"base")` and `smooth(50)` / `flat()` as bare statements set scene export defaults (parts are auto-smoothed at 35 degrees otherwise); `part \| pivot("base")` or `part \| pivot((x, y, z))` sets one part's glTF node origin |
| Queries, state, and units | `clearance(a, b)`, `section(part, z)`, `units("m\|cm\|mm\|um\|in\|ft")`, `checkpoint(tag)`, `rollback(tag)`, `undo()`, `del(name)` |

> **`on(base, gap=0)` is a Z-only, absolute placement.** It sets the part's lowest point to `base`'s highest point plus `gap`, and leaves the part's own X/Y untouched — it does **not** centre the part on `base`. Chain `| move(x, y, 0)` afterwards to offset or centre it. Because the placement is absolute, a part authored at `z=100` and one authored at `z=-100` land in the same place.

## Semantic selectors

| Selector kind | Built-in selectors |
| --- | --- |
| Edge selectors (`bevel`) | `vertical`, `horizontal`, `top_rim`, `bottom_rim`, `outer_rim`, `sharp`, `sharp:<deg>`, `boundary`, `all` |
| Face selectors (`extrude`, `inset`, `mat`) | `top`, `bottom`, `front`, `back`, `left`, `right`, `sides`, `all` |

## Progressive `spec_topic` domains

Query via `sculta spec --topic <name>`, `npx sculta-3d spec --topic <name>`, `GET /spec?topic=<name>`, `getSpecTopic(name)`, or MCP `inspect({ topic })`.

| Topic | Aliases | Exposed operators / behavior |
| --- | --- | --- |
| `deform` | `deform` | `solidify(t, offset=-1.0, open_top=false)`, `deform("bend"\|"twist"\|"taper", axis=, angle=, factor=, subdivs=)`, `deform("curve", path=, axis=)`, `deform("lattice", corners=[8 Vec3 points in (x,y,z) bit order])` |
| `curves` | `curves` | `bezier([(x,y,z), ...], segs=24)`, `nurbs([(x,y,z), ...], degree=3, segs=32, weights=)`, `extrude2d(outer, z0, z1, holes=...)`, `sweep(profile2d, path3d, scale_end=1.0, twist=0.0, closed=false)` |
| `uv` | `uv`, `normals` | `smooth(angle=35, weighted=true)`, `flat()`, `unwrap(angle=45, margin=0.01)`, `decimate(ratio=0.5, faces=)` |
| `remesh` | `remesh` | `remesh(voxel_size=0.0)` (`0` = auto `diag/28`), `bisect(normal=(0,0,1), offset=0.0, clear_inner=false)`, `load("path.glb\|obj\|stl", yup=)`; organic `blend(b, k=, res=)`, `blend_cut`, `blend_intersect`, `offset(d, res=)` (see [Organic shapes](#organic-shapes)) |
| `scene` | `scene` | Multi-object scene graph export & rendering (`--scene` in CLI, `scene: true` in MCP `export` for `.glb`, `.blend`, `.obj`, `.3mf`, `.stl`, `.step`, `.png`, and `.svg`, `exportSceneBytes(format)` in JS/TS); `_`-prefixed locals and `del("name")`. |
| `jewel` | `jewel`, `jewelry`, `gems` | Jewelry toolkit ported from JewelCraft: `gem("round", size=1.0, stone="diamond", w=, l=, h=, ct=)` (17 cuts, 18 stones), `gems()` / `gems(part)` carat table, `gem_overlap(gap=0.0)` girdle spacing check, settings `cutter()`, `prongs()`, `microprongs()`, `auto_prongs()`; layout `distribute()` along a path, `size_curve()`, `ring_size()`, `curve_length()`, `relax()`, `instance_faces()`; reports `weight()`, `ring_size(band)`, `design_report()` and the gem map (CLI `--gem-map`, MCP `*.gemmap.svg`); gems export as glTF node `extras.sculta.gems`. See [Jewelry](#jewelry-gems). |

## Organic shapes

`blend`, `blend_cut`, `blend_intersect` and `offset` model with signed distance fields: each solid becomes a distance field on a voxel grid, the fields combine with a smooth minimum, and Surface Nets turns the result back into a mesh. Joins grow a fillet instead of a hard crease, so leaves melt into a stem, a bezel flows into a shank, and blobs read as one cast piece. The output is always watertight and manifold. Away from the fillets, vertices are placed with the inputs' exact surface normals (dual contouring), so flat faces stay flat and the sharp edges and corners of the inputs (a bezel rim, a band's edge, a cut seat) stay sharp; only the joins are rounded.

| Call | Result |
| --- | --- |
| `a \| blend(b, k=0.5, res=, sharp=true)`, `a \| blend([b, c], k=)`, `blend([a, b, c], k=)` | Smooth union. `k` is the fillet radius in model units; `k=0` is a hard union (voxelized). `sharp=false` gives the older all-soft look, where every edge is slightly rounded. |
| `a \| blend_cut(b, k=)` | Carve `b` (or the smooth union of a list) out of `a`, rounding the cut edge. |
| `a \| blend_intersect(b, k=)` | Keep only what lies in both, with rounded edges. |
| `a \| offset(d, res=, sharp=true)` | Grow (`d > 0`, every edge becomes round) or shrink (`d < 0`) a solid by `d`. |

`res=` is the voxel size. The default picks it from the work: fine enough for three voxels across the thinnest input (its typical thickness, 2 x volume / area) and two across the fillet `k`, never coarser than 1/160 of the bounding-box diagonal nor finer than 1/1200. Use about `k / 4` or finer for a very smooth fillet; a warning says when `k` is under two voxels, or when the grid (capped at 8 million voxels) forced a coarser `res`. The result keeps the base part's material and gets smooth shading. Blends produce dense meshes, so blend the metal first and then cut gem seats into it.

```text
units("mm")
_band = torus(9.0, 0.85, segs=96, rings=24) | rot(90, 0, 0)
def leaf(a, side, s) = sphere(1, segs=32) | scale(2.4 * s, 1.0 * s, 0.35) | rot(0, 0, side * 28) | rot(0, a, 0) | move(9.6 * sin(rad(a)), side * 0.9, 9.6 * cos(rad(a)))
_cup = cyl(2.9, 1.8, segs=64, at=(0, 0, 10.5))
_metal = blend([_band, _cup, leaf(-38, 1, 1), leaf(-52, -1, 0.85), leaf(38, -1, 1), leaf(52, 1, 0.85)], k=0.9, res=0.05)
stone = gem("oval", w=4.6, l=5.6, at=(0, 0, 11.7))
ring = _metal | cut(cutter(stone)) | mat(metal="18k rose gold")
```

This is `tools/render/example_vine_ring.sc`. It builds in about 1.3 s natively, or 3.7 s in WASM.

## Engraving and relief

These tools put artwork on a piece: `svg()`, `heightmap()` and `silhouette()` make flat art solids in the XY plane (z from 0 up, +Z facing the viewer), and `| wrap()` bends them around a ring band so they can be cut in (engraved) or added (embossed). `trace()` turns a drawing or photo into paths for `wire()`.

| Call | Result |
| --- | --- |
| `svg("logo.svg", size=10, depth=0.5, segs=12)` | Extrudes every filled shape: `path` (all commands, arcs included), `polygon`, `polyline`, `rect` (rounded too), `circle`, `ellipse`, with `transform`s on them and their groups. `defs`, masks and `fill="none"` shapes are skipped. The longer side becomes `size`, centred on the origin. Nested outlines alternate filled and hole (even-odd), so letters keep their counters. The first argument can also be inline markup (`"<svg ...>"`) or bare path data (`"M0 0 H10 V10 Z"`). Convert text and strokes to paths first (Inkscape: Object to Path, Stroke to Path). |
| `heightmap("photo.png", size=10, depth=0.5, base=, invert=false, res=)` | A relief solid from a PNG (any color type, 1-16 bit, non-interlaced), JPEG or PGM. Bright pixels are high; `invert=true` flips that. `size=10` keeps the picture's aspect ratio, `size=(w, l)` sets both. The relief rises `depth` above a `base` slab (default 30% of `depth`) with a flat back at z = 0. `res=` sets the sample spacing (default 256 samples on the long side). |
| `trace("sketch.jpg", size=10, mode="center", ink="auto", threshold=, adaptive=false, detail=600, speckle=6, simplify=0.4, blur=0.8, at=, rot=)` | A list of paths traced from a PNG, JPEG or PGM: a sketch, a scan or a phone photo of a drawing. `mode="center"` follows the middle of each stroke (thinned to a skeleton, short spurs pruned, staircase smoothed), ready for `wire(paths, r=)`; it also prints the drawn stroke width so `r` can match it. `mode="outline"` follows the edges of the inked areas as closed loops. The longer side of the inked area becomes `size`, centred, image top toward +Y. Ink is the side that touches the image border less (`ink="dark"` or `"light"` to choose); the cut is automatic (Otsu) unless `threshold=` (0..1) is given. `adaptive=true` compares each pixel with its neighbourhood, for photos with shadows or uneven paper. `detail=` is the working size in pixels, `speckle=` drops dirt smaller than that many pixels. JPEGs may be baseline or progressive; the phone's rotation tag is applied. |
| `silhouette("logo.png", size=10, depth=0.5, ...)` | The inked areas of an image (traced as with `mode="outline"`, holes kept) extruded `depth` thick, like `svg()`. Takes the same options as `trace()`. |
| `piece \| wrap(r, at=0, inside=false)` | Bends a flat piece around a cylinder of radius `r` on the Y axis, the axis of a band made with `torus(...) \| rot(90, 0, 0)`, `pipe(..., axis=y)` or `size_curve()`. The piece's X runs around the band, centred at `at` degrees (0 = top, 90 = +X side, 180 = bottom); its Z becomes height off the surface, outward, or toward the centre with `inside=true`, where text then reads correctly from inside the ring. |

| `piece \| drape(target, dir=(0,0,-1), at=, step=)` | Lays flat art onto any surface of `target`: a dome, a cabochon back, a pendant face. Each point of the art is carried straight along `dir` (default straight down) to the first surface it meets and lifted its own `z` along the surface normal there, so an engraving keeps an even depth and a wire stays round. The art's origin lands over `at=` (default: the target's centre). The art is split into strips `step` apart (automatic) so it bends with the surface. |
| `piece \| drape(target, axis="y", angle=0, inside=false, at=)` | Like `wrap()`, but onto the real outer surface of a band that is oval, tapered, domed (bombe) or comfort-fit: art X runs around the axis (arc length where the art is centred), art Y along it, `angle` places the centre (0 = top, +Z; for `axis="z"`, +Y). `inside=true` uses the inner surface and mirrors the art so it reads from inside. `axis=` may be `"x"`, `"y"`, `"z"` or a vector through `at=`. |
| `drape(paths, target, ...)` | The same for point paths (one path or a list): points are added along long segments, then carried onto the surface, ready for `wire()` so filigree sits on a curved piece. |

Art that hangs over the edge of the target is an error that says how many points missed.

To engrave, place the art from `z = -depth` to a little above 0 and cut it. To emboss, place it from a little below 0 and add it. The small overlap keeps the boolean away from touching surfaces.

```text
units("mm")
_inner = text3d("FOREVER", 1.4, 0.6) | move(0, 0, -0.35) | wrap(8.5, at=180, inside=true)
_heart = svg("heart.svg", 4, 0.5) | move(0, 0, -0.1) | wrap(9.8)
band = pipe(9.8, 8.5, 4, axis=y, segs=128) | cut(_inner) | add(_heart) | mat(metal="platinum 950")
medal = heightmap("portrait.png", 12, 1.2, base=0.8)
```

From a drawing: trace a phone photo of a sketch, build it as wire, and engrave a logo.

```text
units("mm")
_lines = trace("scroll_sketch.jpg", size=18, adaptive=true)
brooch = wire(_lines, r=0.35) | mat(metal="18k yellow gold")
_logo = silhouette("logo.png", 5, 0.4) | move(0, 0, -0.3) | wrap(9.8)
band = pipe(9.8, 8.5, 4, axis=y, segs=128) | cut(_logo)
```

On curved pieces, use `drape()`: here a domed band gets the traced sketch engraved on its side and a filigree scroll on each shoulder (`tools/render/example_draped_band.sc`, about 0.8 s).

```text
units("mm")
_band = torus(10.4, 1.9, segs=96, rings=48) | rot(90, 0, 0) | scale(1, 1.35, 1)
_groove = wire(drape(trace("heart_sketch.jpg", size=4.4, rot=90), _band, axis="y", angle=90), r=0.11)
_left = drape(scroll(3.2, 1.4, rot=90), _band, axis="y", angle=56)
_right = drape(scroll(3.2, 1.4, rot=90), _band, axis="y", angle=124)
band = _band | cut(_groove) | add(wire([_left, _right], r=0.22)) | mat(metal="18k rose gold")
_dome = sphere(10, segs=96) | scale(1, 1, 0.6)
cabochon = _dome | cut(svg("heart.svg", 7, 0.6) | move(0, 0, -0.5) | drape(_dome))
```

Image and SVG files follow the same rules as `load()`: they are read from disk only where filesystem import is allowed (and inside `--allow-import-dir` roots); sandboxed servers take them as uploaded assets.

## Filigree

Wire work is built from exact round wires (capsule chains) and balls on a voxel grid, then meshed watertight like the organic tools. Within one wire, bends stay round with no bulges; where separate wires or balls meet, they join with a small solder fillet `k`.

| Call | Result |
| --- | --- |
| `spiral(r0, r1, turns=3, segs=32, at=, rot=)` | Point list: an Archimedean spiral in XY from radius `r0` out to `r1` (negative `turns` winds clockwise). |
| `scroll(w, turns=1.5, kind="s", segs=32, at=, rot=)` | Point list: an S scroll (ends curl opposite ways) or C scroll (`kind="c"`, same way), `w` wide, centred. `rot=` turns it about Z (degrees, or `(rx, ry, rz)`), then `at=` moves it. |
| `wire(path or [paths], r=0.3, r_end=, strands=1, twist=6r, closed=false, k=)` | Round wire along one or more point lists. `strands=2..6` twists a rope of overall radius `r` with one full turn every `twist`. `r_end=` tapers the wire from `r` at the start to `r_end` at the end (by length), for tendrils and scroll tails; `r=[r0, r1, ...]` gives one radius per point of a single path for any profile (a swelling leaf vein, a bead-and-reel). Tapered wires are smooth cones between points, open, and not twisted. |
| `beads(path, d=0.5, spacing=1.05d, closed=false)` | Balls of diameter `d` every `spacing` along a path: granulation when `spacing > d`, fused milgrain beading when `spacing < d`. |
| `filigree(outline, motif="scroll", size=4, wire=0.25, frame=1.4 wire, rim=0, strands=3, granules=0, res=)` | A lace panel. A frame wire runs along the closed `outline` (2D or 3D points), and motifs (`"scroll"`, `"c"`, `"spiral"`, `"wave"`) `size` wide are tiled in offset rows, every other row turned, and clipped to the outline. Short solder bridges join any motif that does not touch its neighbours, so the panel is always one piece. `rim=` adds a twisted rope border outside the frame and `granules=` a ring of balls outside that. |

`res=` defaults to a fifth of the thinnest wire's diameter. Results above 150,000 triangles are thinned with a watertight QEM pass.

```text
units("mm")
_oval = [(8 * cos(rad(a)), 11 * sin(rad(a))) for a in range(0, 360, 5)]
_panel = filigree(_oval, motif="scroll", size=4.2, wire=0.28, frame=0.4, rim=0.45, granules=0.7)
_bail = torus(1.6, 0.45, segs=48, rings=16) | rot(0, 90, 0) | move(0, 14.4, 0)
pendant = _panel | blend(_bail, k=0.3, res=0.05) | mat(metal="22k yellow gold")
```

This is `tools/render/example_filigree_pendant.sc`; it builds in about 3 s natively.

## Jewelry gems

Ported from the [JewelCraft](https://github.com/mrachinskiy/jewelcraft) Blender add-on (GPL-3.0-or-later). The 17 cut meshes are JewelCraft's own gem assets, and carats use its formula, so `gems()` totals match a JewelCraft design report for the same stones. Model in millimetres (`units("mm")`); `gem()` warns when the scene unit is anything else.

```sculta
units("mm")
center = gem("round", ct=0.5, z0=10.3)                       # round diamond sized by carats (5.15 mm)
sides = gem("oval", stone="ruby", w=3, l=4.5, at=[(-4.2, 0, 9.5), (4.2, 0, 9.5)])
pave = gem("round", 1.3, at=[(i * 1.45, 6, 9) for i in range(5)])
gems()                 # table: stone, cut, size, qty, ct each, ct total; returns total ct
gem_overlap(gap=0.1)   # gem pairs closer than 0.1 mm at the girdle; returns the pair count
```

| Call | Meaning |
| --- | --- |
| `gem(cut="round", size=1.0, stone="diamond", w=, l=, h=, ct=)` | Faceted gem, girdle centre at the origin, table facing +Z, stone-coloured material. `size` scales uniformly (diameter for round cuts, length for the others); `w` / `l` / `h` set width (X), length (Y) and total depth (Z). `ct=` sizes a round diamond from its carat weight. Takes `at=`, `rot=`, `z0=`. |
| `gems()` / `gems(part)` | Groups the scene's (or one part's) gems by stone, cut and size and prints quantities and carats. Returns the total carats. |
| `gem_overlap(gap=0.0)` / `gem_overlap(part, gap=)` | Lists gem pairs whose girdles are closer than `gap` mm (negative gaps overlap). Returns the number of pairs. |

Cuts: `round oval cushion pear marquise princess baguette square emerald asscher radiant flanders octagon heart trillion trilliant triangle`. Stones: `diamond alexandrite amethyst aquamarine citrine cubic_zirconia emerald garnet morganite peridot quartz ruby sapphire spinel tanzanite topaz tourmaline zircon`.

Each gem's cut, stone and frame stay attached to the mesh through `move`, `rot`, `scale`, batch `at=[...]`, `mirror` and `add()`, so a pavé strip built as one part still counts every stone.

### Settings: cutters and prongs

Each setting call takes a part holding gems and builds one piece per gem, sized by JewelCraft's presets for that cut and size, then placed in the gem's frame (so it follows gems you rotated or mirrored). Geometry matches JewelCraft's own output; `crates/sculta-core/tests/jewel_settings_ref.rs` checks it against meshes dumped from JewelCraft running in Blender. Lengths are in model units, angles in degrees.

```sculta
units("mm")
_center = gem("round", ct=0.5, z0=10.9)
band = torus(9.4, 1.0, segs=96) | rot(90, 0, 0) | add(cyl(1.7, 2.6, z0=8.9))
  | cut(cutter(_center))                       # seat + table handle + hole under the culet
head = prongs(_center, n=4, position=45, bottom=1.2)
```

| Call | Meaning |
| --- | --- |
| `cutter(gems, hole=true, handle=true, seat=0, curve_seat=, detail=)` | Seat cutter per gem: handle above the table, girdle seat, and a hole (or a closed seat at the culet with `hole=false`). `seat` deepens the seat by a fraction of the gem depth; `curve_seat` rounds it (on by default for cushions). |
| `prongs(gems, n=, d=, top=, bottom=, position=, intersection=, alignment=, symmetry=, pivot=, bump=0.5, taper=0, detail=)` | Prongs around each gem. `n=` gives that many prongs; without it JewelCraft's preset applies (for example one mirrored pair on round gems). `position` rotates the first prong, `intersection` (percent of `d`) sinks prongs into the girdle, `top`/`bottom` set heights above and below the girdle. |
| `microprongs(gems, side=true, between=true, closed=false, ...)` | Microprong cutters: a side cutter on every gem and a wedge between consecutive gems in the part's order, plus end caps (or a closing cutter with `closed=true`). Sizes: `side_w`, `side_l`, `side_h`, `wedge`, `between_w`, `between_l`, `between_h`, `between_wedge`; placement: `side_offset`, `between_offset`, `tilt`, `rotation`; rounding: `bevel_top`, `bevel_bottom`, `bevel_wedge` (percent), `segs`. |
| `auto_prongs(gems, size=0.4, height=0.2, gap=0.6, max_gap=0.5, merge=0.3, uniformity=0.5, step=0.025)` | Prongs shared between neighbouring gems whose girdles are within `max_gap`: a pair across each gap, merged when closer than `merge`, sizes evened toward the median by `uniformity` and rounded to `step`. |

### Layout: ring sizes and gems along a path

`distribute()` is JewelCraft's Distribute on Curve: it copies one gem along any point list (`size_curve()`, `bezier()`, `nurbs()` or your own), with gems facing the way Blender's Follow Path would turn them. `crates/sculta-core/tests/jewel_distribute_ref.rs` checks positions and orientations, and microprong cutters on a path, against JewelCraft in Blender.

```sculta
units("mm")
ring_size(size=7)                                   # US 7 = 17.32 mm; also prints UK, CH, JP, HK
_band = torus(9.55, 1.15, segs=96) | rot(90, 0, 0)
_rail = size_curve(diameter=21.1)                   # circle in the XZ plane, starting at the top
_span = (4 * 1.2 + 2 * 1.5 + 2 * 1.75 + 2.0) - 1.2 + 8 * 0.15   # first to last gem centre
stones = distribute(gem("round", 1.0), _rail,
  sizes=[(2, 1.2), (1, 1.5), (1, 1.75), (1, 2.0), (1, 1.75), (1, 1.5), (2, 1.2)],
  spacing=0.15, start=-50 * _span / curve_length(_rail), tilt=-90)
band = _band | cut(cutter(stones))
beads = auto_prongs(stones, max_gap=0.6)
```

| Call | Meaning |
| --- | --- |
| `ring_size(size=, fmt="us")` / `ring_size(diameter=)` / `ring_size(circumference=)` | Converts between ring size systems (`us uk ch jp hk`; UK sizes are letters such as `"N 1/2"`) and prints them all. Returns the inner diameter in model units. |
| `size_curve(size=, fmt="us", diameter=, circumference=, start="top", segs=128)` | A closed circle of that inner size in the XZ plane, as a point list. `start="bottom"` begins it at the bottom. |
| `distribute(gem, path, n=, size=, sizes=[(qty, size), ...], start=0, end=100, spacing=, tilt=0, rotation=0, offset=0, up=)` | Copies a one-gem part along `path`, rescaled to each size (defaults to the gem's own size). Without `spacing`, gems spread evenly from `start` to `end` (percent of the path length; a full closed loop leaves an even gap at the seam). With `spacing`, gems sit that far apart at the girdle starting at `start`. `tilt` turns gems about the path (`-90` faces them outward on a size curve, `90` inward), `rotation` about their own axis, `offset` lifts them along their table normal. `up` sets the path's up direction (default: the normal of a flat path). |
| `curve_length(path)` | Length of a point list. |
| `microprongs(row, path=curve, channel=true, channel_d=, channel_offset=, ...)` | With `path=`, side cutters sit in the curve's frame, between cutters sit midway between girdles along the curve, and a round channel (default diameter half the first gem's size) runs from the first to the last between cutter, or round the whole loop. Pass the same `tilt` you gave `distribute`. |

### Spacing relax and instance on faces

```sculta
units("mm")
_dome = sphere(10, segs=64)
_p = gem("round", 1.2, at=[(1.25 * (i % 5) - 2.5, 1.25 * floor(i / 5) - 2.5, 10.3) for i in range(25)])
pave = relax(_p, surface=_dome, spacing=0.15)     # even 0.15 mm gaps, every gem seated on the dome
stones = instance_faces(gem("round", 1.5), box(10, 10, 10))   # one gem on each face, facing out
```

| Call | Meaning |
| --- | --- |
| `relax(gems, fixed=, surface=, spacing=0.2, tether=0.7, tolerance=0.03, strength=0.5, radius=, steps=4000, attract=false)` | JewelCraft's spacing tool, run until the gems stop moving. Gems in `gems` are pushed apart until their girdles sit `spacing` apart (measured centre to centre minus radii, as JewelCraft does); gems in `fixed` never move. With `surface`, each moved gem is cast onto that mesh along its table axis and turned to the surface normal. `attract=true` also pulls linked gems (girdles within `tether`) in to `spacing`, and `radius` limits movement to that distance around the fixed gems with a linear falloff: together they reproduce JewelCraft's behaviour while you drag a gem. Gems keep their own mesh pieces; gems fused into one piece (overlapping copies from one `at=[...]` batch) are rebuilt from their cut, stone and size, with a warning. |
| `instance_faces(part, faces, pivot=(0,0,0))` | A copy of `part` on every face of `faces` (JewelCraft's Instance Face): `pivot` goes to the face centre, +Z along the face normal and +X along the face's first edge. Copies are not scaled. Run it once for the gems and once for their settings with the same faces to keep metal and stones in separate parts. |

`crates/sculta-core/tests/jewel_distribute_ref.rs` checks both against JewelCraft in Blender: instance frames on warped quads, a triangle and a pentagon match exactly, and relax in JewelCraft's mode lands within 0.01 mm of its spacing tool.

### Reports: metal weight, ring size, design report, gem map

```sculta
units("mm")
band = pipe(9.5, 8.4, 2, segs=128) | rot(90, 0, 0)
weight(band, metal="18k yellow gold")      # 1.92 g; weight() alone weighs every part without gems
ring_size(band)                            # 16.79 mm inner diameter (US 6.35, UK M, CH 12.75)
design_report(metal="platinum 950", ring=band)   # 2.56 g, 123.67 mm³, ring size, dimensions
```

| Call | Meaning |
| --- | --- |
| `weight(part, metal="yellow gold 14k", density=)` / `weight(parts=["band", "head"])` | Volume × density in grams, rounded to 0.01 g like JewelCraft. Without a part it weighs every scene part that holds no gems (prefix cutters and other helpers with `_` so they stay out). `metal=` takes JewelCraft's weighting library in any word order (`"18k yellow gold"`, `"sterling silver"`, `"platinum 950"`); `density=` takes g/cm³. |
| `ring_size(band)` | Measures the finger hole of a band whose hole runs along X, Y or Z: twice the closest approach of the mesh to the axis through its box centre, so a faceted band reads slightly under its nominal size. Prints the size in every system and returns the inner diameter. |
| `design_report(metal="yellow gold 14k", density=, ring=part, parts=[...], json=false)` | JewelCraft's design report: gem table, warnings (gems closer than 0.1 mm, unknown cuts or stones), weight of each metal part and the total, ring size of `ring`, and the piece's overall dimensions. Returns the total grams. `json=true` adds the report as JSON laid out like JewelCraft's `Design Report.json`. |

`sculta eval --gem-map map.svg` writes a gem map: every gem's outline seen from `--gem-map-view` (`auto` looks down the gems' mean table direction; also `top`, `bottom`, `front`, `back`, `right`, `left`), filled with one colour per cut, size and stone from JewelCraft's default palette, and a legend with quantities.

Over MCP (native `sculta-mcp` and the npm/WASM server alike), any `eval` `out` or `export` path ending in `.gemmap.svg` writes the same gem map: every gem in the scene, or only `part`'s, seen from `view` (`top`, `bottom`, `front`, `back`, `right` or `left`; `quad`/`iso` look down the gems' mean table direction). For example, `eval({ code, out: ["ring.gemmap.svg"], view: "top" })`.

### Materials and photoreal rendering

Every `gem()` carries a physically based material for its stone: full transmission, zero roughness, the stone's refractive index (diamond 2.417, ruby and sapphire 1.762, emerald 1.577, …), dispersion as `20 / Abbe number` (diamond 0.36), and its depth as the volume thickness. Gem facets are exported flat, never auto-smoothed. In `.glb` these become `KHR_materials_transmission`, `KHR_materials_ior`, `KHR_materials_volume` (thickness scaled to metres) and `KHR_materials_dispersion`.

`mat(metal="18k yellow gold")` gives a part a polished metal: fully metallic, roughness `0.1`, and the metal's measured specular color (F0) as its base color. Any metal name from `weight()` works (`"platinum 950"`, `"silver"`, `"14k rose gold"`). `mat(stone="sapphire")` gives any part a gem's optics. Other arguments override the preset: `mat(metal="platinum", roughness=0.4)` is a satin finish.

```text
units("mm")
band = torus(9, 1, segs=96, rings=24) | rot(90, 0, 0) | mat(metal="18k yellow gold")
stone = gem("round", 6.5, at=(0, 0, 11.4))
head = prongs(stone, n=6) | mat(metal="18k yellow gold")
```

Sculta's own `.png` preview is a fast rasterizer for checking shape. It has no reflections or refraction, so it does not show sparkle. For a photoreal render, export the scene to `.glb` and run `tools/render/render_jewelry.py` in Blender (tested with 5.0) or with the `bpy` wheel:

```bash
sculta eval --scene -u mm --out ring.glb ring.sc
blender --background --python tools/render/render_jewelry.py -- ring.glb ring.png --samples 256 --frame gems
```

The script renders with Cycles in a studio light tent with small point lights for facet flashes, and frames the whole piece (`--frame all`) or just the gems (`--frame gems`). Blender's glTF importer drops `KHR_materials_dispersion`, and Cycles has no dispersion input. To bring back a diamond's colored flashes ("fire"), the script rebuilds each dispersive gem as three glass lobes, one each for red, green and blue, each with that color's refractive index. Viewers that support the dispersion extension, such as the Khronos glTF Sample Viewer, show fire directly.

`crates/sculta-lang/tests/jewel_gems.rs` rebuilds the scene of JewelCraft's own design report test and gets the same gem table, 0.93 g of gold, 0.62 g of silver, 60 mm³ and US 4.5.

## Invariant metrics (`MeshInvariants`)

| Field | Observation key | Strict requirement |
| --- | --- | --- |
| `watertight` | `WT=ok` / `WT=OPEN` | Must be `true` (`boundary_edges == 0` and every undirected edge shared by 2 half-edges). |
| `non_manifold_edges` | `NM=0` | Must be `0`. |
| `boundary_edges` | `B=0` | Must be `0`. |
| `consistent_winding` | Included in `ok` | Opposite half-edge orientation across shared edges. |
| `nan_verts` | Included in `ok` | Must be `0` (all vertex coordinates finite). |
| `degenerate_faces` | Included in `ok` | Area below `1e-12` or fewer than 3 vertices. |
| `volume`, `surface_area` | `vol=...` | Positive volume; compactness `volume / surface_area^1.5 >= 1e-9` (`MIN_COMPACTNESS`). |
| `verts`, `faces`, `genus` | `V=`, `F=`, `g=` | Reported for every named part along with `bbox`, `size`, and `tags`. |

## Unit conversion table (`crates/sculta-core/src/units.rs`)

| Symbol | Accepted aliases (case-insensitive) | Meters per unit | 3MF `model/@unit` |
| --- | --- | --- | --- |
| `um` | `micron`, `microns`, `micrometer`, `micrometers`, `micrometre`, `micrometres` | `1e-6` | `micron` |
| `mm` | `millimeter`, `millimeters`, `millimetre`, `millimetres` | `1e-3` | `millimeter` |
| `cm` | `centimeter`, `centimeters`, `centimetre`, `centimetres` | `1e-2` | `centimeter` |
| `m` (default) | `meter`, `meters`, `metre`, `metres` | `1.0` | `meter` |
| `in` | `inch`, `inches` | `0.0254` | `inch` |
| `ft` | `foot`, `feet` | `0.3048` | `foot` |

## Export and import formats

Import and export support are tracked separately below for core Sculta (`sculta`, `sculta-mcp`, `sculta-3d`, `sculta-server`):

| Format | Extension | Import (core) | Export (core) | Unit handling | Axis / notes |
| --- | --- | --- | --- | --- | --- |
| Binary glTF 2.0 | `.glb` | Yes (`load()`, `inspect`) | Yes (`--out`, `--scene`) | Scaled to meters (`meters_per_unit()`) on export; converted back to scene unit on import | Y-up ↔ Z-up conversion, PBR material factors, optional `TEXCOORD_0` UVs generated via `unwrap()`; supports multi-node `--scene` / `scene: true`. See the round-trip matrix below. |
| Wavefront OBJ | `.obj` | Yes (`load()`, `inspect`) | Yes (`--out`, `--scene`) | Raw model units (format has no unit field) | Polygons/triangles (`v`, `f` geometry only on import); supports multi-object `o <name>` `--scene` / `scene: true`. |
| Binary / ASCII STL | `.stl` | Yes (`load()`, `inspect`) | Yes (binary `.stl`) | Raw model units (format has no unit field) | Triangulated mesh; supports combined `--scene` / `scene: true`. |
| STEP AP214 | `.step`, `.stp` | No in core (opt-in `sculta-cad` crate) | Yes (`--out`, `--scene`) | Declares model unit in header | Lifts analytic B-Rep surfaces (`PLANE`, `CYLINDRICAL_SURFACE`, `CONICAL_SURFACE`, `SPHERICAL_SURFACE`, `TOROIDAL_SURFACE`) with exact analytic edges on tagged primitives/booleans, and falls back to watertight planar facets (`PLANE` faces) on untagged, imported, or deformed meshes; supports multi-solid `--scene` / `scene: true`. |
| 3D Manufacturing Format | `.3mf` | No | Yes (`--out`, `--scene`) | Declares `model/@unit` | Ready for modern 3D-printing slicers; supports multi-object `--scene` / `scene: true`. |
| PNG preview | `.png` | No | Yes (`--render`, `sculta render`) | Scale-invariant framed view | Pure-Rust software rasterizer (4-view `quad` default; single views `front\|back\|right\|left\|top\|iso`); supports `--scene` / `scene: true`. |
| SVG blueprint | `.svg` | No | Yes (`--draw`, `sculta draw`) | Dimensioned in model units | 3-view orthographic engineering drawing; supports `--scene` / `scene: true`. |
| Blender scene | `.blend` | No | Yes (CLI & MCP via local Blender bridge) | Scaled to meters via `.glb` bridge | Export-only: invokes a local Blender executable (`BLENDER_BIN` or `blender` on `PATH`) to import Sculta's `.glb` and save `.blend`; Sculta does not read existing `.blend` files. |
| Autodesk FBX | `.fbx` | No | No | — | Not supported directly; convert to or from `.glb` in Blender or your DCC tool. |

### What survives a `.glb` import → export round trip

`load("asset.glb")` is a geometry and PBR-factor importer, not a full glTF scene passthrough. Distinguish between attributes preserved from an input `.glb` and attributes generated fresh by Sculta operators before export:

| glTF 2.0 data | Imported on `load()` | Exported on `.glb` write | Notes |
| --- | --- | --- | --- |
| Positions & triangles (`POSITION`, `indices`, mode `4`) | Yes | Yes | Y-up converted to Z-up on import (legacy Z-up GLBs auto-detected; override with `yup=true\|false`), scaled between meters and `Scene.unit`, and vertices welded. |
| Node hierarchy, world transforms & `EXT_mesh_gpu_instancing` | Baked to world coordinates | Re-emitted per named part/instance | `load()` merges visual primitives into one part in world space; `read_glb_parts()` splits per visual node while skipping `UCX_*` collision and `*_LOD1+` helper nodes. Export writes clean single-part or `--scene` node hierarchies. |
| PBR scalar/color factors (`name`, `baseColorFactor`, `metallicFactor`, `roughnessFactor`, `emissiveFactor`, `doubleSided`, `KHR_materials_emissive_strength`, `KHR_materials_transmission`, `KHR_materials_ior`, `KHR_materials_volume`, `KHR_materials_dispersion`) | Yes | Yes | Linear ↔ display sRGB conversion; `alpha < 1` exports `alphaMode: "BLEND"`. |
| Image textures (`baseColorTexture`, normal/roughness/metallic/AO maps, `images`, `samplers`) | Dropped | Not exported | Core Sculta exports solid PBR factors only. |
| UV coordinates (`TEXCOORD_0`) | Dropped | Generated fresh only after `unwrap()` | Imported UVs are not kept; run `\| unwrap(...)` to generate new LSCM UVs on export. |
| Normals (`NORMAL`) & tangents (`TANGENT`) | Dropped | Recomputed on export | Export writes flat face normals by default, or angle-weighted smooth normals after `\| smooth(...)`; tangents are not written. |
| Vertex colors (`COLOR_0`) | Dropped | Not exported | Per-vertex color attributes are not stored in core `PolyMesh`. |
| Skeletons, skin weights (`JOINTS_0`/`WEIGHTS_0`), morph targets, animations, cameras & lights | Dropped | Not exported | Handled downstream in Blender or dedicated companion tools. |

Import safety budgets (`crates/sculta-core/src/import.rs`): 32 MB max file size, 200,000 faces per import, 4,096 mesh instances, and 16,384 node visits.

### Blender interoperability and companion boundaries

Sculta focuses on fast headless procedural solid/mesh modeling, strict-by-default manifold booleans, CAD/slicer exports, engineering blueprints, and lightweight studio previews:

- **Use Sculta** to construct parametric geometry, run CSG booleans/bevels/shells, verify watertightness and clearances, and export `.glb`, `.step`, `.3mf`, `.stl`, `.obj`, `.svg`, `.png`, or hand-off `.blend` files.
- **Hand off to Blender or companion tools** for opening/editing existing `.blend` scenes, rigging and skinning, keyframe animation, organic sculpting, image texture painting / map baking, and final path-traced rendering. See [`ROADMAP.md`](../../ROADMAP.md) for the companion-app boundary and the [Goal Planner guide](../../examples/goal-planner/README.md) for multi-engine pipelines (`Hullyeah` for mesh conditioning/colliders, `BoneDry` for rigging/animation, `Jolteon` for lighting/rendering).
