//! Layout tools: ring sizes, size curves and distributing gems along a path. Ported from
//! JewelCraft's `ring_size`, `ringsizelib` and `distribute_on_curve` (GPL-3.0-or-later,
//! (c) 2015-2026 Mikhail Rachinskiy).
//!
//! A path is a polyline (`bezier()`, `nurbs()`, `size_curve()` or any point list); it is closed
//! when its last point repeats the first. Positions along it are fractions of its arc length, as
//! Blender's Follow Path constraint uses them.

use std::f64::consts::{PI, TAU};

use super::GemInstance;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

// ---------------------------------------------------------------------------------------------
// Ring sizes (ringsizelib)
// ---------------------------------------------------------------------------------------------

const US_BASE_CIR: f64 = 36.5367;
const US_STEP_CIR: f64 = 2.5535;
const UK_BASE_CIR: f64 = 37.5;
const UK_STEP_CIR: f64 = 1.25;

const JP_TO_US: &[(u32, f64)] = &[
    (1, 1.0),
    (2, 2.0),
    (3, 2.5),
    (4, 3.0),
    (5, 3.375),
    (6, 3.625),
    (7, 4.0),
    (8, 4.5),
    (9, 5.0),
    (10, 5.375),
    (11, 5.875),
    (12, 6.0),
    (13, 6.5),
    (14, 7.0),
    (15, 7.5),
    (16, 8.0),
    (17, 8.5),
    (18, 9.0),
    (19, 9.5),
    (20, 10.0),
    (21, 10.25),
    (22, 10.5),
    (23, 11.0),
    (24, 11.5),
    (25, 12.0),
    (26, 12.5),
    (27, 13.0),
];

const HK_TO_US: &[(u32, f64)] = &[
    (5, 2.75),
    (6, 3.0),
    (7, 3.5),
    (8, 3.75),
    (9, 4.25),
    (10, 4.75),
    (11, 5.25),
    (12, 5.5),
    (13, 6.0),
    (14, 6.5),
    (15, 7.0),
    (16, 7.5),
    (17, 7.75),
    (18, 8.25),
    (19, 8.75),
    (20, 9.0),
    (21, 9.5),
    (22, 10.0),
    (23, 10.25),
    (24, 10.75),
    (25, 11.25),
    (26, 11.5),
    (27, 12.0),
    (28, 12.5),
    (29, 12.75),
    (30, 13.25),
];

/// Ring size systems JewelCraft supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingFormat {
    Us,
    Uk,
    Ch,
    Jp,
    Hk,
}

impl RingFormat {
    /// Parse `"us"`, `"uk"`, `"ch"` (Swiss), `"jp"`, `"hk"`, case-insensitively.
    ///
    /// # Errors
    /// Unknown format names.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "us" | "usa" => Ok(Self::Us),
            "uk" | "britain" | "gb" => Ok(Self::Uk),
            "ch" | "swiss" | "eu" => Ok(Self::Ch),
            "jp" | "japan" => Ok(Self::Jp),
            "hk" | "hong kong" | "hongkong" => Ok(Self::Hk),
            o => Err(format!(
                "unknown ring size format '{o}' (us, uk, ch, jp, hk)"
            )),
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Us => "US",
            Self::Uk => "UK",
            Self::Ch => "CH",
            Self::Jp => "JP",
            Self::Hk => "HK",
        }
    }
}

/// Inner circumference (mm) for a ring size. UK sizes are letters `A`..`Z` with an optional
/// `" 1/2"`; the others are numbers.
///
/// # Errors
/// Sizes outside the format's table.
pub fn size_to_circumference(size: &str, fmt: RingFormat) -> Result<f64, String> {
    let num = || -> Result<f64, String> {
        size.trim()
            .parse::<f64>()
            .map_err(|_| format!("ring size '{size}' is not a number"))
    };
    let table = |t: &[(u32, f64)], n: f64| -> Result<f64, String> {
        t.iter()
            .find(|(k, _)| (*k as f64 - n).abs() < 1e-9)
            .map(|(_, us)| US_BASE_CIR + US_STEP_CIR * us)
            .ok_or_else(|| format!("no {} ring size {size}", fmt.label()))
    };
    match fmt {
        RingFormat::Ch => Ok(num()? + 40.0),
        RingFormat::Us => Ok(US_BASE_CIR + US_STEP_CIR * num()?),
        RingFormat::Jp => table(JP_TO_US, num()?),
        RingFormat::Hk => table(HK_TO_US, num()?),
        RingFormat::Uk => {
            let s = size.trim().to_ascii_uppercase();
            let (letter, half) = match s.strip_suffix("1/2") {
                Some(r) => (r.trim(), 0.5),
                None => (s.as_str(), 0.0),
            };
            let c = letter
                .chars()
                .next()
                .filter(|c| c.is_ascii_uppercase() && letter.len() == 1);
            let Some(c) = c else {
                return Err(format!(
                    "UK ring sizes are letters A-Z with optional ' 1/2' (got '{size}')"
                ));
            };
            Ok(UK_BASE_CIR + UK_STEP_CIR * ((c as u8 - b'A') as f64 + half))
        }
    }
}

