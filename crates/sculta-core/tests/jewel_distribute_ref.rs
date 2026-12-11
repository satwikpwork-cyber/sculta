//! Distribute on curve must place gems where JewelCraft places them. The fixture was produced by
//! running JewelCraft 3.0.1 inside Blender 5.0.1 (tools/jewelcraft_ref/gen_ref3.py).
use sculta_core::jewel::layout::*;
use sculta_core::jewel::{make_gem, GemSize};
use sculta_core::math::Vec3;
use serde_json::Value;

fn f(x: &Value) -> f64 {
    x.as_f64().unwrap()
}

fn v3(x: &Value) -> Vec3 {
    Vec3::new(f(&x[0]), f(&x[1]), f(&x[2]))
}

fn kw(c: &Value, k: &str, d: f64) -> f64 {
    c["kw"].get(k).map_or(d, f)
}

fn bezier_default() -> Vec<Vec3> {
    // Blender's default Bezier curve at its default resolution (12 segments).
    let (p0, p1, p2, p3) = (
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::new(-0.5, 0.5, 0.0),
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
    );
    (0..=12)
        .map(|i| {
            let t = i as f64 / 12.0;
            let u = 1.0 - t;
            p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t)
        })
        .collect()
}

#[test]
fn distribute_matches_jewelcraft() {
    let fx: Value =
        serde_json::from_str(include_str!("data/jewelcraft_distribute_ref.json")).unwrap();
    let proto = make_gem(
        "ROUND",
        "DIAMOND",
        GemSize {
            size: Some(1.0),
            ..Default::default()
        },
        1,
    )
    .unwrap();
    for c in fx.as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let pts = if name.starts_with("ring") {
            size_curve(17.35, 512, false)
        } else {
            bezier_default()
        };
        let path = Path::new(&pts, None).unwrap();
        let want_len = f(&c["length"]);
        assert!(
            (path.length() - want_len).abs() < 2e-3 * want_len,
            "{name}: length {} vs {want_len}",
            path.length()
        );
        let mut sizes = vec![];
        for s in c["sizes"].as_array().unwrap() {
            for _ in 0..s[0].as_u64().unwrap() {
                sizes.push(f(&s[1]));
            }
        }
        let abs = c["kw"]
            .get("use_absolute_offset")
            .is_some_and(|b| b.as_bool().unwrap());
        let p = DistributeParams {
            sizes,
            start: kw(c, "start", 0.0),
            end: kw(c, "end", 100.0),
            spacing: abs.then(|| kw(c, "spacing", 0.2)),
            rot_x: kw(c, "rot_x", 0.0),
            rot_z: kw(c, "rot_z", 0.0),
            loc_z: kw(c, "loc_z", 0.0),
        };
        let out = distribute(&proto, &path, &p).unwrap();
        let gems = out.gems();
        let want = c["gems"].as_array().unwrap();
        assert_eq!(gems.len(), want.len(), "{name}: count");
        for w in want {
            let o = v3(&w["o"]);
            let g = gems
                .iter()
                .min_by(|a, b| {
                    (a.origin - o)
                        .len()
                        .partial_cmp(&(b.origin - o).len())
                        .unwrap()
                })
                .unwrap();
            let tol = 5e-3 * (1.0 + want_len / 10.0);
            assert!(
                (g.origin - o).len() < tol,
                "{name}: origin {:?} vs {o:?}",
                g.origin
            );
            for (i, k) in ["x", "y", "z"].iter().enumerate() {
                let wa = v3(&w[*k]);
                let ga = g.axes[i];
                // Blender's matrix carries the scale (size) on x/y; compare directions and x/y length.
                assert!(
                    (ga.normalized() - wa.normalized()).len() < 5e-3,
                    "{name}: axis {k} {ga:?} vs {wa:?}"
                );
                if i < 2 {
                    assert!(
                        (ga.len() - wa.len()).abs() < 2e-3,
                        "{name}: axis {k} length {} vs {}",
                        ga.len(),
                        wa.len()
                    );
                }
            }
        }
    }
}

