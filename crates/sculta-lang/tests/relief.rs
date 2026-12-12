//! Engraving and relief: `svg()`, `heightmap()` and `| wrap()`.
use sculta_core::invariants::MeshInvariants;
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

fn run(src: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, src)?;
    Ok(s)
}

fn sound(s: &Scene, name: &str) {
    let inv = MeshInvariants::compute(s.get_part(name).unwrap());
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{name}: {inv:?}");
}

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../sculta-core/tests/data");

#[test]
fn svg_inline_markup_and_file_give_the_same_solid() {
    let dir = std::env::temp_dir().join(format!("sculta_relief_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let svg = r#"<svg viewBox="0 0 20 10"><rect width="20" height="10"/><circle cx="10" cy="5" r="3"/></svg>"#;
    let file = dir.join("logo.svg");
    std::fs::write(&file, svg).unwrap();
    let s = run(&format!(
        r#"units("mm")
a = svg("{}", 10, 0.5)
b = svg('{svg}', 10, 0.5)
c = svg("M0 0H20V10H0Z M7 5a3 3 0 1 0 6 0a3 3 0 1 0 -6 0Z", size=10, depth=0.5)
"#,
        file.display()
    ))
    .unwrap();
    for n in ["a", "b", "c"] {
        sound(&s, n);
        let bb = s.get_part(n).unwrap().aabb();
        assert!((bb.max.x - bb.min.x - 10.0).abs() < 1e-9 && (bb.max.z - 0.5).abs() < 1e-9);
    }
    let va = s.get_part("a").unwrap().signed_volume();
    // 10 x 5 plate with a hole of radius 1.5, 0.5 deep (the hole is a 48-gon).
    let exact = (50.0 - std::f64::consts::PI * 2.25) * 0.5;
    assert!((va - exact).abs() / exact < 0.01, "{va} vs {exact}");
    assert!((va - s.get_part("b").unwrap().signed_volume()).abs() < 1e-9);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn heightmap_from_png_keeps_aspect_and_relief() {
    let s = run(&format!(
        r#"units("mm")
m = heightmap("{DATA}/heightmap_bump.png", 12, 1.5, base=0.5)
sq = heightmap("{DATA}/heightmap_bump.png", size=(8, 8), depth=1, invert=true, res=0.2)
"#
    ))
    .unwrap();
    sound(&s, "m");
    sound(&s, "sq");
    let bb = s.get_part("m").unwrap().aabb();
    // The image is 48 x 40, so 12 mm wide -> 10 mm long; the centre pixel is white.
    assert!((bb.max.x - bb.min.x - 12.0).abs() < 1e-9);
    assert!((bb.max.y - bb.min.y - 10.0).abs() < 1e-9);
    assert!((bb.max.z - 2.0).abs() < 0.02, "peak {}", bb.max.z);
    let sq = s.get_part("sq").unwrap().aabb();
    assert!((sq.max.y - sq.min.y - 8.0).abs() < 1e-9);
}

#[test]
fn engrave_inside_and_emboss_outside_a_band() {
    let s = run(r#"units("mm")
_txt = text3d("LOVE", 1.2, 0.6) | move(0, 0, -0.35) | wrap(8.5, at=180, inside=true)
_dot = svg("M0 0H4V4H0Z", 2, 0.4) | move(0, 0, -0.1) | wrap(9.5)
plain = pipe(9.5, 8.5, 3, axis=y, segs=96)
band = pipe(9.5, 8.5, 3, axis=y, segs=96) | cut(_txt) | add(_dot)
"#)
    .unwrap();
    sound(&s, "band");
    let (vp, vb) = (s.get_part("plain").unwrap().signed_volume(), s.get_part("band").unwrap().signed_volume());
    assert!((vb - vp).abs() > 0.1, "engraving and embossing changed the volume: {vp} -> {vb}");
    // The emboss stands 0.3 above the outside at the top.
    let bb = s.get_part("band").unwrap().aabb();
    assert!((bb.max.z - 9.8).abs() < 0.01, "{}", bb.max.z);
}

#[test]
fn errors_are_clear() {
    let e = run(r#"x = svg("<svg></svg>")"#).unwrap_err();
    assert!(e.contains("no filled shapes"), "{e}");
    let e = run(r#"x = box(1, 1, 1) | wrap(0)"#).unwrap_err();
    assert!(e.contains("radius must be positive"), "{e}");
    let e = run(r#"x = box(1, 1, 4) | wrap(1, inside=true)"#).unwrap_err();
    assert!(e.contains("thicker than the radius"), "{e}");
    let mut s = Scene::new();
    s.allow_fs_import = false;
    let e = eval_script(&mut s, Dialect::Pipe, r#"x = heightmap("a.png")"#).unwrap_err().to_string();
    assert!(e.contains("upload 'a.png'"), "{e}");
}

#[test]
fn trace_feeds_wire_and_silhouette_builds_a_solid() {
    let mut s = run(&format!(
        r#"units("mm")
lines = trace("{DATA}/trace_sketch.jpg", size=20)
art = wire(lines, r=0.25)
loops = trace("{DATA}/trace_logo.png", 12, mode="outline", at=(0, 0, 1))
rim = wire(loops, r=0.2)
logo = silhouette("{DATA}/trace_logo.png", 12, 0.8)
"#
    ))
    .unwrap();
    for p in ["art", "rim", "logo"] {
        sound(&s, p);
    }
    let art = s.get_part("art").unwrap().aabb();
    // Portrait drawing: the longer (vertical) side of the centrelines is 20, plus the wire.
    assert!((art.max.y - art.min.y - 20.5).abs() < 0.3 && art.max.x - art.min.x < 15.0, "{art:?}");
    let rim = s.get_part("rim").unwrap().aabb();
    assert!((rim.min.z - 0.8).abs() < 0.05 && (rim.max.z - 1.2).abs() < 0.05, "{rim:?}");
    let logo = s.get_part("logo").unwrap().aabb();
    assert!((logo.max.x - logo.min.x - 12.0).abs() < 1e-6 && (logo.max.z - 0.8).abs() < 1e-9);
    let w = s.take_warnings().join("\n");
    assert!(w.contains("stroke width about"), "{w}");
}

#[test]
fn trace_rejects_bad_options() {
    let e = run(&format!(r#"t = trace("{DATA}/trace_logo.png", mode="sketch")"#)).unwrap_err();
    assert!(e.contains("mode must be"), "{e}");
    let e = run(&format!(r#"t = trace("{DATA}/trace_logo.png", ink="red")"#)).unwrap_err();
    assert!(e.contains("ink must be"), "{e}");
    let e = run(&format!(r#"t = silhouette("{DATA}/trace_logo.png", threshold=2)"#)).unwrap_err();
    assert!(e.contains("threshold must be"), "{e}");
}

#[test]
fn drape_engraves_a_dome_and_an_oval_band_and_carries_wire_paths() {
    let s = run(r#"units("mm")
_dome = sphere(10, segs=96) | scale(1, 1, 0.6)
_heart = svg("M0 3 C-3 6 -7 2 0 -5 C7 2 3 6 0 3 Z", size=7, depth=0.6) | move(0, 0, -0.5)
dome = _dome | cut(_heart | drape(_dome))
_band = pipe(9.8, 8.5, 4, axis=y, segs=128) | scale(1.15, 1, 0.95)
band = _band | cut(text3d("AMORE", 1.6, 0.6) | move(0, 0, -0.4) | drape(_band, axis="y"))
_paths = drape([scroll(6, 1.5), scroll(6, 1.5, rot=90)], _dome, step=0.1)
fil = wire(_paths, r=0.3)
"#)
    .unwrap();
    for p in ["dome", "band", "fil"] {
        sound(&s, p);
    }
    let dome = s.get_part("dome").unwrap().aabb();
    assert!(dome.max.z < 6.0 - 0.05, "the engraving removed the apex: {dome:?}");
    let fil = s.get_part("fil").unwrap().aabb();
    assert!(fil.max.z > 5.9 && fil.min.z > 4.0, "wires sit on the dome top: {fil:?}");
}

#[test]
fn drape_rejects_mixed_modes() {
    let e = run("t = box(2, 2, 0.2) | drape(sphere(5), dir=(0, 0, -1), axis=\"z\")").unwrap_err();
    assert!(e.contains("not both"), "{e}");
    let e = run("t = box(2, 2, 0.2) | drape(sphere(5), inside=true)").unwrap_err();
    assert!(e.contains("need axis"), "{e}");
    let e = run("t = box(20, 2, 0.2) | drape(sphere(5))").unwrap_err();
    assert!(e.contains("fall off"), "{e}");
}
