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

/// Narrow-band signed distance of a triangle soup on `g`: exact within `band`, clamped to `±band`
/// beyond, negative inside (by winding number along +X rays). Also returns each voxel's closest
/// triangle (`u32::MAX` beyond the band).
fn signed_distance_tris(tris: &[[Vec3; 3]], g: &Grid, band: f64) -> (Vec<f32>, Vec<u32>) {
    let [nx, ny, nz] = g.n;
    let h = g.h;
    let inv_h = 1.0 / h;
    let band_f = band as f32;

    // Unsigned distance, exact near the surface: splat every triangle into the cells within a
    // thin shell (`seed`) of its bounding box, remembering each cell's closest surface point.
    let seed = (1.25 * h).min(band);
    let mut dist = vec![band_f; g.len()];
    let mut cp: Vec<[f32; 3]> = vec![[f32::NAN; 3]; g.len()];
    let mut tri_of: Vec<u32> = vec![u32::MAX; g.len()];
    let cell = |v: f64, o: f64, n: usize, up: bool| -> usize {
        let t = (v - o) * inv_h;
        let i = if up { t.ceil() } else { t.floor() };
        (i.max(0.0) as usize).min(n - 1)
    };
    let pad = Vec3::new(seed, seed, seed);
    for (ti, t) in tris.iter().enumerate() {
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
                        tri_of[row + x] = ti as u32;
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
            let tc = tri_of[c];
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
                    tri_of[nb] = tc;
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
    for t in tris {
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
    (dist, tri_of)
}

/// Where each voxel's distance came from, so the contour can place vertices with exact surface
/// normals (dual contouring) and keep sharp edges and corners of the inputs.
pub(crate) struct Hermite {
    /// Triangles of each source mesh.
    pub(crate) tris: Vec<Vec<[Vec3; 3]>>,
    /// Corner normals of each triangle: smooth across soft edges of the input (so curved
    /// faces stay curved), sharp across creases (so edges stay sharp).
    pub(crate) corner_n: Vec<Vec<[Vec3; 3]>>,
    /// Per voxel: [`SRC_NONE`], [`SRC_BLENDED`] (inside a fillet: use the field gradient), or
    /// `mesh << 33 | flip << 32 | triangle` (`flip`: the solid lies on the triangle's front).
    pub(crate) src: Vec<u64>,
}

/// Corner normals of a triangle soup, averaging across shared vertices only where the faces
/// meet at less than 35 degrees (the default smoothing angle).
pub(crate) fn corner_normals(tris: &[[Vec3; 3]]) -> Vec<[Vec3; 3]> {
    let fn_: Vec<Vec3> = tris.iter().map(|t| (t[1] - t[0]).cross(t[2] - t[0])).collect();
    // Weld corners by exact position.
    let key = |p: Vec3| (p.x.to_bits(), p.y.to_bits(), p.z.to_bits());
    let mut at: std::collections::HashMap<(u64, u64, u64), Vec<u32>> = std::collections::HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        for &p in t {
            at.entry(key(p)).or_default().push(i as u32);
        }
    }
    let cos_lim = 35f64.to_radians().cos();
    tris.iter()
        .enumerate()
        .map(|(i, t)| {
            let ni = fn_[i];
            let nil = ni.len();
            let unit = if nil > 1e-300 { ni / nil } else { Vec3::ZERO };
            std::array::from_fn(|c| {
                let mut sum = Vec3::ZERO;
                for &j in &at[&key(t[c])] {
                    let nj = fn_[j as usize];
                    let l = nj.len();
                    if l > 1e-300 && (nj / l).dot(unit) >= cos_lim {
                        sum = sum + nj;
                    }
                }
                if sum.len() > 1e-300 { sum.normalized() } else { unit }
            })
        })
        .collect()
}

pub(crate) const SRC_NONE: u64 = u64::MAX;
pub(crate) const SRC_BLENDED: u64 = u64::MAX - 1;

#[inline]
fn pack_src(mesh: usize, tri: u32, flip: bool) -> u64 {
    if tri == u32::MAX {
        SRC_NONE
    } else {
        (mesh as u64) << 33 | u64::from(flip) << 32 | u64::from(tri)
    }
}

#[inline]
fn flip_src(s: u64) -> u64 {
    if s >= SRC_BLENDED {
        s
    } else {
        s ^ (1 << 32)
    }
}

/// Combine `b` into `a` with a smooth min (`max = false`) or max, tracking which input wins.
fn combine(a: &mut [f32], sa: &mut [u64], b: &[f32], sb: &[u64], k: f32, max: bool) {
    for i in 0..a.len() {
        let (x, y) = (a[i], b[i]);
        let (out, take_b) = if max { (smax(x, y, k), y > x) } else { (smin(x, y, k), y < x) };
        if k > 0.0 && (x - y).abs() < k {
            sa[i] = SRC_BLENDED;
        } else if take_b {
            sa[i] = sb[i];
        }
        a[i] = out;
    }
}

/// The outward normal of the result surface at `p`, from the triangles closest to the two
/// voxels of its grid edge, or `None` inside a fillet.
fn hermite_normal(hm: &Hermite, p: Vec3, voxels: [usize; 2], cell: &[usize; 8], h: f64) -> Option<Vec3> {
    if voxels.iter().any(|&v| hm.src[v] == SRC_BLENDED) {
        return None;
    }
    let mut best: Option<(f64, Vec3)> = None;
    let mut seen: [u64; 8] = [SRC_NONE; 8];
    for (k, &v) in cell.iter().enumerate() {
        let s = hm.src[v];
        if s >= SRC_BLENDED || seen[..k].contains(&s) {
            continue;
        }
        seen[k] = s;
        let mesh = (s >> 33) as usize;
        let flip = (s >> 32) & 1 == 1;
        let t = hm.tris.get(mesh)?.get((s & 0xFFFF_FFFF) as usize)?;
        let q = closest_pt_on_tri(p, t[0], t[1], t[2]);
        let fnorm = (t[1] - t[0]).cross(t[2] - t[0]);
        if fnorm.len() < 1e-300 {
            continue;
        }
        let fnorm = fnorm.normalized();
        let d = (p - q).len();
        let n = if d > h * 1e-3 {
            let dir = (p - q) / d;
            if dir.dot(fnorm) >= 0.0 { dir } else { dir * -1.0 }
        } else {
            // On the surface: the input's own (smooth or creased) normal at q.
            let cn = hm.corner_n.get(mesh).and_then(|c| c.get((s & 0xFFFF_FFFF) as usize));
            match cn {
                Some(cn) => {
                    let (e0, e1, e2) = (t[1] - t[0], t[2] - t[0], q - t[0]);
                    let (d00, d01, d11, d20, d21) = (e0.dot(e0), e0.dot(e1), e1.dot(e1), e2.dot(e0), e2.dot(e1));
                    let den = d00 * d11 - d01 * d01;
                    if den.abs() < 1e-300 {
                        fnorm
                    } else {
                        let v = (d11 * d20 - d01 * d21) / den;
                        let w = (d00 * d21 - d01 * d20) / den;
                        let n = cn[0] * (1.0 - v - w) + cn[1] * v + cn[2] * w;
                        if n.len() > 1e-12 { n.normalized() } else { fnorm }
                    }
                }
                None => fnorm,
            }
        };
        let n = if flip { n * -1.0 } else { n };
        if best.as_ref().is_none_or(|b| d < b.0) {
            best = Some((d, n));
        }
    }
    best.map(|b| b.1)
}

/// Smallest-error point for planes through `ps` with normals `ns`, pulled toward their mean
/// along directions the planes leave free. Returns the point and how many independent normal
/// directions there are (2 or 3 = an edge or a corner).
fn qef(ps: &[Vec3], ns: &[Vec3]) -> (Vec3, usize) {
    let n = ps.len() as f64;
    let c = ps.iter().fold(Vec3::ZERO, |s, &p| s + p) / n;
    let mut m = [[0.0f64; 3]; 3];
    let mut r = [0.0f64; 3];
    for (p, nn) in ps.iter().zip(ns) {
        let a = [nn.x, nn.y, nn.z];
        let d = nn.dot(*p - c);
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += a[i] * a[j];
            }
            r[i] += a[i] * d;
        }
    }
    // Jacobi eigen-decomposition of the symmetric 3x3 matrix.
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..24 {
        let (mut p, mut q, mut off) = (0usize, 1usize, 0.0f64);
        for i in 0..3 {
            for j in i + 1..3 {
                if m[i][j].abs() > off {
                    off = m[i][j].abs();
                    p = i;
                    q = j;
                }
            }
        }
        if off < 1e-12 {
            break;
        }
        let theta = (m[q][q] - m[p][p]) / (2.0 * m[p][q]);
        let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
        let t = if theta == 0.0 { 1.0 } else { t };
        let (cs, sn) = (1.0 / (t * t + 1.0).sqrt(), t / (t * t + 1.0).sqrt());
        for k in 0..3 {
            let (mkp, mkq) = (m[k][p], m[k][q]);
            m[k][p] = cs * mkp - sn * mkq;
            m[k][q] = sn * mkp + cs * mkq;
        }
        for k in 0..3 {
            let (mpk, mqk) = (m[p][k], m[q][k]);
            m[p][k] = cs * mpk - sn * mqk;
            m[q][k] = sn * mpk + cs * mqk;
        }
        for row in &mut v {
            let (vp, vq) = (row[p], row[q]);
            row[p] = cs * vp - sn * vq;
            row[q] = sn * vp + cs * vq;
        }
    }
    let ev = [m[0][0], m[1][1], m[2][2]];
    let top = ev.iter().cloned().fold(0.0f64, f64::max);
    let mut y = [0.0f64; 3];
    let mut rank = 0;
    for k in 0..3 {
        // Directions within about 30 degrees of each other count as one (a soft curve, not
        // a crease), so only real edges and corners pull vertices.
        if ev[k] > top.max(1e-12) * 0.25 {
            rank += 1;
            // Component of r along eigenvector k, divided by its eigenvalue.
            let proj = (0..3).map(|i| v[i][k] * r[i]).sum::<f64>() / ev[k];
            for i in 0..3 {
                y[i] += v[i][k] * proj;
            }
        }
    }
    (c + Vec3::new(y[0], y[1], y[2]), rank)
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
            // A small odd shift keeps grid planes off the round-number faces most models have
            // (a box side exactly on a voxel layer reads as noise on that face).
            let shift = Vec3::new(0.2137, 0.1713, 0.1291) * h;
            let origin = (lo + hi) * 0.5 - span * 0.5 + shift;
            return (Grid { origin, h, n }, coarsened);
        }
        h *= 1.15;
        coarsened = true;
    }
}

