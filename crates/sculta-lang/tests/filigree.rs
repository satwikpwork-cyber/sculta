//! Filigree: spiral(), scroll(), wire(), beads(), filigree().
use sculta_core::invariants::MeshInvariants;
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

fn run(src: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, src)?;
    Ok(s)
}

fn sound(s: &Scene, name: &str) -> MeshInvariants {
    let inv = MeshInvariants::compute(s.get_part(name).unwrap());
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{name}: {inv:?}");
    inv
}

fn shells(s: &Scene, name: &str) -> usize {
    MeshInvariants::compute(s.get_part(name).unwrap()).components
}

#[test]
fn curves_wires_and_rope() {
    let s = run(r#"units("mm")
_s = scroll(10, turns=1.5, kind="c", at=(0, 5, 0), rot=90)
_p = spiral(0.2, 3, turns=2.5)
plain = wire(_s, r=0.3)
both = wire([_s, _p], r=0.25)
rope = wire([(0, 0, 0), (10, 0, 0)], r=0.5, strands=3, twist=2)
"#)
    .unwrap();
    for n in ["plain", "both", "rope"] {
        sound(&s, n);
    }
    // rot=90 turns the 10 mm wide scroll upright, at= moves it.
    let bb = s.get_part("plain").unwrap().aabb();
    assert!((bb.max.y - bb.min.y - 10.6).abs() < 0.1, "{bb:?}");
    assert!(((bb.max.y + bb.min.y) / 2.0 - 5.0).abs() < 0.1);
    assert_eq!(shells(&s, "rope"), 1, "rope strands fuse");
    // Three strands of a 0.5 rope: a little less than a solid rod of radius 0.5.
    let v = s.get_part("rope").unwrap().signed_volume();
    let rod = std::f64::consts::PI * 0.25 * 10.0;
    assert!(v > rod * 0.3 && v < rod, "rope volume {v} vs rod {rod}");
}

#[test]
fn beads_touch_or_stand_apart() {
    let s = run(r#"units("mm")
_line = [(0, 0, 0), (10, 0, 0)]
milgrain = beads(_line, d=0.6, spacing=0.5)
granules = beads(_line, d=0.6, spacing=1.0)
"#)
    .unwrap();
    sound(&s, "milgrain");
    sound(&s, "granules");
    assert_eq!(shells(&s, "milgrain"), 1);
    assert_eq!(shells(&s, "granules"), 11);
}

#[test]
fn filigree_panel_is_one_piece() {
    let s = run(r#"units("mm")
_oval = [(8 * cos(rad(a)), 11 * sin(rad(a))) for a in range(0, 360, 6)]
panel = filigree(_oval, motif="scroll", size=4, wire=0.28, frame=0.4, res=0.07)
fancy = filigree(_oval, motif="spiral", size=4, wire=0.28, rim=0.4, granules=0.6, res=0.07)
"#)
    .unwrap();
    let inv = sound(&s, "panel");
    assert!(inv.genus > 5, "a lace of openings: genus {}", inv.genus);
    assert_eq!(shells(&s, "panel"), 1, "every scroll is joined to the frame");
    sound(&s, "fancy");
    let bb = s.get_part("fancy").unwrap().aabb();
    assert!(bb.max.x > 9.0, "rim and granules sit outside the frame: {bb:?}");
}

#[test]
fn errors_are_clear() {
    let e = run(r#"x = scroll(10, kind="z")"#).unwrap_err();
    assert!(e.contains("unknown scroll kind"), "{e}");
    let e = run(r#"x = filigree([(0, 0), (1, 0), (0, 1)], motif="lace")"#).unwrap_err();
    assert!(e.contains("unknown motif"), "{e}");
    let e = run(r#"x = wire([(0, 0, 0), (1, 0, 0)], r=0)"#).unwrap_err();
    assert!(e.contains("positive"), "{e}");
}

#[test]
fn tapered_wires_from_r_end_or_a_radius_per_point() {
    let s = run(r#"units("mm")
tendril = wire(scroll(8, 1.6), r=0.5, r_end=0.12)
bead = wire([(0, 0, 0), (2, 0, 0), (4, 0, 0)], r=[0.2, 0.6, 0.2])
"#)
    .unwrap();
    for p in ["tendril", "bead"] {
        let inv = MeshInvariants::compute(s.get_part(p).unwrap());
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{p}: {inv:?}");
    }
    let bb = s.get_part("bead").unwrap().aabb();
    assert!((bb.max.z - 0.6).abs() < 0.03 && (bb.min.x + 0.2).abs() < 0.03, "{bb:?}");
    let e = run("w = wire([(0, 0, 0), (2, 0, 0)], r=[0.2, 0.3, 0.4])").unwrap_err();
    assert!(e.contains("one radius per point"), "{e}");
    let e = run("w = wire(scroll(5), r=0.3, r_end=0.1, strands=3)").unwrap_err();
    assert!(e.contains("cannot also be twisted"), "{e}");
}
