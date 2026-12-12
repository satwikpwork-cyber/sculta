//! Drape flat art onto any surface: domes, pendant backs, tapered or comfort-fit shanks.
//!
//! The art is built flat in XY (z = height off the surface, as for [`super::wrap`]). Each point
//! is carried to the target surface and lifted `z` along the surface normal there, so engraving
//! keeps its depth and wires stay round on curved metal.
//!
//! - [`Mode::Project`] shoots the art straight along a direction (default straight down) onto
//!   the first surface it meets, like holding a stencil over the piece.
//! - [`Mode::Radial`] rolls the art around an axis like [`super::wrap`], but lands on the real
//!   outer (or inner) surface at every point, so a band that tapers, bulges or is not round
//!   still gets art that hugs it. Art X runs around the axis (arc length measured at the
//!   surface where the art is centred), art Y runs along the axis.

use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// How art reaches the target.
#[derive(Debug, Clone, Copy)]
pub enum Mode {
    /// Straight along `dir` (normalised inside).
    Project { dir: Vec3 },
    /// Around `axis` through the origin point; `angle_deg` places the art's centre, `inside`
    /// drapes onto the inner surface (text then reads from inside).
    Radial { axis: Vec3, angle_deg: f64, inside: bool },
}

/// Drape settings.
#[derive(Debug, Clone, Copy)]
pub struct Drape {
    pub mode: Mode,
    /// Where the art's origin lands: for `Project` the art is centred over this point; for
    /// `Radial` it is a point on the axis.
    pub origin: Vec3,
    /// Longest art edge before it is split so it can follow the curve. `None` = automatic.
    pub step: Option<f64>,
}

struct Surface {
    verts: Vec<Vec3>,
    tris: Vec<[usize; 3]>,
    // Per-triangle corner normals (smooth across soft edges, sharp across creases).
    corner_n: Vec<[Vec3; 3]>,
    face_n: Vec<Vec3>,
    // Grid over the 2D parameter plane.
    param: Vec<[(f64, f64); 3]>,
    lo: (f64, f64),
    cell: (f64, f64),
    dims: (usize, usize),
    cells: Vec<Vec<u32>>,
}

struct Frame {
    // Project: u, v span the art plane and w points back toward the viewer (= -dir).
    // Radial: u = angle 0 direction, v = angle 90 direction, w = axis.
    u: Vec3,
    v: Vec3,
    w: Vec3,
    o: Vec3,
    radial: bool,
}

impl Frame {
    fn new(d: &Drape) -> Result<Self, String> {
        match d.mode {
            Mode::Project { dir } => {
                if dir.len() < 1e-12 {
                    return Err("dir must be a non-zero vector".into());
                }
                let w = (dir * -1.0).normalized();
                let up = if w.z.abs() < 0.9 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::new(0.0, 1.0, 0.0) };
                let v = (up - w * w.dot(up)).normalized();
                let u = v.cross(w);
                Ok(Frame { u, v, w, o: d.origin, radial: false })
            }
            Mode::Radial { axis, .. } => {
                if axis.len() < 1e-12 {
                    return Err("axis must be a non-zero vector".into());
                }
                let w = axis.normalized();
                // Angle 0 is "top" (+Z); for an axis along Z it is +Y.
                let top = if w.z.abs() < 0.9 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::new(0.0, 1.0, 0.0) };
                let u = (top - w * w.dot(top)).normalized();
                let v = w.cross(u);
                Ok(Frame { u, v, w, o: d.origin, radial: true })
            }
        }
    }
    /// (param a, param b, "depth" to rank hits).
    fn param(&self, p: Vec3) -> (f64, f64, f64) {
        let d = p - self.o;
        if self.radial {
            let h = d.dot(self.w);
            let (x, y) = (d.dot(self.u), d.dot(self.v));
            (y.atan2(x), h, x.hypot(y))
        } else {
            (d.dot(self.u), d.dot(self.v), -d.dot(self.w))
        }
    }
}

