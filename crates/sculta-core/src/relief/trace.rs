//! Image tracing: turn a drawing, logo or photo into outlines or centerlines.
//!
//! - [`outlines`] follows the edge of the inked areas (sub-pixel marching squares on a lightly
//!   blurred image), for silhouettes, engraved logos and pierced work.
//! - [`centerlines`] thins the inked strokes to one-pixel skeletons and follows them as
//!   polylines, for wire (filigree) and line engraving, and measures the stroke width.
//!
//! Both start from [`prepare`]: downscale to a working size, blur, pick ink vs paper (Otsu's
//! threshold, or a local threshold for unevenly lit photos), and decide which side is ink.
//! Paths are returned in model units, centred on the origin, `+Y` up, scaled so the longer side
//! of the inked area is `size`.

use super::image::Gray;

type Pt = (f64, f64);

/// Which brightness counts as ink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// The class that touches the image border less (dark lines on paper, or a light logo on a
    /// dark or transparent background).
    Auto,
    Dark,
    Light,
}

/// Tracing options. Lengths are in working-image pixels.
#[derive(Debug, Clone)]
pub struct Opts {
    /// Longer side of the working image; larger keeps finer detail and runs slower.
    pub detail: usize,
    /// Ink / paper cut in `0..1`; `None` = automatic (Otsu).
    pub threshold: Option<f64>,
    pub ink: Ink,
    /// Compare each pixel with its neighbourhood instead of one global cut (photos of sketches
    /// with shadows or uneven paper).
    pub adaptive: bool,
    /// Gaussian blur sigma before thresholding.
    pub blur: f64,
    /// Douglas-Peucker tolerance for the output paths.
    pub simplify: f64,
    /// Drop specks and holes smaller than this area (outlines) / strokes shorter than this
    /// length (centerlines), in pixels.
    pub speckle: f64,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { detail: 600, threshold: None, ink: Ink::Auto, adaptive: false, blur: 0.8, simplify: 0.4, speckle: 6.0 }
    }
}

/// The prepared field: `f > 0` is ink, `f < 0` paper, `|f|` grows with contrast.
pub struct Field {
    pub w: usize,
    pub h: usize,
    pub f: Vec<f32>,
    /// The threshold used (global mode), for reporting.
    pub threshold: f64,
    pub ink_is_dark: bool,
}

impl Field {
    fn at(&self, x: isize, y: isize) -> f32 {
        if x < 0 || y < 0 || x >= self.w as isize || y >= self.h as isize {
            -1.0
        } else {
            self.f[y as usize * self.w + x as usize]
        }
    }
    fn ink(&self, x: usize, y: usize) -> bool {
        self.f[y * self.w + x] > 0.0
    }
}

fn downscale(g: &Gray, detail: usize) -> Gray {
    let long = g.w.max(g.h);
    if long <= detail.max(16) {
        return g.clone();
    }
    let s = long as f64 / detail.max(16) as f64;
    let w = ((g.w as f64 / s).round() as usize).max(1);
    let h = ((g.h as f64 / s).round() as usize).max(1);
    let mut px = vec![0f32; w * h];
    for y in 0..h {
        let y0 = (y as f64 * s) as usize;
        let y1 = (((y + 1) as f64 * s) as usize).clamp(y0 + 1, g.h);
        for x in 0..w {
            let x0 = (x as f64 * s) as usize;
            let x1 = (((x + 1) as f64 * s) as usize).clamp(x0 + 1, g.w);
            let mut sum = 0.0;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    sum += g.px[yy * g.w + xx];
                }
            }
            px[y * w + x] = sum / ((y1 - y0) * (x1 - x0)) as f32;
        }
    }
    Gray { w, h, px }
}

fn blur(g: &mut Gray, sigma: f64) {
    if sigma < 0.05 {
        return;
    }
    let r = (sigma * 3.0).ceil() as isize;
    let k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp() as f32).collect();
    let ks: f32 = k.iter().sum();
    let (w, h) = (g.w as isize, g.h as isize);
    let mut tmp = vec![0f32; g.px.len()];
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0;
            for (j, kv) in k.iter().enumerate() {
                let xx = (x + j as isize - r).clamp(0, w - 1);
                s += kv * g.px[(y * w + xx) as usize];
            }
            tmp[(y * w + x) as usize] = s / ks;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0;
            for (j, kv) in k.iter().enumerate() {
                let yy = (y + j as isize - r).clamp(0, h - 1);
                s += kv * tmp[(yy * w + x) as usize];
            }
            g.px[(y * w + x) as usize] = s / ks;
        }
    }
}