#[test]
fn ring_size_round_trip() {
    for fmt in [
        RingFormat::Us,
        RingFormat::Ch,
        RingFormat::Jp,
        RingFormat::Hk,
    ] {
        let s = match fmt {
            RingFormat::Ch => "14",
            RingFormat::Jp => "13",
            RingFormat::Hk => "14",
            _ => "7",
        };
        let c = size_to_circumference(s, fmt).unwrap();
        assert_eq!(circumference_to_size(c, fmt).as_deref(), Some(s), "{fmt:?}");
    }
    let c = size_to_circumference("N 1/2", RingFormat::Uk).unwrap();
    assert!((c - 54.375).abs() < 1e-9);
    assert_eq!(
        circumference_to_size(c, RingFormat::Uk).as_deref(),
        Some("N 1/2")
    );
    let us7 = size_to_circumference("7", RingFormat::Us).unwrap() / std::f64::consts::PI;
    assert!((us7 - 17.32).abs() < 0.01, "{us7}");
}

fn centroid(m: &sculta_core::mesh::PolyMesh) -> Vec3 {
    m.verts.iter().fold(Vec3::ZERO, |s, v| s + *v) * (1.0 / m.verts.len() as f64)
}

fn volume(m: &sculta_core::mesh::PolyMesh) -> f64 {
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

/// Microprong cutters on a distributed row: side and between cutters and the channel, against
/// JewelCraft (tools/jewelcraft_ref/gen_ref4.py).
#[test]
fn microprongs_on_path_match_jewelcraft() {
    use sculta_core::jewel::settings::microprongs_on_path_parts;
    let fx: Value =
        serde_json::from_str(include_str!("data/jewelcraft_microprong_path_ref.json")).unwrap();
    let proto = make_gem(
        "ROUND",
        "DIAMOND",
        GemSize {
            size: Some(1.0),
            ..Default::default()
        },
        1,
    )
    .unwrap();
    for c in fx.as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let pts: Vec<Vec3> = if name.starts_with("ring") {
            size_curve(17.35, 512, false)
        } else {
            bezier_default().into_iter().map(|p| p * 6.0).collect()
        };
        let path = Path::new(&pts, None).unwrap();
        let mut sizes = vec![];
        for s in c["sizes"].as_array().unwrap() {
            for _ in 0..s[0].as_u64().unwrap() {
                sizes.push(f(&s[1]));
            }
        }
        let dk = |k: &str, d: f64| c["dist"].get(k).map_or(d, f);
        let abs = c["dist"]
            .get("use_absolute_offset")
            .is_some_and(|b| b.as_bool().unwrap());
        let p = DistributeParams {
            sizes,
            start: dk("start", 0.0),
            end: dk("end", 100.0),
            spacing: abs.then(|| dk("spacing", 0.2)),
            rot_x: dk("rot_x", 0.0),
            rot_z: 0.0,
            loc_z: 0.0,
        };
        let row = distribute(&proto, &path, &p).unwrap();
        let mp = c["mp"].clone();
        let edit = move |q: &mut sculta_core::jewel::settings::MicroprongParams| {
            let g = |k: &str| mp.get(k).map(f);
            if let Some(v) = g("rot_x") {
                q.rot_x = v;
            }
            if let Some(v) = g("between_loc_z") {
                q.between_loc_z = v;
            }
            if let Some(v) = g("channel_loc_z") {
                q.channel_loc_z = v;
            }
        };
        let (sides, betweens, channel) =
            microprongs_on_path_parts(row.gems(), &path, 1.0, &edit, 1);
        for (kind, got, want) in [
            ("side", &sides, &c["side"]),
            ("between", &betweens, &c["between"]),
        ] {
            let want = want.as_array().unwrap();
            assert_eq!(got.len(), want.len(), "{name}: {kind} count");
            for w in want {
                let wc = v3(&w["c"]);
                let m = got
                    .iter()
                    .min_by(|a, b| {
                        (centroid(a) - wc)
                            .len()
                            .partial_cmp(&(centroid(b) - wc).len())
                            .unwrap()
                    })
                    .unwrap();
                assert!(
                    (centroid(m) - wc).len() < 0.01,
                    "{name}: {kind} at {:?} vs {wc:?}",
                    centroid(m)
                );
                let (vol, wv) = (volume(m), f(&w["vol"]));
                assert!(
                    (vol - wv).abs() < 2e-3 * wv.max(0.1),
                    "{name}: {kind} volume {vol} vs {wv}"
                );
            }
        }
        // JewelCraft trims the channel's geometry-nodes curve from the spline's own first point,
        // which on its size curve sits a quarter turn from where Follow Path starts, so an open
        // channel on a size curve lands a quarter turn off. Sculta runs it from the first to the
        // last between cutter, as intended; the closed ring and the open Bezier path agree.
        if name == "ring_open" {
            continue;
        }
        let ch = channel.expect("channel");
        let w = &c["channel"];
        let bb = ch.aabb();
        let (lo, hi) = (v3(&w["lo"]), v3(&w["hi"]));
        assert!(
            (bb.min - lo).len() < 0.03 && (bb.max - hi).len() < 0.03,
            "{name}: channel bbox {bb:?} vs {lo:?}..{hi:?}"
        );
        let (vol, wv) = (volume(&ch), f(&w["vol"]));
        assert!(
            (vol - wv).abs() < 0.01 * wv,
            "{name}: channel volume {vol} vs {wv}"
        );
    }
}