impl Surface {
    fn new(target: &PolyMesh, fr: &Frame) -> Result<Self, String> {
        let mut tris = Vec::new();
        for fi in 0..target.faces.len() {
            for t in target.triangulate_face(fi) {
                tris.push(t);
            }
        }
        if tris.is_empty() {
            return Err("the target has no faces".into());
        }
        let verts = target.verts.clone();
        let face_n: Vec<Vec3> = tris
            .iter()
            .map(|t| (verts[t[1]] - verts[t[0]]).cross(verts[t[2]] - verts[t[0]]))
            .collect();
        // Vertex -> incident triangles.
        let mut inc: Vec<Vec<u32>> = vec![Vec::new(); verts.len()];
        for (i, t) in tris.iter().enumerate() {
            for &v in t {
                inc[v].push(i as u32);
            }
        }
        let cos_crease = 50f64.to_radians().cos();
        let corner_n: Vec<[Vec3; 3]> = tris
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let ni = face_n[i].normalized();
                std::array::from_fn(|c| {
                    let mut s = Vec3::ZERO;
                    for &j in &inc[t[c]] {
                        let nj = face_n[j as usize];
                        if nj.normalized().dot(ni) >= cos_crease {
                            s = s + nj;
                        }
                    }
                    if s.len() < 1e-20 { ni } else { s.normalized() }
                })
            })
            .collect();
        // Parameter coordinates; in radial mode skip triangles touching the axis and unwrap
        // the angle seam, duplicating triangles that straddle it.
        let vp: Vec<(f64, f64, f64)> = verts.iter().map(|&p| fr.param(p)).collect();
        let mut param: Vec<[(f64, f64); 3]> = Vec::with_capacity(tris.len());
        let mut owner: Vec<u32> = Vec::with_capacity(tris.len());
        let tau = std::f64::consts::TAU;
        for (i, t) in tris.iter().enumerate() {
            let mut q: [(f64, f64); 3] = std::array::from_fn(|c| (vp[t[c]].0, vp[t[c]].1));
            if fr.radial {
                if t.iter().any(|&v| vp[v].2 < 1e-9) {
                    continue;
                }
                for c in 1..3 {
                    while q[c].0 - q[0].0 > std::f64::consts::PI {
                        q[c].0 -= tau;
                    }
                    while q[c].0 - q[0].0 < -std::f64::consts::PI {
                        q[c].0 += tau;
                    }
                }
                let hi = q.iter().map(|p| p.0).fold(f64::MIN, f64::max);
                let lo = q.iter().map(|p| p.0).fold(f64::MAX, f64::min);
                if hi > std::f64::consts::PI {
                    param.push(q.map(|p| (p.0 - tau, p.1)));
                    owner.push(i as u32);
                }
                if lo < -std::f64::consts::PI {
                    param.push(q.map(|p| (p.0 + tau, p.1)));
                    owner.push(i as u32);
                }
            }
            param.push(q);
            owner.push(i as u32);
        }
        let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
        let mut ext = 0.0;
        for q in &param {
            let (mut a0, mut a1, mut b0, mut b1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
            for &(a, b) in q {
                lo = (lo.0.min(a), lo.1.min(b));
                hi = (hi.0.max(a), hi.1.max(b));
                (a0, a1, b0, b1) = (a0.min(a), a1.max(a), b0.min(b), b1.max(b));
            }
            ext += (a1 - a0) + (b1 - b0);
        }
        let n = param.len().max(1);
        let mean = (ext / (2 * n) as f64).max(1e-9);
        let dims = (
            (((hi.0 - lo.0) / mean) as usize).clamp(1, 1024),
            (((hi.1 - lo.1) / mean) as usize).clamp(1, 1024),
        );
        let cell = (((hi.0 - lo.0) / dims.0 as f64).max(1e-12), ((hi.1 - lo.1) / dims.1 as f64).max(1e-12));
        let mut cells: Vec<Vec<u32>> = vec![Vec::new(); dims.0 * dims.1];
        let cix = |a: f64, n: usize, l: f64, c: f64| (((a - l) / c).floor().max(0.0) as usize).min(n - 1);
        for (k, q) in param.iter().enumerate() {
            let (mut a0, mut a1, mut b0, mut b1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
            for &(a, b) in q {
                (a0, a1, b0, b1) = (a0.min(a), a1.max(a), b0.min(b), b1.max(b));
            }
            for j in cix(b0, dims.1, lo.1, cell.1)..=cix(b1, dims.1, lo.1, cell.1) {
                for i in cix(a0, dims.0, lo.0, cell.0)..=cix(a1, dims.0, lo.0, cell.0) {
                    cells[j * dims.0 + i].push(k as u32);
                }
            }
        }
        // Re-index param by owner so a hit knows its 3D triangle.
        let tris_out: Vec<[usize; 3]> = owner.iter().map(|&o| tris[o as usize]).collect();
        let corner_out = owner.iter().map(|&o| corner_n[o as usize]).collect();
        let face_out = owner.iter().map(|&o| face_n[o as usize].normalized()).collect();
        Ok(Surface { verts, tris: tris_out, corner_n: corner_out, face_n: face_out, param, lo, cell, dims, cells })
    }

    /// Where the parameter point `(a, b)` lands: (surface point, normal). `prefer_far` picks
    /// the hit with the largest rank (outermost in radial mode), else the smallest.
    fn hit(&self, fr: &Frame, a: f64, b: f64, prefer_far: bool) -> Option<(Vec3, Vec3)> {
        if a < self.lo.0 - self.cell.0 || b < self.lo.1 - self.cell.1 {
            return None;
        }
        let i = ((a - self.lo.0) / self.cell.0).floor() as isize;
        let j = ((b - self.lo.1) / self.cell.1).floor() as isize;
        let i = i.clamp(0, self.dims.0 as isize - 1) as usize;
        let j = j.clamp(0, self.dims.1 as isize - 1) as usize;
        let mut best: Option<(f64, Vec3, Vec3)> = None;
        for &k in &self.cells[j * self.dims.0 + i] {
            let k = k as usize;
            let q = self.param[k];
            // Barycentrics in the parameter plane.
            let (x0, y0) = q[0];
            let (d1x, d1y) = (q[1].0 - x0, q[1].1 - y0);
            let (d2x, d2y) = (q[2].0 - x0, q[2].1 - y0);
            let det = d1x * d2y - d2x * d1y;
            if det.abs() < 1e-18 {
                continue;
            }
            let (px, py) = (a - x0, b - y0);
            let l1 = (px * d2y - d2x * py) / det;
            let l2 = (d1x * py - px * d1y) / det;
            let l0 = 1.0 - l1 - l2;
            let tol = -1e-9;
            if l0 < tol || l1 < tol || l2 < tol {
                continue;
            }
            // Exact point: the ray for (a, b) meets the triangle's plane.
            let t = self.tris[k];
            let (p0, n) = (self.verts[t[0]], self.face_n[k]);
            let (origin, dir) = if fr.radial {
                (fr.o + fr.w * b, fr.u * a.cos() + fr.v * a.sin())
            } else {
                (fr.o + fr.u * a + fr.v * b, fr.w * -1.0)
            };
            let dn = dir.dot(n);
            let p = if dn.abs() > 1e-12 {
                origin + dir * ((p0 - origin).dot(n) / dn)
            } else {
                self.verts[t[0]] * l0 + self.verts[t[1]] * l1 + self.verts[t[2]] * l2
            };
            let rank = (p - origin).dot(dir);
            let better = match &best {
                None => true,
                Some((r, _, _)) => {
                    if prefer_far {
                        rank > *r
                    } else {
                        rank < *r
                    }
                }
            };
            if better {
                let c = self.corner_n[k];
                let nn = (c[0] * l0 + c[1] * l1 + c[2] * l2).normalized();
                best = Some((rank, p, nn));
            }
        }
        best.map(|(_, p, n)| (p, n))
    }
}

