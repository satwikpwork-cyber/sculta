//! Spacing relax: pushes neighbouring gems apart (or pulls them together) until their girdles sit
//! a set gap apart, optionally keeping them on a surface. A batch port of JewelCraft's interactive
//! spacing tool (`lib/spacing.py`, GPL-3.0-or-later, (c) 2026 Artem Viveritsa and Mikhail
//! Rachinskiy): the same springs, constraint passes and surface snapping, run as fixed time steps
//! until the gems stop moving.

use super::GemInstance;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

const BASE_STRENGTH: f64 = 10.0;
const CONSTRAINT_PASSES: usize = 7;
const DT: f64 = 1.0 / 60.0;

/// Settings in model units (JewelCraft's defaults are in mm: spacing 0.2, tether 0.7,
/// tolerance 0.03, strength 0.5, radius 5).
#[derive(Debug, Clone)]
pub struct RelaxParams {
    /// Target gap between girdles.
    pub spacing: f64,
    /// Gems whose girdles are at most this far apart are linked and pulled to `spacing`.
    pub tether: f64,
    /// How much a gap may shrink below `spacing` before the hard constraint pushes back.
    pub tolerance: f64,
    pub strength: f64,
    /// JewelCraft's effect radius around the fixed gems: mobility falls off linearly with the
    /// distance to the nearest fixed gem and gems beyond it stay put. `None`: every free gem moves
    /// fully.
    pub radius: Option<f64>,
    pub max_steps: usize,
    /// Springs also pull linked gems that are too far apart (JewelCraft's behaviour while
    /// dragging). Off: gems are only pushed apart, so a dense layout keeps its shape.
    pub attract: bool,
    /// Stop once no gem moves more than this in a step.
    pub settle: f64,
}

impl RelaxParams {
    /// JewelCraft's defaults for a scene with `mm_per_unit` millimetres per model unit.
    #[must_use]
    pub fn defaults(mm_per_unit: f64) -> Self {
        let u = 1.0 / mm_per_unit;
        RelaxParams {
            spacing: 0.2 * u,
            tether: 0.7 * u,
            tolerance: 0.03 * u,
            strength: 0.5,
            radius: None,
            max_steps: 4000,
            attract: false,
            settle: 1e-6 * u,
        }
    }
}

#[derive(Clone)]
struct G {
    pos: Vec3,
    radius: f64,
    locked: bool,
}

fn links(gs: &[G], tether: f64) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for i in 0..gs.len() {
        for j in (i + 1)..gs.len() {
            let d = (gs[j].pos - gs[i].pos).len();
            if (d - gs[i].radius - gs[j].radius).max(0.0) <= tether {
                out.push((i, j));
            }
        }
    }
    out
}

/// Distance of each gem to the nearest fixed gem, spread along links within `radius`
/// (JewelCraft's `_distance_map`); `None` for gems not reached.
fn distance_map(gs: &[G], lk: &[(usize, usize)], radius: f64) -> Vec<Option<f64>> {
    let mut dist: Vec<Option<f64>> = gs.iter().map(|g| g.locked.then_some(0.0)).collect();
    let fixed: Vec<Vec3> = gs.iter().filter(|g| g.locked).map(|g| g.pos).collect();
    let mut adj = vec![Vec::new(); gs.len()];
    for &(a, b) in lk {
        adj[a].push(b);
        adj[b].push(a);
    }
    let mut queue: std::collections::VecDeque<usize> =
        (0..gs.len()).filter(|&i| gs[i].locked).collect();
    while let Some(i) = queue.pop_front() {
        for &j in &adj[i] {
            if gs[j].locked {
                continue;
            }
            let d = fixed
                .iter()
                .map(|p| (gs[j].pos - *p).len())
                .fold(f64::INFINITY, f64::min);
            if d > radius {
                continue;
            }
            if dist[j].is_none_or(|old| d < old) {
                dist[j] = Some(d);
                queue.push_back(j);
            }
        }
    }
    dist
}

