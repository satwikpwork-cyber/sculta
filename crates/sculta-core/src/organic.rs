//! Organic modelling: smooth blends of solids through signed distance fields.
//!
//! Each input mesh becomes a narrow-band signed distance field on a shared voxel grid (exact
//! point-triangle distance near the surface, winding-number sign everywhere). Fields combine with
//! polynomial smooth minimum / maximum, so joins grow a fillet of radius about `k` instead of a
//! hard crease. The result is contoured with Surface Nets at interpolated zero crossings, after the
//! same manifold repair the voxel remesher uses, so the output is always watertight and manifold.

use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::remesh::{emit_quads, repair_manifold};
use crate::spatial::closest_pt_on_tri;

/// How the other solids join the base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendMode {
    /// Smooth union: everything merges with a fillet of about `k`.
    Union,
    /// Smooth difference: carve the others out of the base with rounded edges.
    Cut,
    /// Smooth intersection: keep only what lies in the base and every other solid.
    Intersect,
}

/// Results above this many triangles are decimated down to it.
pub const MAX_OUT_TRIS: usize = 150_000;

/// Default cap on grid cells: about 64 MB of working memory in the worst case.
pub const DEFAULT_MAX_CELLS: usize = 8_000_000;

/// What a blend did, for the caller's note.
#[derive(Debug, Clone, Copy)]
pub struct BlendInfo {
    /// Voxel size used.
    pub res: f64,
    /// Grid size.
    pub cells: [usize; 3],
    /// True when the requested `res` was coarsened to fit `max_cells`.
    pub coarsened: bool,
}

pub(crate) struct Grid {
    pub(crate) origin: Vec3,
    pub(crate) h: f64,
    pub(crate) n: [usize; 3],
}

impl Grid {
    #[inline]
    pub(crate) fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n[1] + y) * self.n[0] + x
    }
    #[inline]
    pub(crate) fn pos(&self, x: usize, y: usize, z: usize) -> Vec3 {
        self.origin + Vec3::new(x as f64, y as f64, z as f64) * self.h
    }
    pub(crate) fn len(&self) -> usize {
        self.n[0] * self.n[1] * self.n[2]
    }
}

fn triangles(mesh: &PolyMesh) -> Vec<[Vec3; 3]> {
    let mut tris = Vec::with_capacity(mesh.faces.len() * 2);
    for fi in 0..mesh.faces.len() {
        for [a, b, c] in mesh.triangulate_face(fi) {
            tris.push([mesh.verts[a], mesh.verts[b], mesh.verts[c]]);
        }
    }
    tris
}