fn otsu(px: &[f32]) -> f64 {
    let mut hist = [0f64; 256];
    for &v in px {
        hist[(v.clamp(0.0, 1.0) * 255.0) as usize] += 1.0;
    }
    let total: f64 = hist.iter().sum();
    let sum_all: f64 = hist.iter().enumerate().map(|(i, c)| i as f64 * c).sum();
    let (mut wb, mut sb, mut best, mut t) = (0.0, 0.0, -1.0, 127usize);
    for (i, &c) in hist.iter().enumerate() {
        wb += c;
        if wb == 0.0 {
            continue;
        }
        let wf = total - wb;
        if wf == 0.0 {
            break;
        }
        sb += i as f64 * c;
        let (mb, mf) = (sb / wb, (sum_all - sb) / wf);
        let between = wb * wf * (mb - mf) * (mb - mf);
        if between > best {
            best = between;
            t = i;
        }
    }
    (t as f64 + 0.5) / 255.0
}

/// Box mean with radius `r` (summed-area table).
fn box_mean(g: &Gray, r: usize) -> Vec<f32> {
    let (w, h) = (g.w, g.h);
    let mut sat = vec![0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0.0;
        for x in 0..w {
            row += f64::from(g.px[y * w + x]);
            sat[(y + 1) * (w + 1) + x + 1] = sat[y * (w + 1) + x + 1] + row;
        }
    }
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let s = sat[y1 * (w + 1) + x1] - sat[y0 * (w + 1) + x1] - sat[y1 * (w + 1) + x0] + sat[y0 * (w + 1) + x0];
            out[y * w + x] = (s / ((y1 - y0) * (x1 - x0)) as f64) as f32;
        }
    }
    out
}

/// Downscale, blur and threshold an image into an ink field.
///
/// # Errors
/// A blank image (no ink found).
pub fn prepare(img: &Gray, o: &Opts) -> Result<Field, String> {
    let mut g = downscale(img, o.detail);
    blur(&mut g, o.blur);
    let (w, h) = (g.w, g.h);
    // `d` > 0 where the pixel is darker than the cut.
    let (d, t): (Vec<f32>, f64) = if o.adaptive {
        let m = box_mean(&g, (w.max(h) / 24).max(4));
        // Ink must stand out from its surroundings by a margin; flat areas stay paper.
        let margin = o.threshold.unwrap_or(0.08) as f32;
        (g.px.iter().zip(&m).map(|(&v, &mv)| (mv - margin) - v).collect(), f64::from(margin))
    } else {
        let t = o.threshold.unwrap_or_else(|| otsu(&g.px));
        (g.px.iter().map(|&v| t as f32 - v).collect(), t)
    };
    let dark = match o.ink {
        Ink::Dark => true,
        Ink::Light => false,
        Ink::Auto => {
            if o.adaptive {
                true
            } else {
                // The paper is whatever fills most of the border.
                let mut dark_border = 0usize;
                let mut n = 0usize;
                for x in 0..w {
                    for y in [0, h - 1] {
                        n += 1;
                        dark_border += usize::from(d[y * w + x] > 0.0);
                    }
                }
                for y in 0..h {
                    for x in [0, w - 1] {
                        n += 1;
                        dark_border += usize::from(d[y * w + x] > 0.0);
                    }
                }
                dark_border * 2 <= n
            }
        }
    };
    let f: Vec<f32> = if dark { d } else { d.into_iter().map(|v| -v).collect() };
    let inked = f.iter().filter(|&&v| v > 0.0).count();
    if inked == 0 {
        return Err("no ink found in the image (try ink=, threshold= or adaptive=true)".into());
    }
    if inked * 10 > w * h * 9 {
        return Err("the whole image reads as ink (try ink=\"dark\"/\"light\" or a threshold)".into());
    }
    Ok(Field { w, h, f, threshold: t, ink_is_dark: dark })
}

fn area(l: &[Pt]) -> f64 {
    let mut a = 0.0;
    for i in 0..l.len() {
        let (p, q) = (l[i], l[(i + 1) % l.len()]);
        a += p.0 * q.1 - q.0 * p.1;
    }
    a / 2.0
}

