//! Gem settings: cutters (seats) and prongs, ported from JewelCraft's `add_cutter` and
//! `add_prongs` operators (GPL-3.0-or-later, (c) 2015-2026 Mikhail Rachinskiy).
//!
//! Geometry is generated in millimetres in each gem's local frame (girdle centre at the origin,
//! table toward +Z, length along +Y), with JewelCraft's presets as defaults, then placed on every
//! gem a part carries.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use smallvec::SmallVec;

use super::layout::Path;
use super::{cut as find_cut, GemInstance};
use crate::boolean::{boolean_op, BoolOp};
use crate::math::Vec3;
use crate::mesh::PolyMesh;

// ---------------------------------------------------------------------------------------------
// Shapes
// ---------------------------------------------------------------------------------------------

/// JewelCraft's outline families (`gemlib.SHAPE_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Round,
    Square,
    Rectangle,
    Triangle,
    Fantasy,
}

/// Outline family of a cut key (`"ROUND"`, ...); unknown cuts are treated as round.
#[must_use]
pub fn shape_of(cut_key: &str) -> Shape {
    match cut_key {
        "CUSHION" | "PRINCESS" | "SQUARE" | "ASSCHER" | "RADIANT" | "FLANDERS" | "OCTAGON" => {
            Shape::Square
        }
        "BAGUETTE" | "EMERALD" => Shape::Rectangle,
        "TRILLION" | "TRILLIANT" | "TRIANGLE" => Shape::Triangle,
        "OVAL" | "PEAR" | "MARQUISE" | "HEART" => Shape::Fantasy,
        _ => Shape::Round,
    }
}

// ---------------------------------------------------------------------------------------------
// Stacked-loop solid builder
// ---------------------------------------------------------------------------------------------

/// A solid made of horizontal loops stacked top to bottom. Every loop has the same vertex count
/// `n` (a loop of one point is a pole). Loops run counter-clockwise seen from +Z. Consecutive loops
/// are bridged with quads; the first loop gets a top cap and the last a bottom cap. Coincident
/// vertices are welded afterwards, so collapsed loops (poles, ridges) just become triangles.
#[derive(Default)]
struct Stack {
    loops: Vec<Vec<Vec3>>,
}

impl Stack {
    fn push(&mut self, l: Vec<Vec3>) {
        self.loops.push(l);
    }

    fn build(&self) -> Raw {
        let n = self.loops.iter().map(Vec::len).max().unwrap_or(0);
        let mut raw = Raw::default();
        let ids: Vec<Vec<usize>> = self
            .loops
            .iter()
            .map(|l| {
                let base: Vec<usize> = l.iter().map(|&p| raw.vert(p)).collect();
                if base.len() == 1 {
                    vec![base[0]; n]
                } else {
                    base
                }
            })
            .collect();
        if let Some(first) = ids.first() {
            raw.faces.push(first.clone());
        }
        for w in ids.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            for i in 0..n {
                let j = (i + 1) % n;
                raw.faces.push(vec![a[i], b[i], b[j], a[j]]);
            }
        }
        if let Some(last) = ids.last() {
            raw.faces.push(last.iter().rev().copied().collect());
        }
        raw
    }
}

/// Plain polygon soup with welding, converted to a [`PolyMesh`] at the end.
#[derive(Default, Clone)]
struct Raw {
    verts: Vec<Vec3>,
    faces: Vec<Vec<usize>>,
}

impl Raw {
    fn vert(&mut self, p: Vec3) -> usize {
        self.verts.push(p);
        self.verts.len() - 1
    }

    fn append(&mut self, o: &Raw) {
        let off = self.verts.len();
        self.verts.extend_from_slice(&o.verts);
        self.faces
            .extend(o.faces.iter().map(|f| f.iter().map(|i| i + off).collect()));
    }

    fn transform(&mut self, f: impl Fn(Vec3) -> Vec3, flips: bool) {
        for v in &mut self.verts {
            *v = f(*v);
        }
        if flips {
            for face in &mut self.faces {
                face.reverse();
            }
        }
    }

    /// Weld vertices closer than `eps`, drop repeated corners and degenerate faces, and orient
    /// the result outward (positive volume).
    fn into_mesh(self, eps: f64, op_id: u32) -> PolyMesh {
        let mut map = vec![usize::MAX; self.verts.len()];
        let mut keep: Vec<Vec3> = Vec::new();
        let mut grid: std::collections::HashMap<(i64, i64, i64), Vec<usize>> =
            std::collections::HashMap::new();
        let q = |x: f64| (x / (eps * 4.0)).floor() as i64;
        for (i, &p) in self.verts.iter().enumerate() {
            let key = (q(p.x), q(p.y), q(p.z));
            let mut found = None;
            'search: for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(c) = grid.get(&(key.0 + dx, key.1 + dy, key.2 + dz)) {
                            for &k in c {
                                if (keep[k] - p).len_sq() <= eps * eps {
                                    found = Some(k);
                                    break 'search;
                                }
                            }
                        }
                    }
                }
            }
            map[i] = found.unwrap_or_else(|| {
                keep.push(p);
                grid.entry(key).or_default().push(keep.len() - 1);
                keep.len() - 1
            });
        }
        let mut faces: Vec<Vec<usize>> = Vec::with_capacity(self.faces.len());
        for f in &self.faces {
            let mut g: Vec<usize> = Vec::with_capacity(f.len());
            for &i in f {
                let v = map[i];
                if g.last() != Some(&v) {
                    g.push(v);
                }
            }
            while g.len() > 1 && g.first() == g.last() {
                g.pop();
            }
            // A face that revisits a vertex (a pinched quad) splits into its simple pieces.
            let mut uniq = g.clone();
            uniq.sort_unstable();
            uniq.dedup();
            if uniq.len() >= 3 && uniq.len() == g.len() {
                faces.push(g);
            } else if uniq.len() >= 3 {
                faces.push(uniq_cycle(&g));
            }
        }
        let vol: f64 = faces
            .iter()
            .map(|f| {
                let a = keep[f[0]];
                (1..f.len() - 1)
                    .map(|k| a.dot(keep[f[k]].cross(keep[f[k + 1]])) / 6.0)
                    .sum::<f64>()
            })
            .sum();
        let mut m = PolyMesh::new();
        for p in &keep {
            m.add_vert(*p);
        }
        for f in faces {
            let mut f = f;
            if vol < 0.0 {
                f.reverse();
            }
            let sv: SmallVec<[usize; 4]> = f.into_iter().collect();
            m.add_face(sv, op_id, None);
        }
        m
    }
}

