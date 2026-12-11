//! Physically based jewelry materials: gems carry their optics, `mat(metal=)` / `mat(stone=)`.
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

fn run(src: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, src)?;
    Ok(s)
}

fn glb_json(bytes: &[u8]) -> serde_json::Value {
    let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&bytes[20..20 + n]).unwrap()
}

fn material<'a>(doc: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    doc["materials"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == name)
        .unwrap_or_else(|| panic!("no material {name}"))
}

#[test]
fn gems_export_refraction_volume_and_dispersion() {
    let s = run(r#"units("mm")
d = gem("round", 6.5)
r = gem("round", 2, stone="ruby", at=(5, 0, 0))
"#)
    .unwrap();
    let d = s.get_part("d").unwrap();
    assert_eq!(d.smooth_angle_deg, None, "gem facets must stay flat");
    let m = &d.materials[d.faces[0].mat_id as usize];
    assert!((m.ior - 2.417).abs() < 1e-4 && m.transmission == 1.0 && m.roughness == 0.0);
    assert!((m.dispersion - 20.0 / 55.3).abs() < 1e-4);
    let depth = d.aabb().max.z - d.aabb().min.z;
    assert!((f64::from(m.thickness) - depth).abs() < 1e-3, "thickness = gem depth");

    let doc = glb_json(&s.export_scene_bytes("glb").unwrap());
    let used: Vec<&str> = doc["extensionsUsed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for e in [
        "KHR_materials_dispersion",
        "KHR_materials_ior",
        "KHR_materials_transmission",
        "KHR_materials_volume",
    ] {
        assert!(used.contains(&e), "{e} not in extensionsUsed");
    }
    let dia = &material(&doc, "Diamond")["extensions"];
    assert!((dia["KHR_materials_ior"]["ior"].as_f64().unwrap() - 2.417).abs() < 1e-4);
    // Thickness is a length: scaled from mm to glTF metres like the positions.
    let t = dia["KHR_materials_volume"]["thicknessFactor"].as_f64().unwrap();
    assert!((t - depth * 1e-3).abs() < 1e-6, "thickness {t} vs depth {depth} mm");
    let ruby = &material(&doc, "Ruby")["extensions"];
    assert!((ruby["KHR_materials_ior"]["ior"].as_f64().unwrap() - 1.762).abs() < 1e-4);
}

#[test]
fn glb_round_trip_keeps_dispersion_and_thickness() {
    let s = run(r#"d = gem("round", 2)"#).unwrap();
    let bytes = s.export_scene_bytes("glb").unwrap();
    let parts = sculta_core::import::read_glb_parts(&bytes, None).unwrap();
    let m = parts[0]
        .1
        .materials
        .iter()
        .find(|m| m.name == "Diamond")
        .unwrap();
    assert!((m.dispersion - 20.0 / 55.3).abs() < 1e-4);
    assert!(m.thickness > 0.0);
}

#[test]
fn metal_preset_is_polished_physical_gold() {
    let s = run(r#"units("mm")
band = torus(9, 1) | mat(metal="18k yellow gold")
satin = torus(9, 1) | mat(metal="platinum 950", roughness=0.4)
"#)
    .unwrap();
    let b = s.get_part("band").unwrap();
    let m = &b.materials[b.faces[0].mat_id as usize];
    assert_eq!(m.name, "Yellow Gold 18K");
    assert_eq!(m.metallic, 1.0);
    assert!((m.roughness - 0.1).abs() < 1e-6);
    assert!(m.color[0] > m.color[1] && m.color[1] > m.color[2], "gold is warm");
    let doc = glb_json(&s.export_scene_bytes("glb").unwrap());
    let base = &material(&doc, "Yellow Gold 18K")["pbrMetallicRoughness"]["baseColorFactor"];
    // baseColorFactor is the metal's linear F0.
    assert!((base[0].as_f64().unwrap() - 0.975).abs() < 1e-3);
    assert!((base[2].as_f64().unwrap() - 0.395).abs() < 1e-3);
    let p = s.get_part("satin").unwrap();
    let pm = &p.materials[p.faces[0].mat_id as usize];
    assert_eq!(pm.name, "Platinum 950");
    assert!((pm.roughness - 0.4).abs() < 1e-6, "explicit argument overrides the preset");
}

#[test]
fn stone_preset_and_errors() {
    let s = run(r#"units("mm")
glass = sphere(2) | mat(stone="sapphire")
"#)
    .unwrap();
    let g = s.get_part("glass").unwrap();
    let m = &g.materials[g.faces[0].mat_id as usize];
    assert!((m.ior - 1.762).abs() < 1e-4 && m.transmission == 1.0);
    assert!((f64::from(m.thickness) - 4.0).abs() < 0.05);

    let e = run(r#"x = sphere(1) | mat(metal="gold", stone="ruby")"#).unwrap_err();
    assert!(e.contains("not both"), "{e}");
    let e = run(r#"x = sphere(1) | mat(stone="opal")"#).unwrap_err();
    assert!(e.contains("unknown stone"), "{e}");
    let e = run(r#"x = sphere(1) | mat(metal="unobtainium")"#).unwrap_err();
    assert!(e.contains("unknown metal"), "{e}");
}
