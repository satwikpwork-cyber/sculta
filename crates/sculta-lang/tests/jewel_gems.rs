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
fn gems_survive_a_union_that_touches_none_of_a() {
    // The fifth stone's box overlaps the part's box, so this is a real (localized) union, but
    // its patch selects no face of the part: the result used to keep only the added stone's gem.
    let s = run(r#"units("mm")
def sg(i) = gem("round", 1.3) | move(0, 0, 10.5) | rot(0, (110 + 14 * (i % 3)) * (1 - 2 * floor(i / 3)), 0)
row = sg(0) | add(sg(1)) | add(sg(2)) | add(sg(3)) | add(sg(4)) | add(sg(5))
n = gem_overlap(row, gap=50)
"#)
    .unwrap();
    assert_eq!(s.get_part("row").unwrap().gems().len(), 6);
    assert_eq!(num(&s, "n"), 15.0);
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

// ----- Phase 4: reports -----

#[test]
fn design_report_matches_jewelcraft_example() {
    // JewelCraft's tests/test_design_report.py scene: 15 gems, a 3 x 4 x 5 mm cube weighed in
    // gold (15.53) and silver (10.36), and a 15.29 mm size curve. Expected values from its
    // tests/data/Design Report.json.
    let s = run(r#"units("mm")
a = gem("round", 1.0, at=[(i * 2, 0, 0) for i in range(8)])
b = gem("round", 1.25, at=[(i * 2, 4, 0) for i in range(4)])
c = gem("round", 1.5, at=[(0, 8, 0), (2, 8, 0)])
d = gem("round", 5, stone="ruby", at=(0, 20, 0))
cube = box(3, 4, 5, at=(30, 0, 0))
gold = weight(cube, density=15.53)
silver = weight(cube, density=10.36)
ring = ring_size(diameter=15.29)
total = design_report(density=15.53, json=true)
"#)
    .unwrap();
    assert_eq!(num(&s, "gold"), 0.93);
    assert_eq!(num(&s, "silver"), 0.62);
    let notes = s.query_notes.join("\n");
    assert!(notes.contains("US 4.5"), "{notes}");
    let js = s
        .query_notes
        .iter()
        .find_map(|n| n.strip_prefix("design_report json: "))
        .expect("json note");
    let got: serde_json::Value = serde_json::from_str(js).unwrap();
    let want: serde_json::Value = serde_json::from_str(
        r#"[
        {"stone": "Diamond", "cut": "Round", "color": "Colorless", "size": 1.5, "ct": 0.012, "qty": 2, "ct_sum": 0.024},
        {"stone": "Diamond", "cut": "Round", "color": "Colorless", "size": 1.25, "ct": 0.007, "qty": 4, "ct_sum": 0.028},
        {"stone": "Diamond", "cut": "Round", "color": "Colorless", "size": 1.0, "ct": 0.004, "qty": 8, "ct_sum": 0.032},
        {"stone": "Ruby", "cut": "Round", "color": "Red", "size": 5.0, "ct": 0.531, "qty": 1, "ct_sum": 0.531}]"#,
    )
    .unwrap();
    assert_eq!(got["gems"], want);
    assert_eq!(got["volume"][0]["value"], 60.0);
    assert_eq!(got["weight"][0]["value"], 0.93);
    assert_eq!(num(&s, "total"), 0.93);
    // Rows are 2 mm apart, so no gems overlap.
    assert!(got.get("warnings").is_none(), "{got}");
}

#[test]
fn ring_size_measures_a_band() {
    let s = run(r#"units("mm")
band = pipe(9.5, 8.5, 2, segs=128)
d = ring_size(band)
"#)
    .unwrap();
    // Chords of a 128-gon sit just inside the 17 mm circle.
    assert!((num(&s, "d") - 17.0).abs() < 0.02, "{}", num(&s, "d"));
    let notes = s.query_notes.join("\n");
    assert!(notes.contains("ring_size(band): inner diameter 1"), "{notes}");
    let e = run(r#"units("mm")
b = box(10, 10, 2)
d = ring_size(b)"#)
    .unwrap_err();
    assert!(e.contains("no finger hole"), "{e}");
}

#[test]
fn metals_by_name() {
    let s = run(r#"units("mm")
c = box(10, 10, 10)
ag = weight(c, metal="sterling silver")
pt = weight(c, metal="platinum 950")
au = weight(c, metal="18k yellow gold")
"#)
    .unwrap();
    assert_eq!(num(&s, "ag"), 10.36);
    assert_eq!(num(&s, "pt"), 20.7);
    assert_eq!(num(&s, "au"), 15.53);
    let e = run(r#"c = box(1, 1, 1)
w = weight(c, metal="gold")"#)
    .unwrap_err();
    assert!(e.contains("matches") && e.contains("Yellow Gold 18K"), "{e}");
    let e = run(r#"c = box(1, 1, 1)
w = weight(c, metal="mithril")"#)
    .unwrap_err();
    assert!(e.contains("unknown metal"), "{e}");
}

#[test]
fn design_report_weighs_parts_without_gems_and_warns_on_overlap() {
    let s = run(r#"units("mm")
stones = gem("round", 1.0, at=[(0, 0, 3), (0.95, 0, 3)])
band = pipe(9.5, 8.5, 2, segs=96) | rot(90, 0, 0)
head = cyl(1, 2, z0=9)
w = design_report(metal="silver", ring=band)
"#)
    .unwrap();
    let notes = s.query_notes.join("\n");
    assert!(notes.contains("WARNING: Overlapping gems"), "{notes}");
    assert!(notes.contains("Weight (band)") && notes.contains("Weight (head)") && notes.contains("Weight (total)"), "{notes}");
    assert!(notes.contains("Ring size (band): 16.9"), "{notes}");
    assert!(num(&s, "w") > 0.0);
}

// ----- Spacing relax and instance on faces -----

#[test]
fn instance_faces_puts_a_copy_on_every_face() {
    let s = run(r#"units("mm")
_faces = box(10, 10, 10)
stones = instance_faces(gem("round", 1.5), _faces)
heads = instance_faces(prongs(gem("round", 1.5)), _faces)
ct = gems(stones)
"#)
    .unwrap();
    let st = s.get_part("stones").unwrap();
    assert_eq!(st.gems().len(), 6);
    for g in st.gems() {
        // Table along the face normal, girdle at the face centre.
        assert!((g.origin.len() - 5.0).abs() < 1e-9);
        assert!(g.up().dot(g.origin.normalized()) > 1.0 - 1e-9);
    }
    assert_eq!(part_count(&s, "heads"), 12);
}

#[test]
fn relax_spreads_gems_to_the_gap() {
    let s = run(r#"units("mm")
_c = gem("round", 1.5)
_row = gem("round", 1.5, at=[(1.6, 0, 0), (3.2, 0, 0), (4.9, 0, 0)])
row = relax(_row, fixed=_c, spacing=0.2)
close = gem_overlap(row, gap=0.17)
_dome = sphere(10, segs=64)
_p = gem("round", 1.2, at=[(1.25 * (i % 5) - 2.5, 1.25 * floor(i / 5) - 2.5, 10.3) for i in range(25)])
pave = relax(_p, surface=_dome, spacing=0.15)
close2 = gem_overlap(pave, gap=0.11)
"#)
    .unwrap();
    assert_eq!(num(&s, "close"), 0.0);
    assert_eq!(num(&s, "close2"), 0.0);
    // Every gem on the dome: girdle on the surface, table along the normal.
    for g in s.get_part("pave").unwrap().gems() {
        assert!((g.origin.len() - 10.0).abs() < 0.05, "{:?}", g.origin);
        assert!(g.up().dot(g.origin.normalized()) > 0.99);
    }
    let e = run(r#"units("mm")
r = relax(box(1, 1, 1))"#)
    .unwrap_err();
    assert!(e.contains("holds no gems"), "{e}");
}
