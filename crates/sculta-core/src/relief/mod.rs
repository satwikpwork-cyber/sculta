//! Engraving and relief: SVG art and heightmap images as solids, and wrapping flat pieces onto a
//! ring band.
//!
//! - [`svg_solid`] extrudes the filled shapes of an SVG (or bare path data) into a solid.
//! - [`heightfield`] turns a grayscale image into a relief solid (bright = high).
//! - [`wrap`] bends a flat piece around a cylinder along Y, the axis of a band made with
//!   `torus(...) | rot(90, 0, 0)` or `size_curve()`, so it can be cut into (engraving) or added
//!   onto (embossing) the band's outside or inside.

pub mod image;
pub mod drape;
pub mod jpeg;
pub mod svg;
pub mod trace;

use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::smallvec;
use std::collections::HashMap;

type Pt = (f64, f64);

fn signed_area(l: &[Pt]) -> f64 {
    let mut a = 0.0;
    for i in 0..l.len() {
        let (p, q) = (l[i], l[(i + 1) % l.len()]);
        a += p.0 * q.1 - q.0 * p.1;
    }
    a / 2.0
}

fn point_in(p: Pt, poly: &[Pt]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Drop repeated points and collinear runs so extrusion gets clean outlines.
fn clean(l: &[Pt], eps: f64) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::with_capacity(l.len());
    for &p in l {
        if out.last().is_none_or(|q: &Pt| (q.0 - p.0).hypot(q.1 - p.1) > eps) {
            out.push(p);
        }
    }
    while out.len() > 2 {
        let (a, b) = (out[0], out[out.len() - 1]);
        if (a.0 - b.0).hypot(a.1 - b.1) <= eps {
            out.pop();
        } else {
            break;
        }
    }
    out
}

/// Extrude the filled shapes of SVG art into a solid lying in XY, from `z0` to `z0 + depth`.
///
/// The art is scaled so its longer side is `size` and centred on the origin, with SVG's y-down
/// flipped to +Y up. Nested outlines alternate filled / hole (even-odd), so letters with
/// counters and logos with cut-outs come out right.
///
/// # Errors
/// Bad SVG, no shapes, or an outline the extruder cannot triangulate (self-crossing).
pub fn svg_solid(src: &str, size: f64, depth: f64, z0: f64, segs: usize, op_id: u32) -> Result<PolyMesh, String> {
    if !(size.is_finite() && size > 0.0 && depth.is_finite() && depth > 0.0) {
        return Err("size and depth must be positive".into());
    }
    let raw = svg::svg_loops(src, segs)?;
    // SVG is y-down: flip so the art reads upright from +Z.
    let raw: Vec<Vec<Pt>> = raw.into_iter().map(|l| l.into_iter().map(|(x, y)| (x, -y)).collect()).collect();
    loops_solid(&raw, size, depth, z0, op_id).map_err(|e| e.replace("the art", "the SVG art").replace("outline", "SVG outline"))
}

