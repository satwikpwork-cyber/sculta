//! Jewelry toolkit: gemstones, carat weights and gem spacing checks.
//!
//! Ported from JewelCraft (<https://github.com/mrachinskiy/jewelcraft>), GPL-3.0-or-later,
//! (c) 2015-2026 Mikhail Rachinskiy. The gem cut meshes in `gem_meshes.json` were extracted from
//! JewelCraft's `assets/gems/gems.blend`; stone densities, cut volume corrections and the carat
//! formula come from its `lib/gemlib.py` and `lib/unit.py`.
//!
//! All jewelry math works in millimetres, like JewelCraft. Callers convert model units with
//! [`crate::units::Unit::meters_per_unit`].

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::PI;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::math::Vec3;
use crate::mesh::{Material, PolyMesh};

pub mod layout;
pub mod report;
pub mod settings;
pub mod spacing;

/// Gem volume model used by the carat estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolShape {
    Cone,
    Pyramid,
    Prism,
    Tetrahedron,
}

/// A gem material: display name, density (g/cm³) and default color name.
#[derive(Debug, Clone, Copy)]
pub struct Stone {
    pub key: &'static str,
    pub name: &'static str,
    pub density: f64,
    pub color: &'static str,
    /// Refractive index at the sodium D line (589 nm).
    pub ior: f32,
    /// Abbe number: lower means more dispersion ("fire").
    pub abbe: f32,
}

/// A gem cut: display name, volume model and JewelCraft's volume correction factor.
#[derive(Debug, Clone, Copy)]
pub struct Cut {
    pub key: &'static str,
    pub name: &'static str,
    pub vol_shape: VolShape,
    pub vol_correction: f64,
    /// Round outline: the size is a diameter and the report shows a single number.
    pub xy_symmetric: bool,
}

const DENSITY_CORUNDUM: f64 = 4.1;
const DENSITY_BERYL: f64 = 2.76;
const DENSITY_QUARTZ: f64 = 2.65;

macro_rules! stone {
    ($k:literal, $n:literal, $d:expr, $c:literal, $ior:expr, $abbe:expr) => {
        Stone {
            key: $k,
            name: $n,
            density: $d,
            color: $c,
            ior: $ior,
            abbe: $abbe,
        }
    };
}

/// Gem list. Refractive index and Abbe number are typical gemmological values (for doubly
/// refractive stones, the mean of the two indices).
#[rustfmt::skip]
pub const STONES: &[Stone] = &[
    stone!("DIAMOND", "Diamond", 3.53, "Colorless", 2.417, 55.3),
    stone!("ALEXANDRITE", "Alexandrite", 3.73, "Reddish Purple", 1.75, 86.0),
    stone!("AMETHYST", "Amethyst", DENSITY_QUARTZ, "Purple", 1.544, 70.0),
    stone!("AQUAMARINE", "Aquamarine", DENSITY_BERYL, "Greenish Blue", 1.577, 71.0),
    stone!("CITRINE", "Citrine", DENSITY_QUARTZ, "Yellow", 1.544, 70.0),
    stone!("CUBIC_ZIRCONIA", "Cubic Zirconia", 5.9, "Colorless", 2.16, 33.0),
    stone!("EMERALD", "Emerald", DENSITY_BERYL, "Green", 1.577, 71.0),
    stone!("GARNET", "Garnet", 4.3, "Red", 1.79, 57.0),
    stone!("MORGANITE", "Morganite", DENSITY_BERYL, "Pink", 1.577, 71.0),
    stone!("PERIDOT", "Peridot", 3.34, "Yellowish Green", 1.67, 58.0),
    stone!("QUARTZ", "Quartz", DENSITY_QUARTZ, "Pink", 1.544, 70.0),
    stone!("RUBY", "Ruby", DENSITY_CORUNDUM, "Red", 1.762, 72.0),
    stone!("SAPPHIRE", "Sapphire", DENSITY_CORUNDUM, "Blue", 1.762, 72.0),
    stone!("SPINEL", "Spinel", 3.8, "Reddish Purple", 1.718, 62.0),
    stone!("TANZANITE", "Tanzanite", 3.38, "Violetish Blue", 1.69, 57.0),
    stone!("TOPAZ", "Topaz", 3.57, "Greenish Blue", 1.62, 76.0),
    stone!("TOURMALINE", "Tourmaline", 3.22, "Bluish Green", 1.63, 64.0),
    stone!("ZIRCON", "Zircon", 4.73, "Greenish Blue", 1.95, 42.0),
];