/// Narrow-band signed distance of `mesh` on `g`: exact within `band`, clamped to `±band` beyond.
/// Negative inside (by winding number along +X rays).
fn signed_distance(mesh: &PolyMesh, g: &Grid, band: f64) -> Vec<f32> {
    let tris = triangles(mesh);
    let [nx, ny, nz] = g.n;
    let h = g.h;
    let inv_h = 1.0 / h;
    let band_f = band as f32;

    // Unsigned distance, exact near the surface: splat every triangle into the cells within a
    // thin shell (`seed`) of its bounding box, remembering each cell's closest surface point.
    let seed = (1.25 * h).min(band);
    let mut dist = vec![band_f; g.len()];
    let mut cp: Vec<[f32; 3]> = vec![[f32::NAN; 3]; g.len()];
    let cell = |v: f64, o: f64, n: usize, up: bool| -> usize {
        let t = (v - o) * inv_h;
        let i = if up { t.ceil() } else { t.floor() };
        (i.max(0.0) as usize).min(n - 1)
    };
    let pad = Vec3::new(seed, seed, seed);
    for t in &tris {
        let lo = Vec3::new(
            t[0].x.min(t[1].x).min(t[2].x),
            t[0].y.min(t[1].y).min(t[2].y),
            t[0].z.min(t[1].z).min(t[2].z),
        ) - pad;
        let hi = Vec3::new(
            t[0].x.max(t[1].x).max(t[2].x),
            t[0].y.max(t[1].y).max(t[2].y),
            t[0].z.max(t[1].z).max(t[2].z),
        ) + pad;
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let nl = n.len();
        let unit_n = if nl > 1e-300 { n / nl } else { Vec3::ZERO };
        let (x0, x1) = (cell(lo.x, g.origin.x, nx, false), cell(hi.x, g.origin.x, nx, true));
        let (y0, y1) = (cell(lo.y, g.origin.y, ny, false), cell(hi.y, g.origin.y, ny, true));
        let (z0, z1) = (cell(lo.z, g.origin.z, nz, false), cell(hi.z, g.origin.z, nz, true));
        for z in z0..=z1 {
            for y in y0..=y1 {
                let row = g.idx(0, y, z);
                for x in x0..=x1 {
                    let p = g.pos(x, y, z);
                    // Cheap reject: the plane distance bounds the triangle distance from below.
                    let pd = (p - t[0]).dot(unit_n).abs();
                    let cur = dist[row + x];
                    if pd > seed || pd as f32 >= cur {
                        continue;
                    }
                    let q = closest_pt_on_tri(p, t[0], t[1], t[2]);
                    let d = (p - q).len() as f32;
                    if d < cur {
                        dist[row + x] = d;
                        cp[row + x] = [q.x as f32, q.y as f32, q.z as f32];
                    }
                }
            }
        }
    }

    // Further out, propagate closest surface points outward layer by layer (a closest-point
    // transform): each cell tries its neighbours' closest points. Near-exact Euclidean distance
    // at a cost linear in the band volume.
    let mut frontier: Vec<usize> = (0..g.len()).filter(|&i| !cp[i][0].is_nan()).collect();
    let mut stamp = vec![0u32; g.len()];
    let mut round = 0u32;
    let strides = [1isize, -1, nx as isize, -(nx as isize), (nx * ny) as isize, -((nx * ny) as isize)];
    while !frontier.is_empty() {
        round += 1;
        let mut next = Vec::new();
        for &c in &frontier {
            let q = cp[c];
            let x = c % nx;
            let y = (c / nx) % ny;
            let z = c / (nx * ny);
            let ok = [x + 1 < nx, x > 0, y + 1 < ny, y > 0, z + 1 < nz, z > 0];
            for k in 0..6 {
                if !ok[k] {
                    continue;
                }
                let nb = (c as isize + strides[k]) as usize;
                let p = g.pos(nb % nx, (nb / nx) % ny, nb / (nx * ny));
                let d = ((p.x - f64::from(q[0])).powi(2)
                    + (p.y - f64::from(q[1])).powi(2)
                    + (p.z - f64::from(q[2])).powi(2))
                .sqrt() as f32;
                if d < dist[nb] && d < band_f {
                    dist[nb] = d;
                    cp[nb] = q;
                    if stamp[nb] != round {
                        stamp[nb] = round;
                        next.push(nb);
                    }
                }
            }
        }
        frontier = next;
    }
    drop(cp);

    // Sign: winding number along +X rays through every (y, z) grid line. A tiny fixed jitter
    // keeps the rays off mesh edges and vertices.
    let jy = 1.137e-7 * h;
    let jz = 2.713e-7 * h;
    let mut hits: Vec<Vec<(f64, i32)>> = vec![Vec::new(); ny * nz];
    for t in &tris {
        let (a, b, c) = (t[0], t[1], t[2]);
        let det = (b.y - a.y) * (c.z - a.z) - (b.z - a.z) * (c.y - a.y);
        if det.abs() < 1e-300 {
            continue;
        }
        let dir = if det > 0.0 { 1 } else { -1 };
        let ylo = a.y.min(b.y).min(c.y);
        let yhi = a.y.max(b.y).max(c.y);
        let zlo = a.z.min(b.z).min(c.z);
        let zhi = a.z.max(b.z).max(c.z);
        let iy0 = cell(ylo, g.origin.y + jy, ny, true);
        let iy1 = cell(yhi, g.origin.y + jy, ny, false);
        let iz0 = cell(zlo, g.origin.z + jz, nz, true);
        let iz1 = cell(zhi, g.origin.z + jz, nz, false);
        if iy0 > iy1 || iz0 > iz1 {
            continue;
        }
        let inv_det = 1.0 / det;
        for iz in iz0..=iz1 {
            let pz = g.origin.z + jz + iz as f64 * h;
            for iy in iy0..=iy1 {
                let py = g.origin.y + jy + iy as f64 * h;
                // Barycentric coordinates of (py, pz) in the triangle's YZ projection.
                let u = ((py - a.y) * (c.z - a.z) - (pz - a.z) * (c.y - a.y)) * inv_det;
                let v = ((b.y - a.y) * (pz - a.z) - (b.z - a.z) * (py - a.y)) * inv_det;
                if u < 0.0 || v < 0.0 || u + v > 1.0 {
                    continue;
                }
                let x = a.x + u * (b.x - a.x) + v * (c.x - a.x);
                hits[iz * ny + iy].push((x, dir));
            }
        }
    }
    for iz in 0..nz {
        for iy in 0..ny {
            let line = &mut hits[iz * ny + iy];
            if line.is_empty() {
                continue;
            }
            line.sort_unstable_by(|p, q| p.0.total_cmp(&q.0));
            let row = g.idx(0, iy, iz);
            let mut wind = 0i32;
            let mut k = 0usize;
            for ix in 0..nx {
                let px = g.origin.x + ix as f64 * h;
                while k < line.len() && line[k].0 < px {
                    wind += line[k].1;
                    k += 1;
                }
                if wind != 0 {
                    dist[row + ix] = -dist[row + ix];
                }
            }
        }
    }
    dist
}