fn auto_step(art_bb: &crate::math::Aabb, target: &PolyMesh, r0: Option<f64>) -> f64 {
    let tb = target.aabb();
    let diag = (tb.max - tb.min).len();
    let art = (art_bb.max.x - art_bb.min.x).max(art_bb.max.y - art_bb.min.y).max(1e-9);
    let s = match r0 {
        Some(r) => r * 1.5f64.to_radians(),
        None => diag / 150.0,
    };
    s.max(art / 300.0)
}

struct Mapper<'a> {
    s: Surface,
    fr: Frame,
    radial: Option<(f64, f64, bool)>, // (angle0, reference radius, inside)
    _t: std::marker::PhantomData<&'a ()>,
}

impl Mapper<'_> {
    fn new(target: &PolyMesh, d: &Drape) -> Result<Self, String> {
        let fr = Frame::new(d)?;
        let s = Surface::new(target, &fr)?;
        let radial = match d.mode {
            Mode::Radial { angle_deg, inside, .. } => {
                let a0 = wrap_pi(angle_deg.to_radians());
                let (p, _) = s
                    .hit(&fr, a0, 0.0, !inside)
                    .ok_or("the axis line at this angle meets no surface of the target (check axis= and at=)")?;
                let r = (p - (fr.o + fr.w * (p - fr.o).dot(fr.w))).len();
                if r < 1e-9 {
                    return Err("the target surface touches the axis".into());
                }
                Some((a0, r, inside))
            }
            Mode::Project { .. } => None,
        };
        Ok(Mapper { s, fr, radial, _t: std::marker::PhantomData })
    }
    fn map(&self, p: Vec3) -> Option<Vec3> {
        let (a, b, far) = match self.radial {
            Some((a0, r, inside)) => {
                let x = if inside { -p.x } else { p.x };
                (wrap_pi(a0 + x / r), p.y, !inside)
            }
            None => (p.x, p.y, false),
        };
        let (q, n) = self.s.hit(&self.fr, a, b, far)?;
        Some(q + n * p.z)
    }
}