fn dp(pts: &[Pt], tol: f64, keep: &mut [bool], a: usize, b: usize) {
    if b <= a + 1 {
        return;
    }
    let (p, q) = (pts[a], pts[b]);
    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
    let len = dx.hypot(dy);
    let (mut best, mut bi) = (0.0, a);
    for (i, &r) in pts.iter().enumerate().take(b).skip(a + 1) {
        let dist = if len < 1e-12 { (r.0 - p.0).hypot(r.1 - p.1) } else { ((r.0 - p.0) * dy - (r.1 - p.1) * dx).abs() / len };
        if dist > best {
            best = dist;
            bi = i;
        }
    }
    if best > tol {
        keep[bi] = true;
        dp(pts, tol, keep, a, bi);
        dp(pts, tol, keep, bi, b);
    }
}

/// Douglas-Peucker; a closed loop keeps its two most distant points as anchors.
fn simplify(pts: &[Pt], closed: bool, tol: f64) -> Vec<Pt> {
    if pts.len() < 4 || tol <= 0.0 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    if closed {
        let far = (1..pts.len())
            .max_by(|&i, &j| {
                let di = (pts[i].0 - pts[0].0).hypot(pts[i].1 - pts[0].1);
                let dj = (pts[j].0 - pts[0].0).hypot(pts[j].1 - pts[0].1);
                di.total_cmp(&dj)
            })
            .unwrap_or(1);
        let mut ext = pts.to_vec();
        ext.push(pts[0]);
        let mut k2 = vec![false; ext.len()];
        k2[0] = true;
        k2[far] = true;
        let n = ext.len() - 1;
        dp(&ext, tol, &mut k2, 0, far);
        dp(&ext, tol, &mut k2, far, n);
        keep.copy_from_slice(&k2[..pts.len()]);
    } else {
        keep[0] = true;
        let n = pts.len() - 1;
        keep[n] = true;
        dp(pts, tol, &mut keep, 0, n);
    }
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(&p, _)| p).collect()
}