macro_rules! cut {
    ($k:literal, $n:literal, $v:ident, $c:expr) => {
        Cut {
            key: $k,
            name: $n,
            vol_shape: VolShape::$v,
            vol_correction: $c,
            xy_symmetric: false,
        }
    };
    ($k:literal, $n:literal, $v:ident, $c:expr, sym) => {
        Cut {
            key: $k,
            name: $n,
            vol_shape: VolShape::$v,
            vol_correction: $c,
            xy_symmetric: true,
        }
    };
}

pub const CUTS: &[Cut] = &[
    cut!("ROUND", "Round", Cone, 1.3056, sym),
    cut!("OVAL", "Oval", Cone, 1.34455),
    cut!("CUSHION", "Cushion", Pyramid, 1.2852),
    cut!("PEAR", "Pear", Cone, 1.24936),
    cut!("MARQUISE", "Marquise", Cone, 1.20412),
    cut!("PRINCESS", "Princess", Pyramid, 1.43301),
    cut!("BAGUETTE", "Baguette", Prism, 1.197),
    cut!("SQUARE", "Square", Pyramid, 1.6, sym),
    cut!("EMERALD", "Emerald", Prism, 1.025),
    cut!("ASSCHER", "Asscher", Pyramid, 1.379, sym),
    cut!("RADIANT", "Radiant", Pyramid, 1.3494),
    cut!("FLANDERS", "Flanders", Pyramid, 1.2407, sym),
    cut!("OCTAGON", "Octagon", Cone, 1.479, sym),
    cut!("HEART", "Heart", Cone, 1.29),
    cut!("TRILLION", "Trillion", Tetrahedron, 1.644),
    cut!("TRILLIANT", "Trilliant", Tetrahedron, 1.888),
    cut!("TRIANGLE", "Triangle", Tetrahedron, 1.531),
];

/// JewelCraft's gem map / material colors (display sRGB, 0-255).
pub const GEM_COLORS: &[(&str, [u8; 3])] = &[
    ("Colorless", [0xff, 0xff, 0xff]),
    ("Yellow", [0xf8, 0xf8, 0x00]),
    ("Yellowish Green", [0x4d, 0xc1, 0x00]),
    ("Green", [0x00, 0xc0, 0x00]),
    ("Bluish Green", [0x00, 0xb9, 0x6f]),
    ("Greenish Blue", [0x09, 0xe8, 0xe8]),
    ("Purple", [0xd4, 0x0c, 0xb1]),
    ("Reddish Purple", [0xe9, 0x0a, 0x9e]),
    ("Red", [0xfa, 0x03, 0x03]),
    ("Blue", [0x09, 0x16, 0xa5]),
    ("Violetish Blue", [0x08, 0x08, 0xa0]),
    ("Pink", [0xff, 0xdf, 0xdf]),
];

fn norm_key(s: &str) -> String {
    s.trim().replace([' ', '-'], "_").to_ascii_uppercase()
}

/// Look up a stone by key or display name, case-insensitively (`"ruby"`, `"Cubic Zirconia"`).
#[must_use]
pub fn stone(name: &str) -> Option<&'static Stone> {
    let k = norm_key(name);
    STONES.iter().find(|s| s.key == k)
}