/// Remove later repeats of a vertex in a face cycle (keeps the first visit).
fn uniq_cycle(g: &[usize]) -> Vec<usize> {
    let mut out = Vec::with_capacity(g.len());
    for &v in g {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

fn signed_area_xy(l: &[Vec3]) -> f64 {
    let n = l.len();
    (0..n)
        .map(|i| {
            let (a, b) = (l[i], l[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        / 2.0
}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

// ---------------------------------------------------------------------------------------------
// Blender helpers: vertex bevel profile and smooth subdivision
// ---------------------------------------------------------------------------------------------

/// Blender's bevel `profile` (0.15..1) as a superellipse exponent: 0.5 is a circle.
fn profile_exponent(profile: f64) -> f64 {
    let p = profile.clamp(0.01, 0.999);
    -(2f64.ln()) / p.sqrt().ln()
}

/// `segments + 1` points on the unit superellipse `u^r + v^r = 1` from `(1, 0)` to `(0, 1)` with
/// equal chord lengths, as Blender's bevel spaces its profile.
fn superellipse_points(r: f64, segments: usize) -> Vec<(f64, f64)> {
    let seg = segments.max(1);
    let at = |t: f64| -> (f64, f64) {
        let (s, c) = t.sin_cos();
        (c.max(0.0).powf(2.0 / r), s.max(0.0).powf(2.0 / r))
    };
    if (r - 2.0).abs() < 1e-9 || seg == 1 {
        return (0..=seg)
            .map(|i| at(FRAC_PI_2 * i as f64 / seg as f64))
            .collect();
    }
    let dist = |a: (f64, f64), b: (f64, f64)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    // March with chord d from t=0; return the points and the leftover distance to (0, 1).
    let march = |d: f64| -> (Vec<(f64, f64)>, f64) {
        let mut pts = vec![at(0.0)];
        let mut t0 = 0.0;
        for _ in 1..seg {
            let p0 = at(t0);
            let (mut lo, mut hi) = (t0, FRAC_PI_2);
            if dist(p0, at(hi)) < d {
                t0 = hi;
                pts.push(at(hi));
                continue;
            }
            for _ in 0..60 {
                let mid = 0.5 * (lo + hi);
                if dist(p0, at(mid)) < d {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            t0 = 0.5 * (lo + hi);
            pts.push(at(t0));
        }
        let rest = dist(*pts.last().unwrap(), at(FRAC_PI_2));
        (pts, rest)
    };
    let (mut lo, mut hi) = (0.0, 2f64.sqrt());
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        let (_, rest) = march(mid);
        if rest > mid {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let (mut pts, _) = march(0.5 * (lo + hi));
    pts.push((0.0, 1.0));
    pts
}

/// Points of a bevel profile from `a` to `b` around corner `c` (end points included).
fn profile_between(a: Vec3, c: Vec3, b: Vec3, segments: usize, profile: f64) -> Vec<Vec3> {
    let o = a + b - c;
    superellipse_points(profile_exponent(profile), segments)
        .into_iter()
        .map(|(u, w)| o + (a - o) * u + (b - o) * w)
        .collect()
}

/// How far to cut back from a corner along its two edges.
#[derive(Debug, Clone, Copy)]
enum BevelWidth {
    Offset(f64),
    Percent(f64),
}

/// Blender's vertex bevel (`affect="VERTICES"`, `clamp_overlap=True`) on a closed CCW polygon.
fn bevel_polygon(poly: &[Vec3], width: BevelWidth, segments: usize, profile: f64) -> Vec<Vec3> {
    let n = poly.len();
    let lens: Vec<f64> = (0..n).map(|i| (poly[(i + 1) % n] - poly[i]).len()).collect();
    let mut out = Vec::new();
    for i in 0..n {
        let c = poly[i];
        let (p, nx) = (poly[(i + n - 1) % n], poly[(i + 1) % n]);
        let (lp, ln) = (lens[(i + n - 1) % n], lens[i]);
        let (kp, kn) = match width {
            BevelWidth::Percent(pc) => (pc / 100.0, pc / 100.0),
            BevelWidth::Offset(w) => {
                let wp = w.min(lp / 2.0);
                let wn = w.min(ln / 2.0);
                (wp / lp.max(1e-12), wn / ln.max(1e-12))
            }
        };
        let a = c + (p - c) * kp;
        let b = c + (nx - c) * kn;
        out.extend(profile_between(a, c, b, segments, profile));
    }
    out
}

/// Blender's spherical interpolation through two points with normals
/// (`bmo_subdivide.cc: interp_slerp_co_no_v3`).
fn interp_slerp_co_no(co_a: Vec3, no_a: Vec3, co_b: Vec3, no_b: Vec3, no_dir: Vec3, fac: f64) -> Vec3 {
    let mut center = None;
    let no_mid = (no_a + no_b).normalized();
    let no_ortho = no_mid.cross(no_dir);
    if no_ortho.len_sq() > 1e-24 {
        let no_ortho = no_ortho.normalized();
        let proj = |w: Vec3| w - no_ortho * w.dot(no_ortho);
        let na = proj(no_ortho.cross(no_a));
        let nb = proj(no_ortho.cross(no_b));
        // planes n·x = n·p
        let rows = [(na, na.dot(co_a)), (nb, nb.dot(co_b)), (no_ortho, no_ortho.dot(co_b))];
        let det = rows[0].0.dot(rows[1].0.cross(rows[2].0));
        if det.abs() > 1e-18 {
            let c = (rows[1].0.cross(rows[2].0) * rows[0].1
                + rows[2].0.cross(rows[0].0) * rows[1].1
                + rows[0].0.cross(rows[1].0) * rows[2].1)
                * (1.0 / det);
            center = Some(c);
        }
    }
    let center = center.unwrap_or((co_a + co_b) * 0.5);
    let (oa, ob) = (co_a - center, co_b - center);
    let (da, db) = (oa.len(), ob.len());
    let (oa, ob) = (oa.normalized(), ob.normalized());
    let cosom = oa.dot(ob);
    if cosom < -1.0 + 1e-7 {
        return co_a + (co_b - co_a) * fac;
    }
    let (w0, w1) = if cosom < 1.0 - 1e-4 {
        let om = cosom.acos();
        let s = om.sin();
        (((1.0 - fac) * om).sin() / s, (fac * om).sin() / s)
    } else {
        (1.0 - fac, fac)
    };
    center + (oa * w0 + ob * w1) * (da + (db - da) * fac)
}

fn reflect(vv: Vec3, n: Vec3) -> Vec3 {
    vv - n * (2.0 * vv.dot(n))
}

/// Position of a smooth-subdivided edge point (`bmo_subdivide.cc: alter_co`, linear falloff).
fn smooth_subdiv_point(a: Vec3, na: Vec3, b: Vec3, nb: Vec3, perc: f64, smooth: f64) -> Vec3 {
    let flat = a + (b - a) * perc;
    let no_dir = (a - b).normalized();
    let eps = 1e-5;
    let ra = reflect(na, no_dir);
    let co_a = if (na - ra).len_sq() < eps {
        flat
    } else {
        interp_slerp_co_no(a, na, b, ra, no_dir, perc)
    };
    let rb = reflect(nb, no_dir);
    let co_b = if (nb - rb).len_sq() < eps {
        flat
    } else {
        interp_slerp_co_no(a, rb, b, nb, no_dir, perc)
    };
    let co = co_a + (co_b - co_a) * perc;
    if (smooth - 1.0).abs() > 0.0 {
        flat + (co - flat) * smooth
    } else {
        co
    }
}

// ---------------------------------------------------------------------------------------------
// Cutter
// ---------------------------------------------------------------------------------------------

/// A width, length and top/bottom height block of JewelCraft's cutter dialog.
#[derive(Debug, Clone, Copy, Default)]
pub struct Dims {
    pub x: f64,
    pub y: f64,
    pub z1: f64,
    pub z2: f64,
}

/// Every parameter of JewelCraft's Add Cutter operator. Build one with [`CutterParams::preset`].
#[derive(Debug, Clone)]
pub struct CutterParams {
    pub cut: String,
    pub shape: Shape,
    pub detalization: usize,
    pub use_handle: bool,
    pub handle: Dims,
    pub handle_shift: f64,
    pub girdle: Dims,
    pub table_z: f64,
    pub use_hole: bool,
    pub hole: Dims,
    pub hole_shift: f64,
    pub culet_z: f64,
    pub culet_size: f64,
    pub seat_depth: f64,
    pub use_curve_seat: bool,
    pub curve_seat_profile: f64,
    pub curve_seat_segments: usize,
    pub curve_profile_factor: f64,
    pub curve_profile_segments: usize,
    pub bevel_corners_width: f64,
    pub bevel_corners_percent: f64,
    pub bevel_corners_segments: usize,
    pub bevel_corners_profile: f64,
    pub mul_1: f64,
    pub mul_2: f64,
    pub mul_3: f64,
}

impl CutterParams {
    /// JewelCraft's per-cut presets (`cutter_presets.init_presets`) for a gem of `dim`
    /// (`[width, length, depth]`).
    #[must_use]
    pub fn preset(cut_key: &str, dim: [f64; 3]) -> Self {
        let [gx, gy, gz] = dim;
        let mut p = CutterParams {
            cut: cut_key.to_string(),
            shape: shape_of(cut_key),
            detalization: 32,
            use_handle: true,
            handle: Dims { x: gx * 0.66, y: gy * 0.66, z1: gz * 1.5, z2: gz * 0.3 },
            handle_shift: 0.0,
            girdle: Dims { x: gx * 0.01, y: gy * 0.01, z1: gz * 0.05, z2: 0.0 },
            table_z: gz * 0.5,
            use_hole: true,
            hole: Dims { x: gx * 0.66, y: gy * 0.66, z1: gz * 0.4, z2: gz * 2.0 },
            hole_shift: 0.0,
            culet_z: gz * 0.8,
            culet_size: gy * 0.62,
            seat_depth: 0.0,
            use_curve_seat: false,
            curve_seat_profile: 0.5,
            curve_seat_segments: 15,
            curve_profile_factor: 0.0,
            curve_profile_segments: 10,
            bevel_corners_width: 0.0,
            bevel_corners_percent: 0.0,
            bevel_corners_segments: 1,
            bevel_corners_profile: 0.5,
            mul_1: 1.0,
            mul_2: 1.0,
            mul_3: 1.0,
        };
        match cut_key {
            "ROUND" => p.hole.z1 = gy * 0.2,
            "OVAL" => {
                p.detalization = 64;
                p.girdle.z1 = gz * 0.08;
                p.hole.z1 = gz * 0.25;
            }
            "CUSHION" => {
                p.handle.z2 = gz * 0.28;
                p.hole.z1 = gz * 0.3;
                p.hole.y = gy * 0.76;
                p.use_curve_seat = true;
                p.curve_seat_segments = 10;
                p.bevel_corners_percent = 48.0;
                p.bevel_corners_segments = 28;
                p.bevel_corners_profile = 0.72;
            }
            "PEAR" => {
                p.handle.z2 = gz * 0.35;
                p.girdle.z1 = gz * 0.08;
                p.hole.z1 = gz * 0.3;
                p.hole_shift = gy * 0.07;
                p.handle_shift = gy * 0.07;
                p.mul_1 = 1.82;
                p.mul_2 = 0.64;
                p.detalization = 64;
            }
            "MARQUISE" => {
                p.handle.z2 = gz * 0.32;
                p.girdle.z1 = gz * 0.08;
                p.hole.z1 = gz * 0.3;
                p.mul_1 = 0.47;
                p.mul_2 = 1.4;
                p.detalization = 64;
            }
            "PRINCESS" => p.handle.z2 = gz * 0.25,
            "BAGUETTE" => {
                p.handle.y = gy * 0.83;
                p.handle.z2 = gz * 0.35;
                p.girdle.z1 = gz * 0.08;
                p.hole.y = gy * 0.83;
                p.culet_z = gz * 0.7;
            }
            "SQUARE" => p.hole.y = gy * 0.68,
            "EMERALD" => {
                p.handle.y = gy * 0.75;
                p.handle.z2 = gz * 0.25;
                p.girdle.z1 = gz * 0.06;
                p.hole.y = gy * 0.77;
                p.culet_size = gy * 0.33;
                p.bevel_corners_width = gy * 0.093;
            }
            "ASSCHER" => p.bevel_corners_percent = 18.0,
            "RADIANT" => {
                p.handle.z2 = gz * 0.25;
                p.bevel_corners_percent = 15.0;
            }
            "FLANDERS" => {
                p.handle.y = gy * 0.75;
                p.bevel_corners_percent = 22.0;
            }
            "OCTAGON" => {
                p.girdle.z1 = gz * 0.08;
                p.bevel_corners_percent = 29.3;
            }
            "HEART" => {
                p.handle.z2 = gz * 0.35;
                p.girdle.z1 = gz * 0.08;
                p.hole_shift = gy * 0.03;
                p.handle_shift = gy * 0.03;
                p.mul_1 = 0.54;
                p.mul_2 = 0.45;
                p.mul_3 = gz * 0.3;
                p.detalization = 64;
            }
            "TRILLION" => {
                p.handle.y = gy * 0.6;
                p.handle.x = gx * 0.6;
                p.handle.z2 = gz * 0.28;
                p.girdle.z1 = gz * 0.1;
                p.girdle.y = -gy * 0.1;
                p.girdle.x = gx * 0.005;
                p.hole.z1 = gz * 0.28;
                p.curve_profile_factor = 0.38;
                p.curve_profile_segments = 30;
            }
            "TRILLIANT" => {
                p.handle.y = gy * 0.8;
                p.handle.x = gx * 0.8;
                p.handle.z2 = gz * 0.4;
                p.girdle.z1 = gz * 0.1;
                p.girdle.y = gy * 0.12;
                p.girdle.x = gx * 0.11;
                p.hole.z1 = gz * 0.34;
                p.curve_profile_factor = 0.1;
                p.bevel_corners_percent = 18.0;
                p.bevel_corners_segments = 10;
            }
            "TRIANGLE" => {
                p.handle.y = gy * 0.6;
                p.handle.x = gx * 0.6;
                p.girdle.z1 = gz * 0.1;
                p.hole.y = gy * 0.7;
                p.hole.x = gx * 0.7;
            }
            _ => {}
        }
        p
    }

    /// Turn the handle off, as JewelCraft does: the girdle top moves up to the table.
    pub fn set_handle(&mut self, on: bool) {
        if on != self.use_handle {
            self.use_handle = on;
            std::mem::swap(&mut self.girdle.z1, &mut self.table_z);
        }
    }

    /// Turn the hole off, as JewelCraft does: the seat closes at the culet.
    pub fn set_hole(&mut self, on: bool) {
        if on != self.use_hole {
            self.use_hole = on;
            std::mem::swap(&mut self.hole.z1, &mut self.culet_z);
            std::mem::swap(&mut self.hole.y, &mut self.culet_size);
        }
    }
}

/// One cross-section block: half width `x`, half length `y` (full length for triangles), top `z`
/// and bottom `w`, as JewelCraft's `Vector((x, y, z, w))`.
#[derive(Debug, Clone, Copy)]
struct Sec {
    x: f64,
    y: f64,
    z: f64,
    w: f64,
}

/// The cross-section outline generator for one cut (`add_cutter/profiles`).
struct Profile<'a> {
    p: &'a CutterParams,
    fantasy: Vec<Vec3>,
}

impl<'a> Profile<'a> {
    fn new(p: &'a CutterParams) -> Self {
        let fantasy = if p.shape == Shape::Fantasy {
            let d = p.detalization;
            match p.cut.as_str() {
                "MARQUISE" => marquise(d, p.mul_1, p.mul_2),
                "PEAR" => pear(d, p.mul_1, p.mul_2),
                "HEART" => heart(d, p.mul_1, p.mul_2, p.mul_3),
                _ => oval(d),
            }
        } else {
            Vec::new()
        };
        Profile { p, fantasy }
    }

    /// Outline at height `z` for section size `s`, shifted by `shift` along Y (fantasy cuts only).
    /// `z_of` gives each point's height from its template z (only the heart's girdle uses it).
    fn outline(&self, s: Sec, z: f64, shift: f64, z_of: Option<&dyn Fn(f64) -> f64>) -> Vec<Vec3> {
        let p = self.p;
        match p.shape {
            Shape::Round => {
                let n = p.detalization;
                let a = TAU / n as f64;
                (0..n)
                    .map(|i| v(-(i as f64 * a).sin() * s.y, (i as f64 * a).cos() * s.y, z))
                    .collect()
            }
            Shape::Fantasy => self
                .fantasy
                .iter()
                .map(|c| v(c.x * s.x, c.y * s.y + shift, z_of.map_or(z, |f| f(c.z))))
                .collect(),
            Shape::Rectangle | Shape::Square => {
                let rect = vec![v(s.x, s.y, z), v(-s.x, s.y, z), v(-s.x, -s.y, z), v(s.x, -s.y, z)];
                let w = if p.shape == Shape::Rectangle {
                    BevelWidth::Offset(p.bevel_corners_width)
                } else {
                    BevelWidth::Percent(p.bevel_corners_percent)
                };
                let has = match w {
                    BevelWidth::Offset(x) | BevelWidth::Percent(x) => x > 0.0,
                };
                if has {
                    bevel_polygon(&rect, w, p.bevel_corners_segments, p.bevel_corners_profile)
                } else {
                    rect
                }
            }
            Shape::Triangle => self.triangle(s, z),
        }
    }

    fn triangle(&self, s: Sec, z: f64) -> Vec<Vec3> {
        let p = self.p;
        let tri = [v(s.x, s.y / 3.0, 0.0), v(-s.x, s.y / 3.0, 0.0), v(0.0, -s.y / 1.5, 0.0)];
        if p.bevel_corners_percent <= 0.0 && p.curve_profile_factor <= 0.0 {
            return tri.iter().map(|q| v(q.x, q.y, z)).collect();
        }
        // Corners: (points of the corner arc). Edges between consecutive corners get subdivided.
        let corners: Vec<Vec<Vec3>> = if p.bevel_corners_percent > 0.0 {
            (0..3)
                .map(|i| {
                    let c = tri[i];
                    let (pr, nx) = (tri[(i + 2) % 3], tri[(i + 1) % 3]);
                    let k = p.bevel_corners_percent / 100.0;
                    profile_between(
                        c + (pr - c) * k,
                        c,
                        c + (nx - c) * k,
                        p.bevel_corners_segments,
                        p.bevel_corners_profile,
                    )
                })
                .collect()
        } else {
            tri.iter().map(|&c| vec![c]).collect()
        };
        let mut out = Vec::new();
        for i in 0..3 {
            out.extend_from_slice(&corners[i]);
            if p.curve_profile_factor > 0.0 {
                let a = *corners[i].last().unwrap();
                let b = corners[(i + 1) % 3][0];
                // Loose wire vertices: Blender's normal is the normalized position.
                let (na, nb) = (a.normalized(), b.normalized());
                let cuts = p.curve_profile_segments;
                for k in 0..cuts {
                    let perc = (k + 1) as f64 / (cuts + 1) as f64;
                    out.push(smooth_subdiv_point(a, na, b, nb, perc, p.curve_profile_factor));
                }
            }
        }
        out.into_iter().map(|q| v(q.x, q.y, z)).collect()
    }
}

fn oval(d: usize) -> Vec<Vec3> {
    let a = -TAU / d as f64;
    (0..d)
        .map(|i| v((i as f64 * a).sin(), (i as f64 * a).cos(), 0.0))
        .collect()
}

fn marquise(d: usize, mul_1: f64, mul_2: f64) -> Vec<Vec3> {
    let res = d / 4 + 1;
    let a = FRAC_PI_2 / (res - 1) as f64;
    let (mut m1, mut m2) = (1.0, 1.0);
    let mut vs = Vec::new();
    for i in 0..res {
        let x = (i as f64 * a).sin();
        let y = (i as f64 * a).cos() * m1;
        vs.push(v(-x, y, 0.0));
        m1 *= (mul_1 * m2 - 1.0) / res as f64 + 1.0;
        m2 *= mul_2 / res as f64 + 1.0;
    }
    let q: Vec<Vec3> = vs.clone();
    for c in q[..q.len() - 1].iter().rev() {
        vs.push(v(c.x, -c.y, c.z));
    }
    // reversed(vs[1:-1]) of the full list so far, mirrored in x
    let full = vs.clone();
    for c in full[1..full.len() - 1].iter().rev() {
        vs.push(v(-c.x, c.y, c.z));
    }
    vs
}

fn pear(d: usize, mul_1: f64, mul_2: f64) -> Vec<Vec3> {
    let res = d + 1;
    let a = PI / (res - 1) as f64;
    let mut vs = Vec::new();
    for i in 0..res {
        let x = (i as f64 * a).sin() * (((res - i) as f64 / res as f64) * mul_1).powf(mul_2);
        let y = (i as f64 * a).cos();
        vs.push(v(-x, y, 0.0));
    }
    let full = vs.clone();
    for c in full[1..full.len() - 1].iter().rev() {
        vs.push(v(-c.x, c.y, c.z));
    }
    vs
}

fn heart(d: usize, mul_1: f64, mul_2: f64, mul_3: f64) -> Vec<Vec3> {
    let res = d + 1;
    let a = PI / (res - 1) as f64;
    let mut vs: Vec<[f64; 3]> = Vec::new();
    let mut z = -mul_3;
    let mut m1 = -mul_1;
    let basis1 = res as f64 / 5.0;
    let basis2 = res as f64 / 12.0;
    for i in 0..res {
        let x = (i as f64 * a).sin();
        let y = (i as f64 * a).cos() + m1 + 0.2;
        vs.push([-x, y, z]);
        if m1 < 0.0 {
            m1 -= m1 / basis1;
        }
        if z < 0.0 {
            z -= z / basis2;
        }
    }
    let mut m2 = -mul_2;
    let basis = res as f64 / 4.0;
    for co in vs.iter_mut().rev() {
        if m2 < 0.0 {
            co[1] += m2;
            m2 -= m2 / basis;
        }
    }
    let full = vs.clone();
    for c in full[1..full.len() - 1].iter().rev() {
        vs.push([-c[0], c[1], c[2]]);
    }
    vs.into_iter().map(|c| v(c[0], c[1], c[2])).collect()
}

/// Cutter mesh in the gem's local frame, millimetres (port of `cutter_mesh.get`).
fn cutter_raw(p: &CutterParams, gem_dim: [f64; 3]) -> Raw {
    let [gx, gy, gz] = gem_dim;
    let seat_depth = gz * p.seat_depth;
    let mut handle = Sec { x: p.handle.x / 2.0, y: p.handle.y / 2.0, z: p.handle.z1, w: p.handle.z2 };
    let mut girdle = Sec {
        x: gx / 2.0 + p.girdle.x,
        y: gy / 2.0 + p.girdle.y,
        z: p.girdle.z1,
        w: -p.girdle.z2 - seat_depth,
    };
    let mut hole = Sec {
        x: p.hole.x / 2.0,
        y: p.hole.y / 2.0,
        z: -p.hole.z1 - seat_depth,
        w: -p.hole.z2,
    };
    match p.shape {
        Shape::Square => {
            handle.x = handle.y;
            girdle.x = girdle.y;
            hole.x = hole.y;
        }
        Shape::Triangle => {
            handle.y = p.handle.y;
            girdle.y = gy + p.girdle.y;
            hole.y = p.hole.y;
        }
        _ => {}
    }
    if p.shape == Shape::Rectangle || matches!(p.cut.as_str(), "OVAL" | "MARQUISE" | "PEAR") {
        girdle.x = gx / 2.0 + p.girdle.y;
    }
    let (handle_ofs, hole_ofs) = if matches!(p.cut.as_str(), "PEAR" | "HEART") {
        (p.handle_shift, p.hole_shift)
    } else {
        (0.0, 0.0)
    };
    let culet = if p.cut == "PEAR" {
        v(0.0, gy / 4.0 - p.hole_shift, hole.z)
    } else {
        v(0.0, 0.0, hole.z)
    };

    let prof = Profile::new(p);
    let mut st = Stack::default();
    if p.use_handle {
        st.push(prof.outline(handle, handle.z, handle_ofs, None));
        st.push(prof.outline(handle, handle.w, handle_ofs, None));
    }
    st.push(prof.outline(girdle, girdle.z, 0.0, None));
    if p.cut == "HEART" {
        let w = girdle.w;
        st.push(prof.outline(girdle, w, 0.0, Some(&move |cz| cz - w)));
    } else {
        st.push(prof.outline(girdle, girdle.w, 0.0, None));
    }
    // Seat below the girdle: corner loop for the curved seat, then hole / culet / ridge.
    let girdle_bottom = st.loops.last().cloned().unwrap_or_default();
    let corner_z = (girdle.w + hole.z) / 2.0 * 1.4;
    let corner: Vec<Vec3> = girdle_bottom.iter().map(|q| v(q.x, q.y, corner_z)).collect();
    let mut below: Vec<Vec<Vec3>> = Vec::new();
    let seat_ring = if p.use_curve_seat { &corner } else { &girdle_bottom };
    if p.use_hole {
        below.push(prof.outline(hole, hole.z, hole_ofs, None));
        below.push(prof.outline(hole, hole.w, hole_ofs, None));
    } else if p.shape == Shape::Rectangle {
        // add_seat_rect: scale the ring toward the centre line and collapse each long side to
        // one point, leaving a ridge.
        let sy = hole.y / if girdle.y != 0.0 { girdle.y } else { hole.y };
        let ring: Vec<Vec3> = seat_ring.iter().map(|q| v(q.x, q.y * sy, hole.z)).collect();
        // bmesh.ops.collapse merges each edge net to the mean of its edge midpoints.
        let avg = |pos: bool| {
            let side = |q: &Vec3| if pos { q.y > 0.0 } else { q.y < 0.0 };
            let n = ring.len();
            let mids: Vec<Vec3> = (0..n)
                .filter(|&i| side(&ring[i]) && side(&ring[(i + 1) % n]))
                .map(|i| (ring[i] + ring[(i + 1) % n]) * 0.5)
                .collect();
            let s = mids.iter().fold(Vec3::ZERO, |acc, q| acc + *q);
            s * (1.0 / mids.len().max(1) as f64)
        };
        let (top, bot) = (avg(true), avg(false));
        below.push(
            ring.iter()
                .map(|q| if q.y > 0.0 { top } else if q.y < 0.0 { bot } else { *q })
                .collect(),
        );
    } else {
        below.push(vec![culet]);
    }
    if p.use_curve_seat {
        // Bevel the corner ring at 100%: a profile from the girdle bottom down to the next loop.
        let next = &below[0];
        let segs = p.curve_seat_segments.max(1);
        let mut rings: Vec<Vec<Vec3>> = vec![Vec::new(); segs.saturating_sub(1)];
        for (i, c) in corner.iter().enumerate() {
            let a = girdle_bottom[i];
            let b = if next.len() == 1 { next[0] } else { next[i] };
            let pts = profile_between(a, *c, b, segs, p.curve_seat_profile);
            for (k, ring) in rings.iter_mut().enumerate() {
                ring.push(pts[k + 1]);
            }
        }
        for r in rings {
            st.push(r);
        }
    }
    for l in below {
        st.push(l);
    }
    // Keep every loop counter-clockwise (the bridging and cap winding assume it).
    if let Some(l) = st.loops.iter().find(|l| l.len() > 2) {
        if signed_area_xy(l) < 0.0 {
            for l in &mut st.loops {
                l.reverse();
            }
        }
    }
    st.build()
}

// ---------------------------------------------------------------------------------------------
// Prongs
// ---------------------------------------------------------------------------------------------

/// Every parameter of JewelCraft's Add Prongs operator (lengths in mm, angles in radians).
#[derive(Debug, Clone)]
pub struct ProngParams {
    pub number: usize,
    pub diameter: f64,
    pub z1: f64,
    pub z2: f64,
    pub position: f64,
    /// Percent of the prong diameter that sinks into the gem's girdle.
    pub intersection: f64,
    pub alignment: f64,
    pub use_symmetry: bool,
    pub symmetry_pivot: f64,
    pub bump_scale: f64,
    pub taper: f64,
    pub detalization: usize,
}

impl ProngParams {
    /// JewelCraft's presets (`prongs_presets.init_presets`) for a gem `dim` in mm.
    #[must_use]
    pub fn preset(cut_key: &str, dim: [f64; 3]) -> Self {
        let [gx, gy, _] = dim;
        let mut p = ProngParams {
            number: 2,
            diameter: 0.4 * gy,
            z1: 0.15 * gy,
            z2: 0.3 * gy,
            position: 45f64.to_radians(),
            intersection: 0.0,
            alignment: 0.0,
            use_symmetry: true,
            symmetry_pivot: 0.0,
            bump_scale: 0.5,
            taper: 0.0,
            detalization: 32,
        };
        if gy >= 2.5 {
            p.diameter = 0.8;
        } else if gy >= 1.7 {
            p.diameter = 0.7;
        } else if gy >= 1.5 {
            p.diameter = 0.6;
        } else if gy >= 1.2 {
            p.diameter = 0.5;
        } else if gy >= 1.0 {
            p.diameter = 0.4;
        }
        let shape = shape_of(cut_key);
        if shape == Shape::Round {
            p.number = 1;
            p.position = 60f64.to_radians();
        } else if shape == Shape::Triangle || cut_key == "HEART" {
            p.number = 3;
            p.position = 60f64.to_radians();
            p.intersection = 0.0;
            p.alignment = 10f64.to_radians();
            p.use_symmetry = false;
        } else if shape == Shape::Square {
            p.intersection = if cut_key == "OCTAGON" { 0.0 } else { -20.0 };
        } else if shape == Shape::Rectangle {
            p.number = 2;
            p.position = 36f64.to_radians();
            p.intersection = -20.0;
            p.use_symmetry = true;
            if cut_key == "BAGUETTE" {
                p.position = 29f64.to_radians();
                p.intersection = -10.0;
            }
        } else if shape == Shape::Fantasy {
            p.diameter = 0.28 * gx;
            p.z1 = 0.15 * gx;
            p.z2 = 0.3 * gx;
            match cut_key {
                "OVAL" => {
                    p.position = 30f64.to_radians();
                    p.intersection = 40.0;
                }
                "PEAR" => {
                    p.number = 1;
                    p.position = 50f64.to_radians();
                    p.intersection = 40.0;
                    p.symmetry_pivot = (-90f64).to_radians();
                }
                "MARQUISE" => {
                    p.position = 16f64.to_radians();
                    p.intersection = 70.0;
                }
                _ => {}
            }
        }
        p
    }
}

fn circle_ccw(r: f64, z: f64, n: usize) -> Vec<Vec3> {
    // JewelCraft's prong circle points, listed counter-clockwise.
    let a = TAU / n as f64;
    (0..n)
        .map(|i| {
            let t = -(i as f64) * a;
            v(t.sin() * r, t.cos() * r, z)
        })
        .collect()
}

fn rot_x(p: Vec3, a: f64) -> Vec3 {
    let (s, c) = a.sin_cos();
    v(p.x, p.y * c - p.z * s, p.y * s + p.z * c)
}

fn rot_z(p: Vec3, a: f64) -> Vec3 {
    let (s, c) = a.sin_cos();
    v(p.x * c - p.y * s, p.x * s + p.y * c, p.z)
}

/// One prong at the origin (port of `create_prong`).
fn prong_raw(p: &ProngParams) -> Raw {
    let r = p.diameter / 2.0;
    let n = p.detalization.max(3);
    let mut st = Stack::default();
    if p.bump_scale != 0.0 {
        let res = n.max(4) / 4 + 1;
        let a = FRAC_PI_2 / (res - 1) as f64;
        st.push(vec![v(0.0, 0.0, r * p.bump_scale + p.z1)]);
        for i in 1..res {
            let t = i as f64 * a;
            st.push(circle_ccw(t.sin() * r, t.cos() * r * p.bump_scale + p.z1, n));
        }
    } else {
        st.push(circle_ccw(r, p.z1, n));
    }
    st.push(circle_ccw(r * (p.taper + 1.0), -p.z2, n));
    st.build()
}

/// All prongs of one gem in its local frame, mm (port of `prongs_mesh.get`).
fn prongs_raw(p: &ProngParams, gem_size: f64) -> Vec<Raw> {
    let prong_rad = p.diameter / 2.0;
    let pos_offset = (gem_size / 2.0 + prong_rad) - (p.diameter * (p.intersection / 100.0));
    let mut base = prong_raw(p);
    base.transform(
        |q| rot_z(rot_x(q, -p.alignment) + v(0.0, pos_offset, 0.0), -p.position),
        false,
    );
    let mut out = vec![base.clone()];
    let copies = p.number.max(1) - 1;
    if copies > 0 {
        let step = TAU - TAU / p.number as f64;
        let mut angle = step;
        for _ in 0..copies {
            let mut c = base.clone();
            let a = angle;
            c.transform(|q| rot_z(q, a), false);
            out.push(c);
            angle += step;
        }
    }
    if p.use_symmetry {
        let mirrored: Vec<Raw> = out
            .iter()
            .map(|r| {
                let mut c = r.clone();
                c.transform(|q| v(q.x, -q.y, q.z), true);
                c
            })
            .collect();
        out.extend(mirrored);
        if p.symmetry_pivot != 0.0 {
            for r in &mut out {
                r.transform(|q| rot_z(q, -p.symmetry_pivot), false);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Placement on gems
// ---------------------------------------------------------------------------------------------

/// Orthonormal gem frame `(x, y, z)` that keeps the gem's handedness, and whether it is mirrored.
fn gem_frame(g: &GemInstance) -> ([Vec3; 3], bool) {
    let z = g.axes[2].normalized();
    let mut x = g.axes[0] - z * z.dot(g.axes[0]);
    if x.len_sq() < 1e-24 {
        x = if z.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        x = x - z * z.dot(x);
    }
    let x = x.normalized();
    let y_rh = z.cross(x);
    let mirrored = g.axes[1].dot(y_rh) < 0.0;
    ([x, if mirrored { -y_rh } else { y_rh }, z], mirrored)
}

fn place(raw: &mut Raw, g: &GemInstance, unit_per_mm: f64) {
    let ([ex, ey, ez], mirrored) = gem_frame(g);
    let o = g.origin;
    raw.transform(
        |q| o + (ex * q.x + ey * q.y + ez * q.z) * unit_per_mm,
        mirrored,
    );
}

/// Union a set of solids: disjoint ones are appended, touching ones go through boolean union.
fn combine(parts: Vec<PolyMesh>, op_id: u32) -> Result<PolyMesh, String> {
    let mut out = PolyMesh::new();
    let mut boxes: Vec<crate::math::Aabb> = Vec::new();
    for m in parts {
        let bb = m.aabb();
        if out.faces.is_empty() {
            out = m;
        } else if boxes.iter().any(|b| b.overlaps(&bb, 1e-6)) {
            out = boolean_op(&out, &m, BoolOp::Union, None, op_id)?;
        } else {
            out.append_mesh(&m);
        }
        boxes.push(bb);
    }
    Ok(out)
}

/// Gem `[width, length, depth]` in mm, rounded to 0.01 mm like JewelCraft groups gems.
fn dims_mm(g: &GemInstance, mm_per_unit: f64) -> [f64; 3] {
    g.size_mm(mm_per_unit)
}

/// Cutters for every gem in `gems` (model units), with `edit` applied to each gem's preset.
///
/// # Errors
/// Boolean failures while merging overlapping cutters.
pub fn make_cutters(
    gems: &[GemInstance],
    mm_per_unit: f64,
    edit: &dyn Fn(&mut CutterParams, [f64; 3]),
    op_id: u32,
) -> Result<PolyMesh, String> {
    let mut parts = Vec::with_capacity(gems.len());
    for g in gems {
        let d = dims_mm(g, mm_per_unit);
        let mut p = CutterParams::preset(&g.cut, d);
        edit(&mut p, d);
        let mut raw = cutter_raw(&p, d);
        place(&mut raw, g, 1.0 / mm_per_unit);
        parts.push(raw.into_mesh(1e-5 / mm_per_unit, op_id));
    }
    combine(parts, op_id)
}

/// Prongs for every gem in `gems` (model units), with `edit` applied to each gem's preset.
///
/// # Errors
/// Boolean failures while merging overlapping prongs.
pub fn make_prongs(
    gems: &[GemInstance],
    mm_per_unit: f64,
    edit: &dyn Fn(&mut ProngParams, [f64; 3]),
    op_id: u32,
) -> Result<PolyMesh, String> {
    let mut parts = Vec::new();
    for g in gems {
        let d = dims_mm(g, mm_per_unit);
        let mut p = ProngParams::preset(&g.cut, d);
        edit(&mut p, d);
        for mut raw in prongs_raw(&p, d[1]) {
            place(&mut raw, g, 1.0 / mm_per_unit);
            parts.push(raw.into_mesh(1e-5 / mm_per_unit, op_id));
        }
    }
    combine(parts, op_id)
}

#[doc(hidden)]
/// Local-frame cutter for reference tests: `(verts, faces)` in mm.
#[must_use]
pub fn cutter_local(p: &CutterParams, gem_dim: [f64; 3]) -> PolyMesh {
    cutter_raw(p, gem_dim).into_mesh(1e-5, 0)
}

#[doc(hidden)]
/// Local-frame prongs for reference tests, mm.
#[must_use]
pub fn prongs_local(p: &ProngParams, gem_size: f64) -> PolyMesh {
    let mut all = Raw::default();
    for r in prongs_raw(p, gem_size) {
        all.append(&r);
    }
    all.into_mesh(1e-5, 0)
}

#[doc(hidden)]
#[must_use]
pub fn known_cut(cut_key: &str) -> bool {
    find_cut(cut_key).is_some()
}

// ---------------------------------------------------------------------------------------------
// Microprong cutters (side and between), port of `add_microprong`
// ---------------------------------------------------------------------------------------------

/// Parameters of JewelCraft's Add Microprong Cutter operator (lengths in mm, angles in radians,
/// bevels in percent). Side sizes are for the first gem and scale with each gem's length.
#[derive(Debug, Clone)]
pub struct MicroprongParams {
    pub use_between: bool,
    pub use_side: bool,
    pub between_x: f64,
    pub between_y: f64,
    pub between_z1: f64,
    pub between_z2: f64,
    pub between_loc_z: f64,
    pub side_x: f64,
    pub side_y: f64,
    pub side_z1: f64,
    pub side_z2: f64,
    pub side_loc_z: f64,
    pub rot_x: f64,
    pub rot_z: f64,
    pub bevel_top: f64,
    pub bevel_btm: f64,
    pub bevel_wedge: f64,
    pub bevel_segments: usize,
    /// Gems form a closed loop: add a cutter between the last and first gem instead of end caps.
    pub closed: bool,
    /// Channel cutter (a round tube along the path under the gems); only with a path.
    pub use_channel: bool,
    pub channel_diameter: f64,
    pub channel_loc_z: f64,
}

impl MicroprongParams {
    /// JewelCraft's defaults for a first gem of length `active_y` mm.
    #[must_use]
    pub fn preset(active_y: f64) -> Self {
        MicroprongParams {
            use_between: true,
            use_side: true,
            between_x: 0.3,
            between_y: 2.0,
            between_z1: 0.5,
            between_z2: 0.3,
            between_loc_z: 0.0,
            side_x: active_y * 0.5,
            side_y: 2.0,
            side_z1: 0.5,
            side_z2: 0.0,
            side_loc_z: 0.0,
            rot_x: 0.0,
            rot_z: 0.0,
            bevel_top: 0.0,
            bevel_btm: 50.0,
            bevel_wedge: 0.0,
            bevel_segments: 10,
            closed: false,
            use_channel: true,
            channel_diameter: active_y * 0.5,
            channel_loc_z: 0.0,
        }
    }
}

/// Vertex bevel of selected polygon corners (Blender edge bevel on a prism's long edges, seen in
/// cross-section). `tags` follow the polygon so later bevels can find their corners.
fn bevel_corners(
    poly: &[(Vec3, Option<usize>)],
    which: &[usize],
    width: BevelWidth,
    segments: usize,
) -> Vec<(Vec3, Option<usize>)> {
    let n = poly.len();
    let mut out = Vec::new();
    for i in 0..n {
        let (c, tag) = poly[i];
        if !tag.is_some_and(|t| which.contains(&t)) {
            out.push((c, tag));
            continue;
        }
        let (p, nx) = (poly[(i + n - 1) % n].0, poly[(i + 1) % n].0);
        let (kp, kn) = match width {
            BevelWidth::Percent(pc) => (pc / 100.0, pc / 100.0),
            BevelWidth::Offset(w) => (w / (p - c).len().max(1e-12), w / (nx - c).len().max(1e-12)),
        };
        for q in profile_between(c + (p - c) * kp, c, c + (nx - c) * kn, segments, 0.5) {
            out.push((q, None));
        }
    }
    out
}

/// A prism with cross-section `profile` (points `(x, 0, z)`) running from `y = +half` to `-half`.
fn prism_xz(profile: &[Vec3], half: f64) -> Raw {
    let mut loop2: Vec<Vec3> = profile.iter().map(|q| v(q.x, q.z, 0.0)).collect();
    if signed_area_xy(&loop2) < 0.0 {
        loop2.reverse();
    }
    let mut st = Stack::default();
    st.push(loop2.iter().map(|q| v(q.x, q.y, half)).collect());
    st.push(loop2.iter().map(|q| v(q.x, q.y, -half)).collect());
    let mut raw = st.build();
    // (x, z, y) -> (x, y, z) swaps two axes: mirror, so the winding flips.
    raw.transform(|q| v(q.x, q.z, q.y), true);
    raw
}

/// Side microprong cutter in the first gem's local frame (port of `microprong_side.add`).
fn side_cutter_raw(p: &MicroprongParams) -> Raw {
    let x = p.side_x / 2.0;
    let pts = [
        v(x, 0.0, x + p.side_z1),
        v(x, 0.0, -x),
        v(0.0, 0.0, -x - p.side_z2),
        v(-x, 0.0, -x),
        v(-x, 0.0, x + p.side_z1),
    ];
    let mut poly: Vec<(Vec3, Option<usize>)> = pts.iter().enumerate().map(|(i, &q)| (q, Some(i))).collect();
    let seg = p.bevel_segments.max(1);
    if p.bevel_top > 0.0 {
        poly = bevel_corners(&poly, &[0, 4], BevelWidth::Offset(p.bevel_top / 100.0 * p.side_x), seg);
    }
    if p.bevel_btm > 0.0 {
        poly = bevel_corners(&poly, &[1, 3], BevelWidth::Offset(p.bevel_btm / 100.0 * p.side_x), seg);
    }
    if p.bevel_wedge > 0.0 && p.side_z2 != 0.0 {
        poly = bevel_corners(&poly, &[2], BevelWidth::Percent(p.bevel_wedge), seg);
    }
    let profile: Vec<Vec3> = weld_cycle(poly.into_iter().map(|(q, _)| q).collect(), 1e-4);
    prism_xz(&profile, p.side_y / 2.0)
}

/// Drop consecutive points closer than `eps` (Blender's remove_doubles on a bevelled outline).
fn weld_cycle(pts: Vec<Vec3>, eps: f64) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::with_capacity(pts.len());
    for q in pts {
        if out.last().is_none_or(|l: &Vec3| (*l - q).len() > eps) {
            out.push(q);
        }
    }
    while out.len() > 1 && (out[0] - out[out.len() - 1]).len() <= eps {
        out.pop();
    }
    out
}

/// Between-gems microprong cutter, local frame with X along the row (port of
/// `microprong_between.add`).
fn between_cutter_raw(p: &MicroprongParams) -> Raw {
    let x = p.between_x / 2.0;
    let pts = [
        v(x, 0.0, p.between_z1),
        v(x, 0.0, 0.0),
        v(0.0, 0.0, -p.between_z2),
        v(-x, 0.0, 0.0),
        v(-x, 0.0, p.between_z1),
    ];
    prism_xz(&pts, p.between_y / 2.0)
}

/// `Rx(rot_x) @ Rz(rot_z) @ T(0, 0, loc_z)`, as JewelCraft's `prepare_object` builds the basis.
fn microprong_local(raw: &mut Raw, p: &MicroprongParams, loc_z: f64, scale: f64) {
    raw.transform(
        |q| rot_x(rot_z(q * scale + v(0.0, 0.0, loc_z), p.rot_z), p.rot_x),
        false,
    );
}

/// Side cutters, one per gem, scaled by gem length relative to the active (first) gem.
fn side_parts(gems: &[GemInstance], p: &MicroprongParams, mm_per_unit: f64, active_y: f64, op_id: u32) -> Vec<PolyMesh> {
    let to_unit = 1.0 / mm_per_unit;
    let mut parts = Vec::new();
    if p.use_side {
        let side = side_cutter_raw(p);
        for g in gems {
            let k = g.size_mm(mm_per_unit)[1] / active_y.max(1e-12);
            let mut raw = side.clone();
            microprong_local(&mut raw, p, p.side_loc_z, k);
            place(&mut raw, g, to_unit);
            parts.push(raw.into_mesh(1e-5 * to_unit, op_id));
        }
    }
    parts
}

/// Arc-length fractions and lengths of gems along `path`, in path order. On a closed path the
/// sequence starts after the widest gap, so a row across the seam stays in order.
fn gems_on_path(gems: &[GemInstance], path: &Path) -> Vec<(f64, f64)> {
    let mut row: Vec<(f64, f64)> = gems
        .iter()
        .map(|g| {
            let mut f = path.project(g.origin);
            if path.closed && f > 1.0 - 1e-9 {
                f = 0.0;
            }
            (f, g.dims()[1])
        })
        .collect();
    row.sort_by(|a, b| a.0.total_cmp(&b.0));
    if path.closed && row.len() > 1 {
        let n = row.len();
        let (mut widest, mut at) = (1.0 + row[0].0 - row[n - 1].0, 0);
        for i in 1..n {
            let gap = row[i].0 - row[i - 1].0;
            if gap > widest + 1e-9 {
                widest = gap;
                at = i;
            }
        }
        row.rotate_left(at);
        for r in &mut row[n - at..] {
            r.0 += 1.0;
        }
        if at > 0 {
            for r in &mut row {
                r.0 -= 1.0;
            }
        }
    }
    row
}

/// Microprong cutters for gems laid along `path` (port of JewelCraft's Microprong Cutter on a
/// Follow Path row): side cutters on every gem, between cutters at the middle of each gap along
/// the path (with end caps, or a closing cutter when the row closes the loop), and a channel: a
/// round tube along the path from the first to the last between cutter.
///
/// # Errors
/// Boolean failures while merging touching cutters.
pub fn make_microprongs_on_path(
    gems: &[GemInstance],
    path: &Path,
    mm_per_unit: f64,
    edit: &dyn Fn(&mut MicroprongParams),
    op_id: u32,
) -> Result<PolyMesh, String> {
    let (mut parts, between, channel) = microprongs_on_path_parts(gems, path, mm_per_unit, edit, op_id);
    parts.extend(between);
    parts.extend(channel);
    combine(parts, op_id)
}

/// Side, between and channel cutters of [`make_microprongs_on_path`], before merging.
#[doc(hidden)]
#[must_use]
pub fn microprongs_on_path_parts(
    gems: &[GemInstance],
    path: &Path,
    mm_per_unit: f64,
    edit: &dyn Fn(&mut MicroprongParams),
    op_id: u32,
) -> (Vec<PolyMesh>, Vec<PolyMesh>, Option<PolyMesh>) {
    let Some(first) = gems.first() else {
        return (Vec::new(), Vec::new(), None);
    };
    let active_y = first.size_mm(mm_per_unit)[1];
    let mut p = MicroprongParams::preset(active_y);
    edit(&mut p);
    let to_unit = 1.0 / mm_per_unit;
    let row = gems_on_path(gems, path);
    // Side cutters ride the path frame at each gem (JewelCraft parents them to the gem but
    // cancels the gem's own tilt), with the microprong's tilt, rotation and offset on top.
    let mut sides = Vec::new();
    if p.use_side {
        let side = side_cutter_raw(&p);
        for &(f, size) in &row {
            let k = size * mm_per_unit / active_y.max(1e-12);
            let fr = path.frame(f);
            let (x, y, z) = (fr.x, fr.y(), fr.z);
            let mut raw = side.clone();
            microprong_local(&mut raw, &p, p.side_loc_z, k);
            raw.transform(|q| fr.pos + (x * q.x + y * q.y + z * q.z) * to_unit, false);
            sides.push(raw.into_mesh(1e-5 * to_unit, op_id));
        }
    }
    let mut betweens = Vec::new();
    let mut channel = None;
    let n = row.len();
    if n > 1 {
        let len = path.length();
        let closed_distribution = (row[1].0 - row[0].0 + row[n - 1].0 - 1.0 - row[0].0).abs() < 1e-3;
        let cyclic = path.closed && (p.closed || closed_distribution);
        let (mut start, mut end) = (row[0].0, row[n - 1].0);
        if p.use_between {
            let mut obs = row.clone();
            if cyclic {
                obs.push((row[0].0 + 1.0, row[0].1));
            } else {
                obs.insert(0, (2.0 * row[0].0 - row[1].0, row[0].1));
                obs.push((2.0 * row[n - 1].0 - row[n - 2].0, row[n - 1].1));
            }
            let between = between_cutter_raw(&p);
            for (k, w) in obs.windows(2).enumerate() {
                let ((f1, s1), (f2, s2)) = (w[0], w[1]);
                let mid = (f1 + f2) / 2.0 + (s1 - s2) / (4.0 * len);
                if k == 0 {
                    start = mid;
                }
                end = mid;
                let fr = path.frame(mid);
                let (x, y, z) = (fr.x, fr.y(), fr.z);
                let mut raw = between.clone();
                microprong_local(&mut raw, &p, p.between_loc_z, 1.0);
                raw.transform(|q| fr.pos + (x * q.x + y * q.y + z * q.z) * to_unit, false);
                betweens.push(raw.into_mesh(1e-5 * to_unit, op_id));
            }
        }
        if p.use_channel && p.channel_diameter > 0.0 {
            channel = Some(channel_mesh(path, start, end, cyclic, &p, to_unit, op_id));
        }
    }
    (sides, betweens, channel)
}

/// Round tube along the path between fractions `t0` and `t1` (the whole loop when `cyclic`),
/// lifted by the channel offset along the path's up direction.
fn channel_mesh(path: &Path, t0: f64, t1: f64, cyclic: bool, p: &MicroprongParams, to_unit: f64, op_id: u32) -> PolyMesh {
    let r = p.channel_diameter / 2.0 * to_unit;
    let lift = (p.channel_loc_z - 0.01) * to_unit;
    let segs = 32;
    let (t0, t1) = if cyclic { (0.0, 1.0) } else { (t0, t1) };
    let step = (path.length() / 256.0).min(r.max(1e-9));
    let mut frames = path.points_between(t0, t1, step);
    if cyclic {
        frames.pop();
    }
    let rings: Vec<Vec<Vec3>> = frames
        .iter()
        .map(|f| {
            let (y, z) = (f.y(), f.z);
            let c = f.pos + z * lift;
            (0..segs)
                .map(|i| {
                    let a = TAU * i as f64 / segs as f64;
                    c + (y * a.cos() + z * a.sin()) * r
                })
                .collect()
        })
        .collect();
    let raw = if cyclic {
        let mut raw = Raw::default();
        let ids: Vec<Vec<usize>> = rings.iter().map(|l| l.iter().map(|&q| raw.vert(q)).collect()).collect();
        let m = ids.len();
        for k in 0..m {
            let (a, b) = (&ids[k], &ids[(k + 1) % m]);
            for i in 0..segs {
                let j = (i + 1) % segs;
                raw.faces.push(vec![a[i], b[i], b[j], a[j]]);
            }
        }
        raw
    } else {
        let mut st = Stack { loops: Vec::new() };
        for l in rings {
            st.push(l);
        }
        st.build()
    };
    raw.into_mesh(1e-6 * to_unit, op_id)
}

/// Microprong cutters for a row of gems, in model units: a side cutter on every gem and a cutter
/// in each gap between consecutive gems (plus end caps, or a closing cutter when `closed`).
///
/// # Errors
/// Boolean failures while merging touching cutters.
pub fn make_microprongs(
    gems: &[GemInstance],
    mm_per_unit: f64,
    edit: &dyn Fn(&mut MicroprongParams),
    op_id: u32,
) -> Result<PolyMesh, String> {
    let Some(first) = gems.first() else {
        return Ok(PolyMesh::new());
    };
    let active_y = first.size_mm(mm_per_unit)[1];
    let mut p = MicroprongParams::preset(active_y);
    edit(&mut p);
    let to_unit = 1.0 / mm_per_unit;
    let mut parts = side_parts(gems, &p, mm_per_unit, active_y, op_id);
    if p.use_between && gems.len() > 1 {
        // Virtual end gems continue the row's spacing, like JewelCraft's end caps.
        let mut row: Vec<GemInstance> = gems.to_vec();
        if p.closed {
            row.push(gems[0].clone());
        } else {
            let n = gems.len();
            let mut start = gems[0].clone();
            start.origin = gems[0].origin * 2.0 - gems[1].origin;
            let mut end = gems[n - 1].clone();
            end.origin = gems[n - 1].origin * 2.0 - gems[n - 2].origin;
            row.insert(0, start);
            row.push(end);
        }
        let between = between_cutter_raw(&p);
        for w in row.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            let dir = b.origin - a.origin;
            let d = dir.len();
            if d < 1e-12 {
                continue;
            }
            let dir = dir * (1.0 / d);
            let (ra, rb) = (a.dims()[1] / 2.0, b.dims()[1] / 2.0);
            // Middle of the gap between the two girdles along the row.
            let mid = a.origin + dir * ((d + ra - rb) / 2.0);
            let up0 = (a.up() + b.up()).normalized();
            let mut up = up0 - dir * dir.dot(up0);
            if up.len_sq() < 1e-18 {
                up = Vec3::Z;
            }
            let up = up.normalized();
            let side = up.cross(dir);
            let mut raw = between.clone();
            microprong_local(&mut raw, &p, p.between_loc_z, 1.0);
            raw.transform(|q| mid + (dir * q.x + side * q.y + up * q.z) * to_unit, false);
            parts.push(raw.into_mesh(1e-5 * to_unit, op_id));
        }
    }
    combine(parts, op_id)
}

// ---------------------------------------------------------------------------------------------
// Auto prongs, port of `add_prongs_auto` (Artem Viveritsa, modified by Mikhail Rachinskiy)
// ---------------------------------------------------------------------------------------------

/// Parameters of JewelCraft's Auto Prongs operator (ratios of the pair's mean gem size; lengths
/// in mm).
#[derive(Debug, Clone)]
pub struct AutoProngParams {
    pub size_ratio: f64,
    pub height_ratio: f64,
    pub size_step: f64,
    pub uniformity: f64,
    pub gap: f64,
    pub max_gap: f64,
    pub merge_distance: f64,
    pub bump_scale: f64,
    pub taper: f64,
    pub detalization: usize,
}

impl Default for AutoProngParams {
    fn default() -> Self {
        AutoProngParams {
            size_ratio: 0.4,
            height_ratio: 0.2,
            size_step: 0.025,
            uniformity: 0.5,
            gap: 0.6,
            max_gap: 0.5,
            merge_distance: 0.3,
            bump_scale: 0.5,
            taper: 0.0,
            detalization: 32,
        }
    }
}

const AUTO_EPS: f64 = 1e-6;

#[derive(Clone)]
struct AutoGem {
    loc: Vec3,
    radius: f64,
    inst: GemInstance,
    normal: Vec3,
}

#[derive(Clone)]
struct AutoProng {
    position: Vec3,
    normal: Vec3,
    size: f64,
    height: f64,
}

fn round_size(size: f64, step: f64) -> f64 {
    if size <= AUTO_EPS {
        step
    } else {
        ((size / step).round() * step).max(step)
    }
}

fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = xs.len();
    if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.0
    }
}

/// Blender's `Vector.to_track_quat('Z', 'Y')` as a rotation matrix (columns are the new axes).
fn track_z_up_y(vec: Vec3) -> [Vec3; 3] {
    let len = vec.len();
    if len == 0.0 {
        return [Vec3::X, Vec3::Y, Vec3::Z];
    }
    // mathutils negates, vec_to_quat negates again for axis < 3: tvec = vec.
    let t = vec;
    let mut nor = v(-t.y, t.x, 0.0);
    if t.x.abs() + t.y.abs() < 1e-4 {
        nor.x = 1.0;
    }
    let co = t.z / len;
    let nor = nor.normalized();
    let ang = co.clamp(-1.0, 1.0).acos();
    let q = qmake(nor, ang);
    let m = qmat(q);
    let fp = m[2];
    let angle = -0.5 * (-fp.x).atan2(-fp.y);
    let (si, c) = (angle.sin() / len, angle.cos());
    let q2 = [c, t.x * si, t.y * si, t.z * si];
    qmat(qmul(q2, q))
}

fn qmake(axis: Vec3, angle: f64) -> [f64; 4] {
    let (s, c) = (0.5 * angle).sin_cos();
    [c, axis.x * s, axis.y * s, axis.z * s]
}

fn qmul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] + a[2] * b[0] + a[3] * b[1] - a[1] * b[3],
        a[0] * b[3] + a[3] * b[0] + a[1] * b[2] - a[2] * b[1],
    ]
}

/// Quaternion to the images of the X, Y, Z axes.
fn qmat(q: [f64; 4]) -> [Vec3; 3] {
    let [w, x, y, z] = q;
    [
        v(1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)),
        v(2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)),
        v(2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)),
    ]
}

fn auto_prong_infos(gems: &[AutoGem], p: &AutoProngParams) -> Result<Vec<AutoProng>, String> {
    struct Conn {
        a: usize,
        b: usize,
        pa: Vec3,
        pb: Vec3,
    }
    let mut conns = Vec::new();
    for i in 0..gems.len() {
        for j in (i + 1)..gems.len() {
            let (pa, pb) = super::nearest_coords(&gems[i].inst, &gems[j].inst);
            let gap = super::calc_gap(&gems[i].inst, &gems[j].inst, pa, pb);
            if gap <= p.max_gap {
                conns.push(Conn { a: i, b: j, pa, pb });
                if conns.len() > 2048 {
                    return Err("too many gem connections; reduce max_gap or the number of gems".into());
                }
            }
        }
    }
    let mut neighbors: Vec<Vec<usize>> = vec![Vec::new(); gems.len()];
    for c in &conns {
        neighbors[c.a].push(c.b);
        neighbors[c.b].push(c.a);
    }
    let mut out = Vec::new();
    for c in &conns {
        let (ga, gb) = (&gems[c.a], &gems[c.b]);
        let mut axis = c.pb - c.pa;
        if axis.len_sq() <= AUTO_EPS {
            axis = gb.loc - ga.loc;
            if axis.len_sq() <= AUTO_EPS {
                continue;
            }
        }
        let axis = axis.normalized();
        let mut normal = ga.normal + gb.normal;
        if normal.len_sq() <= AUTO_EPS {
            normal = ga.normal;
            if normal.len_sq() <= AUTO_EPS {
                normal = Vec3::Z;
            }
        }
        let normal = normal.normalized();
        let mut perp = axis.cross(normal);
        if perp.len_sq() <= AUTO_EPS {
            perp = normal.cross(Vec3::X);
            if perp.len_sq() <= AUTO_EPS {
                perp = normal.cross(Vec3::Y);
                if perp.len_sq() <= AUTO_EPS {
                    continue;
                }
            }
        }
        let perp = perp.normalized();
        let mid = c.pa + (c.pb - c.pa) * 0.5;
        let avg_d = ga.radius + gb.radius;
        if avg_d <= AUTO_EPS {
            continue;
        }
        let half_w = avg_d * p.gap * 0.5;
        let size = avg_d * p.size_ratio;
        let height = avg_d * p.height_ratio;
        if size <= AUTO_EPS || height <= AUTO_EPS {
            continue;
        }
        // Chain curvature: shift and resize the prong pair toward the outside of a bend.
        let curvature = {
            let (na, nb) = (&neighbors[c.a], &neighbors[c.b]);
            if na.len() > 2 || nb.len() > 2 {
                0.0
            } else {
                let mut extra = Vec::new();
                let prev: Vec<usize> = na.iter().copied().filter(|&k| k != c.b).collect();
                let next: Vec<usize> = nb.iter().copied().filter(|&k| k != c.a).collect();
                if prev.len() == 1 {
                    extra.push(gems[prev[0]].loc);
                }
                if next.len() == 1 {
                    extra.push(gems[next[0]].loc);
                }
                if extra.is_empty() {
                    0.0
                } else {
                    let center = extra.iter().fold(Vec3::ZERO, |s, q| s + *q) * (1.0 / extra.len() as f64);
                    let chord_mid = (ga.loc + gb.loc) * 0.5;
                    ((center - chord_mid).dot(perp) / avg_d).clamp(-1.0, 1.0)
                }
            }
        };
        let outward = if curvature > 0.0 { -1.0 } else { 1.0 };
        let shift = curvature.abs() * 0.25 * half_w;
        let size_delta = curvature.abs() * 0.25;
        for spread in [-1.0, 1.0] {
            let mut pos = mid + perp * (half_w * spread);
            let mut s = size;
            if curvature != 0.0 {
                pos += perp * (outward * shift);
                let inner = spread * curvature > 0.0;
                s *= if inner { 1.0 - size_delta } else { 1.0 + size_delta };
            }
            out.push(AutoProng { position: pos, normal, size: round_size(s, p.size_step), height });
        }
    }
    if p.merge_distance > 0.0 && out.len() > 1 {
        let n = out.len();
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(par: &mut [usize], mut i: usize) -> usize {
            while par[i] != i {
                par[i] = par[par[i]];
                i = par[i];
            }
            i
        }
        for i in 0..n {
            for j in (i + 1)..n {
                if (out[i].position - out[j].position).len() < p.merge_distance {
                    let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                    if ri != rj {
                        parent[rj] = ri;
                    }
                }
            }
        }
        let mut order: Vec<usize> = Vec::new();
        let mut groups: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
        for i in 0..n {
            let r = find(&mut parent, i);
            if !groups.contains_key(&r) {
                order.push(r);
            }
            groups.entry(r).or_default().push(i);
        }
        out = order
            .into_iter()
            .map(|r| {
                let g = &groups[&r];
                if g.len() == 1 {
                    return out[g[0]].clone();
                }
                let k = g.len() as f64;
                let pos = g.iter().fold(Vec3::ZERO, |s, &i| s + out[i].position) * (1.0 / k);
                let nsum = g.iter().fold(Vec3::ZERO, |s, &i| s + out[i].normal);
                let size = g.iter().map(|&i| out[i].size).sum::<f64>() / k;
                let height = g.iter().map(|&i| out[i].height).sum::<f64>() / k;
                let normal = if nsum.len_sq() <= AUTO_EPS { out[g[0]].normal } else { nsum.normalized() };
                AutoProng { position: pos, normal, size: round_size(size, p.size_step), height }
            })
            .collect();
    }
    if p.uniformity > 0.0 && out.len() > 1 {
        let ms = median(out.iter().map(|q| q.size).collect());
        let mh = median(out.iter().map(|q| q.height).collect());
        for q in &mut out {
            q.size = round_size(q.size + (ms - q.size) * p.uniformity, p.size_step);
            q.height = (q.height + (mh - q.height) * p.uniformity).max(AUTO_EPS);
        }
    }
    if out.len() > 4096 {
        return Err("too many prongs generated; reduce max_gap or the number of gems".into());
    }
    Ok(out)
}

/// Prongs shared between neighbouring gems (JewelCraft's Auto Prongs), in model units.
///
/// # Errors
/// Too many gem connections or prongs, or boolean failures while merging touching prongs.
pub fn make_auto_prongs(
    gems: &[GemInstance],
    mm_per_unit: f64,
    p: &AutoProngParams,
    op_id: u32,
) -> Result<PolyMesh, String> {
    // Work in millimetres like JewelCraft (its sizes and gaps are mm).
    let mm: Vec<AutoGem> = gems
        .iter()
        .map(|g| {
            let inst = g.scaled(v(mm_per_unit, mm_per_unit, mm_per_unit));
            AutoGem { loc: inst.origin, radius: inst.radius(), normal: inst.up(), inst }
        })
        .collect();
    let infos = auto_prong_infos(&mm, p)?;
    let to_unit = 1.0 / mm_per_unit;
    let mut parts = Vec::with_capacity(infos.len());
    for info in infos {
        let pp = ProngParams {
            number: 1,
            diameter: info.size,
            z1: info.height,
            z2: info.height,
            position: 0.0,
            intersection: 0.0,
            alignment: 0.0,
            use_symmetry: false,
            symmetry_pivot: 0.0,
            bump_scale: p.bump_scale,
            taper: p.taper,
            detalization: p.detalization,
        };
        let mut raw = prong_raw(&pp);
        let [ex, ey, ez] = track_z_up_y(info.normal);
        let o = info.position;
        raw.transform(|q| (o + ex * q.x + ey * q.y + ez * q.z) * to_unit, false);
        parts.push(raw.into_mesh(1e-5 * to_unit, op_id));
    }
    combine(parts, op_id)
}

#[doc(hidden)]
/// Side microprong cutter in local mm, for reference tests.
#[must_use]
pub fn side_microprong_local(p: &MicroprongParams) -> PolyMesh {
    side_cutter_raw(p).into_mesh(1e-5, 0)
}