/// Extrude nested closed outlines (even-odd) into a solid, scaled so the longer side is `size`
/// and centred on the origin.
///
/// # Errors
/// No area, or an outline the extruder cannot triangulate.
pub fn loops_solid(raw: &[Vec<Pt>], size: f64, depth: f64, z0: f64, op_id: u32) -> Result<PolyMesh, String> {
    if !(size.is_finite() && size > 0.0 && depth.is_finite() && depth > 0.0) {
        return Err("size and depth must be positive".into());
    }
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for l in raw {
        for &(x, y) in l {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
    }
    let span = (hi.0 - lo.0).max(hi.1 - lo.1);
    if span <= 0.0 {
        return Err("the art has no extent".into());
    }
    let k = size / span;
    let (cx, cy) = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
    let eps = size * 1e-6;
    let loops: Vec<Vec<Pt>> = raw
        .iter()
        .map(|l| clean(&l.iter().map(|&(x, y)| ((x - cx) * k, (y - cy) * k)).collect::<Vec<_>>(), eps))
        .filter(|l| l.len() >= 3 && signed_area(l).abs() > eps * eps * 10.0)
        .collect();
    if loops.is_empty() {
        return Err("the art has no filled area".into());
    }
    // Even-odd nesting: depth = how many other outlines contain this one.
    let areas: Vec<f64> = loops.iter().map(|l| signed_area(l).abs()).collect();
    let mut parent: Vec<Option<usize>> = vec![None; loops.len()];
    let mut depth_of = vec![0usize; loops.len()];
    for i in 0..loops.len() {
        let probe = loops[i][0];
        let mut best: Option<usize> = None;
        for j in 0..loops.len() {
            if i != j && areas[j] > areas[i] && point_in(probe, &loops[j]) {
                depth_of[i] += 1;
                if best.is_none_or(|b| areas[j] < areas[b]) {
                    best = Some(j);
                }
            }
        }
        parent[i] = best;
    }
    let mut pieces: Vec<PolyMesh> = Vec::new();
    for i in 0..loops.len() {
        if depth_of[i] % 2 == 1 {
            continue;
        }
        let holes: Vec<Vec<Pt>> = (0..loops.len())
            .filter(|&j| depth_of[j] % 2 == 1 && parent[j] == Some(i))
            .map(|j| loops[j].clone())
            .collect();
        let m = if holes.is_empty() {
            crate::primitives::make_extrude_2d(&loops[i], z0, z0 + depth, op_id)
        } else {
            crate::curves::make_extrude_2d_with_holes(&loops[i], &holes, z0, z0 + depth, op_id)
        }
        .map_err(|e| format!("outline {}: {e}", i + 1))?;
        pieces.push(m);
    }
    // Separate shapes that overlap (two strokes crossing) are fused; disjoint ones are kept as
    // separate shells, which is much faster.
    let mut out = PolyMesh::new();
    let mut boxes: Vec<crate::math::Aabb> = Vec::new();
    let mut overlapping: Vec<PolyMesh> = Vec::new();
    for p in pieces {
        let b = p.aabb();
        let hits = boxes.iter().any(|q| {
            b.min.x < q.max.x && q.min.x < b.max.x && b.min.y < q.max.y && q.min.y < b.max.y
        });
        boxes.push(b);
        if hits {
            overlapping.push(p);
        } else {
            out.append_mesh(&p);
        }
    }
    for p in overlapping {
        out = crate::boolean::boolean_op(&out, &p, crate::boolean::BoolOp::Union, None, op_id)
            .map_err(|e| format!("joining overlapping shapes: {e}"))?;
    }
    Ok(out)
}

/// A relief solid from a grayscale image: `width` x `length` in XY centred on the origin (image
/// top toward +Y), a flat back at `z = 0`, a `base` slab, and the picture rising `depth` above
/// it (bright = high; `invert` flips that). `cells` caps the samples along the longer side.
///
/// # Errors
/// Non-positive sizes.
pub fn heightfield(
    img: &image::Gray,
    width: f64,
    length: f64,
    depth: f64,
    base: f64,
    invert: bool,
    cells: usize,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if !(width > 0.0 && length > 0.0 && depth.is_finite() && base > 0.0) {
        return Err("size, depth and base must be positive".into());
    }
    let long = img.w.max(img.h).max(2);
    let cap = cells.clamp(8, 1024);
    let scale = (cap as f64 / long as f64).min(1.0);
    let nx = ((img.w as f64 * scale).round() as usize).max(2);
    let ny = ((img.h as f64 * scale).round() as usize).max(2);
    let mut m = PolyMesh::new();
    let top = |m: &mut PolyMesh, i: usize, j: usize| {
        let u = i as f64 / (nx - 1) as f64;
        let v = j as f64 / (ny - 1) as f64; // 0 = top row of the image
        let mut g = f64::from(img.sample(u, v));
        if invert {
            g = 1.0 - g;
        }
        m.add_vert(Vec3::new((u - 0.5) * width, (0.5 - v) * length, base + depth * g))
    };
    let mut ids = vec![0usize; nx * ny];
    for j in 0..ny {
        for i in 0..nx {
            ids[j * nx + i] = top(&mut m, i, j);
        }
    }
    for j in 0..ny - 1 {
        for i in 0..nx - 1 {
            let a = ids[j * nx + i];
            let b = ids[j * nx + i + 1];
            let c = ids[(j + 1) * nx + i + 1];
            let d = ids[(j + 1) * nx + i];
            // +Y is image-up, so (i, j) -> (i+1, j) -> (i+1, j+1) runs clockwise seen from +Z.
            m.add_face(smallvec![a, d, b], op_id, Some("relief"));
            m.add_face(smallvec![b, d, c], op_id, Some("relief"));
        }
    }
    // Perimeter of the top grid, counter-clockwise seen from +Z.
    let mut ring: Vec<usize> = Vec::new();
    for i in 0..nx {
        ring.push(ids[(ny - 1) * nx + i]); // bottom row of the image = -Y edge, left to right
    }
    for j in (0..ny - 1).rev() {
        ring.push(ids[j * nx + nx - 1]);
    }
    for i in (0..nx - 1).rev() {
        ring.push(ids[i]);
    }
    for j in 1..ny - 1 {
        ring.push(ids[j * nx]);
    }
    let bottom: Vec<usize> = ring
        .iter()
        .map(|&t| {
            let p = m.verts[t];
            m.add_vert(Vec3::new(p.x, p.y, 0.0))
        })
        .collect();
    let n = ring.len();
    for k in 0..n {
        let k1 = (k + 1) % n;
        m.add_face(smallvec![bottom[k], bottom[k1], ring[k1], ring[k]], op_id, Some("side"));
    }
    // Flat back: fan around its centre keeps the faces convex.
    let c = m.add_vert(Vec3::ZERO);
    for k in 0..n {
        m.add_face(smallvec![c, bottom[(k + 1) % n], bottom[k]], op_id, Some("bottom"));
    }
    m.ensure_outward_winding();
    Ok(m)
}

/// Split every triangle crossing the planes `x = k * step`, sharing the new vertices along
/// shared edges so the mesh stays watertight.
fn slice_x(mesh: &PolyMesh, step: f64) -> PolyMesh {
    slice_axis(mesh, step, 0)
}

fn comp(v: Vec3, axis: usize) -> f64 {
    match axis {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

/// [`slice_x`] along any axis (0 = X, 1 = Y, 2 = Z).
pub(crate) fn slice_axis(mesh: &PolyMesh, step: f64, axis: usize) -> PolyMesh {
    let mut out = PolyMesh::new();
    out.materials = mesh.materials.clone();
    out.verts = mesh.verts.clone();
    let mut tris: Vec<([usize; 3], usize)> = Vec::new();
    for fi in 0..mesh.faces.len() {
        for t in mesh.triangulate_face(fi) {
            tris.push((t, fi));
        }
    }
    let bb = mesh.aabb();
    let eps = step * 1e-6;
    let first = (comp(bb.min, axis) / step).ceil() as i64;
    let last = (comp(bb.max, axis) / step).floor() as i64;
    for k in first..=last {
        let c = k as f64 * step;
        let mut cut: HashMap<(usize, usize), usize> = HashMap::new();
        let mut next: Vec<([usize; 3], usize)> = Vec::with_capacity(tris.len());
        for (t, fi) in tris {
            let side = |v: usize| -> i8 {
                let d = comp(out.verts[v], axis) - c;
                if d > eps {
                    1
                } else if d < -eps {
                    -1
                } else {
                    0
                }
            };
            let s = [side(t[0]), side(t[1]), side(t[2])];
            if !(s.contains(&1) && s.contains(&-1)) {
                next.push((t, fi));
                continue;
            }
            let mut split = |a: usize, b: usize, verts: &mut Vec<Vec3>| -> usize {
                let key = (a.min(b), a.max(b));
                *cut.entry(key).or_insert_with(|| {
                    let (pa, pb) = (verts[a], verts[b]);
                    let f = (c - comp(pa, axis)) / (comp(pb, axis) - comp(pa, axis));
                    verts.push(pa + (pb - pa) * f);
                    verts.len() - 1
                })
            };
            // Rotate so the lone vertex (or the on-plane vertex) is first.
            let r = if s.contains(&0) {
                (0..3).find(|&i| s[i] == 0).unwrap_or(0)
            } else {
                (0..3).find(|&i| s[i] != s[(i + 1) % 3] && s[i] != s[(i + 2) % 3]).unwrap_or(0)
            };
            let (a, b, cc) = (t[r], t[(r + 1) % 3], t[(r + 2) % 3]);
            if s[r] == 0 {
                // One vertex on the plane: the opposite edge crosses it.
                let m = split(b, cc, &mut out.verts);
                next.push(([a, b, m], fi));
                next.push(([a, m, cc], fi));
            } else {
                let m1 = split(a, b, &mut out.verts);
                let m2 = split(a, cc, &mut out.verts);
                next.push(([a, m1, m2], fi));
                next.push(([m1, b, cc], fi));
                next.push(([m1, cc, m2], fi));
            }
        }
        tris = next;
    }
    for (t, fi) in tris {
        let f = &mesh.faces[fi];
        let tag = f.tags.first().map(|t| t.to_string());
        let ni = out.add_face(smallvec![t[0], t[1], t[2]], f.op_id, tag.as_deref());
        out.faces[ni].mat_id = f.mat_id;
    }
    out
}

/// Bend a flat piece (art in XY, its +Z facing the viewer) around a cylinder of radius `r` whose
/// axis is Y, like a ring band made with `torus(...) | rot(90, 0, 0)`.
///
/// The piece's X runs around the band (its centre lands at `at_deg`, 0 = top, 90 = +X side);
/// Y stays along the axis; Z becomes radial height: outward on the outside, toward the centre
/// with `inside = true` (text then reads correctly from inside the ring). So for engraving,
/// place the art from `z = -depth` to a little above 0 and cut it; for embossing, from a little
/// below 0 to `+height` and add it.
///
/// # Errors
/// Non-positive radius, or a piece reaching the axis.
pub fn wrap(mesh: &PolyMesh, r: f64, at_deg: f64, inside: bool) -> Result<PolyMesh, String> {
    if !(r.is_finite() && r > 0.0) {
        return Err(format!("radius must be positive (got {r})"));
    }
    let bb = mesh.aabb();
    let closest = if inside { r - bb.max.z } else { r + bb.min.z };
    if closest <= 0.0 {
        return Err("the piece is thicker than the radius".into());
    }
    // Facets no wider than 1.5 degrees of arc keep the bend smooth.
    let step = r * 1.5f64.to_radians();
    let mut out = slice_x(mesh, step);
    let a0 = at_deg.to_radians();
    for v in &mut out.verts {
        let (theta, rho) = if inside { (a0 - v.x / r, r - v.z) } else { (a0 + v.x / r, r + v.z) };
        *v = Vec3::new(rho * theta.sin(), v.y, rho * theta.cos());
    }
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.weighted_normals = mesh.weighted_normals;
    out.ensure_outward_winding();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invariants::MeshInvariants;

    #[test]
    fn svg_letter_o_has_a_hole_and_islands_survive() {
        // Outer square, a hole, and an island inside the hole.
        let src = "M0 0H10V10H0Z M2 2H8V8H2Z M4 4H6V6H4Z";
        let m = svg_solid(src, 10.0, 1.0, 0.0, 8, 0).unwrap();
        let inv = MeshInvariants::compute(&m);
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
        assert!((m.signed_volume() - (100.0 - 36.0 + 4.0)).abs() < 1e-6, "{}", m.signed_volume());
        let bb = m.aabb();
        assert!((bb.min.x + 5.0).abs() < 1e-9 && (bb.max.y - 5.0).abs() < 1e-9);
    }

    #[test]
    fn heightfield_volume_matches_the_image_mean() {
        let img = image::Gray { w: 3, h: 3, px: vec![0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0] };
        let m = heightfield(&img, 2.0, 2.0, 1.0, 0.5, false, 64, 0).unwrap();
        let inv = MeshInvariants::compute(&m);
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
        // Base slab 2 x 2 x 0.5 = 2, plus the peak, which adds 1 in total (1/6 or 1/3 per grid
        // square, depending on whether its diagonal runs through the peak).
        assert!((m.signed_volume() - 3.0).abs() < 1e-9, "{}", m.signed_volume());
    }

    #[test]
    fn wrap_bends_a_strip_into_an_arc() {
        let strip = crate::primitives::make_box(6.0, 1.0, 0.5, 0);
        let w = wrap(&strip, 10.0, 0.0, false).unwrap();
        let inv = MeshInvariants::compute(&w);
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
        // Annular sector: angle 0.6 rad between radii 9.75 and 10.25, length 1.
        let exact = 0.5 * 0.6 * (10.25f64.powi(2) - 9.75f64.powi(2));
        assert!((w.signed_volume() - exact).abs() / exact < 1e-3, "{} vs {exact}", w.signed_volume());
        for v in &w.verts {
            let rho = v.x.hypot(v.z);
            assert!(rho > 9.75 - 1e-9 && rho < 10.25 + 1e-9);
        }
        let inner = wrap(&strip, 10.0, 0.0, true).unwrap();
        assert!(MeshInvariants::compute(&inner).watertight);
        assert!((inner.signed_volume() - exact).abs() / exact < 1e-3);
    }
}

/// Trace an image and extrude its inked areas into a solid lying in XY from `z0` to
/// `z0 + depth`, the inked area's longer side `size`.
///
/// # Errors
/// A blank image, or outlines the extruder cannot triangulate.
pub fn silhouette(img: &image::Gray, o: &trace::Opts, size: f64, depth: f64, z0: f64, op_id: u32) -> Result<PolyMesh, String> {
    let f = trace::prepare(img, o)?;
    let loops = trace::outline_loops(&f, o);
    if loops.is_empty() {
        return Err("tracing found no shapes (try a larger detail= or smaller speckle=)".into());
    }
    // Pixel y runs down: flip so the picture reads upright from +Z.
    let flipped: Vec<Vec<Pt>> = loops.into_iter().map(|l| l.into_iter().map(|(x, y)| (x, -y)).collect()).collect();
    loops_solid(&flipped, size, depth, z0, op_id)
}

/// Traced paths in model units (see [`trace`]), with a closed flag each.
#[derive(Debug, Clone)]
pub struct TracedPaths {
    pub paths: Vec<(Vec<Pt>, bool)>,
    /// Median stroke width in model units (centerlines only, else 0).
    pub stroke: f64,
    /// Model units per working-image pixel.
    pub unit_per_px: f64,
}

/// Trace an image to centerlines (`center = true`) or outlines, scaled so the inked area's
/// longer side is `size`.
///
/// # Errors
/// A blank image or nothing left after speck removal.
pub fn trace_paths(img: &image::Gray, o: &trace::Opts, size: f64, center: bool) -> Result<TracedPaths, String> {
    if !(size.is_finite() && size > 0.0) {
        return Err("size must be positive".into());
    }
    let f = trace::prepare(img, o)?;
    let (px, stroke_px): (Vec<(Vec<Pt>, bool)>, f64) = if center {
        trace::centerline_paths(&f, o)
    } else {
        (trace::outline_loops(&f, o).into_iter().map(|l| (l, true)).collect(), 0.0)
    };
    if px.is_empty() {
        return Err("tracing found no lines (try a larger detail= or smaller speckle=)".into());
    }
    let (model, k) = trace::to_model(px.iter().map(|(p, _)| p), size);
    Ok(TracedPaths {
        paths: model.into_iter().zip(px.iter().map(|(_, c)| *c)).collect(),
        stroke: stroke_px * k,
        unit_per_px: k,
    })
}