/// Look up a cut by key or display name, case-insensitively.
#[must_use]
pub fn cut(name: &str) -> Option<&'static Cut> {
    let k = norm_key(name);
    CUTS.iter().find(|c| c.key == k)
}

/// The display sRGB color (`0..1`) for a JewelCraft color name.
#[must_use]
pub fn color_rgb(name: &str) -> [f32; 3] {
    let c = GEM_COLORS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map_or([0xff, 0xff, 0xff], |(_, c)| *c);
    [
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
    ]
}

/// A physically based material for a stone: fully transmissive, polished, with the stone's
/// refractive index and dispersion, tinted with its default color. `thickness` is the gem's
/// depth in model units (glTF volume thickness).
pub fn stone_material(s: &Stone, thickness: f32) -> Material {
    let col = color_rgb(s.color);
    Material {
        name: s.name.to_string(),
        color: [col[0], col[1], col[2], 1.0],
        metallic: 0.0,
        roughness: 0.0,
        transmission: 1.0,
        ior: s.ior,
        dispersion: if s.abbe > 0.0 { 20.0 / s.abbe } else { 0.0 },
        thickness: thickness.max(1e-3),
        ..Material::default()
    }
}

/// Estimated carat weight of a gem with girdle `x` × `y` and total depth `z`, all in millimetres.
/// Same formula and rounding (3 decimals) as JewelCraft's `gemlib.ct_calc`; unknown names give 0.
#[must_use]
pub fn ct_calc(stone_name: &str, cut_name: &str, size_mm: [f64; 3]) -> f64 {
    let (Some(s), Some(c)) = (stone(stone_name), cut(cut_name)) else {
        return 0.0;
    };
    let [x, y, z] = size_mm;
    let vol = match c.vol_shape {
        VolShape::Cone => PI * (x / 2.0) * (y / 2.0) * (z / 3.0),
        VolShape::Pyramid => x * y * z / 3.0,
        VolShape::Tetrahedron => x * y * z / 6.0,
        VolShape::Prism => x * y * (z / 2.0),
    };
    // density g/cm³ -> g/mm³, then 1 g = 5 ct
    let g = vol * c.vol_correction * (s.density / 1000.0);
    round_to(g * 5.0, 3)
}

/// Round diamond diameter (mm) for a carat weight, as JewelCraft's `unit.convert_ct_mm`.
#[must_use]
pub fn round_diamond_ct_to_mm(ct: f64) -> f64 {
    round_to(ct.cbrt() / 0.00365f64.cbrt(), 2)
}

/// Round diamond carat weight for a diameter in mm, as JewelCraft's `unit.convert_mm_ct`.
#[must_use]
pub fn round_diamond_mm_to_ct(mm: f64) -> f64 {
    round_to(mm.powi(3) * 0.00365, 3)
}

fn round_to(x: f64, places: i32) -> f64 {
    let f = 10f64.powi(places);
    (x * f).round() / f
}

/// One gemstone carried by a mesh: its cut, stone, and a frame whose axes are scaled to the gem's
/// width (X), length (Y) and total depth (Z). The frame follows the mesh through `move`, `rot`,
/// `scale`, batch `at=[...]` and boolean unions, so every gem in a part can still be counted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GemInstance {
    pub cut: String,
    pub stone: String,
    /// Girdle center in model coordinates.
    pub origin: Vec3,
    /// `[width, length, depth]` axis vectors in model coordinates.
    pub axes: [Vec3; 3],
}

impl GemInstance {
    /// `[width, length, depth]` in model units.
    #[must_use]
    pub fn dims(&self) -> [f64; 3] {
        [self.axes[0].len(), self.axes[1].len(), self.axes[2].len()]
    }

    /// Girdle radius used by the overlap check: half the larger outline dimension.
    #[must_use]
    pub fn radius(&self) -> f64 {
        let [w, l, _] = self.dims();
        w.max(l) / 2.0
    }

