//! Filigree: wire work, scrolls, spirals, twisted rope, granulation and milgrain.
//!
//! Wires and beads are exact signed distance shapes (capsule chains and spheres) evaluated on
//! a voxel grid. Within one wire the capsules join with a hard minimum, so bends stay round
//! without bulges; separate wires and beads join with a smooth minimum, like solder fillets.
//! The field is contoured with the same watertight Surface Nets as [`crate::organic`].

use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::organic::{contour, plan_grid, smin, BlendInfo};

/// A round wire along a polyline.
#[derive(Debug, Clone)]
pub struct Stroke {
    pub pts: Vec<Vec3>,
    /// Radius (the largest radius when `radii` is given).
    pub r: f64,
    pub closed: bool,
    /// Per-point radii for a tapered wire (same length as `pts`); empty = `r` throughout.
    pub radii: Vec<f64>,
}

impl Stroke {
    /// A wire of one radius.
    pub fn new(pts: Vec<Vec3>, r: f64, closed: bool) -> Self {
        Stroke { pts, r, closed, radii: Vec::new() }
    }

    /// A wire whose radius runs linearly (by length) from `r0` at the start to `r1` at the end.
    pub fn tapered(pts: Vec<Vec3>, r0: f64, r1: f64) -> Self {
        let mut len = vec![0.0f64; pts.len()];
        for i in 1..pts.len() {
            len[i] = len[i - 1] + (pts[i] - pts[i - 1]).len();
        }
        let total = len.last().copied().unwrap_or(0.0).max(1e-300);
        let radii = len.iter().map(|l| r0 + (r1 - r0) * l / total).collect();
        Stroke { pts, r: r0.max(r1), closed: false, radii }
    }
}

/// Distance to a "round cone": the hull of a ball of radius `ra` at `a` and `rb` at `b`.
#[inline]
fn round_cone_dist(p: Vec3, a: Vec3, b: Vec3, ra: f64, rb: f64) -> f64 {
    let ba = b - a;
    let l2 = ba.len_sq();
    let rr = ra - rb;
    // One ball inside the other (or a zero-length segment): the bigger ball.
    if rr * rr >= l2 {
        return ((p - a).len() - ra).min((p - b).len() - rb);
    }
    let a2 = l2 - rr * rr;
    let il2 = 1.0 / l2;
    let pa = p - a;
    let y = pa.dot(ba);
    let z = y - l2;
    let xv = pa * l2 - ba * y;
    let x2 = xv.len_sq();
    let y2 = y * y * l2;
    let z2 = z * z * l2;
    let k = rr.signum() * rr * rr * x2;
    if z.signum() * a2 * z2 > k {
        return (x2 + z2).sqrt() * il2 - rb;
    }
    if y.signum() * a2 * y2 < k {
        return (x2 + y2).sqrt() * il2 - ra;
    }
    ((x2 * a2 * il2).sqrt() + y * rr) * il2 - ra
}

/// A ball (granule).
#[derive(Debug, Clone, Copy)]
pub struct Bead {
    pub c: Vec3,
    pub r: f64,
}

/// What [`build`] produced.
pub type Built = (PolyMesh, BlendInfo);

#[inline]
fn seg_dist(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = b - a;
    let l2 = ab.len_sq();
    let t = if l2 > 1e-300 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p - (a + ab * t)).len()
}