/// Ring size for an inner circumference (mm), formatted as JewelCraft reports it, or `None`
/// when no size of that format corresponds.
#[must_use]
pub fn circumference_to_size(cir: f64, fmt: RingFormat) -> Option<String> {
    let int_or = |x: f64| {
        if (x - x.round()).abs() < 1e-9 {
            format!("{}", x.round() as i64)
        } else {
            format!("{x}")
        }
    };
    let r2 = |x: f64| (x * 100.0).round() / 100.0;
    match fmt {
        RingFormat::Ch => {
            let s = r2(cir - 40.0);
            (s >= 0.0).then(|| int_or(s))
        }
        RingFormat::Us | RingFormat::Jp | RingFormat::Hk => {
            let us = r2((cir - US_BASE_CIR) / US_STEP_CIR);
            if us < 0.0 {
                return None;
            }
            let near = |t: &[(u32, f64)]| {
                t.iter()
                    .find(|(_, u)| (us - u).abs() < 0.12)
                    .map(|(k, _)| k.to_string())
            };
            match fmt {
                RingFormat::Us => Some(int_or(us)),
                RingFormat::Jp => near(JP_TO_US),
                _ => near(HK_TO_US),
            }
        }
        RingFormat::Uk => {
            let raw = (cir - UK_BASE_CIR) / UK_STEP_CIR;
            if raw < 0.0 {
                return None;
            }
            let (mut int, frac) = (raw.trunc(), raw.fract());
            if frac > 0.75 {
                int += 1.0;
            }
            if int >= 26.0 {
                return None;
            }
            let mut s = ((b'A' + int as u8) as char).to_string();
            if 0.25 < frac && frac < 0.75 {
                s.push_str(" 1/2");
            }
            Some(s)
        }
    }
}

