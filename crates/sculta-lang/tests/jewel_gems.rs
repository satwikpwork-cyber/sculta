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

// ----- Phase 2: settings -----

fn part_count(s: &Scene, name: &str) -> usize {
    s.get_invariants(name).unwrap().components
}

#[test]
fn cutter_seats_every_gem_and_cuts_watertight() {
    let s = run(r#"units("mm")
_g = gem("round", 1.5, at=[(i * 1.8, 0, 0) for i in range(4)])
c = cutter(_g)
plate = box(9, 3, 1.5, at=(2.7, 0, -0.2)) | cut(cutter(_g))
"#)
    .unwrap();
    assert_eq!(part_count(&s, "c"), 4);
    let inv = s.get_invariants("plate").unwrap();
    assert!(inv.watertight && inv.non_manifold_edges == 0);
}

#[test]
fn cutter_follows_a_rotated_gem() {
    let s = run(r#"units("mm")
_g = gem("oval", w=4, l=6, rot=(90, 0, 0))
c = cutter(_g, handle=false, hole=false)
"#)
    .unwrap();
    // Table now faces -Y: the cutter's long axis stays X/Z, its depth runs along Y.
    let bb = s.get_part("c").unwrap().aabb();
    let size = bb.max - bb.min;
    assert!(size.z > 5.9 && size.x > 3.9 && size.y < 3.0, "{size:?}");
}

#[test]
fn prong_counts_follow_presets_and_arguments() {
    let s = run(r#"units("mm")
_g = gem("round", 3)
a = prongs(_g)
b = prongs(_g, n=6)
c = prongs(_g, n=2, symmetry=true, position=30)
"#)
    .unwrap();
    assert_eq!(part_count(&s, "a"), 2); // JewelCraft's round preset: one prong, mirrored
    assert_eq!(part_count(&s, "b"), 6);
    assert_eq!(part_count(&s, "c"), 4);
}

#[test]
fn microprongs_side_and_between() {
    let s = run(r#"units("mm")
_g = gem("round", 1.5, at=[(i * 1.7, 0, 0) for i in range(3)])
side = microprongs(_g, between=false)
gaps = microprongs(_g, side=false)
ring = microprongs(_g, side=false, closed=true)
"#)
    .unwrap();
    assert_eq!(part_count(&s, "side"), 3);
    assert_eq!(part_count(&s, "gaps"), 4); // 2 gaps + 2 end caps
    assert_eq!(part_count(&s, "ring"), 3); // 2 gaps + closing cutter
}

#[test]
fn auto_prongs_between_neighbours() {
    let s = run(r#"units("mm")
_g = gem("round", 1.5, at=[(i * 1.7, 0, 0) for i in range(4)])
p = auto_prongs(_g)
"#)
    .unwrap();
    // 3 gaps x 2 prongs, none close enough to merge
    assert_eq!(part_count(&s, "p"), 6);
    let e = run(r#"units("mm")
_g = gem("round", 1.5, at=[(0, 0, 0), (9, 0, 0)])
p = auto_prongs(_g)"#)
    .unwrap_err();
    assert!(e.contains("no gem pairs within max_gap"), "{e}");
}

#[test]
fn settings_need_gems() {
    let e = run(r#"p = prongs(box(1, 1, 1))"#).unwrap_err();
    assert!(e.contains("holds no gems"), "{e}");
}

#[test]
fn ring_sizes_and_size_curve() {
    let s = run(r#"units("mm")
d = ring_size(size=7)
d_uk = ring_size(size="N 1/2", fmt="uk")
d_ch = ring_size(14, fmt="ch")
c = size_curve(size=7)
len = curve_length(c)
c2 = size_curve(diameter=20, start="bottom", segs=64)
len2 = curve_length(c2)
"#)
    .unwrap();
    assert!((num(&s, "d") - 17.3192).abs() < 1e-3);
    assert!((num(&s, "d_uk") - 17.3080).abs() < 1e-3);
    assert!((num(&s, "d_ch") - 54.0 / std::f64::consts::PI).abs() < 1e-3);
    assert!((num(&s, "len") - 54.41).abs() < 0.01, "{}", num(&s, "len"));
    assert!((num(&s, "len2") - 20.0 * std::f64::consts::PI).abs() < 0.1);
    let note = s.query_notes.join("\n");
    assert!(note.contains("US 7") && note.contains("UK N 1/2"), "{note}");
    let e = run(r#"c = size_curve(size=7, diameter=17)"#).unwrap_err();
    assert!(e.contains("give one of"), "{e}");
    let e = run(r#"c = size_curve(size="Q", fmt="jp")"#).unwrap_err();
    assert!(e.contains("not a number"), "{e}");
}

#[test]
fn distribute_on_a_ring() {
    let s = run(r#"units("mm")
_g = gem("round", 1.0)
_path = size_curve(diameter=18)
full = distribute(_g, _path, n=20, size=1.5, tilt=-90)
grad = distribute(_g, _path, sizes=[(2, 1.2), (1, 2.0), (2, 1.2)], spacing=0.2, start=-5)
ct = gems(grad)
over = gem_overlap(full)
"#)
    .unwrap();
    let full = s.get_part("full").unwrap();
    assert_eq!(full.gems().len(), 20);
    // tilt=-90 faces every table away from the ring's centre.
    for g in full.gems() {
        assert!(g.up().dot(g.origin.normalized()) > 0.999);
        assert!((g.origin.len() - 9.0).abs() < 5e-3); // chords of the 128-segment circle
    }
    assert_eq!(s.get_part("grad").unwrap().gems().len(), 5);
    assert!((num(&s, "ct") - (4.0 * 0.006 + 0.029)).abs() < 0.002, "{}", num(&s, "ct"));
    assert_eq!(num(&s, "over"), 0.0);
    let e = run(r#"units("mm")
p = distribute(gem("round", 1), size_curve(size=7))"#)
    .unwrap_err();
    assert!(e.contains("give n="), "{e}");
    let e = run(r#"p = distribute(box(1, 1, 1), [(0, 0, 0), (1, 0, 0)], n=2)"#).unwrap_err();
    assert!(e.contains("holds no gem"), "{e}");
}

#[test]
fn microprongs_follow_the_path_with_a_channel() {
    let s = run(r#"units("mm")
_path = size_curve(diameter=18)
_row = distribute(gem("round", 1.0), _path, n=6, size=1.3, start=0, end=25, tilt=90)
mp = microprongs(_row, path=_path, tilt=90, side=false, channel=false)
ch = microprongs(_row, path=_path, tilt=90, side=false, between=false, channel_d=0.5)
"#)
    .unwrap();
    assert_eq!(part_count(&s, "mp"), 7); // 5 gaps + 2 end caps
    assert_eq!(part_count(&s, "ch"), 1);
    let e = run(r#"units("mm")
_g = gem("round", 1.0, at=[(0, 0, 0), (1.2, 0, 0)])
m = microprongs(_g, channel=true)"#)
    .unwrap_err();
    assert!(e.contains("pass path="), "{e}");
}