/// Polynomial smooth minimum (blend radius `k`).
#[inline]
pub(crate) fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

#[inline]
fn smax(a: f32, b: f32, k: f32) -> f32 {
    -smin(-a, -b, k)
}

pub(crate) fn plan_grid(lo: Vec3, hi: Vec3, pad: f64, res: f64, max_cells: usize) -> (Grid, bool) {
    let lo = lo - Vec3::new(pad, pad, pad);
    let hi = hi + Vec3::new(pad, pad, pad);
    let size = hi - lo;
    let diag = size.len().max(1e-9);
    let mut h = if res.is_finite() && res > 0.0 { res } else { diag / 160.0 };
    let mut coarsened = false;
    loop {
        let n = [
            (size.x / h).ceil() as usize + 3,
            (size.y / h).ceil() as usize + 3,
            (size.z / h).ceil() as usize + 3,
        ];
        if n[0] * n[1] * n[2] <= max_cells.max(64) {
            // Centre the grid on the box so the padding is even on both sides.
            let span = Vec3::new(
                (n[0] - 1) as f64 * h,
                (n[1] - 1) as f64 * h,
                (n[2] - 1) as f64 * h,
            );
            let origin = (lo + hi) * 0.5 - span * 0.5;
            return (Grid { origin, h, n }, coarsened);
        }
        h *= 1.15;
        coarsened = true;
    }
}

