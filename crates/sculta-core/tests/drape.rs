//! Draping flat art onto curved targets.
use sculta_core::invariants::MeshInvariants;
use sculta_core::math::Vec3;
use sculta_core::primitives::{make_box, make_pipe, make_sphere};
use sculta_core::relief::drape::{drape_mesh, drape_paths, Drape, Mode};

fn down() -> Drape {
    Drape { mode: Mode::Project { dir: Vec3::new(0.0, 0.0, -1.0) }, origin: Vec3::ZERO, step: None }
}

fn around_z(angle_deg: f64, inside: bool) -> Drape {
    Drape { mode: Mode::Radial { axis: Vec3::new(0.0, 0.0, 1.0), angle_deg, inside }, origin: Vec3::ZERO, step: None }
}

#[test]
fn projected_art_follows_a_dome_and_keeps_its_thickness() {
    let dome = make_sphere(10.0, 96, 48, 1);
    let mut tile = make_box(6.0, 6.0, 0.4, 2);
    tile.translate(Vec3::new(0.0, 0.0, 0.2)); // z from 0 to 0.4 above the surface
    let m = drape_mesh(&tile, &dome, &down()).unwrap();
    let inv = MeshInvariants::compute(&m);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    // Every vertex sits between the sphere and 0.4 above it (facet error of the target allowed).
    for v in &m.verts {
        let r = v.len();
        assert!(r > 10.0 - 0.03 && r < 10.4 + 0.03, "radius {r} at {v:?}");
    }
    // It was split so it bends: far more vertices than a box.
    assert!(m.verts.len() > 200);
}

#[test]
fn radial_drape_lands_on_an_oval_band_not_a_circle() {
    // Oval band around Z: outer 10 x 7 (scaled pipe), inner 8.5 x 5.95.
    let mut band = make_pipe(10.0, 8.5, 4.0, 256, 1).unwrap();
    for v in &mut band.verts {
        v.y *= 0.7;
    }
    let path = vec![(0..=20).map(|i| Vec3::new(-3.0 + 0.3 * f64::from(i), 0.5, 0.0)).collect::<Vec<_>>()];
    let out = drape_paths(&path, &band, &around_z(0.0, false)).unwrap();
    for p in &out[0] {
        // Angle 0 for a Z axis is +Y, where the oval is 7 out.
        let e = (p.x / 10.0).powi(2) + (p.y / 7.0).powi(2);
        assert!((e - 1.0).abs() < 0.01, "{p:?} is off the outer surface ({e})");
        assert!((p.z - 0.5).abs() < 1e-9, "art Y runs along the axis");
    }
    let inner = drape_paths(&path, &band, &around_z(180.0, true)).unwrap();
    for p in &inner[0] {
        let e = (p.x / 8.5).powi(2) + (p.y / 5.95).powi(2);
        assert!((e - 1.0).abs() < 0.01 && p.y < 0.0, "{p:?} is off the inner surface ({e})");
    }
}

#[test]
fn radial_art_x_is_arc_length_on_a_round_band() {
    let band = make_pipe(10.0, 8.0, 4.0, 360, 1).unwrap();
    let quarter = std::f64::consts::FRAC_PI_2 * 10.0;
    let out = drape_paths(&[vec![Vec3::new(quarter, 0.0, 1.0)]], &band, &around_z(0.0, false)).unwrap();
    let p = out[0][0];
    // From +Y a quarter turn on: +Y x Z gives the 90 degree direction, which is -X here.
    assert!((p - Vec3::new(-11.0, 0.0, 0.0)).len() < 0.01, "{p:?}");
}

#[test]
fn art_that_overhangs_the_target_is_an_error() {
    let dome = make_sphere(5.0, 48, 24, 1);
    let big = make_box(12.0, 2.0, 0.2, 2);
    let e = drape_mesh(&big, &dome, &down()).unwrap_err();
    assert!(e.contains("fall off"), "{e}");
}
