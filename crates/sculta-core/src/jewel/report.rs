//! Reports: metal weight, ring size of a band, JewelCraft's design report and gem map. Ported from
//! JewelCraft's `weighting`, `design_report` and `gem_map` (GPL-3.0-or-later, (c) 2015-2026
//! Mikhail Rachinskiy).

use std::fmt::Write as _;

use serde_json::{json, Value};

use super::layout::{circumference_to_size, RingFormat};
use super::{cut as find_cut, gem_overlaps, gem_table, unit_dims, unit_verts, GemInstance, GemRow};
use crate::math::Vec3;
use crate::mesh::PolyMesh;

// ---------------------------------------------------------------------------------------------
// Metals (assets/weighting/Precious.json and Base.json)
// ---------------------------------------------------------------------------------------------

/// A metal from JewelCraft's weighting library; density in g/cm³.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metal {
    pub name: &'static str,
    pub composition: &'static str,
    pub density: f64,
    /// Linear-RGB specular color at normal incidence (F0), for a physically based metal
    /// material. Pure metals use measured values; alloys are blends of them.
    pub f0: [f32; 3],
}

const fn m(name: &'static str, composition: &'static str, density: f64, f0: [f32; 3]) -> Metal {
    Metal {
        name,
        composition,
        density,
        f0,
    }
}

/// A physically based, polished material for a metal: fully metallic, with the metal's
/// color, and `roughness` (about `0.1` for a high polish, `0.4` and up for satin or matte).
pub fn metal_material(mt: &Metal, roughness: f32) -> crate::Material {
    let c = mt.f0.map(crate::export::linear_to_srgb);
    crate::Material {
        name: mt.name.to_string(),
        color: [c[0], c[1], c[2], 1.0],
        metallic: 1.0,
        roughness: roughness.clamp(0.0, 1.0),
        ..crate::Material::default()
    }
}

/// JewelCraft's Precious and Base metal lists.
pub const METALS: &[Metal] = &[
    m("Yellow Gold 24K", "Au 99.9%", 19.32, [1.000, 0.766, 0.336]),
    m(
        "Yellow Gold 22K",
        "Au 91.6%, Ag 4.9%, Cu 3.5%",
        17.86,
        [0.990, 0.760, 0.350],
    ),
    m(
        "Yellow Gold 18K",
        "Au 75.3%, Ag 16.5%, Cu 6.7%, Zn 1.5%",
        15.53,
        [0.975, 0.745, 0.395],
    ),
    m(
        "Yellow Gold 14K",
        "Au 58.4%, Ag 9.8%, Cu 28%, Zn 3.8%",
        13.05,
        [0.950, 0.735, 0.440],
    ),
    m(
        "Yellow Gold 10K",
        "Au 41.7%, Ag 11.2%, Cu 40.5%, Zn 6.6%",
        11.47,
        [0.920, 0.720, 0.470],
    ),
    m(
        "White Gold 18K Pd",
        "Au 78.7%, Cu 8.3%, Pd 13%",
        15.66,
        [0.820, 0.780, 0.710],
    ),
    m(
        "White Gold 18K Ni",
        "Au 75.15%, Cu 8.75%, Ni 12%, Zn 4.1%",
        14.69,
        [0.800, 0.770, 0.700],
    ),
    m(
        "White Gold 14K Pd",
        "Au 58.55%, Cu 7.2%, Ag 20%, Pd 13.5%, Zn 0.75%",
        14.6,
        [0.810, 0.770, 0.690],
    ),
    m(
        "White Gold 14K Ni",
        "Au 58.43%, Cu 21%, Ni 12.73%, Zn 7.84%",
        12.61,
        [0.800, 0.760, 0.680],
    ),
    m(
        "White Gold 10K",
        "Au 41.7%, Cu 35.7%, Ni 10.3%, Zn 12.3%",
        10.99,
        [0.800, 0.750, 0.660],
    ),
    m(
        "Rose Gold 18K",
        "Au 75.3%, Cu 23.3%, Ag 1.2%, Zn 0.2%",
        15.02,
        [0.980, 0.710, 0.520],
    ),
    m(
        "Rose Gold 14K",
        "Au 58.4%, Cu 39.2%, Ag 2%, Zn 0.4%",
        13.03,
        [0.970, 0.670, 0.530],
    ),
    m(
        "Rose Gold 10K",
        "Au 41.5%, Cu 55%, Ag 3%, Zn 0.5%",
        11.52,
        [0.960, 0.650, 0.530],
    ),
    m("Platinum 950", "Pt 95%, Ru 5%", 20.7, [0.673, 0.637, 0.585]),
    m(
        "Platinum 900",
        "Pt 90%, Ir 10%",
        21.54,
        [0.673, 0.637, 0.585],
    ),
    m(
        "Palladium 950",
        "Pd 95%, Ru 5%",
        12.16,
        [0.733, 0.697, 0.652],
    ),
    m(
        "Silver Sterling",
        "Ag 92.5%, Cu 7.5%",
        10.36,
        [0.962, 0.949, 0.922],
    ),
    m("Brass", "Cu 85%, Zn 15%", 8.75, [0.910, 0.778, 0.423]),
    m("Bronze", "Cu 92%, Sn 8%", 8.8, [0.875, 0.635, 0.415]),
    m("Steel Stainless", "Grade 420", 7.75, [0.670, 0.640, 0.600]),
    m("Titanium", "Ti6Al4V", 4.43, [0.542, 0.497, 0.449]),
];