/// Mesh wires and beads into one watertight solid; `k` is the solder fillet between elements.
///
/// # Errors
/// Nothing to build, non-positive radii, or a grid that cannot hold the work.
pub fn build(strokes: &[Stroke], beads: &[Bead], k: f64, res: f64, max_cells: usize, op_id: u32) -> Result<Built, String> {
    if strokes.is_empty() && beads.is_empty() {
        return Err("nothing to build".into());
    }
    let mut lo = Vec3::new(f64::MAX, f64::MAX, f64::MAX);
    let mut hi = Vec3::new(f64::MIN, f64::MIN, f64::MIN);
    let mut rmin = f64::MAX;
    let mut grow = |p: Vec3, r: f64| {
        lo = Vec3::new(lo.x.min(p.x - r), lo.y.min(p.y - r), lo.z.min(p.z - r));
        hi = Vec3::new(hi.x.max(p.x + r), hi.y.max(p.y + r), hi.z.max(p.z + r));
    };
    for s in strokes {
        if !(s.r.is_finite() && s.r > 0.0) || s.pts.len() < 2 {
            return Err("every wire needs a positive radius and at least 2 points".into());
        }
        if !s.radii.is_empty() && (s.radii.len() != s.pts.len() || s.radii.iter().any(|r| !(r.is_finite() && *r > 0.0))) {
            return Err("a tapered wire needs one positive radius per point".into());
        }
        rmin = rmin.min(s.radii.iter().copied().fold(s.r, f64::min));
        for &p in &s.pts {
            grow(p, s.r);
        }
    }
    for b in beads {
        if !(b.r.is_finite() && b.r > 0.0) {
            return Err("bead diameter must be positive".into());
        }
        rmin = rmin.min(b.r);
        grow(b.c, b.r);
    }
    // Default voxel: a fifth of the thinnest wire, so it stays round.
    let res = if res > 0.0 { res } else { (rmin / 2.5).max(1e-4) };
    let (g, coarsened) = plan_grid(lo, hi, k + 3.0 * res, res, max_cells);
    let band = k + 2.5 * g.h;
    let band_f = band as f32;
    let kf = k as f32;
    let [nx, ny, nz] = g.n;
    let inv_h = 1.0 / g.h;
    let cell = |v: f64, o: f64, n: usize, up: bool| -> usize {
        let t = (v - o) * inv_h;
        let i = if up { t.ceil() } else { t.floor() };
        (i.max(0.0) as usize).min(n - 1)
    };
    let mut field = vec![band_f; g.len()];
    // One element at a time in a scratch field (hard min within it), then smooth-min it in.
    let mut scratch = vec![f32::MAX; g.len()];
    let mut touched: Vec<usize> = Vec::new();
    let splat = |a: Vec3, b: Vec3, ra: f64, rb: f64, scratch: &mut Vec<f32>, touched: &mut Vec<usize>| {
        let r = ra.max(rb);
        let pad = r + band;
        let (x0, x1) = (cell(a.x.min(b.x) - pad, g.origin.x, nx, false), cell(a.x.max(b.x) + pad, g.origin.x, nx, true));
        let (y0, y1) = (cell(a.y.min(b.y) - pad, g.origin.y, ny, false), cell(a.y.max(b.y) + pad, g.origin.y, ny, true));
        let (z0, z1) = (cell(a.z.min(b.z) - pad, g.origin.z, nz, false), cell(a.z.max(b.z) + pad, g.origin.z, nz, true));
        for z in z0..=z1 {
            for y in y0..=y1 {
                let row = g.idx(0, y, z);
                for x in x0..=x1 {
                    let p = g.pos(x, y, z);
                    let d = if ra == rb { seg_dist(p, a, b) - ra } else { round_cone_dist(p, a, b, ra, rb) } as f32;
                    if d < band_f {
                        let c = &mut scratch[row + x];
                        if *c == f32::MAX {
                            touched.push(row + x);
                        }
                        if d < *c {
                            *c = d;
                        }
                    }
                }
            }
        }
    };
    let merge = |scratch: &mut Vec<f32>, touched: &mut Vec<usize>, field: &mut Vec<f32>| {
        for &i in touched.iter() {
            field[i] = smin(field[i], scratch[i], kf);
            scratch[i] = f32::MAX;
        }
        touched.clear();
    };
    for s in strokes {
        let n = s.pts.len();
        let segs = if s.closed { n } else { n - 1 };
        let rad = |i: usize| if s.radii.len() == n { s.radii[i] } else { s.r };
        for i in 0..segs {
            let j = (i + 1) % n;
            splat(s.pts[i], s.pts[j], rad(i), rad(j), &mut scratch, &mut touched);
        }
        merge(&mut scratch, &mut touched, &mut field);
    }
    for b in beads {
        splat(b.c, b.c, b.r, b.r, &mut scratch, &mut touched);
        merge(&mut scratch, &mut touched, &mut field);
    }
    let mut out = contour(&mut field, &g, op_id, "filigree")?;
    out.smooth_angle_deg = Some(70.0);
    Ok((out, BlendInfo { res: g.h, cells: g.n, coarsened }))
}