/// Contour the zero level of `field` (negative inside) into a watertight Surface Nets mesh.
pub(crate) fn contour(field: &mut [f32], g: &Grid, op_id: u32, tag: &str) -> Result<PolyMesh, String> {
    contour_hermite(field, g, op_id, tag, None)
}

/// [`contour`], placing vertices by dual contouring where `herm` gives exact surface normals,
/// so flat faces stay flat and sharp edges and corners stay sharp.
pub(crate) fn contour_hermite(field: &mut [f32], g: &Grid, op_id: u32, tag: &str, herm: Option<&Hermite>) -> Result<PolyMesh, String> {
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
    let mut sharp: Vec<bool> = Vec::new();
    let mut mass_pts: Vec<Vec3> = Vec::new();
    let mut ps: Vec<Vec3> = Vec::with_capacity(12);
    let mut ns: Vec<Vec3> = Vec::with_capacity(12);
    // Field gradient at a voxel by central differences (for fillets).
    let grad = |x: usize, y: usize, z: usize| -> Option<Vec3> {
        if x == 0 || y == 0 || z == 0 || x + 1 >= nx || y + 1 >= ny || z + 1 >= nz {
            return None;
        }
        let f = |x: usize, y: usize, z: usize| f64::from(field[g.idx(x, y, z)]);
        let d = Vec3::new(f(x + 1, y, z) - f(x - 1, y, z), f(x, y + 1, z) - f(x, y - 1, z), f(x, y, z + 1) - f(x, y, z - 1));
        (d.len() > 1e-12).then(|| d.normalized())
    };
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
                ps.clear();
                ns.clear();
                let mut exact = true;
                for &(a, b) in &CUBE_EDGES {
                    if ((mask >> a) & 1) != ((mask >> b) & 1) {
                        let va = f64::from(field[ids[a]]);
                        let vb = f64::from(field[ids[b]]);
                        let t = if (va - vb).abs() > 1e-30 { (va / (va - vb)).clamp(0.0, 1.0) } else { 0.5 };
                        let p = corner(a) + (corner(b) - corner(a)) * t;
                        sum += p;
                        cnt += 1;
                        if let Some(hm) = herm {
                            match hermite_normal(hm, p, [ids[a], ids[b]], &ids, g.h) {
                                Some(n) => {
                                    ps.push(p);
                                    ns.push(n);
                                }
                                None => {
                                    exact = false;
                                    let near = if va.abs() <= vb.abs() { a } else { b };
                                    let (cx, cy, cz) = (x + (near & 1), y + ((near >> 1) & 1), z + ((near >> 2) & 1));
                                    if let Some(n) = grad(cx, cy, cz) {
                                        ps.push(p);
                                        ns.push(n);
                                    }
                                }
                            }
                        }
                    }
                }
                let mass = sum / cnt as f64;
                // Dual contouring only where every normal is exact; fillets and anything else
                // keep the plain Surface Nets average, which never folds.
                // Two sheets of surface in one cell (a thin fin or a knife edge) point opposite
                // ways; dual contouring would fold there.
                let opposed = ns.iter().enumerate().any(|(i, a)| ns[i + 1..].iter().any(|b| a.dot(*b) < -0.6));
                let (pos, is_sharp) = if herm.is_some() && exact && !opposed && ps.len() >= 2 {
                    let (q, rank) = qef(&ps, &ns);
                    // Keep the vertex inside its own cell, a little off the cell walls, so two
                    // cells sharing a feature that lies on their common wall never produce the
                    // same point. Solutions far outside fall back to the mean.
                    let (lo, hi) = (p0, p0 + Vec3::new(g.h, g.h, g.h));
                    let far = g.h * 0.5;
                    let way_out = q.x < lo.x - far || q.y < lo.y - far || q.z < lo.z - far || q.x > hi.x + far || q.y > hi.y + far || q.z > hi.z + far;
                    if way_out {
                        (mass, false)
                    } else {
                        let m = g.h * 0.05;
                        let c = Vec3::new(q.x.clamp(lo.x + m, hi.x - m), q.y.clamp(lo.y + m, hi.y - m), q.z.clamp(lo.z + m, hi.z - m));
                        (c, exact && rank >= 2)
                    }
                } else {
                    (mass, false)
                };
                let vi = out.add_vert(pos);
                sharp.push(is_sharp);
                mass_pts.push(mass);
                cell_vert[ids[0]] = vi as u32;
            }
        }
    }
    emit_quads(&mut out, &inside, &cell_vert, nx, ny, nz, op_id, tag);
    if out.faces.is_empty() {
        return Err("the blend is empty (nothing left inside)".into());
    }
    let moved = out.verts.iter().zip(&mass_pts).any(|(p, m)| *p != *m);
    if !moved {
        taubin(&mut out, 4, &[]);
        return finish_contour(out, op_id);
    }
    // The plain Surface Nets mesh (vertices at the crossing means) as a fold-free reference.
    let mut reference = out.clone();
    reference.verts.clone_from(&mass_pts);
    taubin(&mut reference, 4, &[]);
    taubin(&mut out, 4, &sharp);
    split_quads(&mut out, &sharp);
    // Where a dual-contoured face turned far from the reference face, put its corners back.
    for _ in 0..4 {
        let mut fixed_any = false;
        for f in &out.faces {
            let v = &f.verts;
            if v.len() != 3 {
                continue;
            }
            let n = |m: &[Vec3]| (m[v[1]] - m[v[0]]).cross(m[v[2]] - m[v[0]]);
            let (a, r) = (n(&out.verts), n(&reference.verts));
            let l = a.len() * r.len();
            if l > 1e-300 && a.dot(r) / l < 0.3 {
                for &k in v.iter() {
                    if out.verts[k] != reference.verts[k] {
                        out.verts[k] = reference.verts[k];
                        fixed_any = true;
                    }
                }
            }
        }
        if !fixed_any {
            break;
        }
    }
    reference.faces.clone_from(&out.faces);
    // Snapping vertices onto edges and corners leaves a few sliver triangles beside them; a
    // light QEM pass collapses those first (they cost nothing to remove).
    let tris: usize = out.faces.len();
    out.ensure_outward_winding();
    let out = crate::ops::decimate_mesh(&out, 1.0, Some((tris * 96 / 100).min(MAX_OUT_TRIS)), op_id)?;
    let candidate = finish_contour(out, op_id)?;
    // Last line of defence: if faces still cross, use the plain Surface Nets result.
    if crate::boolean::check_self_intersections(&candidate, 8_000_000) == crate::boolean::OverlapCheck::Overlap {
        return finish_contour(reference, op_id);
    }
    Ok(candidate)
}