/// Triangles bucketed in a uniform grid, so short snapping rays test only nearby ones.
struct TriGrid {
    tris: Vec<[Vec3; 3]>,
    cell: f64,
    cells: std::collections::HashMap<(i64, i64, i64), Vec<u32>>,
}

impl TriGrid {
    fn new(tris: Vec<[Vec3; 3]>, cell: f64) -> Self {
        let cell = cell.max(1e-9);
        let mut cells: std::collections::HashMap<(i64, i64, i64), Vec<u32>> =
            std::collections::HashMap::new();
        let key = |x: f64| (x / cell).floor() as i64;
        for (i, t) in tris.iter().enumerate() {
            let lo = Vec3::new(
                t[0].x.min(t[1].x).min(t[2].x),
                t[0].y.min(t[1].y).min(t[2].y),
                t[0].z.min(t[1].z).min(t[2].z),
            );
            let hi = Vec3::new(
                t[0].x.max(t[1].x).max(t[2].x),
                t[0].y.max(t[1].y).max(t[2].y),
                t[0].z.max(t[1].z).max(t[2].z),
            );
            for x in key(lo.x)..=key(hi.x) {
                for y in key(lo.y)..=key(hi.y) {
                    for z in key(lo.z)..=key(hi.z) {
                        cells.entry((x, y, z)).or_default().push(i as u32);
                    }
                }
            }
        }
        TriGrid { tris, cell, cells }
    }

    fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// Nearest hit of the segment `o + d t`, `0 <= t <= max`: distance and unit face normal.
    fn ray(&self, o: Vec3, d: Vec3, max: f64) -> Option<(f64, Vec3)> {
        let e = o + d * max;
        let key = |x: f64| (x / self.cell).floor() as i64;
        let mut cand: Vec<u32> = Vec::new();
        for x in key(o.x.min(e.x))..=key(o.x.max(e.x)) {
            for y in key(o.y.min(e.y))..=key(o.y.max(e.y)) {
                for z in key(o.z.min(e.z))..=key(o.z.max(e.z)) {
                    if let Some(c) = self.cells.get(&(x, y, z)) {
                        cand.extend_from_slice(c);
                    }
                }
            }
        }
        cand.sort_unstable();
        cand.dedup();
        let tris: Vec<[Vec3; 3]> = cand.iter().map(|&i| self.tris[i as usize]).collect();
        ray_hit(&tris, o, d, max)
    }
}

fn ray_hit(tris: &[[Vec3; 3]], o: Vec3, d: Vec3, max: f64) -> Option<(f64, Vec3)> {
    let mut best: Option<(f64, Vec3)> = None;
    for t in tris {
        let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
        let p = d.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1e-18 {
            continue;
        }
        let inv = 1.0 / det;
        let s = o - t[0];
        let u = s.dot(p) * inv;
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let q = s.cross(e1);
        let v = d.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        let dist = e2.dot(q) * inv;
        if dist >= 0.0 && dist <= max && best.is_none_or(|b| dist < b.0) {
            best = Some((dist, e1.cross(e2).normalized()));
        }
    }
    best
}

/// Rotation (row-major) taking unit `a` to unit `b` by the shortest arc.
fn rotation_between(a: Vec3, b: Vec3) -> [[f64; 3]; 3] {
    let v = a.cross(b);
    let c = a.dot(b);
    if c < -1.0 + 1e-12 {
        // Half turn about any axis perpendicular to a.
        let seed = if a.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let k = (seed - a * a.dot(seed)).normalized();
        return [
            [2.0 * k.x * k.x - 1.0, 2.0 * k.x * k.y, 2.0 * k.x * k.z],
            [2.0 * k.y * k.x, 2.0 * k.y * k.y - 1.0, 2.0 * k.y * k.z],
            [2.0 * k.z * k.x, 2.0 * k.z * k.y, 2.0 * k.z * k.z - 1.0],
        ];
    }
    let f = 1.0 / (1.0 + c);
    [
        [
            1.0 - f * (v.y * v.y + v.z * v.z),
            f * v.x * v.y - v.z,
            f * v.x * v.z + v.y,
        ],
        [
            f * v.x * v.y + v.z,
            1.0 - f * (v.x * v.x + v.z * v.z),
            f * v.y * v.z - v.x,
        ],
        [
            f * v.x * v.z - v.y,
            f * v.y * v.z + v.x,
            1.0 - f * (v.x * v.x + v.y * v.y),
        ],
    ]
}