/// Archimedean spiral in XY from radius `r0` (inside) to `r1` (outside), `turns` turns,
/// counter-clockwise, starting on +X.
pub fn spiral(r0: f64, r1: f64, turns: f64, segs_per_turn: usize) -> Vec<Vec3> {
    let n = ((turns.abs() * segs_per_turn as f64).ceil() as usize).max(2);
    let tmax = turns.abs() * std::f64::consts::TAU;
    (0..=n)
        .map(|i| {
            let f = i as f64 / n as f64;
            let t = f * tmax;
            let r = r0 + (r1 - r0) * f;
            Vec3::new(r * t.cos(), r * t.sin(), 0.0)
        })
        .collect()
}

/// A scroll of width `w` in XY, centred on the origin: `"s"` curls the two ends opposite ways,
/// `"c"` curls both ends the same way. Each end winds `turns` times into its eye.
pub fn scroll(w: f64, turns: f64, kind: &str, segs_per_turn: usize) -> Result<Vec<Vec3>, String> {
    let s_shape = match kind.to_ascii_lowercase().as_str() {
        "s" => true,
        "c" => false,
        other => return Err(format!("unknown scroll kind '{other}' (use \"s\" or \"c\")")),
    };
    // One curl: spiral from a small eye out to radius 1, then rotate and move it so its outer
    // end sits at the origin heading along +X.
    let a = spiral(0.12, 1.0, turns.max(0.25), segs_per_turn);
    let n = a.len();
    let end = a[n - 1];
    let dir = (a[n - 1] - a[n - 2]).normalized();
    let ang = -dir.y.atan2(dir.x);
    let (sn, cs) = ang.sin_cos();
    let curl: Vec<Vec3> = a
        .iter()
        .map(|p| {
            let q = *p - end;
            Vec3::new(q.x * cs - q.y * sn, q.x * sn + q.y * cs, 0.0)
        })
        .collect();
    // Second curl: point reflection (S) or mirror across Y (C), walked back to its eye. Both
    // keep the tangent continuous at the origin.
    let mut pts = curl.clone();
    for p in curl.iter().rev().skip(1) {
        pts.push(if s_shape { Vec3::new(-p.x, -p.y, 0.0) } else { Vec3::new(-p.x, p.y, 0.0) });
    }
    let (lo, hi) = pts.iter().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p.x), h.max(p.x)));
    let ymid = {
        let (l, h) = pts.iter().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p.y), h.max(p.y)));
        (l + h) / 2.0
    };
    let k = w / (hi - lo).max(1e-12);
    let xmid = (lo + hi) / 2.0;
    Ok(pts.into_iter().map(|p| Vec3::new((p.x - xmid) * k, (p.y - ymid) * k, 0.0)).collect())
}

/// Resample a polyline at even arc-length spacing (`closed` wraps around).
pub fn resample(path: &[Vec3], closed: bool, step: f64) -> Vec<Vec3> {
    let n = path.len();
    if n < 2 || step <= 0.0 {
        return path.to_vec();
    }
    let segs = if closed { n } else { n - 1 };
    let total: f64 = (0..segs).map(|i| (path[(i + 1) % n] - path[i]).len()).sum();
    let count = (total / step).round().max(1.0) as usize;
    let step = total / count as f64;
    let mut out = Vec::with_capacity(count + 1);
    let (mut seg, mut acc) = (0usize, 0.0f64);
    let last = if closed { count } else { count + 1 };
    for i in 0..last {
        let target = i as f64 * step;
        while seg < segs - 1 && acc + (path[(seg + 1) % n] - path[seg]).len() < target {
            acc += (path[(seg + 1) % n] - path[seg]).len();
            seg += 1;
        }
        let (a, b) = (path[seg], path[(seg + 1) % n]);
        let l = (b - a).len();
        let t = if l > 1e-300 { ((target - acc) / l).clamp(0.0, 1.0) } else { 0.0 };
        out.push(a + (b - a) * t);
    }
    out
}