/// Contour the zero level of `field` (negative inside) into a watertight Surface Nets mesh.
pub(crate) fn contour(field: &mut [f32], g: &Grid, op_id: u32, tag: &str) -> Result<PolyMesh, String> {
    let [nx, ny, nz] = g.n;
    // Keep the outer layer strictly outside so the surface closes.
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                if x == 0 || y == 0 || z == 0 || x == nx - 1 || y == ny - 1 || z == nz - 1 {
                    let i = g.idx(x, y, z);
                    field[i] = field[i].abs().max(1e-6);
                }
            }
        }
    }
    let mut inside: Vec<bool> = field.iter().map(|&v| v < 0.0).collect();
    let before = inside.clone();
    repair_manifold(&mut inside, nx, ny, nz);
    // Voxels the repair switched on sit just inside the surface.
    let eps = (g.h * 1e-3) as f32;
    for (i, (&b, &a)) in before.iter().zip(&inside).enumerate() {
        if a && !b {
            field[i] = -eps;
        }
    }

    const CUBE_EDGES: [(usize, usize); 12] = [
        (0, 1), (2, 3), (4, 5), (6, 7),
        (0, 2), (1, 3), (4, 6), (5, 7),
        (0, 4), (1, 5), (2, 6), (3, 7),
    ];
    let mut out = PolyMesh::new();
    let mut cell_vert = vec![u32::MAX; g.len()];
    for z in 0..(nz - 1) {
        for y in 0..(ny - 1) {
            for x in 0..(nx - 1) {
                let ids = [
                    g.idx(x, y, z),
                    g.idx(x + 1, y, z),
                    g.idx(x, y + 1, z),
                    g.idx(x + 1, y + 1, z),
                    g.idx(x, y, z + 1),
                    g.idx(x + 1, y, z + 1),
                    g.idx(x, y + 1, z + 1),
                    g.idx(x + 1, y + 1, z + 1),
                ];
                let mut mask = 0u8;
                for (k, &i) in ids.iter().enumerate() {
                    if inside[i] {
                        mask |= 1 << k;
                    }
                }
                if mask == 0 || mask == 255 {
                    continue;
                }
                let p0 = g.pos(x, y, z);
                let corner = |k: usize| {
                    p0 + Vec3::new((k & 1) as f64, ((k >> 1) & 1) as f64, ((k >> 2) & 1) as f64)
                        * g.h
                };
                let mut sum = Vec3::ZERO;
                let mut cnt = 0usize;
                for &(a, b) in &CUBE_EDGES {
                    if ((mask >> a) & 1) != ((mask >> b) & 1) {
                        let va = f64::from(field[ids[a]]);
                        let vb = f64::from(field[ids[b]]);
                        let t = if (va - vb).abs() > 1e-30 { (va / (va - vb)).clamp(0.0, 1.0) } else { 0.5 };
                        sum += corner(a) + (corner(b) - corner(a)) * t;
                        cnt += 1;
                    }
                }
                let vi = out.add_vert(sum / cnt as f64);
                cell_vert[ids[0]] = vi as u32;
            }
        }
    }
    emit_quads(&mut out, &inside, &cell_vert, nx, ny, nz, op_id, tag);
    if out.faces.is_empty() {
        return Err("the blend is empty (nothing left inside)".into());
    }
    taubin(&mut out, 4);
    out.ensure_outward_winding();
    // Fine grids make very dense meshes; thin them with a watertight QEM pass so results stay
    // well inside the per-part face budget.
    if out.faces.len() * 2 > MAX_OUT_TRIS {
        out = crate::ops::decimate_mesh(&out, 1.0, Some(MAX_OUT_TRIS), op_id)?;
    }
    Ok(out)
}

/// Volume-preserving Taubin smoothing: removes the voxel terracing Surface Nets leaves on
/// slanted flat faces without shrinking the shape.
fn taubin(m: &mut PolyMesh, passes: usize) {
    let nv = m.verts.len();
    let mut nbrs: Vec<Vec<usize>> = vec![Vec::with_capacity(6); nv];
    for f in &m.faces {
        let k = f.verts.len();
        for i in 0..k {
            let a = f.verts[i];
            let b = f.verts[(i + 1) % k];
            if !nbrs[a].contains(&b) {
                nbrs[a].push(b);
            }
            if !nbrs[b].contains(&a) {
                nbrs[b].push(a);
            }
        }
    }
    let mut prev = m.verts.clone();
    for _ in 0..passes {
        for factor in [0.5f64, -0.53] {
            prev.copy_from_slice(&m.verts);
            for (vi, nb) in nbrs.iter().enumerate() {
                if nb.is_empty() {
                    continue;
                }
                let mut avg = Vec3::ZERO;
                for &n in nb {
                    avg += prev[n];
                }
                avg = avg / nb.len() as f64;
                m.verts[vi] = prev[vi] + (avg - prev[vi]) * factor;
            }
        }
    }
}