    /// Unit table normal (from culet toward table).
    #[must_use]
    pub fn up(&self) -> Vec3 {
        self.axes[2].normalized()
    }

    /// `[width, length, depth]` in millimetres rounded to 0.01 mm, as JewelCraft reports them.
    #[must_use]
    pub fn size_mm(&self, mm_per_unit: f64) -> [f64; 3] {
        self.dims().map(|v| round_to(v * mm_per_unit, 2))
    }

    /// Estimated carats from [`GemInstance::size_mm`]; `mm_per_unit` converts model units to mm.
    #[must_use]
    pub fn carats(&self, mm_per_unit: f64) -> f64 {
        ct_calc(&self.stone, &self.cut, self.size_mm(mm_per_unit))
    }

    #[must_use]
    pub fn translated(&self, d: Vec3) -> Self {
        let mut g = self.clone();
        g.origin += d;
        g
    }

    #[must_use]
    pub fn rotated_mat3(&self, m: &[[f64; 3]; 3]) -> Self {
        Self {
            cut: self.cut.clone(),
            stone: self.stone.clone(),
            origin: self.origin.mul_mat3(m),
            axes: self.axes.map(|a| a.mul_mat3(m)),
        }
    }

    #[must_use]
    pub fn scaled(&self, s: Vec3) -> Self {
        let sc = |v: Vec3| Vec3::new(v.x * s.x, v.y * s.y, v.z * s.z);
        Self {
            cut: self.cut.clone(),
            stone: self.stone.clone(),
            origin: sc(self.origin),
            axes: self.axes.map(sc),
        }
    }

    /// glTF `extras` record: origin and table normal in glTF space (metres, Y-up when `yup`),
    /// girdle/depth size in mm, and the estimated carats.
    #[must_use]
    pub fn to_gltf_json(&self, yup: bool, meters_per_unit: f64) -> serde_json::Value {
        let conv = |v: Vec3| {
            if yup {
                [v.x, v.z, -v.y]
            } else {
                [v.x, v.y, v.z]
            }
        };
        let mm = meters_per_unit * 1000.0;
        serde_json::json!({
            "cut": self.cut,
            "stone": self.stone,
            "size_mm": self.size_mm(mm),
            "ct": self.carats(mm),
            "origin": conv(self.origin * meters_per_unit),
            "up": conv(self.up()),
        })
    }

    /// Orthonormal local frame `(x, y, z)` with `z` the table normal.
    fn frame(&self) -> [Vec3; 3] {
        let z = self.up();
        let x0 = self.axes[0];
        let mut x = x0 - z * z.dot(x0);
        if x.len_sq() < 1e-18 {
            x = if z.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            x = x - z * z.dot(x);
        }
        let x = x.normalized();
        [x, z.cross(x), z]
    }

    fn to_local(&self, p: Vec3) -> Vec3 {
        let f = self.frame();
        let d = p - self.origin;
        Vec3::new(d.dot(f[0]), d.dot(f[1]), d.dot(f[2]))
    }

    fn to_world(&self, p: Vec3) -> Vec3 {
        let f = self.frame();
        self.origin + f[0] * p.x + f[1] * p.y + f[2] * p.z
    }
}

/// The facing points of two gems' girdle circles (JewelCraft's `nearest_coords`).
#[must_use]
pub fn nearest_coords(a: &GemInstance, b: &GemInstance) -> (Vec3, Vec3) {
    let (r1, r2) = (a.radius(), b.radius());
    let toward = |g: &GemInstance, r: f64, other: Vec3| {
        let mut v = g.to_local(other);
        v.z = 0.0;
        if v.len_sq() < 1e-24 {
            return g.to_world(Vec3::new(r, 0.0, 0.0));
        }
        g.to_world(v * (r / v.len()))
    };
    let co1 = toward(a, r1, b.origin);
    let co2 = if (a.origin - b.origin).len() < 1e-12 {
        b.to_world(Vec3::new(r2, 0.0, 0.0))
    } else {
        toward(b, r2, a.origin)
    };
    (co1, co2)
}