/// Strands of a twisted (rope) wire of overall radius `r` along `path`: `strands` wires of radius
/// about `r / 2` wound around the path with one full twist every `pitch`.
pub fn twisted(path: &[Vec3], closed: bool, r: f64, strands: usize, pitch: f64) -> Vec<Stroke> {
    let strands = strands.clamp(2, 6);
    // Strand radius so the strands just touch around the axis, slightly overlapping to fuse.
    let ang = std::f64::consts::PI / strands as f64;
    let rs = r * ang.sin() / (1.0 + ang.sin()) * 1.08;
    let off = r - rs;
    let pts = resample(path, closed, (pitch / 16.0).min(r * 0.5).max(1e-4));
    let n = pts.len();
    // Parallel-transport frame along the path.
    let tangent = |i: usize| -> Vec3 {
        let a = if closed { pts[(i + n - 1) % n] } else { pts[i.saturating_sub(1)] };
        let b = if closed { pts[(i + 1) % n] } else { pts[(i + 1).min(n - 1)] };
        (b - a).normalized()
    };
    let t0 = tangent(0);
    let seed = if t0.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let mut u = (seed - t0 * seed.dot(t0)).normalized();
    let mut frames = Vec::with_capacity(n);
    let mut s_len = 0.0;
    for i in 0..n {
        let t = tangent(i);
        u = (u - t * u.dot(t)).normalized();
        let v = t.cross(u);
        if i > 0 {
            s_len += (pts[i] - pts[i - 1]).len();
        }
        frames.push((u, v, s_len));
    }
    (0..strands)
        .map(|k| {
            let phase = std::f64::consts::TAU * k as f64 / strands as f64;
            let p: Vec<Vec3> = (0..n)
                .map(|i| {
                    let (u, v, s) = frames[i];
                    let a = phase + std::f64::consts::TAU * s / pitch;
                    pts[i] + (u * a.cos() + v * a.sin()) * off
                })
                .collect();
            Stroke::new(p, rs, closed)
        })
        .collect()
}

/// Bead centres every `spacing` along `path`.
pub fn bead_points(path: &[Vec3], closed: bool, spacing: f64) -> Vec<Vec3> {
    resample(path, closed, spacing)
}

fn point_in(p: (f64, f64), poly: &[(f64, f64)]) -> bool {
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

/// Where segment p->q first crosses the polygon boundary, as a fraction of p->q.
fn crossing(p: (f64, f64), q: (f64, f64), poly: &[(f64, f64)]) -> f64 {
    let mut best: f64 = 0.5;
    let mut best_d = f64::MAX;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let d = (q.0 - p.0) * (b.1 - a.1) - (q.1 - p.1) * (b.0 - a.0);
        if d.abs() < 1e-300 {
            continue;
        }
        let t = ((a.0 - p.0) * (b.1 - a.1) - (a.1 - p.1) * (b.0 - a.0)) / d;
        let u = ((a.0 - p.0) * (q.1 - p.1) - (a.1 - p.1) * (q.0 - p.0)) / d;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) && t < best_d {
            best_d = t;
            best = t;
        }
    }
    best
}

