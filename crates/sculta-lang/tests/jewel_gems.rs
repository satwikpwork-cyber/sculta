//! Jewelry gems ported from JewelCraft: `gem()`, `gems()`, `gem_overlap()`.
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

fn run(src: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, src)?;
    Ok(s)
}

fn num(s: &Scene, name: &str) -> f64 {
    s.get_scalar(name)
        .unwrap_or_else(|| panic!("no scalar {name}"))
}

#[test]
fn design_report_carats_match_jewelcraft() {
    // Same gems as JewelCraft's tests/data/Design Report.json: 0.024 + 0.028 + 0.032 + 0.531 ct
    let s = run(r#"units("mm")
a = gem("round", 1.5, at=[(0, 0, 0), (3, 0, 0)])
b = gem("round", 1.25, at=[(i * 2, 4, 0) for i in range(4)])
c = gem("round", 1.0, at=[(i * 2, 8, 0) for i in range(8)])
d = gem("round", 5, stone="ruby", at=(0, 20, 0))
total = gems()
ruby = gems(d)
"#)
    .unwrap();
    assert_eq!(num(&s, "total"), 0.615);
    assert_eq!(num(&s, "ruby"), 0.531);
}

#[test]
fn gems_survive_transforms_and_unions() {
    let s = run(r#"units("mm")
row = gem("princess", 2, at=[(i * 2.5, 0, 0) for i in range(3)]) | rot(0, 0, 45) | move(1, 2, 3)
both = row | add(gem("emerald", stone="emerald", w=4, l=6, at=(0, 10, 0)))
n_ct = gems(both)
"#)
    .unwrap();
    let both = s.get_part("both").unwrap();
    assert_eq!(both.gems().len(), 4);
    assert!(num(&s, "n_ct") > 0.0);
}

#[test]
fn overlap_counts_close_pairs() {
    let s = run(r#"units("mm")
g = gem("round", 1.0, at=[(0, 0, 0), (0.9, 0, 0), (2.1, 0, 0)])
touching = gem_overlap(g)
tight = gem_overlap(gap=0.25)
"#)
    .unwrap();
    assert_eq!(num(&s, "touching"), 1.0);
    assert_eq!(num(&s, "tight"), 2.0);
}

#[test]
fn ct_sizes_round_diamonds_only() {
    let s = run(r#"units("mm")
g = gem("round", ct=1.0)
"#)
    .unwrap();
    let w = s.get_part("g").unwrap().gems()[0].dims()[0];
    assert!((w - 6.49).abs() < 1e-9, "{w}");
    assert!(run(r#"units("mm")
g = gem("oval", ct=1.0)"#)
    .unwrap_err()
    .contains("round diamonds only"));
}

#[test]
fn unknown_names_list_the_choices() {
    let e = run(r#"g = gem("rose")"#).unwrap_err();
    assert!(
        e.contains("unknown cut 'rose'") && e.contains("marquise"),
        "{e}"
    );
    let e = run(r#"g = gem("round", stone="opal")"#).unwrap_err();
    assert!(
        e.contains("unknown stone 'opal'") && e.contains("tanzanite"),
        "{e}"
    );
}

#[test]
fn every_cut_evaluates_watertight() {
    for cut in [
        "round",
        "oval",
        "cushion",
        "pear",
        "marquise",
        "princess",
        "baguette",
        "square",
        "emerald",
        "asscher",
        "radiant",
        "flanders",
        "octagon",
        "heart",
        "trillion",
        "trilliant",
        "triangle",
    ] {
        let s = run(&format!("units(\"mm\")\ng = gem(\"{cut}\", 3)"))
            .unwrap_or_else(|e| panic!("{cut}: {e}"));
        let inv = s.get_invariants("g").unwrap();
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{cut}");
    }
}

#[test]
fn scene_glb_carries_gem_extras() {
    let s = run(r#"units("mm")
g = gem("pear", 6, stone="sapphire")
"#)
    .unwrap();
    let bytes = s.export_scene_bytes("glb").unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains(r#""gems":[{"#) && text.contains("SAPPHIRE"),
        "no gem extras"
    );
}
