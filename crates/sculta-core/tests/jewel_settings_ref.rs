//! The jewelry settings must build what JewelCraft builds. The fixture was produced by running
//! JewelCraft 3.0.1 inside Blender 5.0.1 (see tools/jewelcraft_ref).
use sculta_core::jewel::settings::*;
use sculta_core::jewel::GemInstance;
use sculta_core::math::Vec3;
use sculta_core::mesh::PolyMesh;
use sculta_core::MeshInvariants;
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("data/jewelcraft_settings_ref.json")).unwrap()
}

fn f(x: &Value) -> f64 {
    x.as_f64().unwrap()
}

fn v3(x: &Value) -> Vec3 {
    Vec3::new(f(&x[0]), f(&x[1]), f(&x[2]))
}

fn volume(m: &PolyMesh) -> f64 {
    m.faces
        .iter()
        .map(|fc| {
            let a = m.verts[fc.verts[0]];
            (1..fc.verts.len() - 1)
                .map(|k| a.dot(m.verts[fc.verts[k]].cross(m.verts[fc.verts[k + 1]])) / 6.0)
                .sum::<f64>()
        })
        .sum()
}

fn check(name: &str, m: &PolyMesh, r: &Value) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{name}: not a closed solid");
    assert_eq!(m.verts.len() as u64, r["nv"].as_u64().unwrap(), "{name}: vertex count");
    let (vol, want) = (volume(m), f(&r["vol"]));
    assert!((vol - want).abs() <= 1e-4 * want.abs().max(1.0), "{name}: volume {vol} vs {want}");
    let bb = m.aabb();
    for (got, key) in [(bb.min, "lo"), (bb.max, "hi")] {
        assert!((got - v3(&r[key])).len() < 2e-4, "{name}: {key} {got:?} vs {}", r[key]);
    }
    let c = m.verts.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / m.verts.len() as f64);
    assert!((c - v3(&r["centroid"])).len() < 2e-4, "{name}: centroid {c:?} vs {}", r["centroid"]);
}

fn dims(j: &Value, cut: &str) -> [f64; 3] {
    let d = &j["dims"][cut];
    [f(&d[0]), f(&d[1]), f(&d[2])]
}

#[test]
fn cutters_match_jewelcraft() {
    let j = fixture();
    let cases = j["cutters"].as_object().unwrap();
    assert_eq!(cases.len(), 84);
    for (key, r) in cases {
        let (cut, variant) = key.split_once('/').unwrap();
        let d = dims(&j, cut);
        let mut p = CutterParams::preset(cut, d);
        match variant {
            "no_hole" => p.set_hole(false),
            "no_handle" => p.set_handle(false),
            "seat" => p.seat_depth = 0.3,
            "curve_seat" => p.use_curve_seat = true,
            _ => {}
        }
        check(key, &cutter_local(&p, d), r);
    }
}

#[test]
fn prongs_match_jewelcraft() {
    let j = fixture();
    for (cut, r) in j["prongs"].as_object().unwrap() {
        let d = dims(&j, cut);
        let p = ProngParams::preset(cut, d);
        check(cut, &prongs_local(&p, (d[1] * 100.0).round() / 100.0), r);
    }
}

#[test]
fn side_microprongs_match_jewelcraft() {
    let j = fixture();
    for (i, c) in j["side"].as_array().unwrap().iter().enumerate() {
        let q = &c["p"];
        let mut p = MicroprongParams::preset(1.5);
        p.side_x = f(&q["side_x"]);
        p.side_y = f(&q["side_y"]);
        p.side_z1 = f(&q["side_z1"]);
        p.side_z2 = f(&q["side_z2"]);
        p.bevel_top = f(&q["bevel_top"]);
        p.bevel_btm = f(&q["bevel_btm"]);
        p.bevel_wedge = f(&q["bevel_wedge"]);
        p.bevel_segments = q["seg"].as_u64().unwrap() as usize;
        check(&format!("side #{i}"), &side_microprong_local(&p), c);
    }
}

#[test]
fn auto_prongs_match_jewelcraft() {
    let j = fixture();
    for case in j["auto"].as_array().unwrap() {
        let gems: Vec<GemInstance> = case["gems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                let m = &g["mat"];
                let d = &g["dims"];
                let col = |k: usize| Vec3::new(f(&m[0][k]), f(&m[1][k]), f(&m[2][k])).normalized();
                GemInstance {
                    cut: g["cut"].as_str().unwrap().into(),
                    stone: "DIAMOND".into(),
                    origin: Vec3::new(f(&m[0][3]), f(&m[1][3]), f(&m[2][3])),
                    axes: [col(0) * f(&d[0]), col(1) * f(&d[1]), col(2) * f(&d[2])],
                }
            })
            .collect();
        let m = make_auto_prongs(&gems, 1.0, &AutoProngParams::default(), 0).unwrap();
        check(case["name"].as_str().unwrap(), &m, case);
    }
}