fn tokens(s: &str) -> Vec<String> {
    let mut t: Vec<String> = s
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| match w {
            "sterling" => "sterling".to_string(),
            "stainless" => "stainless".to_string(),
            "pt" => "platinum".to_string(),
            "pd" => "pd".to_string(),
            w => w.to_string(),
        })
        .collect();
    t.sort();
    t.dedup();
    t
}

/// Find a metal by name, in any word order and case: `"18k yellow gold"`, `"silver"`,
/// `"platinum 950"`. Words must pick out exactly one metal.
///
/// # Errors
/// No match, or several (the message lists them).
pub fn metal(name: &str) -> Result<&'static Metal, String> {
    let want = tokens(name);
    if want.is_empty() {
        return Err("empty metal name".into());
    }
    let exact: Vec<&Metal> = METALS.iter().filter(|mt| tokens(mt.name) == want).collect();
    if exact.len() == 1 {
        return Ok(exact[0]);
    }
    let hits: Vec<&Metal> = METALS
        .iter()
        .filter(|mt| {
            let have = tokens(mt.name);
            want.iter().all(|w| have.contains(w))
        })
        .collect();
    match hits.len() {
        1 => Ok(hits[0]),
        0 => Err(format!(
            "unknown metal '{name}' (metals: {}; or give density= in g/cm³)",
            METALS.iter().map(|m| m.name).collect::<Vec<_>>().join(", ")
        )),
        _ => Err(format!(
            "metal '{name}' matches {}; name one",
            hits.iter().map(|m| m.name).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// Grams of metal for a volume in mm³ and a density in g/cm³, rounded to 0.01 g like JewelCraft.
#[must_use]
pub fn weight_g(volume_mm3: f64, density: f64) -> f64 {
    (volume_mm3 * density / 1000.0 * 100.0).round() / 100.0
}

/// Enclosed volume of a closed mesh (absolute signed volume, as `bmesh.calc_volume`).
#[must_use]
pub fn mesh_volume(m: &PolyMesh) -> f64 {
    m.signed_volume().abs()
}

// ---------------------------------------------------------------------------------------------
// Ring size of a band
// ---------------------------------------------------------------------------------------------

/// The bore of a ring: inner diameter (model units), the axis it runs along and its centre.
#[derive(Debug, Clone, Copy)]
pub struct RingBore {
    pub diameter: f64,
    pub axis: Vec3,
    pub center: Vec3,
}

/// Measure the finger hole of a band: the axis is the box's thinnest direction (X, Y or Z), and
/// the diameter is twice the closest approach of the mesh to that axis through the box centre.
/// `None` when nothing surrounds the axis (no hole there).
#[must_use]
pub fn ring_bore(mesh: &PolyMesh) -> Option<RingBore> {
    let bb = mesh.aabb();
    let ext = bb.max - bb.min;
    let e = [ext.x, ext.y, ext.z];
    let k = (0..3).min_by(|&a, &b| e[a].total_cmp(&e[b]))?;
    let (i, j) = ((k + 1) % 3, (k + 2) % 3);
    let c = (bb.min + bb.max) * 0.5;
    let comp = |p: Vec3, n: usize| [p.x, p.y, p.z][n];
    let flat = |p: Vec3| (comp(p, i) - comp(c, i), comp(p, j) - comp(c, j));
    let mut best = f64::INFINITY;
    // Closest approach of every edge (seen down the axis) to the centre.
    for f in &mesh.faces {
        let n = f.verts.len();
        for a in 0..n {
            let (p, q) = (
                flat(mesh.verts[f.verts[a]]),
                flat(mesh.verts[f.verts[(a + 1) % n]]),
            );
            let d = (q.0 - p.0, q.1 - p.1);
            let l2 = d.0 * d.0 + d.1 * d.1;
            let t = if l2 > 0.0 {
                (-(p.0 * d.0 + p.1 * d.1) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (x, y) = (p.0 + d.0 * t, p.1 + d.1 * t);
            best = best.min((x * x + y * y).sqrt());
        }
    }
    let half = e[i].min(e[j]) / 2.0;
    if !best.is_finite() || best < 0.05 * half {
        return None;
    }
    // A hole must be surrounded: some geometry on every side of the axis.
    let mut quad = [false; 4];
    for &v in &mesh.verts {
        let (x, y) = flat(v);
        quad[usize::from(x >= 0.0) + 2 * usize::from(y >= 0.0)] = true;
    }
    if !quad.iter().all(|q| *q) {
        return None;
    }
    // ... and open along the axis: no face may cover the centre when seen down the axis.
    for f in &mesh.faces {
        let poly: Vec<(f64, f64)> = f.verts.iter().map(|&v| flat(mesh.verts[v])).collect();
        let mut inside = false;
        let n = poly.len();
        for a in 0..n {
            let (p, q) = (poly[a], poly[(a + n - 1) % n]);
            if (p.1 > 0.0) != (q.1 > 0.0) && 0.0 < (q.0 - p.0) * (0.0 - p.1) / (q.1 - p.1) + p.0 {
                inside = !inside;
            }
        }
        if inside {
            return None;
        }
    }
    let mut axis = Vec3::ZERO;
    match k {
        0 => axis.x = 1.0,
        1 => axis.y = 1.0,
        _ => axis.z = 1.0,
    }
    Some(RingBore {
        diameter: 2.0 * best,
        axis,
        center: c,
    })
}

/// Ring size labels for an inner diameter in mm: `(system, size)`, `-` when a system has none.
#[must_use]
pub fn ring_sizes(diameter_mm: f64) -> Vec<(&'static str, String)> {
    let cir = diameter_mm * std::f64::consts::PI;
    [
        RingFormat::Us,
        RingFormat::Uk,
        RingFormat::Ch,
        RingFormat::Jp,
        RingFormat::Hk,
    ]
    .iter()
    .map(|f| {
        (
            f.label(),
            circumference_to_size(cir, *f).unwrap_or_else(|| "-".into()),
        )
    })
    .collect()
}

// ---------------------------------------------------------------------------------------------
// Design report
// ---------------------------------------------------------------------------------------------

/// Metal weight line of a report.
#[derive(Debug, Clone)]
pub struct WeightEntry {
    /// Part name, or `"total"`.
    pub part: String,
    pub metal: String,
    pub volume_mm3: f64,
    pub grams: f64,
}

/// JewelCraft's design report: gems, warnings, metal weight, ring size and overall dimensions.
#[derive(Debug, Clone, Default)]
pub struct DesignReport {
    pub warnings: Vec<String>,
    pub gems: Vec<GemRow>,
    pub weights: Vec<WeightEntry>,
    /// Inner diameter (mm) and the part it was measured on.
    pub ring: Option<(String, f64)>,
    /// Overall size of the piece in mm.
    pub dimensions: Option<[f64; 3]>,
}

impl DesignReport {
    /// Build a report. `gems` in model units; `metal_parts` are `(name, mesh)` pairs weighed in
    /// `metal`; `ring` is the band to size; `bbox_mm` the piece's overall size.
    #[must_use]
    pub fn build(
        gems: &[GemInstance],
        metal_parts: &[(String, &PolyMesh)],
        metal: Option<&Metal>,
        ring: Option<(String, &PolyMesh)>,
        bbox_mm: Option<[f64; 3]>,
        mm_per_unit: f64,
    ) -> Self {
        let mut r = DesignReport {
            gems: gem_table(gems, mm_per_unit),
            dimensions: bbox_mm,
            ..Default::default()
        };
        if gems
            .iter()
            .any(|g| find_cut(&g.cut).is_none() || super::stone(&g.stone).is_none())
        {
            r.warnings
                .push("Unknown gem IDs, carats are not calculated for marked gems (*)".into());
        }
        if !gem_overlaps(gems, 0.1 / mm_per_unit).is_empty() {
            r.warnings.push("Overlapping gems".into());
        }
        if let Some(mt) = metal {
            let v3 = mm_per_unit.powi(3);
            let mut total = 0.0;
            for (name, mesh) in metal_parts {
                let vol = mesh_volume(mesh) * v3;
                total += vol;
                r.weights.push(WeightEntry {
                    part: name.clone(),
                    metal: mt.name.into(),
                    volume_mm3: (vol * 100.0).round() / 100.0,
                    grams: weight_g(vol, mt.density),
                });
            }
            if metal_parts.len() > 1 {
                r.weights.push(WeightEntry {
                    part: "total".into(),
                    metal: mt.name.into(),
                    volume_mm3: (total * 100.0).round() / 100.0,
                    grams: weight_g(total, mt.density),
                });
            }
        }
        if let Some((name, mesh)) = ring {
            match ring_bore(mesh) {
                Some(b) => {
                    r.ring = Some((name, (b.diameter * mm_per_unit * 100.0).round() / 100.0))
                }
                None => r
                    .warnings
                    .push(format!("Ring size: '{name}' has no finger hole to measure")),
            }
        }
        r
    }

    /// Plain-text report.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut s = String::from("design_report:");
        for w in &self.warnings {
            let _ = write!(s, "\n  WARNING: {w}");
        }
        if !self.gems.is_empty() {
            let qty: usize = self.gems.iter().map(|g| g.qty).sum();
            let ct: f64 = self.gems.iter().map(|g| g.ct_sum).sum();
            let _ = write!(s, "\n  Gems: {qty} stone(s), {ct:.3} ct");
            for g in &self.gems {
                let _ = write!(
                    s,
                    "\n    {} {} {} mm  x{}  {:.3} ct each  {:.3} ct",
                    g.stone,
                    g.cut,
                    g.size_label(),
                    g.qty,
                    g.ct,
                    g.ct_sum
                );
            }
        }
        for w in &self.weights {
            let _ = write!(
                s,
                "\n  Weight ({}): {:.2} g {} ({:.2} mm³)",
                w.part, w.grams, w.metal, w.volume_mm3
            );
        }
        if let Some((name, d)) = &self.ring {
            let sizes: Vec<String> = ring_sizes(*d)
                .iter()
                .map(|(f, v)| format!("{f} {v}"))
                .collect();
            let _ = write!(
                s,
                "\n  Ring size ({name}): {d:.2} mm inner diameter ({})",
                sizes.join(", ")
            );
        }
        if let Some(d) = self.dimensions {
            let _ = write!(
                s,
                "\n  Dimensions: {:.2} × {:.2} × {:.2} mm",
                d[0], d[1], d[2]
            );
        }
        s
    }

    /// The report as JSON, laid out like JewelCraft's `Design Report.json`
    /// (`warnings`, `gems`, `weight`, `ring_size`, `dimensions`).
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut o = serde_json::Map::new();
        if !self.warnings.is_empty() {
            o.insert("warnings".into(), json!(self.warnings));
        }
        if !self.gems.is_empty() {
            let gems: Vec<Value> = self
                .gems
                .iter()
                .map(|g| {
                    let sym = find_cut(&g.cut).is_some_and(|c| c.xy_symmetric);
                    let size = if sym {
                        json!(g.size[1])
                    } else {
                        json!([g.size[1], g.size[0]])
                    };
                    json!({"stone": g.stone, "cut": g.cut, "color": g.color, "size": size,
                           "ct": g.ct, "qty": g.qty, "ct_sum": g.ct_sum})
                })
                .collect();
            o.insert("gems".into(), Value::Array(gems));
        }
        if !self.weights.is_empty() {
            let single = self.weights.len() == 1;
            let label = |w: &WeightEntry| {
                if single {
                    w.metal.clone()
                } else {
                    format!("{} ({})", w.metal, w.part)
                }
            };
            let w: Vec<Value> = self
                .weights
                .iter()
                .map(|w| json!({"name": label(w), "value": w.grams}))
                .collect();
            o.insert("weight".into(), Value::Array(w));
            let v: Vec<Value> = self
                .weights
                .iter()
                .map(|w| json!({"name": if single { "Volume".to_string() } else { format!("Volume ({})", w.part) }, "value": w.volume_mm3}))
                .collect();
            o.insert("volume".into(), Value::Array(v));
        }
        if let Some((name, d)) = &self.ring {
            let _ = name;
            let mut v = Vec::new();
            for (f, size) in ring_sizes(*d) {
                // Numbers stay numbers (US 4.5, CH 12), like JewelCraft's report; UK letters are text.
                let value = match size.parse::<f64>() {
                    Ok(x) => json!(x),
                    Err(_) if size == "-" => Value::Null,
                    Err(_) => json!(size),
                };
                v.push(json!({"name": format!("Ring Size ({f})"), "value": value}));
            }
            v.push(json!({"name": "Ring Size (DIAMETER)", "value": d}));
            o.insert("ring_size".into(), Value::Array(v));
        }
        if let Some(d) = self.dimensions {
            o.insert(
                "dimensions".into(),
                json!([{"name": "Dimensions", "value": d}]),
            );
        }
        Value::Object(o)
    }
}

// ---------------------------------------------------------------------------------------------
// Gem map
// ---------------------------------------------------------------------------------------------

/// JewelCraft's default gem map palette (generated: full hue range, 6 colours, then lightened).
const PALETTE: [&str; 24] = [
    "#ff2727", "#ffff27", "#27ff27", "#27ffff", "#2727ff", "#ff27ff", "#ff8181", "#ffff81",
    "#81ff81", "#81ffff", "#8181ff", "#ff81ff", "#ffadad", "#ffffad", "#adffad", "#adffff",
    "#adadff", "#ffadff", "#ffcece", "#ffffce", "#ceffce", "#ceffff", "#ceceff", "#ffceff",
];

/// Which way the gem map looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapView {
    /// Along the gems' mean table direction (top view when they disagree).
    Auto,
    Top,
    Bottom,
    Front,
    Back,
    Right,
    Left,
}

impl MapView {
    /// # Errors
    /// Unknown view names.
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "auto" => Self::Auto,
            "top" => Self::Top,
            "bottom" => Self::Bottom,
            "front" => Self::Front,
            "back" => Self::Back,
            "right" => Self::Right,
            "left" => Self::Left,
            o => {
                return Err(format!(
                    "unknown gem map view '{o}' (auto, top, bottom, front, back, right, left)"
                ))
            }
        })
    }
}