fn finish_contour(mut out: PolyMesh, op_id: u32) -> Result<PolyMesh, String> {
    out.ensure_outward_winding();
    // Fine grids make very dense meshes; thin them with a watertight QEM pass so results stay
    // well inside the per-part face budget.
    let tri_count: usize = out.faces.iter().map(|f| f.verts.len().saturating_sub(2)).sum();
    if tri_count > MAX_OUT_TRIS {
        out = crate::ops::decimate_mesh(&out, 1.0, Some(MAX_OUT_TRIS), op_id)?;
    }
    Ok(out)
}

/// Split each quad along the diagonal that follows a sharp edge (both ends sharp), or else the
/// one whose two triangles bend least, so dual-contoured creases do not fold.
fn split_quads(m: &mut PolyMesh, sharp: &[bool]) {
    let faces = std::mem::take(&mut m.faces);
    for f in faces {
        if f.verts.len() != 4 {
            m.faces.push(f);
            continue;
        }
        let [a, b, c, d] = [f.verts[0], f.verts[1], f.verts[2], f.verts[3]];
        let p = |i: usize| m.verts[i];
        let nrm = |x: usize, y: usize, z: usize| (p(y) - p(x)).cross(p(z) - p(x));
        let bend = |n1: Vec3, n2: Vec3| {
            let l = n1.len() * n2.len();
            if l < 1e-300 { -1.0 } else { n1.dot(n2) / l }
        };
        let ac = bend(nrm(a, b, c), nrm(a, c, d));
        let bd = bend(nrm(a, b, d), nrm(b, c, d));
        let s = |i: usize| sharp.get(i).copied().unwrap_or(false);
        let use_ac = match (s(a) && s(c), s(b) && s(d)) {
            (true, false) => true,
            (false, true) => false,
            _ => ac >= bd,
        };
        let tris: [[usize; 3]; 2] = if use_ac { [[a, b, c], [a, c, d]] } else { [[a, b, d], [b, c, d]] };
        for t in tris {
            let mut nf = f.clone();
            nf.verts = smallvec::smallvec![t[0], t[1], t[2]];
            m.faces.push(nf);
        }
    }
}