fn wrap_pi(a: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let mut a = a % tau;
    if a > std::f64::consts::PI {
        a -= tau;
    } else if a < -std::f64::consts::PI {
        a += tau;
    }
    a
}

/// Drape a flat piece (built in XY, z = height off the surface) onto `target`.
///
/// # Errors
/// A degenerate direction or axis, an empty target, or art that falls off the target.
pub fn drape_mesh(piece: &PolyMesh, target: &PolyMesh, d: &Drape) -> Result<PolyMesh, String> {
    let m = Mapper::new(target, d)?;
    let bb = piece.aabb();
    let step = match d.step {
        Some(s) if s.is_finite() && s > 0.0 => s,
        Some(_) => return Err("step must be positive".into()),
        None => auto_step(&bb, target, m.radial.map(|r| r.1)),
    };
    let planes = ((bb.max.x - bb.min.x) / step) + ((bb.max.y - bb.min.y) / step);
    if planes > 4000.0 {
        return Err(format!("step={step:.4} would slice the art into too many strips; use a larger step"));
    }
    let mut out = super::slice_axis(&super::slice_axis(piece, step, 0), step, 1);
    let mut missed = 0usize;
    for v in &mut out.verts {
        match m.map(*v) {
            Some(q) => *v = q,
            None => missed += 1,
        }
    }
    if missed > 0 {
        return Err(format!(
            "{missed} of {} points of the art fall off the target surface (make the art smaller or move it with at=)",
            out.verts.len()
        ));
    }
    out.smooth_angle_deg = piece.smooth_angle_deg;
    out.weighted_normals = piece.weighted_normals;
    out.ensure_outward_winding();
    Ok(out)
}

/// Drape point paths (art XY, z = lift off the surface) onto `target`, adding points so the
/// path follows the curve.
///
/// # Errors
/// As [`drape_mesh`].
pub fn drape_paths(paths: &[Vec<Vec3>], target: &PolyMesh, d: &Drape) -> Result<Vec<Vec<Vec3>>, String> {
    let m = Mapper::new(target, d)?;
    let mut bb = crate::math::Aabb::empty();
    for p in paths {
        for &q in p {
            bb.include(q);
        }
    }
    let step = match d.step {
        Some(s) if s.is_finite() && s > 0.0 => s,
        Some(_) => return Err("step must be positive".into()),
        None => auto_step(&bb, target, m.radial.map(|r| r.1)),
    };
    let mut out = Vec::with_capacity(paths.len());
    let mut missed = 0usize;
    let mut total = 0usize;
    for p in paths {
        let mut dense: Vec<Vec3> = Vec::with_capacity(p.len());
        for (i, &q) in p.iter().enumerate() {
            if i > 0 {
                let a = p[i - 1];
                let n = ((q - a).len() / step).ceil() as usize;
                for k in 1..n.min(10_000) {
                    dense.push(a.lerp(q, k as f64 / n as f64));
                }
            }
            dense.push(q);
        }
        total += dense.len();
        let mapped: Vec<Vec3> = dense
            .into_iter()
            .filter_map(|q| {
                let r = m.map(q);
                if r.is_none() {
                    missed += 1;
                }
                r
            })
            .collect();
        out.push(mapped);
    }
    if missed > 0 {
        return Err(format!(
            "{missed} of {total} path points fall off the target surface (make the art smaller or move it with at=)"
        ));
    }
    Ok(out)
}