/// Screen basis (right, up, toward the viewer) for a view.
fn view_basis(view: MapView, gems: &[GemInstance]) -> (Vec3, Vec3, Vec3) {
    let v = |x, y, z| Vec3::new(x, y, z);
    match view {
        MapView::Top => (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)),
        MapView::Bottom => (v(1.0, 0.0, 0.0), v(0.0, -1.0, 0.0), v(0.0, 0.0, -1.0)),
        MapView::Front => (v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0), v(0.0, -1.0, 0.0)),
        MapView::Back => (v(-1.0, 0.0, 0.0), v(0.0, 0.0, 1.0), v(0.0, 1.0, 0.0)),
        MapView::Right => (v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0), v(1.0, 0.0, 0.0)),
        MapView::Left => (v(0.0, -1.0, 0.0), v(0.0, 0.0, 1.0), v(-1.0, 0.0, 0.0)),
        MapView::Auto => {
            let mean =
                gems.iter().fold(Vec3::ZERO, |s, g| s + g.up()) * (1.0 / gems.len().max(1) as f64);
            if mean.len() < 0.5 {
                return view_basis(MapView::Top, gems);
            }
            let toward = mean.normalized();
            let seed = if toward.z.abs() < 0.9 {
                Vec3::Z
            } else {
                Vec3::Y
            };
            let up = (seed - toward * toward.dot(seed)).normalized();
            (up.cross(toward), up, toward)
        }
    }
}