/// A closed circle path of inner `diameter` in the XZ plane (a ring standing up, viewed from the
/// front), starting at the top and running clockwise seen from -Y, like JewelCraft's size curve.
/// The last point repeats the first.
#[must_use]
pub fn size_curve(diameter: f64, segs: usize, start_bottom: bool) -> Vec<Vec3> {
    let r = diameter / 2.0;
    let n = segs.max(8);
    let a0 = if start_bottom { PI } else { 0.0 };
    (0..=n)
        .map(|i| {
            let a = a0 + TAU * (i % n) as f64 / n as f64;
            Vec3::new(r * a.sin(), 0.0, r * a.cos())
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Path sampling
// ---------------------------------------------------------------------------------------------

/// A polyline with cumulative arc length and a twist-minimising up vector at every point.
pub struct Path {
    pts: Vec<Vec3>,
    cum: Vec<f64>,
    ups: Vec<Vec3>,
    tans: Vec<Vec3>,
    pub closed: bool,
}

/// One sample: position, unit tangent, unit up (perpendicular to the tangent).
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub pos: Vec3,
    pub x: Vec3,
    pub z: Vec3,
}

impl Frame {
    #[must_use]
    pub fn y(&self) -> Vec3 {
        self.z.cross(self.x)
    }
}

impl Path {
    /// Build a path. `up` overrides the default up direction (see [`Path::default_up`]).
    ///
    /// # Errors
    /// Fewer than two distinct points.
    pub fn new(points: &[Vec3], up: Option<Vec3>) -> Result<Self, String> {
        let mut pts: Vec<Vec3> = Vec::with_capacity(points.len());
        for &p in points {
            if pts.last().is_none_or(|l: &Vec3| (*l - p).len() > 1e-12) {
                pts.push(p);
            }
        }
        if pts.len() < 2 {
            return Err("a path needs at least two distinct points".into());
        }
        let closed =
            pts.len() > 2 && (pts[0] - pts[pts.len() - 1]).len() < 1e-9 * (1.0 + pts[0].len());
        if closed {
            let first = pts[0];
            let last = pts.len() - 1;
            pts[last] = first;
        }
        let mut cum = vec![0.0];
        for w in pts.windows(2) {
            cum.push(cum[cum.len() - 1] + (w[1] - w[0]).len());
        }
        let n = pts.len();
        let tangent_at = |i: usize| -> Vec3 {
            // Finite differences by point index: sampled curves (bezier, nurbs, size_curve) are
            // sampled evenly in their parameter, so these follow the curve's own tangent;
            // third-order one-sided at open ends.
            let d = if n == 2 {
                pts[1] - pts[0]
            } else if (i == 0 || i == n - 1) && closed {
                pts[1] - pts[n - 2]
            } else if i == 0 {
                if n >= 4 {
                    pts[1] * 18.0 - pts[0] * 11.0 - pts[2] * 9.0 + pts[3] * 2.0
                } else {
                    pts[1] * 4.0 - pts[0] * 3.0 - pts[2]
                }
            } else if i == n - 1 {
                if n >= 4 {
                    pts[n - 1] * 11.0 - pts[n - 2] * 18.0 + pts[n - 3] * 9.0 - pts[n - 4] * 2.0
                } else {
                    pts[n - 1] * 3.0 - pts[n - 2] * 4.0 + pts[n - 3]
                }
            } else {
                pts[i + 1] - pts[i - 1]
            };
            let d = if d.len_sq() > 1e-24 {
                d
            } else {
                pts[(i + 1).min(n - 1)] - pts[i.saturating_sub(1)]
            };
            d.normalized()
        };
        let up0 = up.unwrap_or_else(|| Self::default_up(&pts));
        let tans: Vec<Vec3> = (0..n).map(tangent_at).collect();
        let mut ups = Vec::with_capacity(n);
        let mut prev = up0;
        for &t in &tans {
            let mut u = prev - t * t.dot(prev);
            if u.len_sq() < 1e-18 {
                u = Self::any_perp(t);
            }
            let u = u.normalized();
            ups.push(u);
            prev = u;
        }
        Ok(Path {
            pts,
            cum,
            ups,
            tans,
            closed,
        })
    }

    fn any_perp(t: Vec3) -> Vec3 {
        let seed = if t.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
        seed - t * t.dot(seed)
    }

    /// The up direction gems face when none is given: for a flat path, the normal of its plane,
    /// taken as +Z for paths that lie flat (XY plane) and -Y for paths standing in the XZ plane
    /// (this matches Blender's Follow Path frame on JewelCraft's size curve). Non-flat paths
    /// start from world +Z.
    #[must_use]
    pub fn default_up(pts: &[Vec3]) -> Vec3 {
        let c = pts.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / pts.len() as f64);
        // Best-fit plane normal: largest cross product of spokes from the centroid.
        let mut nrm = Vec3::ZERO;
        for w in pts.windows(2) {
            let cr = (w[0] - c).cross(w[1] - c);
            nrm += if nrm.dot(cr) < 0.0 { -cr } else { cr };
        }
        let size = pts
            .iter()
            .map(|p| (*p - c).len())
            .fold(0.0, f64::max)
            .max(1e-12);
        if nrm.len() < 1e-9 * size * size {
            return Vec3::Z; // straight line
        }
        let n = nrm.normalized();
        let flat = pts.iter().all(|p| (*p - c).dot(n).abs() < 1e-6 * size);
        if !flat {
            return Vec3::Z;
        }
        if n.z.abs() > 1e-6 {
            if n.z > 0.0 {
                n
            } else {
                -n
            }
        } else if n.y.abs() > 1e-6 {
            if n.y < 0.0 {
                n
            } else {
                -n
            }
        } else if n.x > 0.0 {
            n
        } else {
            -n
        }
    }

    #[must_use]
    pub fn length(&self) -> f64 {
        self.cum[self.cum.len() - 1]
    }

    /// Frame at arc-length fraction `t` (0..1; wraps on closed paths, clamps on open ones).
    #[must_use]
    pub fn frame(&self, t: f64) -> Frame {
        let len = self.length();
        let mut s = t * len;
        if self.closed {
            s = s.rem_euclid(len);
        } else {
            s = s.clamp(0.0, len);
        }
        let i = match self.cum.binary_search_by(|c| c.total_cmp(&s)) {
            Ok(i) => i.min(self.pts.len() - 2),
            Err(i) => i.saturating_sub(1).min(self.pts.len() - 2),
        };
        let seg = self.cum[i + 1] - self.cum[i];
        let f = if seg > 0.0 {
            (s - self.cum[i]) / seg
        } else {
            0.0
        };
        let pos = self.pts[i] + (self.pts[i + 1] - self.pts[i]) * f;
        let tx = self.tans[i] * (1.0 - f) + self.tans[i + 1] * f;
        let x = if tx.len_sq() > 1e-18 {
            tx.normalized()
        } else {
            (self.pts[i + 1] - self.pts[i]).normalized()
        };
        let u = self.ups[i] + (self.ups[i + 1] - self.ups[i]) * f;
        let mut z = u - x * x.dot(u);
        if z.len_sq() < 1e-18 {
            z = Self::any_perp(x);
        }
        Frame {
            pos,
            x,
            z: z.normalized(),
        }
    }

    /// Arc-length fraction of the point on the path nearest to `p`.
    #[must_use]
    pub fn project(&self, p: Vec3) -> f64 {
        let mut best = (f64::INFINITY, 0.0);
        for i in 0..self.pts.len() - 1 {
            let (a, b) = (self.pts[i], self.pts[i + 1]);
            let ab = b - a;
            let l2 = ab.len_sq();
            let f = if l2 > 0.0 {
                ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = (a + ab * f - p).len_sq();
            if d < best.0 {
                best = (d, (self.cum[i] + f * l2.sqrt()) / self.length());
            }
        }
        best.1
    }

    /// Points of the path between fractions `t0` and `t1` (inclusive), for sweeps.
    #[must_use]
    pub fn points_between(&self, t0: f64, t1: f64, step: f64) -> Vec<Frame> {
        let n = (((t1 - t0).abs() * self.length() / step.max(1e-9)).ceil() as usize).clamp(2, 4096);
        (0..=n)
            .map(|k| self.frame(t0 + (t1 - t0) * k as f64 / n as f64))
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Distribute on curve
// ---------------------------------------------------------------------------------------------

/// Settings of JewelCraft's Distribute on Curve (positions in percent of the path length;
/// spacing and offset in model units; angles in radians).
#[derive(Debug, Clone)]
pub struct DistributeParams {
    /// Gem lengths in model units, in order along the path.
    pub sizes: Vec<f64>,
    pub start: f64,
    pub end: f64,
    /// Gap between neighbouring girdles; switches from even spread to absolute spacing.
    pub spacing: Option<f64>,
    pub rot_x: f64,
    pub rot_z: f64,
    pub loc_z: f64,
}

/// Arc-length fractions of each gem (port of the offset math in `distribute_func.execute`).
#[must_use]
pub fn distribute_fractions(p: &DistributeParams, length: f64, cyclic: bool) -> Vec<f64> {
    let num = p.sizes.len();
    let (mut start, mut end) = (p.start, p.end);
    let mut ofst = 0.0;
    if p.spacing.is_none() && num > 1 {
        let closed_distribution = ((end - start) - 100.0).abs() < 0.1;
        if cyclic && closed_distribution {
            ofst = (end - start) / num as f64;
        } else {
            if !cyclic {
                start = start.max(0.0);
                end = end.min(100.0);
            }
            ofst = (end - start) / (num - 1) as f64;
        }
    }
    let base_unit = 100.0 / length;
    let mut fac = start;
    let mut size_prev = 0.0;
    let mut out = Vec::with_capacity(num);
    for (i, &size) in p.sizes.iter().enumerate() {
        if let Some(sp) = p.spacing {
            ofst = base_unit * ((size + size_prev) / 2.0 + sp);
            size_prev = size;
        }
        if i > 0 {
            fac += ofst;
        }
        out.push(fac / 100.0);
    }
    out
}

fn gem_frame_inv(g: &GemInstance) -> impl Fn(Vec3) -> Vec3 + '_ {
    let z = g.axes[2].normalized();
    let x0 = g.axes[0] - z * z.dot(g.axes[0]);
    let x = if x0.len_sq() > 1e-24 {
        x0.normalized()
    } else {
        Vec3::X
    };
    let y_rh = z.cross(x);
    let y = if g.axes[1].dot(y_rh) < 0.0 {
        -y_rh
    } else {
        y_rh
    };
    move |p: Vec3| {
        let d = p - g.origin;
        Vec3::new(d.dot(x), d.dot(y), d.dot(z))
    }
}

/// Copies of the prototype gem along `path`, one per entry of `p.sizes`, each scaled so its
/// length matches and oriented like Blender's Follow Path (+X along the path, +Z up), then turned
/// by `rot_x` (tilt about the path), `rot_z` and lifted by `loc_z`, as JewelCraft does.
///
/// # Errors
/// A prototype without a gem.
pub fn distribute(proto: &PolyMesh, path: &Path, p: &DistributeParams) -> Result<PolyMesh, String> {
    let g = proto
        .gems()
        .first()
        .ok_or("the prototype holds no gem (use gem())")?
        .clone();
    if proto.gems().len() > 1 {
        return Err("the prototype must hold exactly one gem".into());
    }
    // Prototype in its gem's local frame, gem record reset to that frame.
    let mut local = proto.clone();
    let inv = gem_frame_inv(&g);
    let mirrored = {
        let z = g.axes[2];
        g.axes[0].cross(g.axes[1]).dot(z) < 0.0
    };
    for v in &mut local.verts {
        *v = inv(*v);
    }
    if mirrored {
        local.flip_winding();
    }
    let len0 = g.dims()[1].max(1e-12);
    let fracs = distribute_fractions(p, path.length(), path.closed);
    let mut out = PolyMesh::new();
    for (&size, &t) in p.sizes.iter().zip(&fracs) {
        let k = size / len0;
        let f = path.frame(t);
        let (fx, fy, fz) = (f.x, f.y(), f.z);
        let (sx, cx) = p.rot_x.sin_cos();
        let (sz, cz) = p.rot_z.sin_cos();
        // basis = Rx(rot_x) @ Rz(rot_z) @ T(0, 0, loc_z), then the path frame.
        let local_to_world = |q: Vec3| -> Vec3 {
            let q = Vec3::new(q.x, q.y, q.z + p.loc_z);
            let q = Vec3::new(q.x * cz - q.y * sz, q.x * sz + q.y * cz, q.z);
            let q = Vec3::new(q.x, q.y * cx - q.z * sx, q.y * sx + q.z * cx);
            f.pos + fx * q.x + fy * q.y + fz * q.z
        };
        let mut m = local.clone();
        for v in &mut m.verts {
            *v = local_to_world(*v * k);
        }
        if let Some(meta) = m.render_meta.as_mut() {
            meta.gems.clear();
        }
        let dims = g.dims();
        let o = local_to_world(Vec3::ZERO);
        let ax = |e: Vec3, d: f64| local_to_world(e * (d * k)) - o;
        m.add_gem(GemInstance {
            cut: g.cut.clone(),
            stone: g.stone.clone(),
            origin: o,
            axes: [
                ax(Vec3::X, dims[0]),
                ax(Vec3::Y, dims[1]),
                ax(Vec3::Z, dims[2]),
            ],
        });
        out.append_mesh(&m);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Instance on faces (JewelCraft's Instance Face geometry nodes)
// ---------------------------------------------------------------------------------------------

/// Frame of a face as JewelCraft's `.face_rotation` node group builds it: origin at the mean of
/// the face's corners, +Z along the face normal, +X along its first edge (projected flat).
#[must_use]
pub fn face_frame(mesh: &PolyMesh, face: usize) -> Option<(Vec3, [Vec3; 3])> {
    let f = mesh.faces.get(face)?;
    let pts: Vec<Vec3> = f.verts.iter().map(|&i| mesh.verts[i]).collect();
    if pts.len() < 3 {
        return None;
    }
    let c = pts.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / pts.len() as f64);
    // Newell normal.
    let mut n = Vec3::ZERO;
    for k in 0..pts.len() {
        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
        n += Vec3::new(
            (a.y - b.y) * (a.z + b.z),
            (a.z - b.z) * (a.x + b.x),
            (a.x - b.x) * (a.y + b.y),
        );
    }
    if n.len_sq() < 1e-30 {
        return None;
    }
    let z = n.normalized();
    let e = pts[1] - pts[0];
    let ex = e - z * z.dot(e);
    if ex.len_sq() < 1e-30 {
        return None;
    }
    let x = ex.normalized();
    Some((c, [x, z.cross(x), z]))
}

/// A copy of `proto` on every face of `faces` (port of JewelCraft's Instance Face): `pivot` of
/// the prototype goes to the face centre, its +Z along the face normal and +X along the face's
/// first edge. Copies are not scaled. Degenerate faces are skipped.
#[must_use]
pub fn instance_faces(proto: &PolyMesh, faces: &PolyMesh, pivot: Vec3) -> PolyMesh {
    let mut out = PolyMesh::new();
    for fi in 0..faces.faces.len() {
        let Some((c, [x, y, z])) = face_frame(faces, fi) else {
            continue;
        };
        let mut m = proto.clone();
        m.translate(-pivot);
        m.rotate_mat3(&[[x.x, y.x, z.x], [x.y, y.y, z.y], [x.z, y.z, z.z]]);
        m.translate(c);
        out.append_mesh(&m);
    }
    out
}
