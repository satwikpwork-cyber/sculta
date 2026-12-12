//! sculta-lang: Parsers and transactional evaluators for Sculta's modeling languages.
//!
//! - `pipeline` (`Sculta-Pipe`, default): Declarative pipe notation
//!   (`name = prim(...) | op(...)`) with named keyword arguments and semantic selectors.
//! - `compact` (`Sculta-DSL`): Positional line-oriented notation
//!   (`new f box 4 2 .4` / `sub f cyl .5 1 @ ...`).

pub mod compact;
pub mod pipeline;

use sculta_core::{Observation, Scene, SceneError};
use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

/// Typed error returned by `eval_script_typed`, eliminating string-sniffing at CLI/server boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LangError {
    InvariantViolation {
        context: String,
        part: String,
        reason: String,
    },
    Message(String),
}

impl LangError {
    pub fn from_scene(context: impl Into<String>, err: SceneError) -> Self {
        let context = context.into();
        match err {
            SceneError::InvariantViolation { part, reason } => Self::InvariantViolation {
                context,
                part,
                reason,
            },
            other => Self::Message(format!("{context}: {other}")),
        }
    }

    pub fn is_invariant_violation(&self) -> bool {
        matches!(self, Self::InvariantViolation { .. })
    }
}

impl fmt::Display for LangError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvariantViolation {
                context,
                part,
                reason,
            } => write!(
                f,
                "{context}: invariant violation on '{part}': {reason} (auto-rolled back)"
            ),
            Self::Message(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for LangError {}

impl From<String> for LangError {
    fn from(s: String) -> Self {
        Self::Message(s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Pipe,
    Compact,
}

impl Dialect {
    pub fn parse_name(s: &str) -> Result<Self, String> {
        match s.to_lowercase().as_str() {
            "pipe" | "sculta-pipe" | "a" | "default" => Ok(Self::Pipe),
            "compact" | "dsl" | "sculta-dsl" | "b" => Ok(Self::Compact),
            _ => Err(format!("unknown dialect '{s}' (use 'pipe' or 'compact')")),
        }
    }
}

/// Evaluate a script in the chosen dialect against a Scene, returning a compact Observation.
/// On any error, the Scene is automatically rolled back to its pre-eval state (transactional!).
pub fn eval_script(scene: &mut Scene, dialect: Dialect, src: &str) -> Result<Observation, String> {
    eval_script_typed(scene, dialect, src).map_err(|e| e.to_string())
}

/// Typed variant of [`eval_script`] returning [`LangError`] so callers can distinguish
/// strict invariant violations without substring sniffing.
pub fn eval_script_typed(
    scene: &mut Scene,
    dialect: Dialect,
    src: &str,
) -> Result<Observation, LangError> {
    eval_script_with_unit_typed(scene, dialect, src, None)
}

/// Apply an optional starting unit inside the same undo/rollback boundary as the script.
pub fn eval_script_with_unit(
    scene: &mut Scene,
    dialect: Dialect,
    src: &str,
    unit: Option<sculta_core::Unit>,
) -> Result<Observation, String> {
    eval_script_with_unit_typed(scene, dialect, src, unit).map_err(|e| e.to_string())
}

/// Typed variant of [`eval_script_with_unit`] using `Scene::with_transaction`.
pub fn eval_script_with_unit_typed(
    scene: &mut Scene,
    dialect: Dialect,
    src: &str,
    unit: Option<sculta_core::Unit>,
) -> Result<Observation, LangError> {
    #[cfg(not(target_arch = "wasm32"))]
    let t0 = Instant::now();
    let prev = scene.invariants_map();
    scene.with_transaction(|sc| {
        if let Some(unit) = unit {
            sc.unit = unit;
        }
        sc.take_notes();
        sc.take_warnings();
        match dialect {
            Dialect::Pipe => pipeline::eval_pipe_typed(sc, src),
            Dialect::Compact => compact::eval_compact(sc, src).map_err(|e| {
                if is_invariant_violation_err(&e) {
                    LangError::InvariantViolation {
                        context: String::new(),
                        part: String::new(),
                        reason: e,
                    }
                } else {
                    LangError::Message(e)
                }
            }),
        }
    })?;
    #[cfg(not(target_arch = "wasm32"))]
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    #[cfg(target_arch = "wasm32")]
    let ms = 0.0;
    Ok(scene.observe(ms, Some(&prev)))
}

/// Returns true when an `eval_script` error string originated from a strict manifold/invariant
/// violation (`SceneError::InvariantViolation`), so CLIs can exit with the documented code `3`.
pub fn is_invariant_violation_err(err: &str) -> bool {
    err.contains("invariant violation on '")
}

/// Formal GBNF grammar for zero-syntax-error constrained decoding (llama.cpp / XGrammar / vLLM).
pub const SPEC_PIPE_GBNF: &str = include_str!("../../../grammar/sculta_pipe.gbnf");

/// Concise reference for Sculta-Pipe (~485 o200k tokens).
/// Keeps core MCP tool schemas strictly under 800 tokens; advanced topics load on demand via `spec_topic`.
pub const SPEC_PIPE: &str = r#"Sculta-Pipe (Z-up, watertight, default m; scalars persist):
name = expr | op (multi-line |; _tmp local; del("name"); def f(a=1)=expr; [e for i in range(n)] (a mesh list pipes as its union; add/cut/union([..])); math +-*/ sqrt sin cos tan asin acos atan atan2 abs pi; last exports; pass --scene (CLI) or scene=true (MCP) to export/render ALL parts).
Prims (at=(x,y,z)|[...], z0=Z, rot=(rx,ry,rz)):
box(sx,sy,sz) cyl(r,h,segs=32,axis=z) [6:k*60deg] cone(r0,r1,h,segs=32) sphere(r,segs=32,rings=) torus(R,r,segs=32,rings=) pipe(ro,ri,h)
revolve([(r,z),...],segs=32) extrude2d([(x,y),...],z0,z1,holes=) loft([(z,[(x,y),...]),...],t=0) sheet([[(x,y,z),...],...],t=0.02,closed=false) gear(z,m=,h=,bore=)
arc_tube(center=,rx=,rz=,start=-90,end=90,r=) tube([(x,y,z),...],r=) thread(r0,r1,pitch,turns) text3d("T",height=,depth=)
Ops (| or op(m,...); add/cut take at=):
add(b,at=) cut(b,at=) intersect(b) mirror(x|y|z) array(n,step) radial(n,r=,axis=z) shell(t,open_top=true) subsurf(levels=1,crease=false)
bevel(edges,w,segs=1) [vertical|top_rim|bottom_rim|outer_rim|sharp|seam|between(a,b)|all] extrude(faces,d) inset(faces,amt,depth=0) [top|bottom|sides|all]
move(x,y,z) rot(rx,ry,rz) scale(sx,sy,sz) align(x|y|z,min|center|max,val) on(base) align_z0(z)
mat(name,color=(r,g,b[,a]),metallic=0,roughness=0.5,alpha=1,emissive=(r,g,b),transmission=0,ior=1.5,dispersion=0,thickness=0,double_sided=false,metal=,stone=) color(r,g,b[,a]) smooth(angle=35) flat() group(path) inst(p,at=,rot=,group=) units("mm") [m|cm|mm|um|in|ft] clearance(a,b) section(part,z) features(part)
Topics (inspect): deform(solidify,deform) curves(bezier,nurbs,sweep,svg,heightmap,trace,silhouette,wrap,drape) uv(unwrap,tangents,decimate,vcolor) remesh(remesh,bisect,load,blend,blend_cut,blend_intersect,offset) scene(group,inst,decal_anchor) jewel(gem,gems,gem_overlap,cutter,prongs,microprongs,auto_prongs,distribute,size_curve,ring_size,relax,instance_faces,weight,design_report,spiral,scroll,wire,beads,filigree)"#;

/// Compact 1-line usage signature for progressive-topic ops, attached inline on errors to save an `inspect(topic=...)` turn.
pub fn op_usage_hint(name: &str) -> Option<&'static str> {
    match name {
        "solidify" => Some("solidify(t, offset=-1.0, open_top=false)"),
        "deform" => Some("deform(\"bend\"|\"twist\"|\"taper\", axis=x|y|z, angle=45, factor=0.5, subdivs=0) | deform(\"curve\", path=[(x,y,z),...], axis=x|y|z) | deform(\"lattice\", corners=[8 pts])"),
        "bezier" => Some("bezier([(x,y,z),...], segs=24)"),
        "nurbs" | "bspline" => Some("nurbs([(x,y,z),...], degree=3, segs=32, weights=)"),
        "sweep" => Some("sweep(profile2d, path3d, scale_end=1.0, twist=0.0, closed=false)"),
        "unwrap" | "uv" => Some("unwrap(angle=45, margin=0.01)"),
        "tangents" => Some("tangents(mode=\"mikk\"|\"radial\", origin=(x,y,z), axis=z)"),
        "decal_anchor" | "anchor" => Some("decal_anchor(name, size=(w,h[,d]), at=(x,y,z), normal=(0,0,1), up=(0,1,0), mode=)"),
        "vcolor" | "bake_color" => Some("vcolor(color=(r,g,b), low=, high=, axis=z, sun=(x,y,z), shadow=, ambient=0.35, steps=0, ao=0, faces=, multiply=false)"),
        "decimate" | "lod" => Some("decimate(ratio=0.5, faces=)"),
        "gem" => Some("gem(\"round\", size=1.0, stone=\"diamond\", w=, l=, h=, ct=)"),
        "gems" => Some("gems() or gems(part)"),
        "gem_overlap" => Some("gem_overlap(gap=0.0) or gem_overlap(part, gap=)"),
        "distribute" => Some("distribute(gem, path, n=12, size=, sizes=[(qty, size),...], start=0, end=100, spacing=, tilt=0, rotation=0, offset=0, up=)"),
        "size_curve" => Some("size_curve(size=7, fmt=\"us\") or size_curve(diameter=17.35); start=\"top\"|\"bottom\", segs=128"),
        "ring_size" => Some("ring_size(size=7, fmt=\"us\") or ring_size(diameter=) or ring_size(circumference=) or ring_size(band) to measure"),
        "curve_length" => Some("curve_length(path)"),
        "instance_faces" => Some("instance_faces(part, faces_mesh, pivot=(0,0,0))"),
        "relax" => Some("relax(gems, fixed=, surface=, spacing=0.2, tether=0.7, tolerance=0.03, strength=0.5, radius=, steps=4000)"),
        "weight" => Some("weight(part, metal=\"yellow gold 18k\") or weight(parts=[...], density=g/cm3); default: every part without gems"),
        "design_report" => Some("design_report(metal=\"yellow gold 14k\", ring=band, parts=[...], json=false)"),
        "cutter" | "cutters" => Some("cutter(gems, hole=true, handle=true, seat=0, curve_seat=, detail=)"),
        "prongs" => Some("prongs(gems, n=, d=, top=, bottom=, position=deg, intersection=%, symmetry=, bump=0.5, taper=0)"),
        "microprongs" | "microprong" => Some("microprongs(gems, side=true, between=true, closed=false, side_w=, side_h=, wedge=, between_w=, between_h=, tilt=, bevel_bottom=50, path=, channel=true, channel_d=)"),
        "auto_prongs" => Some("auto_prongs(gems, size=0.4, height=0.2, gap=0.6, max_gap=0.5, merge=0.3, uniformity=0.5)"),
        "remesh" => Some("remesh(voxel_size=0.0)"),
        "blend" | "blend_cut" | "blend_intersect" => Some("a | blend(b or [b, c], k=0.5, res=, sharp=true) or blend([a, b, c], k=); blend_cut / blend_intersect the same"),
        "offset" => Some("offset(d, res=)"),
        "svg" => Some("svg(\"file.svg\" or \"<svg...>\" or \"M0 0 L...\", size=10, depth=0.5, segs=12)"),
        "heightmap" | "relief" => Some("heightmap(\"img.png\", size=10 or (w, l), depth=0.5, base=, invert=false, res=)"),
        "wrap" => Some("piece | wrap(r, at=0, inside=false)"),
        "drape" => Some("piece | drape(target, dir=(0,0,-1) | axis=\"y\", angle=0, inside=false, at=, step=)  or  drape(paths, target, ...)"),
        "spiral" => Some("spiral(r0, r1, turns=3, segs=32, at=, rot=)"),
        "scroll" => Some("scroll(w, turns=1.5, kind=\"s\"|\"c\", segs=32, at=, rot=)"),
        "trace" => Some("trace(\"img.png|.jpg\", size=10, mode=\"center\"|\"outline\", ink=\"auto\", threshold=, adaptive=false, detail=600, speckle=6)"),
        "silhouette" => Some("silhouette(\"img.png|.jpg\", size=10, depth=0.5, ink=\"auto\", threshold=, adaptive=false, detail=600)"),
        "wire" => Some("wire(path or [paths], r=0.3, strands=1, twist=, closed=false, k=, res=)"),
        "beads" => Some("beads(path, d=0.5, spacing=d*1.05, closed=false, k=, res=)"),
        "filigree" => Some("filigree(outline, motif=\"scroll\"|\"c\"|\"spiral\"|\"wave\", size=4, wire=0.25, frame=, rim=0, strands=3, granules=0, k=, res=)"),
        "bisect" => Some("bisect(normal=(0,0,1), offset=0.0, clear_inner=false)"),
        "load_scene" => Some("load_scene(\"path.glb\", yup=)"),
        "load_solid" => Some("load_solid(\"path.glb\", yup=)"),
        "load" | "import" => Some("load(\"path.glb|obj|stl\", yup=)"),
        "group" => Some("group(\"parent/child\") or group(\"parent/child\", [\"a\", \"b\"])"),
        "inst" | "instance" => Some("inst(proto, at=[(x,y,z),...], rot=[(rx,ry,rz),...], scale=, group=, name=)"),
        _ => None,
    }
}

/// Progressive on-demand domain specs (loaded only when requested).
pub fn spec_topic(topic: &str) -> Result<&'static str, String> {
    match topic.trim().to_lowercase().as_str() {
        "deform" => Ok(
            "Sculta-Pipe // Deform & Solidify:\n\
             - `solidify(t, offset=-1.0, open_top=false)` — true vertex-normal offset shell (safe on concave/curved shapes)\n\
             - `deform(\"bend\"|\"twist\"|\"taper\", axis=x|y|z, angle=45, factor=0.5, subdivs=0)` — auto-subdivides & deforms\n\
             - `deform(\"curve\", path=[(x,y,z),...], axis=x|y|z)` — parallel-transport curve warp (accepts `bezier()`/`nurbs()`)\n\
             - `deform(\"lattice\", corners=[8 Vec3 points in (x,y,z) bit order: 000,100,010,110,001,101,011,111])` — trilinear 3D FFD cage"
        ),
        "curves" => Ok(
            "Sculta-Pipe // Curves & Sketch Holes:\n\
             - `bezier([(x,y,z),...], segs=24)` -> returns 3D path list for `tube()`, `sweep()`, `deform(\"curve\")`\n\
             - `nurbs([(x,y,z),...], degree=3, segs=32, weights=)` -> clamped Cox-de Boor NURBS 3D path\n\
             - `extrude2d(outer, z0, z1, holes=[[(x,y),...], ...])` -> watertight extrusion with inner holes (no booleans)\n\
             - `sweep(profile2d, path3d, scale_end=1.0, twist=0.0, closed=false)` -> tapered/twisted 3D rail sweep\n\
             Engraving & relief (art lies in XY, z from 0 up, +Z faces the viewer):\n\
             - `svg(\"logo.svg\" | \"<svg...>\" | \"M0 0 L...\", size=10, depth=0.5, segs=12)` -> extruded filled shapes (path/polygon/rect/circle/ellipse, transforms; text must be converted to paths); longer side = size, centred\n\
             - `heightmap(\"img.png|jpg|pgm\", size=10 or (w, l), depth=0.5, base=, invert=false, res=)` -> relief solid, bright = high, flat back at z=0\n\
             - `trace(\"sketch.jpg|png\", size=10, mode=\"center\"|\"outline\", ink=\"auto\"|\"dark\"|\"light\", threshold=, adaptive=false, detail=600, speckle=6, simplify=0.4, at=, rot=)` -> list of point paths from a drawing or photo; longer side of the ink = size. center = stroke centrelines for `wire(paths, r=)` (prints the drawn stroke width), outline = closed edges. adaptive=true for photos with shadows\n\
             - `silhouette(\"logo.png|jpg\", size=10, depth=0.5, ...trace options)` -> the inked areas of an image extruded (holes kept), like svg()\n\
             - `piece | wrap(r, at=0, inside=false)` -> bend around a Y-axis band of radius r (at = degrees, 0 = top); z becomes height off the surface. Engrave: art from z=-depth to +0.1, then `band | cut(art)`; emboss: from z=-0.1, then `add`. `inside=true` for the inner surface (text reads from inside).\n\
             - `piece | drape(target, dir=(0,0,-1), at=)` -> lay flat art onto any surface (dome, cabochon, pendant face): projected along dir, lifted z along the surface normal. `piece | drape(target, axis=\"y\", angle=0, inside=false)` -> like wrap() but onto the real surface of an oval/tapered/domed band. `drape(paths, target, ...)` does the same to point paths for wire()."
        ),
        "uv" | "normals" => Ok(
            "Sculta-Pipe // Smooth Normals, Tangents & LSCM UVs:\n\
             - `smooth(angle=35, weighted=true)` / `flat()` — auto-smooth & area/angle-weighted normals in GLB\n\
             - Bare `smooth(50)` or bare `flat()` (no part) changes the default for every part that never calls `smooth()`/`flat()`\n\
             - `unwrap(angle=45, margin=0.01)` — pure-Rust LSCM conformal UV unwrap + MaxRects atlas pack into [0,1]^2 (auto-emits MikkTSpace glTF `TANGENT`)\n\
             - `tangents(mode=\"mikk\"|\"radial\", origin=, axis=)` — emit glTF `TANGENT` (`VEC4`); `\"radial\"` infers revolution axis for spun-metal anisotropy\n\
             - `vcolor(color=, low=, high=, axis=z, sun=, shadow=, ambient=0.35, steps=0, ao=0, faces=, multiply=false)` — bake per-corner vertex colors (gradients, directional/toon ramps, base/underside AO) exported as glTF 2.0 `COLOR_0`\n\
             - `decimate(ratio=0.5, faces=)` — Link-Condition QEM LOD reduction keeping WT=ok NM=0"
        ),
        "remesh" => Ok(
            "Sculta-Pipe // Remesh, Bisect & Import:\n\
             - `remesh(voxel_size=0.0)` — Surface Nets voxel remesh (0 = auto diag/28; heals dirty/multi-shell meshes to watertight)\n\
             - `bisect(normal=(0,0,1), offset=0.0, clear_inner=false)` — exact watertight half-space plane cut + planar cap\n\
             Organic (signed distance fields, Surface Nets; always watertight):\n\
             - `a | blend(b, k=0.5, res=)` / `blend([a, b, c], k=)` — smooth union: joins grow a fillet of radius ~k (leaves on a stem, melted settings, flowing shanks). k=0 is a voxelized hard union. Sharp edges of the inputs stay sharp away from the fillet (`sharp=false` rounds everything slightly).\n\
             - `a | blend_cut(b, k=)` — carve b out with rounded edges; `a | blend_intersect(b, k=)` — keep the overlap, rounded.\n\
             - `offset(d, res=)` — grow (d>0, rounds every edge) or shrink (d<0) a solid by d.\n\
             - `res=` voxel size (auto: 3 voxels across the thinnest input, 2 across k, at most diagonal/160; capped at 8M voxels): use about k/4 or finer for a visible fillet; blends output dense meshes, so blend first, then cut gem seats.\n\
             - `load(\"path.glb|obj|stl\")` — import external 3D asset (or uploaded key in sculta-server)\n\
             - `features(part)` — compile & cache compact CAD facts (planes, bores/bosses, symmetry, wall thickness)"
        ),
        "scene" => Ok(
            "Sculta-Pipe // Multi-Object Scene Graph, Hierarchy & Instancing:\n\
             - `part = expr | group(\"pavilion/drum\")` or `group(\"pavilion/drum\", [\"a\", \"b\"])` — build nested glTF parent/child node hierarchies with zero booleans.\n\
             - `inst(proto, at=[(x,y,z),...], rot=[(rx,ry,rz),...], scale=..., group=\"pavilion/grille\", name=\"bar\")` — spawn lightweight instances sharing 1 `Arc<PolyMesh>` prototype (O(1) RAM, 1-line observe summary, shared glTF mesh).\n\
             - `part | decal_anchor(\"label\", size=(w,h[,d]), at=(x,y,z), normal=(0,0,1), up=(0,1,0), mode=\"foil_sticker\")` — attach an OBB decal projection frame (auto-transforms with part & exports in glTF `extras` / `asset.extras.sculta_decals`).\n\
             - Automatic O(V) GLB deduplication also collapses identical/translated/rotated/scaled parts into 1 shared glTF mesh automatically.\n\
             - Engine-ready GLB nodes: bare `pivot(\"base\"|\"center\"|\"origin\")` sets every node's origin (geometry is stored relative to it; world placement unchanged); per part `| pivot(\"base\")` or a hinge point `| pivot((x,y,z))` (set last). A scene that uses pivots keeps one mesh per part (no deduplication).\n\
             - Pass `scene: true` to MCP `export` (or `--scene` in `sculta eval` / `sculta render` / `sculta draw`) to export ALL named parts & instances together (`.glb`/`.blend` hierarchy, `.obj` `o <name>` groups, multi-`<object>` `.3mf`, multi-solid `.step`, combined `.stl`, and full-scene `.png`/`.svg` previews). Without `--scene`, only the last-modified part exports.\n\
             - Prefix temporary/helper meshes with `_` (e.g. `_bar = ...`) so they stay local and do not appear in `scene.parts` or `scene: true` exports; remove an existing named part or instance set with `del(\"name\")`."
        ),
        "jewel" | "jewelry" | "gems" => Ok(
            "Sculta-Pipe // Jewelry (ported from JewelCraft; start with units(\"mm\")):\n\
             - `gem(\"round\", size=1.5, stone=\"diamond\", w=, l=, h=, ct=)` — faceted gem, girdle at origin, table +Z, stone-colored. Cuts: round oval cushion pear marquise princess baguette square emerald asscher radiant flanders octagon heart trillion trilliant triangle. Stones: diamond ruby sapphire emerald amethyst aquamarine citrine cubic_zirconia garnet morganite peridot quartz spinel tanzanite topaz tourmaline zircon alexandrite. `size` scales uniformly (diameter of round, length of others); `w`/`l`/`h` set width/length/depth; `ct=` sizes a round diamond by carats.\n\
             - Gems keep their identity through move/rot/scale, `at=[...]` batches and `add()`, so `pave = gem(\"round\", 1.3, at=[...])` is one part holding many stones.\n\
             - `gems()` / `gems(part)` — JewelCraft-style table (stone, cut, size, qty, carats); returns total ct.\n\
             - `gem_overlap(gap=0.1)` / `gem_overlap(part, gap=)` — lists gem pairs closer than `gap` mm at the girdle (negative = overlapping); returns the pair count.\n\
             - Gems export in glTF node `extras.sculta.gems` (cut, stone, size_mm, ct, origin).\n\
             Settings (one per gem in the part, JewelCraft presets per cut and size; lengths in model units):\n\
             - `cutter(gems, hole=true, handle=true, seat=0, curve_seat=, detail=)` — seat cutter; `band | cut(cutter(stones))`.\n\
             - `prongs(gems, n=, d=, top=, bottom=, position=deg, intersection=%, alignment=deg, symmetry=, pivot=deg, bump=0.5, taper=0, detail=)` — n= gives n prongs unless symmetry=true mirrors them.\n\
             - `microprongs(gems, side=true, between=true, closed=false, side_w=, side_l=, side_h=, wedge=, between_w=, between_l=, between_h=, tilt=, rotation=, bevel_top=%, bevel_bottom=%, segs=)` — side cutters per gem and gap cutters between consecutive gems.\n\
             - `auto_prongs(gems, size=0.4, height=0.2, gap=0.6, max_gap=0.5, merge=0.3, uniformity=0.5, step=0.025)` — shared prongs between neighbouring gems.\n\
             Layout:\n\
             - `ring_size(size=7, fmt=\"us\")` (fmt us uk ch jp hk; or `diameter=` / `circumference=`) — prints the size in every system; returns the inner diameter.\n\
             - `size_curve(size=7, fmt=\"us\")` / `size_curve(diameter=17.35)` — closed circle point list in the XZ plane, starting at the top (`start=\"bottom\"`), `segs=128`.\n\
             - `distribute(gem, path, n=12, size=, sizes=[(qty, size), ...], start=0, end=100, spacing=, tilt=0, rotation=0, offset=0, up=)` — copies one gem along a point list (`size_curve()`, `bezier()`, ...) like JewelCraft's Distribute on Curve: `start`/`end` in percent of the length (a full closed loop spreads evenly), `spacing=` switches to fixed girdle gaps, `tilt=-90` faces gems outward on a size curve.\n\
             - `curve_length(path)` — length of a point list.\n\
             - `microprongs(row, path=curve, channel=true, channel_d=, channel_offset=)` — with `path=`, cutters follow the curve and a round channel runs under the row.\n\
             - `relax(gems, fixed=, surface=, spacing=0.2, tether=0.7, tolerance=0.03, strength=0.5, radius=, attract=false)` — JewelCraft's spacing tool run to rest: pushes gems apart to `spacing` around `fixed` gems, snapping onto `surface` along each gem's axis.\n\
             - `instance_faces(part, faces, pivot=(0,0,0))` — a copy of part on every face: centre, +Z on the face normal, +X along its first edge (JewelCraft's Instance Face).\n\
             Reports:\n\
             - `weight(part, metal=\"yellow gold 18k\")` or `density=` g/cm³ — grams (no part: every part without gems). Metals: yellow/white/rose gold 24K-10K, platinum 950/900, palladium 950, silver sterling, brass, bronze, steel, titanium.\n\
             - `ring_size(band)` — measures the finger hole (axis X, Y or Z) and prints US/UK/CH/JP/HK sizes; returns the inner diameter.\n\
             - `design_report(metal=\"yellow gold 14k\", ring=band, parts=[\"band\", ...], json=false)` — gems, overlap warnings, metal weight per part, ring size, dimensions; returns total grams. `json=true` adds JewelCraft's report JSON.\n\
             - CLI `sculta eval --gem-map map.svg [--gem-map-view auto|top|front|...]` — gem outlines coloured by kind with a legend.\n\
             Filigree (wires are exact round capsules on a voxel grid; always watertight):\n\
             - `spiral(r0, r1, turns=3, at=, rot=)` / `scroll(w, turns=1.5, kind=\"s\"|\"c\", at=, rot=)` — point lists in XY for wire(), tube(), distribute().\n\
             - `wire(path or [paths], r=0.3, r_end=, strands=1, twist=6r, closed=false, k=)` — round wire; strands=2-6 twists a rope with one turn per `twist`; `r_end=` tapers it (or `r=[...]` one radius per point); k = solder fillet between wires.\n\
             - `beads(path, d=0.5, spacing=d*1.05, closed=false)` — granulation (spacing > d, separate balls) or milgrain (spacing < d, fused beading).\n\
             - `filigree(outline, motif=\"scroll\"|\"c\"|\"spiral\"|\"wave\", size=4, wire=0.25, frame=1.4*wire, rim=0, strands=3, granules=0, res=)` — a lace panel: frame wire on the outline, motifs clipped inside and bridged so the piece is one part; rim= adds a twisted rope border, granules= a ring of balls."
        ),
        other => Err(format!("unknown spec topic '{other}' (valid: deform, curves, uv, remesh, scene, jewel)")),
    }
}

/// Concise reference and EBNF for Sculta-DSL (compact positional notation).
pub const SPEC_COMPACT: &str = r#"Sculta-DSL (Z-up, default meters, watertight 3D line DSL; last modified part exports):
EBNF:
  stmt := 'new' ID prim | ('add'|'sub'|'int') ID (ID|prim) ['@' x y z (',' x y z)*] | mod | tx
  prim := 'box' sx sy sz [opts] | 'cyl' r h [segs] [ax] [opts] | 'cone' r0 r1 h [segs] [ax] [opts]
        | 'sph' r [opts] | 'tor' R r [opts] | 'rev' segs r0,z0 r1,z1 ...
        | 'arc' cx cy cz rx rz a0 a1 r [segs] | 'tube' r x0,y0,z0 ... | 'ext2' z0 z1 x0,y0 ...
  opts := ('@' x y z | 'z0' z | 'ax' x|y|z | 'rot' rx ry rz)*
  mod  := 'bev' ID vertical|top_rim|bottom_rim|outer_rim|sharp|all w [segs]
        | 'shl' ID t [open|closed] | 'ext' ID top|bottom|sides d | 'ins' ID top|bottom a [d]
        | 'subdiv' ID n | 'mov'|'rot'|'scl' ID a b c | 'z0' ID z | 'mir' ID x|y|z
  tx   := 'ckpt' ID | 'rb' ID | 'undo' | 'units' m|cm|mm|um|in|ft
Notes: centered unless `@ x y z` or `z0 z`. `cyl` 6 segs vertices at k*60deg. `rev` auto-closes to r=0. `arc` is XZ ellipse (deg)."#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unknown_kwargs_and_clamp_warnings() {
        let mut s = Scene::new();
        s.strict_manifold = true;
        // Unknown kwarg rejected
        let err = eval_script(&mut s, Dialect::Pipe, "p = box(1, 1, 1, foo=3)").unwrap_err();
        assert!(err.contains("unknown keyword argument 'foo'"), "err={err}");

        // Typo triggers "did you mean" suggestion
        let err2 = eval_script(&mut s, Dialect::Pipe, "p = box(1, 1, 1, widht=2)").unwrap_err();
        assert!(err2.contains("did you mean 'width'"), "err2={err2}");

        let err3 = eval_script(
            &mut s,
            Dialect::Pipe,
            "p = box(1, 1, 1) | bevel(vertical, 0.1, wdth=0.2)",
        )
        .unwrap_err();
        assert!(err3.contains("did you mean 'width'"), "err3={err3}");

        // Clamped segs emits WARN without failing valid geometry
        let obs = eval_script(
            &mut s,
            Dialect::Pipe,
            "p = loft([(0, [(-1,-1),(1,-1),(1,1),(-1,1)]), (2, [(-0.5,-0.5),(0.5,-0.5),(0.5,0.5),(-0.5,0.5)])], segs=200)",
        )
        .unwrap();
        assert!(obs.ok);
        assert!(
            obs.warnings
                .iter()
                .any(|w| w.contains("loft: segs=200 clamped to 128")),
            "expected clamp warning, got {:?}",
            obs.warnings
        );
        assert!(obs.text.contains("WARN:"));
    }

    #[test]
    fn test_units_statement_sets_scene_unit_and_exports() {
        for (dialect, script) in [
            (Dialect::Pipe, "units(\"mm\")\ncase = box(100, 50, 20)"),
            (Dialect::Pipe, "case = box(100, 50, 20)\nunits(unit=\"MM\")"),
            (Dialect::Compact, "units mm\nnew case box 100 50 20"),
        ] {
            let mut s = Scene::new();
            s.strict_manifold = true;
            let obs = eval_script(&mut s, dialect, script).unwrap();
            assert_eq!(s.unit, sculta_core::Unit::Millimeter, "script: {script}");
            assert!(obs.text.contains("unit=mm"), "obs={}", obs.text);
            let mesh = s.merged_mesh(None).unwrap();
            let step = String::from_utf8(s.export_mesh_bytes(&mesh, "step").unwrap()).unwrap();
            assert!(step.contains("SI_UNIT(.MILLI.,.METRE.)"));
            let zip = s.export_mesh_bytes(&mesh, "3mf").unwrap();
            assert!(String::from_utf8_lossy(&zip).contains("<model unit=\"millimeter\""));
        }
    }

    #[test]
    fn test_units_default_and_errors_roll_back() {
        let mut s = Scene::new();
        let obs = eval_script(&mut s, Dialect::Pipe, "p = box(1, 1, 1)").unwrap();
        assert_eq!(s.unit, sculta_core::Unit::Meter);
        assert!(
            !obs.text.contains("unit="),
            "default metre scenes omit the unit= suffix"
        );

        let err = eval_script(&mut s, Dialect::Pipe, "units(\"parsec\")").unwrap_err();
        assert!(err.contains("unknown unit 'parsec'"), "err={err}");
        assert!(eval_script(&mut s, Dialect::Pipe, "units()").is_err());
        assert!(eval_script(&mut s, Dialect::Compact, "units").is_err());

        // A later failure in the same script undoes the unit change too.
        assert!(eval_script(
            &mut s,
            Dialect::Pipe,
            "units(\"in\")\nq = box(1, 1, nope=2)"
        )
        .is_err());
        assert_eq!(s.unit, sculta_core::Unit::Meter);
    }

    #[test]
    fn test_multi_segment_general_and_seam_bevel() {
        let mut s = Scene::new();
        s.strict_manifold = true;
        let obs1 = eval_script(
            &mut s,
            Dialect::Pipe,
            "a = box(2, 2, 2) | bevel(all, 0.3, segs=1)",
        )
        .unwrap();
        assert!(obs1.ok);
        let f1 = s.get_part("a").unwrap().faces.len();

        let obs4 = eval_script(
            &mut s,
            Dialect::Pipe,
            "b = box(2, 2, 2) | bevel(all, 0.3, segs=4)\n\
             d = box(3, 3, 2) | bevel(between(top, sides), 0.2, segs=3)",
        )
        .unwrap();
        assert!(obs4.ok, "{}", obs4.text);
        assert!(
            obs4.warnings.is_empty(),
            "unexpected warnings: {:?}",
            obs4.warnings
        );
        assert!(s.get_part("b").unwrap().faces.len() > f1 * 4);

        let obs_seam = eval_script(
            &mut s,
            Dialect::Pipe,
            "c = box(4, 4, 1) | cut(cyl(0.8, 3)) | bevel(seam, 0.12, segs=3)",
        )
        .unwrap();
        assert!(obs_seam.ok, "{}", obs_seam.text);
        assert!(
            !obs_seam
                .warnings
                .iter()
                .any(|w| w.contains("fell back to 1-segment")),
            "seam bevel should emit multi-segment fillet, got {:?}",
            obs_seam.warnings
        );

        // segs > 8 still emits clamp warning cleanly
        let obs_clamp = eval_script(
            &mut s,
            Dialect::Pipe,
            "e = box(2, 2, 2) | bevel(all, 0.3, segs=12)",
        )
        .unwrap();
        assert!(
            obs_clamp
                .warnings
                .iter()
                .any(|w| w.contains("clamped to 8")),
            "expected segs clamp warning, got {:?}",
            obs_clamp.warnings
        );
    }

    #[test]
    fn test_deform_curve_positional_axis() {
        let mut s = Scene::new();
        s.strict_manifold = true;
        let obs = eval_script(
            &mut s,
            Dialect::Pipe,
            "p = box(2, 0.4, 0.4) | deform(\"curve\", [(0,0,0), (1,0.3,0), (2,0,0)], \"x\")",
        )
        .unwrap();
        assert!(obs.ok, "{}", obs.text);
        let p = s.get_part("p").unwrap();
        let bb = p.aabb();
        assert!(
            bb.max.y > 0.35,
            "expected X-axis curve warp to displace in Y, got bbox={bb:?}"
        );
    }

    #[test]
    fn test_features_query_in_pipe() {
        let mut s = Scene::new();
        s.strict_manifold = true;
        let obs = eval_script(
            &mut s,
            Dialect::Pipe,
            "units(\"mm\")\n\
             plate = box(40, 20, 4) | cut(cyl(5, 10))\n\
             n = features(plate)\n",
        )
        .unwrap();
        assert!(obs.ok, "{}", obs.text);
        assert!(obs.text.contains("features(plate):"), "{}", obs.text);
        assert!(obs.text.contains("planes(6):"), "{}", obs.text);
        assert!(obs.text.contains("cylinders(1):"), "{}", obs.text);
        assert!(obs.text.contains("bore axis=+z r=5.000"), "{}", obs.text);
        assert!(obs.text.contains("unit=mm"), "{}", obs.text);
        assert_eq!(s.get_scalar("n"), Some(7.0));
    }

    #[test]
    fn test_topic_usage_hints_on_error_and_spec_discovery() {
        for op in [
            "solidify", "deform", "bezier", "nurbs", "sweep", "unwrap", "decimate", "remesh",
            "bisect", "load",
        ] {
            assert!(
                SPEC_PIPE.contains(op),
                "SPEC_PIPE should advertise topic op '{op}'"
            );
        }
        let mut s = Scene::new();
        s.strict_manifold = true;

        let e_solidify =
            eval_script(&mut s, Dialect::Pipe, "a = box(1,1,1) | solidify()").unwrap_err();
        assert!(
            e_solidify.contains("(usage: solidify(t, offset=-1.0, open_top=false))"),
            "{e_solidify}"
        );

        let e_deform = eval_script(&mut s, Dialect::Pipe, "a = box(1,1,1) | deform()").unwrap_err();
        assert!(e_deform.contains("(usage: deform("), "{e_deform}");

        let e_sweep = eval_script(&mut s, Dialect::Pipe, "a = sweep()").unwrap_err();
        assert!(
            e_sweep.contains("(usage: sweep(profile2d, path3d"),
            "{e_sweep}"
        );

        let e_bisect =
            eval_script(&mut s, Dialect::Pipe, "a = box(1,1,1) | bisect(normal=123)").unwrap_err();
        assert!(
            e_bisect.contains("(usage: bisect(normal=(0,0,1), offset=0.0, clear_inner=false))"),
            "{e_bisect}"
        );

        let e_load = eval_script(&mut s, Dialect::Pipe, "a = load()").unwrap_err();
        assert!(
            e_load.contains("(usage: load(\"path.glb|obj|stl\", yup=))"),
            "{e_load}"
        );
    }
}