fn mat_mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut m = [[0.0; 3]; 3];
    for (r, row) in m.iter_mut().enumerate() {
        for (c, x) in row.iter_mut().enumerate() {
            *x = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    m
}

/// Where each gem ends up: new girdle centre and the rotation (row-major, about the old centre)
/// that takes the old frame to the new one.
#[derive(Debug, Clone)]
pub struct RelaxMove {
    pub origin: Vec3,
    pub rotation: [[f64; 3]; 3],
}

/// Relax `gems` against each other and the `fixed` ones, which never move. With a `surface`, each
/// moved gem is snapped onto it along its table axis and turned to the surface normal, as
/// JewelCraft's Snap to Surface does. Returns one move per gem in `gems` and the number of steps.
#[must_use]
pub fn relax(
    gems: &[GemInstance],
    fixed: &[GemInstance],
    surface: Option<&PolyMesh>,
    p: &RelaxParams,
) -> (Vec<RelaxMove>, usize) {
    let radius_of = |g: &GemInstance| {
        let [w, l, _] = g.dims();
        w.max(l) / 2.0
    };
    let mut gs: Vec<G> = gems
        .iter()
        .map(|g| G {
            pos: g.origin,
            radius: radius_of(g),
            locked: false,
        })
        .chain(fixed.iter().map(|g| G {
            pos: g.origin,
            radius: radius_of(g),
            locked: true,
        }))
        .collect();
    let mut axes: Vec<Vec3> = gems.iter().map(GemInstance::up).collect();
    let ident = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut rots: Vec<[[f64; 3]; 3]> = vec![ident; gems.len()];
    let reach_max = gems
        .iter()
        .map(|g| g.dims().iter().fold(0.0f64, |a, b| a.max(*b)))
        .fold(0.0, f64::max)
        * 4.0;
    let grid = TriGrid::new(
        surface.map_or_else(Vec::new, |m| {
            let mut t = Vec::new();
            for f in &m.faces {
                for k in 1..f.verts.len().saturating_sub(1) {
                    t.push([
                        m.verts[f.verts[0]],
                        m.verts[f.verts[k]],
                        m.verts[f.verts[k + 1]],
                    ]);
                }
            }
            t
        }),
        reach_max,
    );
    let n = gems.len();
    let alpha = 1.0 - (-BASE_STRENGTH * p.strength * DT).exp();
    let mut steps = 0;
    for step in 0..p.max_steps {
        steps = step + 1;
        let lk = links(&gs, p.tether);
        let mobility: Vec<f64> = match p.radius {
            Some(r) => distance_map(&gs, &lk, r)
                .iter()
                .zip(&gs)
                .map(|(d, g)| {
                    if g.locked {
                        0.0
                    } else {
                        d.map_or(0.0, |d| 1.0 - d / r)
                    }
                })
                .collect(),
            None => gs
                .iter()
                .map(|g| if g.locked { 0.0 } else { 1.0 })
                .collect(),
        };
        let active = |i: usize| p.radius.is_none() || mobility[i] > 0.0 || gs[i].locked;
        let mut offs = vec![Vec3::ZERO; gs.len()];
        // Springs.
        for &(a, b) in &lk {
            if !(active(a) && active(b)) {
                continue;
            }
            let (m1, m2) = (mobility[a], mobility[b]);
            let mt = m1 + m2;
            if mt == 0.0 {
                continue;
            }
            let ov = gs[b].pos - gs[a].pos;
            let d = ov.len();
            let dir = if d > 0.0 { ov * (1.0 / d) } else { Vec3::X };
            let target = gs[a].radius + gs[b].radius + p.spacing;
            if !p.attract && d >= target {
                continue;
            }
            let influence = if p.radius.is_some() {
                mobility[a].max(mobility[b]).max(0.0)
            } else {
                1.0
            };
            let a_i = 1.0 - (-BASE_STRENGTH * p.strength * influence * DT).exp();
            let corr = dir * ((d - target) * a_i);
            offs[a] += corr * (m1 / mt);
            offs[b] += corr * (-m2 / mt);
        }
        // Hard constraints: no gap below spacing - tolerance.
        let mut prop: Vec<Vec3> = gs
            .iter()
            .zip(&offs)
            .map(|(g, o)| if g.locked { g.pos } else { g.pos + *o })
            .collect();
        let compressed = p.spacing - p.tolerance.min(p.spacing);
        for _ in 0..CONSTRAINT_PASSES {
            let mut changed = false;
            for &(a, b) in &lk {
                if !(active(a) && active(b)) || (gs[a].locked && gs[b].locked) {
                    continue;
                }
                let target = gs[a].radius + gs[b].radius + compressed;
                let ov = prop[b] - prop[a];
                let d = ov.len();
                if d >= target {
                    continue;
                }
                let dir = if d > 0.0 {
                    ov * (1.0 / d)
                } else {
                    let cur = gs[b].pos - gs[a].pos;
                    if cur.len_sq() > 0.0 {
                        cur.normalized()
                    } else {
                        Vec3::X
                    }
                };
                let (m1, m2) = (mobility[a], mobility[b]);
                let mt = m1 + m2;
                if mt == 0.0 {
                    continue;
                }
                let corr = dir * ((target - d) * alpha);
                prop[a] = prop[a] - corr * (m1 / mt);
                prop[b] += corr * (m2 / mt);
                changed = true;
            }
            if !changed {
                break;
            }
        }
        // Move (and snap).
        let mut moved = 0.0f64;
        for i in 0..n {
            let off = prop[i] - gs[i].pos;
            if off.len() <= p.settle {
                continue;
            }
            let mut next = prop[i];
            if !grid.is_empty() {
                let ax = axes[i];
                let reach = gems[i].dims().iter().fold(0.0f64, |a, b| a.max(*b)) * 2.0;
                let mut best: Option<(Vec3, Vec3)> = None;
                for dir in [ax, -ax] {
                    if let Some((t, nrm)) = grid.ray(next - dir * reach, dir, reach * 2.0) {
                        let hit = next - dir * reach + dir * t;
                        if best.is_none_or(|b| (hit - next).len_sq() < (b.0 - next).len_sq()) {
                            best = Some((hit, nrm));
                        }
                    }
                }
                if let Some((hit, nrm)) = best {
                    next = hit;
                    // Turn the gem by the shortest arc onto the normal, step by step like
                    // JewelCraft's `_align_rotation_to_normal`.
                    rots[i] = mat_mul(&rotation_between(axes[i], nrm), &rots[i]);
                    axes[i] = nrm;
                }
            }
            moved = moved.max((next - gs[i].pos).len());
            gs[i].pos = next;
        }
        if moved <= p.settle {
            break;
        }
    }
    let moves = (0..n)
        .map(|i| RelaxMove {
            origin: gs[i].pos,
            rotation: rots[i],
        })
        .collect();
    (moves, steps)
}

/// Apply relax moves to a part made of gems: each connected piece of the mesh (by shared
/// vertices) goes with the gem whose girdle centre it surrounds.
///
/// # Errors
/// Pieces that hold no gem, or gems without their own piece.
pub fn apply_moves(mesh: &PolyMesh, moves: &[RelaxMove]) -> Result<PolyMesh, String> {
    let gems = mesh.gems().to_vec();
    if gems.len() != moves.len() {
        return Err("one move per gem".into());
    }
    // Connected pieces (union-find over face corners).
    let mut parent: Vec<usize> = (0..mesh.verts.len()).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for f in &mesh.faces {
        for w in 1..f.verts.len() {
            let (a, b) = (find(&mut parent, f.verts[0]), find(&mut parent, f.verts[w]));
            if a != b {
                parent[a] = b;
            }
        }
    }
    let mut piece_of = vec![usize::MAX; mesh.verts.len()];
    let mut pieces: Vec<(crate::math::Aabb, Vec3, usize)> = Vec::new();
    let mut root_piece = std::collections::HashMap::new();
    for f in &mesh.faces {
        for &v in &f.verts {
            if piece_of[v] != usize::MAX {
                continue;
            }
            let r = find(&mut parent, v);
            let id = *root_piece.entry(r).or_insert_with(|| {
                pieces.push((crate::math::Aabb::empty(), Vec3::ZERO, 0));
                pieces.len() - 1
            });
            piece_of[v] = id;
            pieces[id].0.include(mesh.verts[v]);
            pieces[id].1 += mesh.verts[v];
            pieces[id].2 += 1;
        }
    }
    let mut gem_of_piece = vec![usize::MAX; pieces.len()];
    for (pi, (bb, sum, cnt)) in pieces.iter().enumerate() {
        let c = *sum * (1.0 / (*cnt).max(1) as f64);
        let pad = (bb.max - bb.min).len() * 1e-6;
        let inside = |o: Vec3| {
            o.x >= bb.min.x - pad
                && o.x <= bb.max.x + pad
                && o.y >= bb.min.y - pad
                && o.y <= bb.max.y + pad
                && o.z >= bb.min.z - pad
                && o.z <= bb.max.z + pad
        };
        gem_of_piece[pi] = (0..gems.len())
            .filter(|&g| inside(gems[g].origin))
            .min_by(|&a, &b| (gems[a].origin - c).len().total_cmp(&(gems[b].origin - c).len()))
            .ok_or("relax moves parts made only of gems (gem(), distribute(), instance_faces()); this part has other geometry")?;
    }
    let mut used = vec![0usize; gems.len()];
    for &g in &gem_of_piece {
        used[g] += 1;
    }
    if used.contains(&0) {
        return Err("relax needs each gem as its own separate piece (gems merged with each other or with settings can't be moved apart)".into());
    }
    let mut out = mesh.clone();
    for (v, p) in out.verts.iter_mut().zip(&piece_of) {
        if *p == usize::MAX {
            continue;
        }
        let g = gem_of_piece[*p];
        *v = (*v - gems[g].origin).mul_mat3(&moves[g].rotation) + moves[g].origin;
    }
    if let Some(meta) = out.render_meta.as_mut() {
        for (g, mv) in meta.gems.iter_mut().zip(moves) {
            let mut ng = g.rotated_mat3(&mv.rotation);
            ng.origin = mv.origin;
            *g = ng;
        }
    }
    Ok(out)
}

/// Gem meshes rebuilt from their records after a move (for parts whose gems were fused, e.g.
/// overlapping copies from one `at=[...]` batch): each gem is made again with its cut, stone
/// and size and placed in its new frame.
///
/// # Errors
/// Unknown cuts, or mirrored gem frames.
pub fn rebuild_moved(mesh: &PolyMesh, moves: &[RelaxMove], op_id: u32) -> Result<PolyMesh, String> {
    let mut out = PolyMesh::new();
    for (g, mv) in mesh.gems().iter().zip(moves) {
        let mut ng = g.rotated_mat3(&mv.rotation);
        ng.origin = mv.origin;
        let [w, l, h] = ng.dims();
        let (x, y, z) = (
            ng.axes[0].normalized(),
            ng.axes[1].normalized(),
            ng.axes[2].normalized(),
        );
        if x.cross(y).dot(z) < 0.0 {
            return Err(
                "can't rebuild a mirrored gem; keep gems apart so each is its own piece".into(),
            );
        }
        let size = super::GemSize {
            size: None,
            w: Some(w),
            l: Some(l),
            h: Some(h),
        };
        let mut m = super::make_gem(&g.cut, &g.stone, size, op_id)?;
        m.rotate_mat3(&[[x.x, y.x, z.x], [x.y, y.y, z.y], [x.z, y.z, z.z]]);
        m.translate(ng.origin);
        out.append_mesh(&m);
    }
    Ok(out)
}