/// Keep the parts of a polyline inside a polygon, cut exactly at the boundary.
fn clip(path: &[Vec3], poly: &[(f64, f64)]) -> Vec<Vec<Vec3>> {
    let mut runs: Vec<Vec<Vec3>> = Vec::new();
    let mut cur: Vec<Vec3> = Vec::new();
    for i in 0..path.len() {
        let p = path[i];
        let pin = point_in((p.x, p.y), poly);
        if i > 0 {
            let q = path[i - 1];
            let qin = point_in((q.x, q.y), poly);
            if pin != qin {
                let t = crossing((q.x, q.y), (p.x, p.y), poly);
                let x = q + (p - q) * t;
                if qin {
                    cur.push(x);
                    if cur.len() >= 2 {
                        runs.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                } else {
                    cur.push(x);
                }
            }
        }
        if pin {
            cur.push(p);
        }
    }
    if cur.len() >= 2 {
        runs.push(cur);
    }
    runs
}

/// Wires for a filigree panel: a frame along `outline` plus repeated motifs clipped to it.
/// Motifs are `size` wide, laid in rows offset by half a motif, every other row turned 180°.
pub fn panel(outline: &[(f64, f64)], motif: &str, size: f64, wire: f64, frame: f64) -> Result<Vec<Stroke>, String> {
    let mut strokes = motifs(outline, motif, size, wire, frame)?;
    connect(&mut strokes, wire);
    Ok(strokes)
}

/// Join every wire into one piece: link the closest pair of separate clusters with a short
/// solder bridge until everything touches (Kruskal on closest-point distances).
pub fn connect(strokes: &mut Vec<Stroke>, bridge_r: f64) {
    let n = strokes.len();
    if n < 2 {
        return;
    }
    let samples: Vec<Vec<Vec3>> = strokes
        .iter()
        .map(|s| resample(&s.pts, s.closed, (bridge_r * 1.5).max(1e-3)))
        .collect();
    let mut pairs: Vec<(f64, usize, usize, Vec3, Vec3)> = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            let mut best = (f64::MAX, Vec3::ZERO, Vec3::ZERO);
            for &a in &samples[i] {
                for &b in &samples[j] {
                    let d = (a - b).len_sq();
                    if d < best.0 {
                        best = (d, a, b);
                    }
                }
            }
            let gap = best.0.sqrt() - strokes[i].r - strokes[j].r;
            pairs.push((gap, i, j, best.1, best.2));
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut groups = n;
    for (gap, i, j, a, b) in pairs {
        if groups == 1 {
            break;
        }
        let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
        if ri == rj {
            continue;
        }
        parent[ri] = rj;
        groups -= 1;
        if gap > -0.2 * bridge_r {
            strokes.push(Stroke::new(vec![a, b], bridge_r, false));
        }
    }
}

fn motifs(outline: &[(f64, f64)], motif: &str, size: f64, wire: f64, frame: f64) -> Result<Vec<Stroke>, String> {
    if outline.len() < 3 {
        return Err("outline needs at least 3 points".into());
    }
    if !(size > 0.0 && wire > 0.0) {
        return Err("size and wire must be positive".into());
    }
    let unit: Vec<Vec3> = match motif {
        "scroll" | "s" => scroll(size, 1.25, "s", 24)?,
        "c" | "cscroll" => scroll(size, 1.25, "c", 24)?,
        "spiral" => spiral(size * 0.05, size * 0.48, 2.0, 24),
        "wave" => (0..=32)
            .map(|i| {
                let t = i as f64 / 32.0;
                Vec3::new((t - 0.5) * size, (t * std::f64::consts::TAU).sin() * size * 0.22, 0.0)
            })
            .collect(),
        other => return Err(format!("unknown motif '{other}' (scroll, c, spiral, wave)")),
    };
    let (mut ylo, mut yhi) = (f64::MAX, f64::MIN);
    for p in &unit {
        ylo = ylo.min(p.y);
        yhi = yhi.max(p.y);
    }
    let row_h = (yhi - ylo) + wire;
    let col_w = size + wire;
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for &(x, y) in outline {
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    let mut strokes = Vec::new();
    if frame > 0.0 {
        strokes.push(Stroke::new(outline.iter().map(|&(x, y)| Vec3::new(x, y, 0.0)).collect(), frame, true));
    }
    let rows = ((hi.1 - lo.1) / row_h).ceil() as i64 + 1;
    let cols = ((hi.0 - lo.0) / col_w).ceil() as i64 + 2;
    let cy = (lo.1 + hi.1) / 2.0;
    let cx = (lo.0 + hi.0) / 2.0;
    for r in -rows / 2 - 1..=rows / 2 + 1 {
        let flip = r.rem_euclid(2) == 1;
        let shift = if flip { col_w / 2.0 } else { 0.0 };
        for c in -cols / 2 - 1..=cols / 2 + 1 {
            let ox = cx + c as f64 * col_w + shift;
            let oy = cy + r as f64 * row_h;
            let placed: Vec<Vec3> = unit
                .iter()
                .map(|p| if flip { Vec3::new(ox - p.x, oy - p.y, 0.0) } else { Vec3::new(ox + p.x, oy + p.y, 0.0) })
                .collect();
            for run in clip(&placed, outline) {
                let len: f64 = run.windows(2).map(|w| (w[1] - w[0]).len()).sum();
                if len > wire * 3.0 {
                    strokes.push(Stroke::new(run, wire, false));
                }
            }
        }
    }
    Ok(strokes)
}

/// Offset a closed outline outward by `d` (per-vertex miter of the neighbouring edge normals).
pub fn offset_outline(outline: &[(f64, f64)], d: f64) -> Vec<Vec3> {
    let n = outline.len();
    let mut area = 0.0;
    for i in 0..n {
        let (p, q) = (outline[i], outline[(i + 1) % n]);
        area += p.0 * q.1 - q.0 * p.1;
    }
    let ccw = area > 0.0;
    let normal = |a: (f64, f64), b: (f64, f64)| -> (f64, f64) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.hypot(dy).max(1e-300);
        // Outward is to the right of travel for a CCW outline.
        if ccw { (dy / l, -dx / l) } else { (-dy / l, dx / l) }
    };
    (0..n)
        .map(|i| {
            let (p0, p, p1) = (outline[(i + n - 1) % n], outline[i], outline[(i + 1) % n]);
            let (a, b) = (normal(p0, p), normal(p, p1));
            let (mx, my) = (a.0 + b.0, a.1 + b.1);
            let ml = mx.hypot(my).max(1e-9);
            let (mx, my) = (mx / ml, my / ml);
            let cosh = (mx * a.0 + my * a.1).max(0.25);
            Vec3::new(p.0 + mx * d / cosh, p.1 + my * d / cosh, 0.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invariants::MeshInvariants;
    use crate::organic::DEFAULT_MAX_CELLS;

    #[test]
    fn straight_wire_volume_is_a_capsule() {
        let s = Stroke::new(vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0)], 0.5, false);
        let (m, _) = build(&[s], &[], 0.0, 0.04, DEFAULT_MAX_CELLS, 0).unwrap();
        let inv = MeshInvariants::compute(&m);
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
        let exact = std::f64::consts::PI * 0.25 * 4.0 + 4.0 / 3.0 * std::f64::consts::PI * 0.125;
        assert!((m.signed_volume() - exact).abs() / exact < 0.02, "{} vs {exact}", m.signed_volume());
    }

    #[test]
    fn scrolls_are_continuous_and_sized() {
        for kind in ["s", "c"] {
            let p = scroll(10.0, 1.5, kind, 24).unwrap();
            let (lo, hi) = p.iter().fold((f64::MAX, f64::MIN), |(l, h), q| (l.min(q.x), h.max(q.x)));
            assert!((hi - lo - 10.0).abs() < 1e-9);
            let max_step = p.windows(2).map(|w| (w[1] - w[0]).len()).fold(0.0, f64::max);
            assert!(max_step < 10.0 / 6.0, "{kind}: jump of {max_step}");
        }
        assert!(scroll(10.0, 1.5, "z", 24).is_err());
    }

    #[test]
    fn rope_beads_and_panel_are_watertight() {
        let path: Vec<Vec3> = (0..=20).map(|i| Vec3::new(i as f64 * 0.5, 0.0, 0.0)).collect();
        let rope = twisted(&path, false, 0.4, 3, 1.5);
        assert_eq!(rope.len(), 3);
        let beads: Vec<Bead> = bead_points(&path, false, 0.6).into_iter().map(|c| Bead { c: c + Vec3::new(0.0, 1.5, 0.0), r: 0.3 }).collect();
        let (m, _) = build(&rope, &beads, 0.05, 0.05, DEFAULT_MAX_CELLS, 0).unwrap();
        let inv = MeshInvariants::compute(&m);
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");

        let square = [(-6.0, -4.0), (6.0, -4.0), (6.0, 4.0), (-6.0, 4.0)];
        let strokes = panel(&square, "scroll", 4.0, 0.2, 0.3).unwrap();
        assert!(strokes.len() > 6);
        for s in &strokes[1..] {
            for p in &s.pts {
                assert!(p.x.abs() <= 6.0 + 1e-9 && p.y.abs() <= 4.0 + 1e-9, "motif outside the frame");
            }
        }
        let (m, _) = build(&strokes, &[], 0.08, 0.06, DEFAULT_MAX_CELLS, 0).unwrap();
        let inv = MeshInvariants::compute(&m);
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    }
}