/// Closed outlines of the inked areas, in pixel coordinates (x right, y down).
pub fn outline_loops(fd: &Field, o: &Opts) -> Vec<Vec<Pt>> {
    // Sample grid with a one-pixel paper border so every contour closes.
    let (gw, gh) = (fd.w as isize + 2, fd.h as isize + 2);
    let val = |x: isize, y: isize| fd.at(x - 1, y - 1);
    // Edge ids: horizontal edge from (x,y) to (x+1,y) = 2*(y*gw+x); vertical (x,y)-(x,y+1) = +1.
    let hid = |x: isize, y: isize| (2 * (y * gw + x)) as usize;
    let vid = |x: isize, y: isize| (2 * (y * gw + x) + 1) as usize;
    let cross = |id: usize| -> Pt {
        let c = (id / 2) as isize;
        let (x, y) = (c % gw, c / gw);
        let (x2, y2) = if id % 2 == 0 { (x + 1, y) } else { (x, y + 1) };
        let (a, b) = (val(x, y), val(x2, y2));
        let t = f64::from(a / (a - b)).clamp(0.0, 1.0);
        ((x as f64 + t * (x2 - x) as f64) - 1.0 + 0.5, (y as f64 + t * (y2 - y) as f64) - 1.0 + 0.5)
    };
    let mut link: std::collections::HashMap<usize, [usize; 2]> = std::collections::HashMap::new();
    let mut add = |a: usize, b: usize| {
        for (p, q) in [(a, b), (b, a)] {
            let e = link.entry(p).or_insert([usize::MAX; 2]);
            if e[0] == usize::MAX {
                e[0] = q;
            } else {
                e[1] = q;
            }
        }
    };
    for y in 0..gh - 1 {
        for x in 0..gw - 1 {
            let c = [val(x, y) > 0.0, val(x + 1, y) > 0.0, val(x + 1, y + 1) > 0.0, val(x, y + 1) > 0.0];
            let idx = usize::from(c[0]) | usize::from(c[1]) << 1 | usize::from(c[2]) << 2 | usize::from(c[3]) << 3;
            let (top, right, bot, left) = (hid(x, y), vid(x + 1, y), hid(x, y + 1), vid(x, y));
            match idx {
                0 | 15 => {}
                1 | 14 => add(left, top),
                2 | 13 => add(top, right),
                3 | 12 => add(left, right),
                4 | 11 => add(right, bot),
                6 | 9 => add(top, bot),
                7 | 8 => add(left, bot),
                5 | 10 => {
                    let centre = (val(x, y) + val(x + 1, y) + val(x + 1, y + 1) + val(x, y + 1)) > 0.0;
                    // Corners 0 and 2 inked (5): joined through the centre or not.
                    if (idx == 5) == centre {
                        add(left, bot);
                        add(top, right);
                    } else {
                        add(left, top);
                        add(right, bot);
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    let mut seen: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut keys: Vec<usize> = link.keys().copied().collect();
    keys.sort_unstable();
    let mut loops = Vec::new();
    for start in keys {
        if seen.contains(&start) {
            continue;
        }
        let mut ids = vec![start];
        seen.insert(start);
        let (mut prev, mut cur) = (start, link[&start][0]);
        while cur != start && cur != usize::MAX && seen.insert(cur) {
            ids.push(cur);
            let l = link[&cur];
            let nx = if l[0] == prev { l[1] } else { l[0] };
            prev = cur;
            cur = nx;
        }
        if ids.len() < 3 {
            continue;
        }
        let pts: Vec<Pt> = ids.iter().map(|&i| cross(i)).collect();
        if area(&pts).abs() < o.speckle {
            continue;
        }
        let s = simplify(&pts, true, o.simplify);
        if s.len() >= 3 {
            loops.push(s);
        }
    }
    loops
}

/// Zhang-Suen thinning, then removal of staircase corners so lines are one pixel wide.
fn thin(mask: &mut [bool], w: usize, h: usize) {
    let at = |m: &[bool], x: isize, y: isize| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && m[y as usize * w + x as usize];
    // Neighbours P2..P9 clockwise from north.
    const NB: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    loop {
        let mut changed = false;
        for pass in 0..2 {
            let mut del = Vec::new();
            for y in 0..h as isize {
                for x in 0..w as isize {
                    if !at(mask, x, y) {
                        continue;
                    }
                    let p: [bool; 8] = std::array::from_fn(|i| at(mask, x + NB[i].0, y + NB[i].1));
                    let b = p.iter().filter(|&&v| v).count();
                    if !(2..=6).contains(&b) {
                        continue;
                    }
                    let a = (0..8).filter(|&i| !p[i] && p[(i + 1) % 8]).count();
                    if a != 1 {
                        continue;
                    }
                    let ok = if pass == 0 {
                        !(p[0] && p[2] && p[4]) && !(p[2] && p[4] && p[6])
                    } else {
                        !(p[0] && p[2] && p[6]) && !(p[0] && p[4] && p[6])
                    };
                    if ok {
                        del.push(y as usize * w + x as usize);
                    }
                }
            }
            changed |= !del.is_empty();
            for i in del {
                mask[i] = false;
            }
        }
        if !changed {
            break;
        }
    }
    // A pixel whose neighbours stay connected to each other without it, and that is not a line
    // end, is redundant (the inside corner of a staircase step, or a junction clump).
    loop {
        let mut changed = false;
        for y in 0..h as isize {
            for x in 0..w as isize {
                if !at(mask, x, y) {
                    continue;
                }
                let on: Vec<(isize, isize)> = NB.iter().copied().filter(|d| at(mask, x + d.0, y + d.1)).collect();
                if on.len() < 2 {
                    continue;
                }
                // Are the neighbours one 8-connected group among themselves?
                let mut grp = vec![false; on.len()];
                grp[0] = true;
                let mut stack = vec![0usize];
                while let Some(i) = stack.pop() {
                    for j in 0..on.len() {
                        if !grp[j] && (on[i].0 - on[j].0).abs() <= 1 && (on[i].1 - on[j].1).abs() <= 1 {
                            grp[j] = true;
                            stack.push(j);
                        }
                    }
                }
                if grp.iter().all(|&g| g) && on.len() <= 4 {
                    mask[y as usize * w + x as usize] = false;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Chamfer (3-4) distance to the nearest paper pixel, in pixels.
fn distance(mask: &[bool], w: usize, h: usize) -> Vec<f32> {
    let big = 1e9f32;
    let mut d: Vec<f32> = mask.iter().map(|&m| if m { big } else { 0.0 }).collect();
    let get = |d: &[f32], x: isize, y: isize| if x < 0 || y < 0 || x >= w as isize || y >= h as isize { 0.0 } else { d[y as usize * w + x as usize] };
    for y in 0..h as isize {
        for x in 0..w as isize {
            let i = y as usize * w + x as usize;
            if d[i] > 0.0 {
                let v = (get(&d, x - 1, y) + 1.0).min(get(&d, x, y - 1) + 1.0).min(get(&d, x - 1, y - 1) + std::f32::consts::SQRT_2).min(get(&d, x + 1, y - 1) + std::f32::consts::SQRT_2);
                d[i] = d[i].min(v);
            }
        }
    }
    for y in (0..h as isize).rev() {
        for x in (0..w as isize).rev() {
            let i = y as usize * w + x as usize;
            if d[i] > 0.0 {
                let v = (get(&d, x + 1, y) + 1.0).min(get(&d, x, y + 1) + 1.0).min(get(&d, x + 1, y + 1) + std::f32::consts::SQRT_2).min(get(&d, x - 1, y + 1) + std::f32::consts::SQRT_2);
                d[i] = d[i].min(v);
            }
        }
    }
    d
}

/// Centerline paths in pixel coordinates (`closed` loops repeat no point), and the median
/// stroke width in pixels.
pub fn centerline_paths(fd: &Field, o: &Opts) -> (Vec<(Vec<Pt>, bool)>, f64) {
    let (w, h) = (fd.w, fd.h);
    let mut mask: Vec<bool> = (0..w * h).map(|i| fd.ink(i % w, i / w)).collect();
    let dist = distance(&mask, w, h);
    thin(&mut mask, w, h);
    let mut widths: Vec<f32> = (0..w * h).filter(|&i| mask[i]).map(|i| dist[i] * 2.0 - 1.0).collect();
    widths.sort_by(f32::total_cmp);
    let stroke = f64::from(widths.get(widths.len() / 2).copied().unwrap_or(1.0)).max(1.0);
    let on = |m: &[bool], x: isize, y: isize| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && m[y as usize * w + x as usize];
    const NB: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    let nbrs = |m: &[bool], i: usize| -> Vec<usize> {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        NB.iter().filter(|d| on(m, x + d.0, y + d.1)).map(|d| (y + d.1) as usize * w + (x + d.0) as usize).collect()
    };
    let spur = (stroke * 1.5).max(o.speckle.sqrt() * 1.5);
    // Edges: (pixel chain, closed).
    let mut edges: Vec<(Vec<usize>, bool)>;
    let mut round = 0;
    loop {
        edges = Vec::new();
        let deg: Vec<u8> = (0..w * h).map(|i| if mask[i] { nbrs(&mask, i).len() as u8 } else { 0 }).collect();
        let is_node = |i: usize| deg[i] != 2;
        let mut used: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
        let mut visited = vec![false; w * h];
        for s in 0..w * h {
            if !mask[s] || !is_node(s) {
                continue;
            }
            visited[s] = true;
            if deg[s] == 0 {
                edges.push((vec![s], false));
                continue;
            }
            for n0 in nbrs(&mask, s) {
                if used.contains(&(s, n0)) {
                    continue;
                }
                let mut chain = vec![s, n0];
                let (mut prev, mut cur) = (s, n0);
                while !is_node(cur) {
                    visited[cur] = true;
                    let next = nbrs(&mask, cur).into_iter().find(|&q| q != prev && !(chain.len() > 2 && q == chain[chain.len() - 2]));
                    match next {
                        Some(q) => {
                            prev = cur;
                            cur = q;
                            chain.push(cur);
                        }
                        None => break,
                    }
                    if chain.len() > w * h {
                        break;
                    }
                }
                let a = chain[chain.len() - 2];
                used.insert((s, n0));
                used.insert((cur, a));
                edges.push((chain, false));
            }
        }
        // Cycles with no nodes on them.
        for s in 0..w * h {
            if !mask[s] || visited[s] {
                continue;
            }
            let mut chain = vec![s];
            visited[s] = true;
            let (mut prev, mut cur) = (usize::MAX, s);
            loop {
                let next = nbrs(&mask, cur).into_iter().find(|&q| q != prev && !visited[q]);
                match next {
                    Some(q) => {
                        visited[q] = true;
                        chain.push(q);
                        prev = cur;
                        cur = q;
                    }
                    None => break,
                }
            }
            edges.push((chain, true));
        }
        // Prune short spurs (a line end hanging off a junction), then rebuild once.
        if round >= 2 {
            break;
        }
        round += 1;
        let mut pruned = false;
        for (chain, closed) in &edges {
            if *closed || chain.len() < 2 {
                continue;
            }
            let (a, b) = (chain[0], chain[chain.len() - 1]);
            let len = chain.len() as f64;
            let end_a = deg[a] == 1;
            let end_b = deg[b] == 1;
            if len < spur && (end_a ^ end_b) {
                // Remove the pixels up to (not including) the junction.
                let body: Vec<usize> = if end_a { chain[..chain.len() - 1].to_vec() } else { chain[1..].to_vec() };
                for i in body {
                    mask[i] = false;
                }
                pruned = true;
            }
        }
        if !pruned {
            break;
        }
    }
    // Join edges that meet end to end at a pixel with exactly two of them.
    let pt = |i: usize| ((i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
    let mut open: Vec<Vec<usize>> = Vec::new();
    let mut out: Vec<(Vec<Pt>, bool)> = Vec::new();
    for (c, closed) in edges {
        if closed {
            if c.len() as f64 >= o.speckle.sqrt().max(3.0) {
                out.push((c.iter().map(|&i| pt(i)).collect(), true));
            }
        } else {
            open.push(c);
        }
    }
    let mut ends: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for (k, c) in open.iter().enumerate() {
        ends.entry(c[0]).or_default().push(k);
        ends.entry(c[c.len() - 1]).or_default().push(k);
    }
    let mut taken = vec![false; open.len()];
    for k in 0..open.len() {
        if taken[k] {
            continue;
        }
        taken[k] = true;
        let mut chain = open[k].clone();
        // Extend forward, then backward.
        for _dir in 0..2 {
            loop {
                let end = chain[chain.len() - 1];
                let cands: Vec<usize> = ends.get(&end).map(|v| v.iter().copied().filter(|&j| !taken[j]).collect()).unwrap_or_default();
                let total = ends.get(&end).map_or(0, Vec::len);
                if total != 2 || cands.len() != 1 {
                    break;
                }
                let j = cands[0];
                taken[j] = true;
                let mut nx = open[j].clone();
                if nx[0] != end {
                    nx.reverse();
                }
                chain.extend_from_slice(&nx[1..]);
            }
            chain.reverse();
        }
        let closed = chain.len() > 3 && chain[0] == chain[chain.len() - 1];
        if closed {
            chain.pop();
        }
        let joined = |i: usize| ends.get(&i).map_or(0, Vec::len) > 1;
        let attached = joined(chain[0]) || joined(chain[chain.len() - 1]);
        if (chain.len() as f64) < o.speckle.sqrt().max(2.0) && !closed && !attached {
            // A lone dot or tiny tick: keep it only if it is a real blob.
            if chain.len() == 1 && f64::from(dist[chain[0]]) * 2.0 >= stroke * 0.8 {
                out.push((vec![pt(chain[0])], false));
            }
            continue;
        }
        out.push((chain.iter().map(|&i| pt(i)).collect(), closed));
    }
    // Smooth the pixel staircase (ends stay put so joints still meet), then simplify.
    for (p, closed) in &mut out {
        let n = p.len();
        if n < 3 {
            continue;
        }
        for _ in 0..4 {
            let src = p.clone();
            for i in 0..n {
                if !*closed && (i == 0 || i == n - 1) {
                    continue;
                }
                let a = src[(i + n - 1) % n];
                let b = src[(i + 1) % n];
                p[i] = (0.5 * src[i].0 + 0.25 * (a.0 + b.0), 0.5 * src[i].1 + 0.25 * (a.1 + b.1));
            }
        }
        *p = simplify(p, *closed, o.simplify);
    }
    (out, stroke)
}

/// Map pixel paths to model units: the inked area's longer side becomes `size`, centred on the
/// origin, image-down flipped to `+Y` up. Returns the paths and the model units per pixel.
pub fn to_model<'a>(paths: impl Iterator<Item = &'a Vec<Pt>> + Clone, size: f64) -> (Vec<Vec<Pt>>, f64) {
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in paths.clone() {
        for &(x, y) in p {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
    }
    let span = (hi.0 - lo.0).max(hi.1 - lo.1).max(1.0);
    let k = size / span;
    let (cx, cy) = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
    (paths.map(|p| p.iter().map(|&(x, y)| ((x - cx) * k, (cy - y) * k)).collect()).collect(), k)
}