/// Signed gap between facing girdle points `co1` (on `a`) and `co2` (on `b`): negative when the
/// gems overlap (JewelCraft's `calc_gap`).
#[must_use]
pub fn calc_gap(a: &GemInstance, b: &GemInstance, co1: Vec3, co2: Vec3) -> f64 {
    let r1 = a.radius();
    let dist_locs = (a.origin - b.origin).len();
    let d = (co1 - co2).len();
    if (a.origin - co2).len() < r1 || dist_locs < r1 {
        -d
    } else {
        d
    }
}

/// Signed girdle-to-girdle gap between two gems in model units (negative when they overlap).
/// Each girdle is a circle of the gem's [`GemInstance::radius`] in its own table plane.
#[must_use]
pub fn gem_gap(a: &GemInstance, b: &GemInstance) -> f64 {
    let (co1, co2) = nearest_coords(a, b);
    calc_gap(a, b, co1, co2)
}

/// Pairs of gems whose girdle gap is below `threshold` (model units), as `(i, j, gap)` with `i < j`.
#[must_use]
pub fn gem_overlaps(gems: &[GemInstance], threshold: f64) -> Vec<(usize, usize, f64)> {
    let mut out = Vec::new();
    for i in 0..gems.len() {
        for j in (i + 1)..gems.len() {
            let (a, b) = (&gems[i], &gems[j]);
            let reach = a.radius() + b.radius() + threshold.max(0.0);
            if (a.origin - b.origin).len() > reach + 1e-9 {
                continue;
            }
            let gap = gem_gap(a, b);
            if gap < threshold {
                out.push((i, j, gap));
            }
        }
    }
    out
}

#[derive(Deserialize)]
struct RawMesh {
    v: Vec<[f64; 3]>,
    f: Vec<Vec<usize>>,
}

fn unit_meshes() -> &'static HashMap<String, RawMesh> {
    static DATA: OnceLock<HashMap<String, RawMesh>> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("gem_meshes.json")).expect("embedded gem meshes parse")
    })
}

/// Size of a gem: uniform `size` (JewelCraft's gem size: the length for most cuts, the diameter for
/// round ones), optionally overridden per axis by `w` (X), `l` (Y) and total depth `h` (Z), all in
/// model units.
#[derive(Debug, Clone, Copy, Default)]
pub struct GemSize {
    pub size: Option<f64>,
    pub w: Option<f64>,
    pub l: Option<f64>,
    pub h: Option<f64>,
}

/// Vertices of a cut's unit mesh (girdle centre at the origin, table +Z).
pub(crate) fn unit_verts(cut_key: &str) -> Option<&'static [[f64; 3]]> {
    unit_meshes().get(cut_key).map(|m| m.v.as_slice())
}

/// Unit-scale `[width, length, depth]` of a cut's mesh (size 1).
#[must_use]
pub fn unit_dims(cut_key: &str) -> Option<[f64; 3]> {
    let raw = unit_meshes().get(cut_key)?;
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for v in &raw.v {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    }
    Some([hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]])
}

