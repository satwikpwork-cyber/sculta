//! Sharp edges through blends (dual contouring), tapered wires and automatic resolution.
use sculta_core::filigree::{build, Stroke};
use sculta_core::invariants::MeshInvariants;
use sculta_core::math::Vec3;
use sculta_core::organic::{blend, offset, BlendMode, DEFAULT_MAX_CELLS};
use sculta_core::primitives::{make_box, make_sphere};

fn nearest(m: &sculta_core::mesh::PolyMesh, p: Vec3) -> f64 {
    m.verts.iter().map(|v| (*v - p).len()).fold(f64::MAX, f64::min)
}

fn sound(m: &sculta_core::mesh::PolyMesh) -> MeshInvariants {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    assert!(!sculta_core::boolean::has_self_intersections(m), "faces cross");
    inv
}

#[test]
fn blend_keeps_the_corners_of_a_box_sharp() {
    let b = make_box(10.0, 10.0, 4.0, 1);
    let mut s = make_sphere(3.0, 48, 24, 2);
    s.translate(Vec3::new(0.0, 0.0, 2.5));
    let (sharp, _) = blend(&b, &[s.clone()], BlendMode::Union, 1.0, 0.1, DEFAULT_MAX_CELLS, true, 1).unwrap();
    let (soft, _) = blend(&b, &[s], BlendMode::Union, 1.0, 0.1, DEFAULT_MAX_CELLS, false, 1).unwrap();
    sound(&sharp);
    sound(&soft);
    let corner = Vec3::new(5.0, 5.0, 2.0);
    let (ds, dn) = (nearest(&sharp, corner), nearest(&soft, corner));
    assert!(ds < 0.02, "sharp blend keeps the box corner: {ds}");
    assert!(dn > 2.0 * ds && dn > 0.03, "the plain contour rounds it: {dn}");
}

#[test]
fn offset_of_a_box_has_the_exact_rounded_volume() {
    let (a, b, c, d) = (6.0, 4.0, 2.0, 0.5);
    let bx = make_box(a, b, c, 1);
    let (m, _) = offset(&bx, d, 0.06, DEFAULT_MAX_CELLS, true, 1).unwrap();
    let inv = sound(&m);
    let pi = std::f64::consts::PI;
    let want = a * b * c + 2.0 * d * (a * b + b * c + c * a) + pi * d * d * (a + b + c) + 4.0 / 3.0 * pi * d.powi(3);
    assert!((inv.volume - want).abs() / want < 0.01, "volume {} vs {want}", inv.volume);
}

#[test]
fn cut_keeps_the_rim_of_a_hole_sharp() {
    let plate = make_box(8.0, 8.0, 2.0, 1);
    let mut tool = make_box(3.0, 3.0, 4.0, 2);
    tool.translate(Vec3::new(0.0, 0.0, 0.0));
    let (m, _) = blend(&plate, &[tool], BlendMode::Cut, 0.0, 0.08, DEFAULT_MAX_CELLS, true, 1).unwrap();
    sound(&m);
    // The square hole's top corner and the plate's outer corner both stay put.
    let (a, b) = (nearest(&m, Vec3::new(1.5, 1.5, 1.0)), nearest(&m, Vec3::new(4.0, -4.0, -1.0)));
    assert!(a < 0.03 && b < 0.03, "hole corner {a}, plate corner {b}");
}

#[test]
fn tapered_wire_runs_from_thick_to_thin() {
    let pts: Vec<Vec3> = (0..=10).map(|i| Vec3::new(f64::from(i), 0.0, 0.0)).collect();
    let s = Stroke::tapered(pts, 0.5, 0.1);
    let (m, _) = build(&[s], &[], 0.0, 0.03, DEFAULT_MAX_CELLS, 1).unwrap();
    let inv = sound(&m);
    let bb = m.aabb();
    assert!((bb.min.x + 0.5).abs() < 0.03 && (bb.max.x - 10.1).abs() < 0.03, "{bb:?}");
    let pi = std::f64::consts::PI;
    // Round cone: frustum plus the two end caps (close to hemispheres for a gentle taper).
    let (r0, r1, l) = (0.5f64, 0.1f64, 10.0f64);
    let want = pi / 3.0 * l * (r0 * r0 + r0 * r1 + r1 * r1) + 2.0 / 3.0 * pi * (r0.powi(3) + r1.powi(3));
    assert!((inv.volume - want).abs() / want < 0.04, "volume {} vs {want}", inv.volume);
    // Thinner near the end: the cross-section half-height at x = 9 is about 0.14.
    let near_end = m.verts.iter().filter(|v| (v.x - 9.0).abs() < 0.05).map(|v| v.y.abs()).fold(0.0, f64::max);
    assert!((near_end - 0.14).abs() < 0.03, "{near_end}");
}

#[test]
fn automatic_resolution_follows_thin_parts() {
    // A 0.2 thick plate blended with a ball: 1/160 of the diagonal would be 0.1, too coarse.
    let plate = make_box(14.0, 6.0, 0.2, 1);
    let mut s = make_sphere(1.0, 32, 16, 2);
    s.translate(Vec3::new(0.0, 0.0, 1.0));
    let (m, info) = blend(&plate, &[s], BlendMode::Union, 0.4, 0.0, DEFAULT_MAX_CELLS, true, 1).unwrap();
    sound(&m);
    assert!(info.res < 0.07, "res {}", info.res);
    // Away from the ball the plate keeps its thickness and its corners.
    assert!(nearest(&m, Vec3::new(7.0, 3.0, -0.1)) < 0.02 && nearest(&m, Vec3::new(-7.0, -3.0, 0.1)) < 0.02);
}