/// Volume-preserving Taubin smoothing: removes the voxel terracing Surface Nets leaves on
/// slanted flat faces without shrinking the shape.
fn taubin(m: &mut PolyMesh, passes: usize, fixed: &[bool]) {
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
                if nb.is_empty() || fixed.get(vi).copied().unwrap_or(false) {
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

/// A typical thickness of a solid: `2 * volume / area` (a slab's thickness, a rod's radius).
fn thickness(m: &PolyMesh) -> f64 {
    let (mut vol, mut area) = (0.0, 0.0);
    for [a, b, c] in triangles(m) {
        vol += a.dot(b.cross(c)) / 6.0;
        area += (b - a).cross(c - a).len() / 2.0;
    }
    if area > 1e-300 { 2.0 * vol.abs() / area } else { 0.0 }
}

/// Automatic voxel size: fine enough for the thinnest input (three voxels across it) and for the
/// fillet (two across it), never coarser than 1/160 of the diagonal nor finer than 1/1200.
fn auto_res(meshes: &[&PolyMesh], lo: Vec3, hi: Vec3, k: f64) -> f64 {
    let diag = (hi - lo).len().max(1e-9);
    let mut r = diag / 160.0;
    for m in meshes {
        let t = thickness(m);
        if t > 0.0 {
            r = r.min(t / 3.0);
        }
    }
    if k > 0.0 {
        r = r.min(k / 2.0);
    }
    r.max(diag / 1200.0)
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
#[expect(clippy::too_many_arguments, reason = "public blend entry point")]
pub fn blend(
    base: &PolyMesh,
    others: &[PolyMesh],
    mode: BlendMode,
    k: f64,
    res: f64,
    max_cells: usize,
    sharp: bool,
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
    let res = if res > 0.0 { res } else { auto_res(&all, lo, hi, k) };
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
    let tris: Vec<Vec<[Vec3; 3]>> = all.iter().map(|m| triangles(m)).collect();
    let field_of = |i: usize| -> (Vec<f32>, Vec<u64>) {
        let (f, t) = signed_distance_tris(&tris[i], &g, band);
        let src = t.into_iter().map(|t| pack_src(i, t, false)).collect();
        (f, src)
    };
    let (mut field, mut src) = field_of(0);
    match mode {
        BlendMode::Union => {
            for i in 1..all.len() {
                let (f, sf) = field_of(i);
                combine(&mut field, &mut src, &f, &sf, kf, false);
            }
        }
        BlendMode::Cut | BlendMode::Intersect => {
            // The tools combine with each other first (smooth union), then with the base.
            let (mut tool, mut stool) = field_of(1);
            for i in 2..all.len() {
                let (f, sf) = field_of(i);
                combine(&mut tool, &mut stool, &f, &sf, kf, mode == BlendMode::Intersect);
            }
            if mode == BlendMode::Cut {
                for (v, s) in tool.iter_mut().zip(stool.iter_mut()) {
                    *v = -*v;
                    *s = flip_src(*s);
                }
            }
            combine(&mut field, &mut src, &tool, &stool, kf, true);
        }
    }
    let herm = sharp.then(|| Hermite { corner_n: tris.iter().map(|t| corner_normals(t)).collect(), tris, src });
    let out = contour_hermite(&mut field, &g, op_id, "blend", herm.as_ref())?;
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
    sharp: bool,
    op_id: u32,
) -> Result<(PolyMesh, BlendInfo), String> {
    if mesh.faces.is_empty() {
        return Err("empty mesh".into());
    }
    if !d.is_finite() {
        return Err(format!("offset distance must be finite (got {d})"));
    }
    let (lo, hi) = bounds(&[mesh]);
    let res = if res > 0.0 { res } else { auto_res(&[mesh], lo, hi, d.abs()) };
    let grow = d.max(0.0);
    let (g, coarsened) = plan_grid(lo, hi, grow + 3.0 * res.max(0.0), res, max_cells);
    let (g, coarsened) = if g.h > res {
        let (g2, c2) = plan_grid(lo, hi, grow + 3.0 * g.h, g.h, max_cells);
        (g2, coarsened || c2)
    } else {
        (g, coarsened)
    };
    let band = d.abs() + 2.5 * g.h;
    let tris = triangles(mesh);
    let (mut field, t) = signed_distance_tris(&tris, &g, band);
    let df = d as f32;
    for v in &mut field {
        *v -= df;
    }
    let herm = sharp.then(|| Hermite { src: t.into_iter().map(|t| pack_src(0, t, false)).collect(), corner_n: vec![corner_normals(&tris)], tris: vec![tris] });
    let out = contour_hermite(&mut field, &g, op_id, "offset", herm.as_ref())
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
        let (hard, _) = blend(&a, &[b.clone()], BlendMode::Union, 0.0, 0.03, DEFAULT_MAX_CELLS, true, 1).unwrap();
        let (soft, _) = blend(&a, &[b], BlendMode::Union, 0.6, 0.03, DEFAULT_MAX_CELLS, true, 1).unwrap();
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
        let (cut, _) = blend(&a, &[b], BlendMode::Cut, 0.2, 0.03, DEFAULT_MAX_CELLS, true, 1).unwrap();
        assert!(MeshInvariants::compute(&cut).watertight);
        assert!(cut.signed_volume() < a.signed_volume() * 0.95);
        let (grown, _) = offset(&a, 0.25, 0.03, DEFAULT_MAX_CELLS, true, 1).unwrap();
        let r = (grown.signed_volume() * 3.0 / (4.0 * std::f64::consts::PI)).cbrt();
        assert!((r - 1.25).abs() < 0.02, "grown radius {r}");
        assert!(offset(&a, -2.0, 0.05, DEFAULT_MAX_CELLS, true, 1).is_err());
    }
}
