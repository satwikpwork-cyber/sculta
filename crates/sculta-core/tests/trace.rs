//! JPEG decoding and image tracing.
use sculta_core::relief::{self, image, trace};

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");

fn load(name: &str) -> image::Gray {
    image::decode_gray(&std::fs::read(format!("{DATA}/{name}")).unwrap()).unwrap()
}

#[test]
fn progressive_jpeg_decodes_upright_using_exif_orientation() {
    // Stored 240x180 with orientation 6; displayed 180 wide, 240 tall.
    let g = load("trace_sketch.jpg");
    assert_eq!((g.w, g.h), (180, 240));
    let at = |x: usize, y: usize| g.px[y * g.w + x];
    assert!(at(90, 200) < 0.3, "line pixel {}", at(90, 200));
    assert!(at(90, 170) > 0.6, "paper pixel {}", at(90, 170));
    assert!(at(90, 34) < 0.3, "top of the ring {}", at(90, 34));
}

#[test]
fn bad_jpeg_is_an_error_not_a_panic() {
    let mut b = std::fs::read(format!("{DATA}/trace_sketch.jpg")).unwrap();
    b.truncate(b.len() / 2);
    let _ = image::decode_gray(&b);
    assert!(image::decode_gray(&[0xFF, 0xD8, 0xFF, 0xD9]).is_err());
}

#[test]
fn centerlines_find_the_ring_and_the_line_with_their_stroke_width() {
    let g = load("trace_sketch.jpg");
    let t = relief::trace_paths(&g, &trace::Opts::default(), 100.0, true).unwrap();
    let closed: Vec<_> = t.paths.iter().filter(|p| p.1).collect();
    let open: Vec<_> = t.paths.iter().filter(|p| !p.1).collect();
    assert_eq!((closed.len(), open.len()), (1, 1), "{:?}", t.paths.iter().map(|p| (p.0.len(), p.1)).collect::<Vec<_>>());
    let line = &open[0].0;
    let (a, b) = (line[0], line[line.len() - 1]);
    let len = (b.0 - a.0).hypot(b.1 - a.1);
    assert!((b.1 - a.1).abs() < len * 0.05, "the line stays horizontal: {a:?} {b:?}");
    let ring = &closed[0].0;
    let cy = ring.iter().map(|p| p.1).sum::<f64>() / ring.len() as f64;
    assert!(a.1 < cy, "the line is below the ring (image top is +Y)");
    let cx = ring.iter().map(|p| p.0).sum::<f64>() / ring.len() as f64;
    let r = ring.iter().map(|p| (p.0 - cx).hypot(p.1 - cy)).sum::<f64>() / ring.len() as f64;
    // Drawn: ring centreline radius 46 px, line 120 px (centre to centre of its round-ish caps).
    assert!((r / len - 46.0 / 120.0).abs() < 0.04, "ring radius / line length = {}", r / len);
    assert!((t.stroke / len - 8.0 / 120.0).abs() < 0.02, "stroke / line length = {}", t.stroke / len);
}

#[test]
fn outlines_and_silhouette_of_a_transparent_logo() {
    let g = load("trace_logo.png");
    // Light ink on a transparent (black) background is found automatically.
    let t = relief::trace_paths(&g, &trace::Opts::default(), 10.0, false).unwrap();
    assert_eq!(t.paths.len(), 2, "disc edge and square hole");
    let m = relief::silhouette(&g, &trace::Opts::default(), 10.0, 1.0, 0.0, 1).unwrap();
    let inv = sculta_core::invariants::MeshInvariants::compute(&m);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    let bb = m.aabb();
    assert!(((bb.max.x - bb.min.x) - 10.0).abs() < 1e-6);
    // Disc of diameter 10 minus a 4.1 x 4.1 square (41 of 101 pixels).
    let want = std::f64::consts::PI * 25.0 - (41.0f64 / 101.0 * 10.0).powi(2);
    let vol = inv.volume;
    assert!((vol - want).abs() / want < 0.03, "volume {vol} vs {want}");
}

#[test]
fn blank_images_are_reported() {
    let g = image::Gray { w: 50, h: 40, px: vec![0.8; 2000] };
    let e = relief::trace_paths(&g, &trace::Opts::default(), 10.0, true).unwrap_err();
    assert!(e.contains("no ink"), "{e}");
}