fn bounds(meshes: &[&PolyMesh]) -> (Vec3, Vec3) {
    let mut lo = Vec3::new(f64::MAX, f64::MAX, f64::MAX);
    let mut hi = Vec3::new(f64::MIN, f64::MIN, f64::MIN);
    for m in meshes {
        let b = m.aabb();
        lo = Vec3::new(lo.x.min(b.min.x), lo.y.min(b.min.y), lo.z.min(b.min.z));
        hi = Vec3::new(hi.x.max(b.max.x), hi.y.max(b.max.y), hi.z.max(b.max.z));
    }
    (lo, hi)
}

fn finish(mut out: PolyMesh, base: &PolyMesh) -> PolyMesh {
    // Keep the base's look: its material (the one on its first face) and its smoothing.
    if let Some(f) = base.faces.first() {
        if let Some(m) = base.materials.get(f.mat_id as usize) {
            out.materials = vec![m.clone()];
            for face in &mut out.faces {
                face.mat_id = 0;
            }
        }
    }
    out.smooth_angle_deg = Some(base.smooth_angle_deg.unwrap_or(crate::mesh::DEFAULT_SMOOTH_ANGLE_DEG).max(60.0));
    out.weighted_normals = base.weighted_normals;
    out
}

/// Smoothly join `others` to `base`.
///
/// `k` is the blend radius in model units (0 gives a plain boolean, voxelized). `res` is the
/// voxel size (`0` = automatic, about 1/160 of the diagonal). The grid is coarsened if it would
/// exceed `max_cells`.
///
/// # Errors
/// Empty inputs, a non-finite `k`, or an empty result.
pub fn blend(
    base: &PolyMesh,
    others: &[PolyMesh],
    mode: BlendMode,
    k: f64,
    res: f64,
    max_cells: usize,
    op_id: u32,
) -> Result<(PolyMesh, BlendInfo), String> {
    if base.faces.is_empty() || others.iter().any(|m| m.faces.is_empty()) {
        return Err("empty mesh".into());
    }
    if !(k.is_finite() && k >= 0.0) {
        return Err(format!("k must be a blend radius >= 0 (got {k})"));
    }
    let all: Vec<&PolyMesh> = std::iter::once(base).chain(others.iter()).collect();
    let (lo, hi) = match mode {
        BlendMode::Union => bounds(&all),
        BlendMode::Cut | BlendMode::Intersect => bounds(&[base]),
    };
    let (g, coarsened) = plan_grid(lo, hi, k + 3.0 * res.max(0.0), res, max_cells);
    // Re-pad with the final voxel size so the contour never touches the border.
    let (g, coarsened) = if g.h > res {
        let (g2, c2) = plan_grid(lo, hi, k + 3.0 * g.h, g.h, max_cells);
        (g2, coarsened || c2)
    } else {
        (g, coarsened)
    };
    let band = k + 2.5 * g.h;
    let kf = k as f32;
    let mut field = signed_distance(base, &g, band);
    match mode {
        BlendMode::Union => {
            for m in others {
                let f = signed_distance(m, &g, band);
                for (a, b) in field.iter_mut().zip(&f) {
                    *a = smin(*a, *b, kf);
                }
            }
        }
        BlendMode::Cut | BlendMode::Intersect => {
            // The tools combine with each other first (smooth union), then with the base.
            let mut tool = signed_distance(&others[0], &g, band);
            for m in &others[1..] {
                let f = signed_distance(m, &g, band);
                for (a, b) in tool.iter_mut().zip(&f) {
                    *a = if mode == BlendMode::Cut { smin(*a, *b, kf) } else { smax(*a, *b, kf) };
                }
            }
            for (a, b) in field.iter_mut().zip(&tool) {
                *a = if mode == BlendMode::Cut { smax(*a, -*b, kf) } else { smax(*a, *b, kf) };
            }
        }
    }
    let out = contour(&mut field, &g, op_id, "blend")?;
    Ok((
        finish(out, base),
        BlendInfo { res: g.h, cells: g.n, coarsened },
    ))
}