/// Instance on faces against JewelCraft's Instance Face (tools/jewelcraft_ref/gen_ref5.py).
#[test]
fn instance_faces_matches_jewelcraft() {
    let fx: Value =
        serde_json::from_str(include_str!("data/jewelcraft_instance_face_ref.json")).unwrap();
    let mut faces = sculta_core::mesh::PolyMesh::new();
    for v in fx["verts"].as_array().unwrap() {
        faces.add_vert(v3(v));
    }
    for f in fx["faces"].as_array().unwrap() {
        let idx: smallvec::SmallVec<[usize; 4]> = f
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i.as_u64().unwrap() as usize)
            .collect();
        faces.add_face(idx, 1, None);
    }
    let proto = make_gem(
        "OVAL",
        "DIAMOND",
        GemSize {
            size: Some(1.0),
            ..Default::default()
        },
        1,
    )
    .unwrap();
    let out = instance_faces(&proto, &faces, Vec3::ZERO);
    let gems = out.gems();
    let want = fx["instances"].as_array().unwrap();
    assert_eq!(gems.len(), want.len());
    for w in want {
        let o = v3(&w["o"]);
        let g = gems
            .iter()
            .min_by(|a, b| (a.origin - o).len().total_cmp(&(b.origin - o).len()))
            .unwrap();
        assert!(
            (g.origin - o).len() < 1e-5,
            "origin {:?} vs {o:?}",
            g.origin
        );
        for (i, k) in ["x", "y", "z"].iter().enumerate() {
            let wa = v3(&w[*k]).normalized();
            assert!(
                (g.axes[i].normalized() - wa).len() < 1e-5,
                "axis {k}: {:?} vs {wa:?}",
                g.axes[i]
            );
        }
    }
}

/// Spacing relax in JewelCraft's own mode (fixed gem, effect radius, springs that pull) against
/// its `lib/spacing.py` stepped in Blender (tools/jewelcraft_ref/gen_ref6.py).
#[test]
fn relax_matches_jewelcraft_spacing() {
    use sculta_core::jewel::spacing::{relax, RelaxParams};
    let fx: Value = serde_json::from_str(include_str!("data/jewelcraft_spacing_ref.json")).unwrap();
    for c in fx.as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let locked: Vec<usize> = c["locked"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as usize)
            .collect();
        let (mut free, mut fixed, mut free_idx) = (vec![], vec![], vec![]);
        for (i, g) in c["gems"].as_array().unwrap().iter().enumerate() {
            let mut m = make_gem(
                "ROUND",
                "DIAMOND",
                GemSize {
                    size: Some(f(&g[2])),
                    ..Default::default()
                },
                1,
            )
            .unwrap();
            m.translate(Vec3::new(f(&g[0]), f(&g[1]), 0.0));
            if locked.contains(&i) {
                fixed.extend_from_slice(m.gems());
            } else {
                free.extend_from_slice(m.gems());
                free_idx.push(i);
            }
        }
        let mut p = RelaxParams::defaults(1.0);
        p.radius = Some(f(&c["radius"]));
        p.attract = true;
        p.settle = 0.001;
        let (moves, _) = relax(&free, &fixed, None, &p);
        let want = c["final"].as_array().unwrap();
        for (mv, &i) in moves.iter().zip(&free_idx) {
            let w = v3(&want[i]);
            assert!(
                (mv.origin - w).len() < 0.01,
                "{name} gem {i}: {:?} vs {w:?}",
                mv.origin
            );
        }
    }
}