/// Build a gemstone mesh centered on its girdle at the origin, table up (+Z), with a stone-colored
/// material and a [`GemInstance`] attached.
///
/// # Errors
/// Unknown cut or stone names, or non-positive sizes.
pub fn make_gem(
    cut_name: &str,
    stone_name: &str,
    size: GemSize,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let c = cut(cut_name).ok_or_else(|| {
        format!(
            "unknown cut '{cut_name}' (cuts: {})",
            CUTS.iter()
                .map(|c| c.key.to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let s = stone(stone_name).ok_or_else(|| {
        format!(
            "unknown stone '{stone_name}' (stones: {})",
            STONES
                .iter()
                .map(|s| s.key.to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let raw = unit_meshes()
        .get(c.key)
        .ok_or_else(|| format!("no mesh for cut '{}'", c.key))?;
    let ud = unit_dims(c.key).unwrap_or([1.0; 3]);
    let base = size.size.unwrap_or(1.0);
    for (n, v) in [
        ("size", Some(base)),
        ("w", size.w),
        ("l", size.l),
        ("h", size.h),
    ] {
        if let Some(v) = v {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{n} must be a positive number (got {v})"));
            }
        }
    }
    let sx = size.w.map_or(base, |w| w / ud[0]);
    let sy = size.l.map_or(base, |l| l / ud[1]);
    let sz = size.h.map_or(sy, |h| h / ud[2]);

    let mut m = PolyMesh::new();
    let idx: Vec<usize> = raw
        .v
        .iter()
        .map(|v| m.add_vert(Vec3::new(v[0] * sx, v[1] * sy, v[2] * sz)))
        .collect();
    let mat = m.add_material(stone_material(s, (ud[2] * sz) as f32));
    // Facets are flat: auto-smoothing would blur the small crown angles into a glassy blob.
    m.smooth_angle_deg = None;
    for f in &raw.f {
        let verts: SmallVec<[usize; 4]> = f.iter().map(|&i| idx[i]).collect();
        let fi = m.add_face(verts, op_id, None);
        m.faces[fi].mat_id = mat;
    }
    m.add_gem(GemInstance {
        cut: c.key.to_string(),
        stone: s.key.to_string(),
        origin: Vec3::ZERO,
        axes: [
            Vec3::X * (ud[0] * sx),
            Vec3::Y * (ud[1] * sy),
            Vec3::Z * (ud[2] * sz),
        ],
    });
    Ok(m)
}

/// One row of a gem table: gems of the same stone, cut and size (rounded to 0.01 mm).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GemRow {
    pub stone: String,
    pub cut: String,
    pub color: String,
    /// `[width, length, depth]` in mm, rounded to 2 decimals.
    pub size: [f64; 3],
    pub ct: f64,
    pub qty: usize,
    pub ct_sum: f64,
}

impl GemRow {
    /// `1.50` for round outlines, `6.00 × 4.00` otherwise (girdle only, like JewelCraft's report).
    #[must_use]
    pub fn size_label(&self) -> String {
        let sym = cut(&self.cut).is_some_and(|c| c.xy_symmetric);
        if sym && (self.size[0] - self.size[1]).abs() < 0.005 {
            format!("{:.2}", self.size[1])
        } else {
            format!("{:.2} × {:.2}", self.size[1], self.size[0])
        }
    }
}

/// Group gems into report rows, largest carat first, as in JewelCraft's design report.
#[must_use]
pub fn gem_table(gems: &[GemInstance], mm_per_unit: f64) -> Vec<GemRow> {
    let mut groups: BTreeMap<(String, String, [i64; 3]), usize> = BTreeMap::new();
    for g in gems {
        let key = g.size_mm(mm_per_unit).map(|v| (v * 100.0).round() as i64);
        *groups
            .entry((g.stone.clone(), g.cut.clone(), key))
            .or_default() += 1;
    }
    let mut rows: Vec<GemRow> = groups
        .into_iter()
        .map(|((st, ct_key, sz), qty)| {
            let size = sz.map(|v| v as f64 / 100.0);
            let ct = ct_calc(&st, &ct_key, size);
            let s = stone(&st);
            GemRow {
                stone: s.map_or(st.clone(), |s| s.name.to_string()),
                cut: cut(&ct_key).map_or(ct_key.clone(), |c| c.name.to_string()),
                color: s.map_or("", |s| s.color).to_string(),
                size,
                ct,
                qty,
                ct_sum: round_to(ct * qty as f64, 3),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        a.stone
            .cmp(&b.stone)
            .then(a.cut.cmp(&b.cut))
            .then(b.ct.partial_cmp(&a.ct).unwrap_or(std::cmp::Ordering::Equal))
    });
    rows
}

/// Human-readable gem table for eval notes.
#[must_use]
pub fn gem_table_summary(label: &str, rows: &[GemRow]) -> String {
    let qty: usize = rows.iter().map(|r| r.qty).sum();
    let ct: f64 = rows.iter().map(|r| r.ct_sum).sum();
    let mut s = format!("gems({label}): {qty} stone(s), {ct:.3} ct total");
    for r in rows {
        s.push_str(&format!(
            "\n  {} {} {} mm  x{}  {:.3} ct each  {:.3} ct",
            r.stone,
            r.cut,
            r.size_label(),
            r.qty,
            r.ct,
            r.ct_sum
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carats_match_jewelcraft_design_report() {
        // tests/data/Design Report.json in JewelCraft
        let round = |mm: f64, st: &str| {
            let g = make_gem(
                "round",
                st,
                GemSize {
                    size: Some(mm),
                    ..Default::default()
                },
                0,
            )
            .unwrap();
            g.gems()[0].carats(1.0)
        };
        assert_eq!(round(1.5, "diamond"), 0.012);
        assert_eq!(round(1.25, "diamond"), 0.007);
        assert_eq!(round(1.0, "diamond"), 0.004);
        assert_eq!(round(5.0, "ruby"), 0.531);
    }

    #[test]
    fn every_cut_is_closed_and_counts() {
        for c in CUTS {
            let m = make_gem(
                c.key,
                "diamond",
                GemSize {
                    size: Some(2.0),
                    ..Default::default()
                },
                0,
            )
            .unwrap();
            let inv = crate::MeshInvariants::compute(&m);
            assert!(inv.watertight, "{} not watertight", c.key);
            assert_eq!(inv.non_manifold_edges, 0, "{}", c.key);
            assert!(m.gems()[0].carats(1.0) > 0.0, "{}", c.key);
        }
    }

    #[test]
    fn round_diamond_conversions() {
        assert_eq!(round_diamond_mm_to_ct(1.0), 0.004);
        assert_eq!(round_diamond_ct_to_mm(0.004), 1.03);
        assert_eq!(round_diamond_ct_to_mm(1.0), 6.49);
    }

    #[test]
    fn gem_frame_follows_transforms() {
        let mut m = make_gem(
            "oval",
            "ruby",
            GemSize {
                w: Some(4.0),
                l: Some(6.0),
                ..Default::default()
            },
            0,
        )
        .unwrap();
        m.rotate_deg(90.0, 0.0, 0.0);
        m.translate(Vec3::new(1.0, 2.0, 3.0));
        let g = &m.gems()[0];
        let d = g.dims();
        assert!((d[0] - 4.0).abs() < 1e-9 && (d[1] - 6.0).abs() < 1e-9);
        assert!((g.origin - Vec3::new(1.0, 2.0, 3.0)).len() < 1e-9);
        assert!((g.up() - Vec3::new(0.0, -1.0, 0.0)).len() < 1e-9);
    }

    #[test]
    fn overlap_detects_touching_round_gems() {
        let g = |x: f64| GemInstance {
            cut: "ROUND".into(),
            stone: "DIAMOND".into(),
            origin: Vec3::new(x, 0.0, 0.0),
            axes: [Vec3::X, Vec3::Y, Vec3::Z * 0.6],
        };
        // 1 mm gems: centers 0.9 apart overlap by 0.1, 1.2 apart have a 0.2 gap
        let gems = [g(0.0), g(0.9), g(2.1)];
        let o = gem_overlaps(&gems, 0.0);
        assert_eq!(o.len(), 1);
        assert_eq!((o[0].0, o[0].1), (0, 1));
        assert!((o[0].2 + 0.1).abs() < 1e-9);
        assert!((gem_gap(&gems[1], &gems[2]) - 0.2).abs() < 1e-9);
        assert_eq!(gem_overlaps(&gems, 0.25).len(), 2);
    }
}