fn hull(mut pts: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    pts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let mut lower: Vec<(f64, f64)> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<(f64, f64)> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// A gem outline in view space: depth toward the viewer, kind index, hull points (mm).
type Shape2d = (f64, usize, Vec<(f64, f64)>);

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Gem map of a scene's gems, or of one part's: the SVG, the number of gems and the view used.
/// `view` is `top|bottom|front|back|right|left`; anything else (`auto`, `quad`, `iso`) looks down
/// the gems' mean table direction.
///
/// # Errors
/// Unknown part names, or no gems.
pub fn scene_gem_map(
    scene: &crate::Scene,
    part: Option<&str>,
    view: &str,
) -> Result<(String, usize, MapView), String> {
    let mut names = match part.filter(|p| !p.is_empty()) {
        Some(n) => vec![n.to_string()],
        None => scene.part_names(),
    };
    names.sort();
    let mut gems = Vec::new();
    for n in &names {
        let m = scene.get_part(n).map_err(|e| e.to_string())?;
        gems.extend_from_slice(m.gems());
    }
    if gems.is_empty() {
        return Err("gem map: no gems in the scene (make them with gem())".into());
    }
    let map_view = MapView::parse(view).unwrap_or(MapView::Auto);
    let mpu = scene.unit.meters_per_unit() * 1000.0;
    Ok((
        gem_map_svg(&gems, mpu, map_view, 1000),
        gems.len(),
        map_view,
    ))
}

/// A gem map as SVG: each gem's outline seen from `view`, filled with one colour per gem kind
/// (cut, size, stone), and a legend table below, like JewelCraft's Gem Map.
#[must_use]
pub fn gem_map_svg(gems: &[GemInstance], mm_per_unit: f64, view: MapView, width_px: u32) -> String {
    let (rx, ry, rz) = view_basis(view, gems);
    // Group like the gem map: by cut, then larger first, then stone.
    let key = |g: &GemInstance| {
        let s = g.size_mm(mm_per_unit);
        (
            g.cut.clone(),
            (s[1] * 100.0).round() as i64,
            (s[0] * 100.0).round() as i64,
            g.stone.clone(),
        )
    };
    let mut kinds: Vec<(String, i64, i64, String)> = gems.iter().map(key).collect();
    kinds.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(b.1.cmp(&a.1))
            .then(b.2.cmp(&a.2))
            .then(a.3.cmp(&b.3))
    });
    kinds.dedup();
    // Outlines in view coordinates (mm), drawn back to front.
    let mut shapes: Vec<Shape2d> = Vec::new();
    for g in gems {
        let kind = kinds.iter().position(|k| *k == key(g)).unwrap_or(0);
        let ck = find_cut(&g.cut).map_or("ROUND", |c| c.key);
        let (Some(vs), Some(ud)) = (unit_verts(ck), unit_dims(ck)) else {
            continue;
        };
        let pts: Vec<(f64, f64)> = vs
            .iter()
            .map(|v| {
                let p = g.origin
                    + g.axes[0] * (v[0] / ud[0])
                    + g.axes[1] * (v[1] / ud[1])
                    + g.axes[2] * (v[2] / ud[2]);
                (p.dot(rx) * mm_per_unit, p.dot(ry) * mm_per_unit)
            })
            .collect();
        shapes.push((g.origin.dot(rz), kind, hull(pts)));
    }
    shapes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut lo, mut hi) = (
        (f64::INFINITY, f64::INFINITY),
        (f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for (_, _, h) in &shapes {
        for &(x, y) in h {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
    }
    if !lo.0.is_finite() {
        lo = (0.0, 0.0);
        hi = (1.0, 1.0);
    }
    let w = f64::from(width_px.max(200));
    let margin = 40.0;
    let span = (hi.0 - lo.0).max(hi.1 - lo.1).max(1e-6);
    let k = (w - 2.0 * margin) / span;
    let map_h = (hi.1 - lo.1) * k + 2.0 * margin;
    let row_h = 30.0;
    let total_h = map_h + row_h * (kinds.len() as f64 + 1.0) + margin;
    let tx = |x: f64| margin + (x - lo.0) * k + ((w - 2.0 * margin) - (hi.0 - lo.0) * k) / 2.0;
    let ty = |y: f64| margin + (hi.1 - y) * k;
    let mut s = String::new();
    let _ = write!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{total_h:.0}\" viewBox=\"0 0 {w:.0} {total_h:.0}\" font-family=\"monospace\" font-size=\"16\">\n<rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>\n"
    );
    for (_, kind, h) in &shapes {
        let pts: Vec<String> = h
            .iter()
            .map(|&(x, y)| format!("{:.2},{:.2}", tx(x), ty(y)))
            .collect();
        let _ = writeln!(
            s,
            "<polygon points=\"{}\" fill=\"{}\" stroke=\"#1a1a1a\" stroke-width=\"1\"/>",
            pts.join(" "),
            PALETTE[kind % PALETTE.len()]
        );
    }
    // Legend: cut, size, stone, quantity.
    let rows: Vec<(String, String, String, usize)> = kinds
        .iter()
        .map(|kd| {
            let qty = gems.iter().filter(|g| key(g) == *kd).count();
            let c = find_cut(&kd.0);
            let cut_name = c.map_or(kd.0.clone(), |c| c.name.to_string());
            let (l, wd) = (kd.1 as f64 / 100.0, kd.2 as f64 / 100.0);
            let size = if c.is_some_and(|c| c.xy_symmetric) && kd.1 == kd.2 {
                format!("{l} mm")
            } else {
                format!("{l} × {wd} mm")
            };
            let stone = super::stone(&kd.3).map_or(kd.3.clone(), |st| st.name.to_string());
            (cut_name, size, stone, qty)
        })
        .collect();
    let cw =
        |f: fn(&(String, String, String, usize)) -> usize| rows.iter().map(f).max().unwrap_or(0);
    let (c0, c1, c2) = (
        cw(|r| r.0.chars().count()),
        cw(|r| r.1.chars().count()),
        cw(|r| r.2.chars().count()),
    );
    for (i, (cut_name, size, stone, qty)) in rows.iter().enumerate() {
        let y = map_h + row_h * (i as f64 + 1.0);
        let line = format!("{cut_name:c0$}   {size:c1$}   {stone:c2$}   {qty} pcs");
        let _ = writeln!(
            s,
            "<rect x=\"{margin}\" y=\"{:.1}\" width=\"20\" height=\"20\" fill=\"{}\" stroke=\"#1a1a1a\"/><text x=\"{:.1}\" y=\"{:.1}\" xml:space=\"preserve\">{}</text>",
            y - 16.0,
            PALETTE[i % PALETTE.len()],
            margin + 32.0,
            y,
            xml_escape(&line)
        );
    }
    s.push_str("</svg>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jewel::{make_gem, GemSize};

    #[test]
    fn gem_map_draws_every_gem_and_a_legend_row_per_kind() {
        let mut gems = Vec::new();
        for (i, size) in [1.0, 1.0, 1.5].iter().enumerate() {
            let mut m = make_gem(
                "ROUND",
                "DIAMOND",
                GemSize {
                    size: Some(*size),
                    ..Default::default()
                },
                1,
            )
            .unwrap();
            m.translate(Vec3::new(i as f64 * 2.0, 0.0, 0.0));
            gems.extend_from_slice(m.gems());
        }
        let ruby = make_gem(
            "PEAR",
            "RUBY",
            GemSize {
                w: Some(3.0),
                l: Some(4.0),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        gems.extend_from_slice(ruby.gems());
        let svg = gem_map_svg(&gems, 1.0, MapView::Top, 800);
        assert_eq!(svg.matches("<polygon").count(), 4);
        assert_eq!(svg.matches("<text").count(), 3);
        assert!(
            svg.contains("Round   1 mm") && svg.contains("2 pcs") && svg.contains("4 × 3 mm"),
            "{svg}"
        );
    }

    #[test]
    fn metal_lookup_and_weight() {
        assert_eq!(metal("14k white gold pd").unwrap().density, 14.6);
        assert!(metal("white gold 14k").is_err());
        assert_eq!(weight_g(60.0, 15.53), 0.93);
    }
}
