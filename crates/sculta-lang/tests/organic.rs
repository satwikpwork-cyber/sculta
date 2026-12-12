//! Organic modelling: smooth blends and offsets through signed distance fields.
use sculta_core::invariants::MeshInvariants;
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

fn run(src: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, src)?;
    Ok(s)
}

fn vol(s: &Scene, name: &str) -> f64 {
    s.get_part(name).unwrap().signed_volume()
}

fn sound(s: &Scene, name: &str) {
    let inv = MeshInvariants::compute(s.get_part(name).unwrap());
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{name}: {inv:?}");
}

#[test]
fn blend_forms_agree_and_fillet_adds_volume() {
    let s = run(r#"
_a = sphere(1, at=(-0.9, 0, 0))
_b = sphere(1, at=(0.9, 0, 0))
hard = _a | blend(_b, k=0, res=0.04)
pipe = _a | blend(_b, k=0.6, res=0.04)
call = blend(_a, _b, k=0.6, res=0.04)
list = blend([_a, _b], k=0.6, res=0.04)
"#)
    .unwrap();
    for n in ["hard", "pipe", "call", "list"] {
        sound(&s, n);
    }
    assert!((vol(&s, "pipe") - vol(&s, "call")).abs() < 1e-9);
    assert!((vol(&s, "pipe") - vol(&s, "list")).abs() < 1e-9);
    assert!(vol(&s, "pipe") > vol(&s, "hard") * 1.02, "the fillet fills the waist");
}

#[test]
fn blend_many_cut_intersect_and_offset() {
    let s = run(r#"units("mm")
_stem = tube([(0, 0, 0), (3, 1, 1), (6, 0, 2)], r=0.5)
_leaf = sphere(1, segs=32) | scale(2, 0.8, 0.3) | move(3, 1.5, 1)
vine = _stem | blend([_leaf], k=0.6, res=0.05)
_box = box(4, 4, 4)
dish = _box | blend_cut(sphere(1.6, at=(0, 0, 2)), k=0.4, res=0.06)
lens = sphere(2) | blend_intersect(sphere(2, at=(0, 0, 2.5)), k=0.3, res=0.05)
fat = box(2, 2, 2) | offset(0.3, res=0.04)
thin = box(2, 2, 2) | offset(-0.3, res=0.04)
"#)
    .unwrap();
    for n in ["vine", "dish", "lens", "fat", "thin"] {
        sound(&s, n);
    }
    assert!(vol(&s, "dish") < 64.0 * 0.97 && vol(&s, "dish") > 50.0);
    // Hard lens of two r=2 spheres 2.5 apart: pi (4r + d)(2r - d)^2 / 12; rounding trims it.
    let lens = std::f64::consts::PI * 10.5 * 2.25 / 12.0;
    assert!(vol(&s, "lens") < lens && vol(&s, "lens") > lens * 0.8, "lens {}", vol(&s, "lens"));
    // Offset of a 2-cube by 0.3: 2.6^3 minus the rounded corners and edges.
    let fat_exact = 8.0 + 6.0 * 4.0 * 0.3 + 12.0 * 2.0 * std::f64::consts::PI * 0.09 / 4.0
        + 4.0 / 3.0 * std::f64::consts::PI * 0.027;
    assert!((vol(&s, "fat") - fat_exact).abs() / fat_exact < 0.02, "fat {}", vol(&s, "fat"));
    assert!((vol(&s, "thin") - 1.4f64.powi(3)).abs() / 1.4f64.powi(3) < 0.03, "thin {}", vol(&s, "thin"));
}

#[test]
fn blend_keeps_base_material_and_errors_are_clear() {
    let s = run(r#"x = sphere(1) | mat(metal="18k yellow gold") | blend(sphere(1, at=(1.2, 0, 0)), k=0.3, res=0.05)"#)
        .unwrap();
    let x = s.get_part("x").unwrap();
    assert_eq!(x.materials[x.faces[0].mat_id as usize].name, "Yellow Gold 18K");

    let e = run("x = sphere(1) | blend(k=0.3)").unwrap_err();
    assert!(e.contains("missing the mesh"), "{e}");
    let e = run("x = sphere(1) | blend(sphere(1), k=-1)").unwrap_err();
    assert!(e.contains("k must be"), "{e}");
    let e = run("x = blend([sphere(1)], k=0.2)").unwrap_err();
    assert!(e.contains("at least two"), "{e}");
    let e = run("x = sphere(1) | offset(-3, res=0.05)").unwrap_err();
    assert!(e.contains("removes the whole solid"), "{e}");
}

#[test]
fn coarse_voxels_warn() {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, "x = sphere(1) | blend(sphere(1, at=(1, 0, 0)), k=0.01)").unwrap();
    let w = s.take_warnings().join("\n");
    assert!(w.contains("under two voxels"), "{w}");
}

#[test]
fn blends_keep_sharp_edges_unless_asked_not_to() {
    let s = run(r#"units("mm")
_b = box(10, 10, 4)
_s = sphere(3, segs=48) | move(0, 0, 2.5)
crisp = _b | blend(_s, k=1, res=0.1)
soft = _b | blend(_s, k=1, res=0.1, sharp=false)
grown = _b | offset(0.5, res=0.1, sharp=true)
"#)
    .unwrap();
    let near = |part: &str, p: (f64, f64, f64)| {
        s.get_part(part).unwrap().verts.iter().map(|v| ((v.x - p.0).powi(2) + (v.y - p.1).powi(2) + (v.z - p.2).powi(2)).sqrt()).fold(f64::MAX, f64::min)
    };
    let (c, f) = (near("crisp", (5.0, 5.0, 2.0)), near("soft", (5.0, 5.0, 2.0)));
    assert!(c < 0.02 && f > 2.0 * c, "crisp corner {c}, soft corner {f}");
}