/// Grow (`d > 0`) or shrink (`d < 0`) a solid by `d`, with rounded edges where it grows.
///
/// # Errors
/// Empty input, non-finite `d`, or a shrink that removes everything.
pub fn offset(
    mesh: &PolyMesh,
    d: f64,
    res: f64,
    max_cells: usize,
    op_id: u32,
) -> Result<(PolyMesh, BlendInfo), String> {
    if mesh.faces.is_empty() {
        return Err("empty mesh".into());
    }
    if !d.is_finite() {
        return Err(format!("offset distance must be finite (got {d})"));
    }
    let (lo, hi) = bounds(&[mesh]);
    let grow = d.max(0.0);
    let (g, coarsened) = plan_grid(lo, hi, grow + 3.0 * res.max(0.0), res, max_cells);
    let (g, coarsened) = if g.h > res {
        let (g2, c2) = plan_grid(lo, hi, grow + 3.0 * g.h, g.h, max_cells);
        (g2, coarsened || c2)
    } else {
        (g, coarsened)
    };
    let band = d.abs() + 2.5 * g.h;
    let mut field = signed_distance(mesh, &g, band);
    let df = d as f32;
    for v in &mut field {
        *v -= df;
    }
    let out = contour(&mut field, &g, op_id, "offset")
        .map_err(|_| format!("offset({d}) removes the whole solid"))?;
    Ok((finish(out, mesh), BlendInfo { res: g.h, cells: g.n, coarsened }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invariants::MeshInvariants;
    use crate::primitives;

    fn sphere(r: f64, c: Vec3) -> PolyMesh {
        let mut m = primitives::make_sphere(r, 48, 24, 0);
        m.translate(c);
        m
    }

    #[test]
    fn blend_two_spheres_is_watertight_with_a_neck() {
        let a = sphere(1.0, Vec3::new(-0.9, 0.0, 0.0));
        let b = sphere(1.0, Vec3::new(0.9, 0.0, 0.0));
        let (hard, _) = blend(&a, &[b.clone()], BlendMode::Union, 0.0, 0.03, DEFAULT_MAX_CELLS, 1).unwrap();
        let (soft, _) = blend(&a, &[b], BlendMode::Union, 0.6, 0.03, DEFAULT_MAX_CELLS, 1).unwrap();
        for m in [&hard, &soft] {
            let inv = MeshInvariants::compute(m);
            assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
        }
        // The fillet fills the waist: more volume than the hard union.
        assert!(soft.signed_volume() > hard.signed_volume() * 1.02);
        let hv = hard.signed_volume();
        // Hard union of two r=1 spheres 1.8 apart: 2 * (4/3 pi) - lens.
        let lens = std::f64::consts::PI * (4.0 + 1.8) * (2.0 - 1.8f64).powi(2) / 12.0;
        let exact = 2.0 * 4.0 / 3.0 * std::f64::consts::PI - lens;
        assert!((hv - exact).abs() / exact < 0.03, "hard volume {hv} vs {exact}");
    }

    #[test]
    fn smooth_cut_and_offset() {
        let a = sphere(1.0, Vec3::ZERO);
        let b = sphere(0.6, Vec3::new(1.0, 0.0, 0.0));
        let (cut, _) = blend(&a, &[b], BlendMode::Cut, 0.2, 0.03, DEFAULT_MAX_CELLS, 1).unwrap();
        assert!(MeshInvariants::compute(&cut).watertight);
        assert!(cut.signed_volume() < a.signed_volume() * 0.95);
        let (grown, _) = offset(&a, 0.25, 0.03, DEFAULT_MAX_CELLS, 1).unwrap();
        let r = (grown.signed_volume() * 3.0 / (4.0 * std::f64::consts::PI)).cbrt();
        assert!((r - 1.25).abs() < 0.02, "grown radius {r}");
        assert!(offset(&a, -2.0, 0.05, DEFAULT_MAX_CELLS, 1).is_err());
    }
}
