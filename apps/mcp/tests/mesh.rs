//! Mallas, impresión, render y escaneos por el conector, como lo haría una IA.

use std::path::Path;
use std::sync::Mutex;

use pinocchio_mcp::backend::Local;
use pinocchio_mcp::protocol;
use pinocchio_mcp::server::Server;
use pinocchio_mcp::session::Session;
use serde_json::{json, Value};

fn server() -> Server {
    Server::new(Session::new(Box::new(Local::new())))
}

/// (texto, datos, es error, imágenes)
fn call_full(s: &Server, name: &str, args: Value) -> (String, Value, bool, usize) {
    let out = Mutex::new(Vec::new());
    let line = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string();
    s.handle(protocol::parse(&line).unwrap().unwrap(), &|m| out.lock().unwrap().push(m));
    let r = out.into_inner().unwrap().pop().unwrap();
    let result = &r["result"];
    let images = result["content"].as_array().map_or(0, |c| c.iter().filter(|x| x["type"] == "image").count());
    (result["content"][0]["text"].as_str().unwrap_or_default().to_string(), result["structuredContent"].clone(), result["isError"] == true, images)
}

fn call(s: &Server, name: &str, args: Value) -> (String, Value, bool) {
    let (t, d, e, _) = call_full(s, name, args);
    (t, d, e)
}

fn ok(s: &Server, name: &str, args: Value) -> (String, Value) {
    let (text, data, err) = call(s, name, args);
    assert!(!err, "{name} falló:\n{text}");
    (text, data)
}

/// Cubo de `size` mm en ASCII STL; sin la cara de arriba si `open`
fn cube_stl(dir: &Path, name: &str, size: f64, open: bool) -> String {
    let s = size;
    let p = |x: f64, y: f64, z: f64| [x * s, y * s, z * s];
    let v = [p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.), p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)];
    let mut faces = vec![[0, 2, 1], [0, 3, 2], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
    if !open {
        faces.extend([[4, 5, 6], [4, 6, 7]]);
    }
    let mut text = String::from("solid c\n");
    for f in faces {
        text.push_str("facet normal 0 0 0\nouter loop\n");
        for i in f {
            text.push_str(&format!("vertex {} {} {}\n", v[i][0], v[i][1], v[i][2]));
        }
        text.push_str("endloop\nendfacet\n");
    }
    text.push_str("endsolid c\n");
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().into_owned()
}

fn dims(data: &Value) -> Vec<f64> {
    (0..3).map(|k| data["analysis"]["dimensions"][k].as_f64().unwrap_or(0.0)).collect()
}

#[test]
fn import_check_cut_and_export_plates() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    let (text, _, err) = call(&s, "print_check", json!({}));
    assert!(err && text.contains("mesh_import"), "sin modelo dice cómo tener uno: {text}");

    let (text, data) = ok(&s, "mesh_import", json!({ "path": cube_stl(dir.path(), "cube.stl", 40.0, false) }));
    assert!(text.contains("closed"), "{text}");
    let d = dims(&data);
    assert!(d.iter().all(|x| (x - 40.0).abs() < 1e-6), "40 mm por lado: {d:?}");

    let (text, data) = ok(&s, "print_check", json!({ "printer": "Prusa MINI", "material": "PETG" }));
    assert!(text.contains("printable") && text.contains("Fits the bed"), "{text}");
    assert!(data["estimate"]["mass_g"].as_f64().unwrap() > 0.0);

    // En una cama chica no cabe: piezas, uniones y placas
    let tiny = json!({ "build_volume": [30, 30, 30] });
    let (text, _) = ok(&s, "print_check", json!({ "printer": tiny }));
    assert!(text.contains("Too big"), "{text}");
    let (text, data) = ok(&s, "print_cut", json!({ "printer": tiny, "margin": 0 }));
    let pieces = data["piece_count"].as_u64().unwrap();
    assert!(pieces >= 2, "{text}");
    let (text, data) = ok(&s, "print_joints", json!({ "size": 5, "depth": 5, "count": 1 }));
    assert!(data["joints_placed"].as_u64().unwrap() > 0, "{text}");
    let (_, _, err, images) = call_full(&s, "view", json!({ "show": "pieces", "width": 320, "height": 240 }));
    assert!(!err && images == 1);

    let plate = dir.path().join("plate.stl");
    let (text, data) = ok(&s, "print_plates", json!({ "path": plate, "printer": tiny, "spacing": 2 }));
    let files = data["files"].as_array().unwrap();
    assert!(!files.is_empty() && files.iter().all(|f| Path::new(f.as_str().unwrap()).is_file()), "{text}");
    // No pisa sin permiso
    let first = files[0].as_str().unwrap();
    let (text, _, err) = call(&s, "print_plates", json!({ "path": first, "printer": tiny }));
    assert!(err && text.contains("overwrite"), "{text}");

    // Deshacer vuelve al cubo entero (sin piezas)
    ok(&s, "undo", json!({}));
    ok(&s, "undo", json!({}));
    let (_, _, err) = call(&s, "view", json!({ "show": "pieces" }));
    assert!(err, "sin piezas tras deshacer el corte");
}

#[test]
fn repair_an_open_mesh_and_remesh() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    ok(&s, "mesh_import", json!({ "path": cube_stl(dir.path(), "open.stl", 20.0, true) }));
    let (text, data) = ok(&s, "mesh_info", json!({ "diagnose": true }));
    assert!(text.contains("hole"), "{text}");
    assert_eq!(data["diagnostics"]["boundary_loops"], 1);
    let (text, _) = ok(&s, "print_check", json!({}));
    assert!(text.contains("not watertight"), "{text}");

    let (text, data) = ok(&s, "mesh_repair", json!({}));
    assert!(text.contains("holes filled") && data["analysis"]["is_closed"] == true, "{text}");

    let (text, data) = ok(&s, "mesh_remesh", json!({ "mode": "isotropic", "edge_mm": 4 }));
    assert!(data["remesh"]["stats"]["after"]["triangles"].as_u64().unwrap() > 12, "{text}");
    let (text, _, err) = call(&s, "mesh_remesh", json!({ "mode": "simplify" }));
    assert!(err && text.contains("ratio"), "{text}");
    let (_, _, err, images) = call_full(&s, "view", json!({ "show": "model", "view": "top", "width": 200, "height": 160 }));
    assert!(!err && images == 1);

    // Exportar en dos formatos, sin pisar
    for name in ["out.stl", "out.glb"] {
        let path = dir.path().join(name);
        let (text, _) = ok(&s, "mesh_export", json!({ "path": path }));
        assert!(path.is_file(), "{text}");
        let (text, _, err) = call(&s, "mesh_export", json!({ "path": path }));
        assert!(err && text.contains("overwrite"), "{text}");
    }
    let (text, _, err) = call(&s, "mesh_export", json!({ "path": dir.path().join("x.fbx") }));
    assert!(err && text.contains("glb"), "{text}");
}

#[test]
fn scale_and_orient() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    ok(&s, "mesh_import", json!({ "path": cube_stl(dir.path(), "c.stl", 10.0, false) }));
    let (text, data) = ok(&s, "print_scale", json!({ "size": [0, 0, 25] }));
    let z = data["after"]["dimensions"][2].as_f64().unwrap();
    assert!((z - 25.0).abs() < 1e-3, "{text}");
    let (text, _, err) = call(&s, "print_scale", json!({ "factor": 2, "size": [1, 1, 1] }));
    assert!(err && text.contains("exactly one"), "{text}");
    let (text, data) = ok(&s, "print_orient", json!({}));
    assert!(!data["candidates"].as_array().unwrap().is_empty(), "{text}");
    let (_, data) = ok(&s, "mesh_info", json!({}));
    assert!(dims(&data).iter().all(|x| (x - 25.0).abs() < 1e-3), "un cubo sigue igual de grande al apoyarlo: {:?}", dims(&data));
}

#[test]
fn every_import_is_a_new_object_and_undo_takes_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    ok(&s, "mesh_import", json!({ "path": cube_stl(dir.path(), "a.stl", 10.0, false) }));
    ok(&s, "mesh_import", json!({ "path": cube_stl(dir.path(), "b.stl", 30.0, false) }));
    let ui = s.session().ui();
    let names: Vec<&str> = ui["objects"].as_array().unwrap().iter().map(|o| o["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["a.stl", "b.stl"], "{ui}");
    assert_eq!(ui["activeObject"], ui["objects"][1]["id"]);
    let (text, data) = ok(&s, "mesh_info", json!({}));
    assert!(text.contains("a.stl") && (dims(&data)[0] - 30.0).abs() < 1e-6, "{text}");
    let (_, status) = ok(&s, "status", json!({}));
    assert_eq!(status["workspace"]["other_objects"], 1);

    ok(&s, "undo", json!({}));
    let ui = s.session().ui();
    assert_eq!(ui["objects"].as_array().unwrap().len(), 1, "{ui}");
    let (_, data) = ok(&s, "mesh_info", json!({}));
    assert!((dims(&data)[0] - 10.0).abs() < 1e-6);

    // Un archivo que no existe o de otro formato no deja nada
    let (text, _, err) = call(&s, "mesh_import", json!({ "path": dir.path().join("nada.stl") }));
    assert!(err && text.contains("does not exist"), "{text}");
    std::fs::write(dir.path().join("x.step"), "ISO").unwrap();
    let (text, _, err) = call(&s, "mesh_import", json!({ "path": dir.path().join("x.step") }));
    assert!(err && text.contains("CAD"), "{text}");
}

#[test]
fn saved_project_keeps_the_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    ok(&s, "mesh_import", json!({ "path": cube_stl(dir.path(), "a.stl", 10.0, false) }));
    ok(&s, "mesh_import", json!({ "path": cube_stl(dir.path(), "b.stl", 20.0, false) }));
    let file = dir.path().join("p.pinocchio");
    ok(&s, "project_save", json!({ "path": file }));
    let t = server();
    ok(&t, "project_open", json!({ "path": file }));
    let ui = t.session().ui();
    assert_eq!(ui["objects"].as_array().unwrap().len(), 2, "{ui}");
    let (_, data) = ok(&t, "mesh_info", json!({}));
    assert!((dims(&data)[0] - 20.0).abs() < 1e-6);
}

#[test]
fn render_an_image() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    ok(&s, "mesh_import", json!({ "path": cube_stl(dir.path(), "c.stl", 10.0, false) }));
    let png = dir.path().join("r.png");
    let (text, _, err, images) = call_full(&s, "render_image", json!({ "quality": "draft", "width": 96, "height": 64, "path": png }));
    assert!(!err && images == 1, "{text}");
    assert!(std::fs::read(&png).unwrap().starts_with(b"\x89PNG"), "{text}");
    let (text, _, err) = call(&s, "render_image", json!({ "background": "color" }));
    assert!(err && text.contains("color"), "{text}");
}

#[test]
fn scan_a_point_cloud() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    // Esfera de 20 mm de radio en puntos (espiral de Fibonacci)
    let n = 4000;
    let mut ply = format!("ply\nformat ascii 1.0\nelement vertex {n}\nproperty float x\nproperty float y\nproperty float z\nend_header\n");
    for i in 0..n {
        let y = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
        let r = (1.0 - y * y).sqrt();
        let a = i as f64 * 2.399_963;
        ply.push_str(&format!("{} {} {}\n", 20.0 * r * a.cos(), 20.0 * y, 20.0 * r * a.sin()));
    }
    let path = dir.path().join("ball.ply");
    std::fs::write(&path, ply).unwrap();
    let (text, data) = ok(&s, "scan_import", json!({ "path": path, "watertight": true }));
    let d = dims(&data);
    assert!(d.iter().all(|x| (30.0..50.0).contains(x)), "unos 40 mm de diámetro: {d:?} — {text}");
}

#[test]
fn a_cad_part_becomes_a_mesh_object() {
    if !cad_model::occt::available() {
        return;
    }
    let s = server();
    ok(&s, "cad_primitive", json!({ "shape": "box", "dimensions": [30, 20, 10], "name": "Bloque" }));
    let (text, data) = ok(&s, "mesh_from_part", json!({}));
    let d = dims(&data);
    assert!((d[0] - 30.0).abs() < 1e-3 && (d[1] - 20.0).abs() < 1e-3 && (d[2] - 10.0).abs() < 1e-3, "{d:?} — {text}");
    let ui = s.session().ui();
    assert_eq!(ui["objects"][0]["source"]["kind"], "cad", "{ui}");
    // Otra vez: el mismo objeto, no uno nuevo
    ok(&s, "mesh_from_part", json!({}));
    assert_eq!(s.session().ui()["objects"].as_array().unwrap().len(), 1);
    let (text, _) = ok(&s, "print_check", json!({}));
    assert!(text.contains("printable"), "{text}");
}

#[test]
fn slice_for_resin_and_calibrate() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    let (text, data) = ok(&s, "print_machines", json!({}));
    assert!(text.contains("LD-002H") && text.contains("Halot-Sky"), "{text}");
    assert!(data["resin"]["profiles"].as_array().unwrap().len() >= 5);

    ok(&s, "mesh_import", json!({ "path": cube_stl(dir.path(), "cube.stl", 12.0, false) }));
    let (text, data) = ok(&s, "resin_tilts", json!({}));
    let options = data["options"].as_array().unwrap();
    assert!(text.starts_with("Best first") && options.len() >= 2 && options[0]["turn"]["x"].is_number(), "{text}");
    // Un cubo queda de punta: sin caras en voladizo
    assert!(options[0]["overhang_mm2"].as_f64().unwrap() < 1.0, "{text}");

    // Con soportes y giro: sin islas, archivo escrito
    let ctb = dir.path().join("cube.ctb");
    let (text, data) = ok(&s, "resin_slice", json!({ "path": ctb, "supports": "light", "tilt": { "x": 30 }, "settings": { "exposure": 2.8 } }));
    assert!(text.contains("No islands left") && ctb.is_file(), "{text}");
    let points = data["points"].as_array().unwrap().len();
    assert!(points > 0, "{text}");
    let (text, _, err) = call(&s, "resin_slice", json!({ "path": ctb }));
    assert!(err && text.contains("overwrite"), "{text}");
    let (text, _, err) = call(&s, "resin_slice", json!({ "settings": { "exposicion": 3 } }));
    assert!(err && text.contains("exposure"), "ajuste desconocido dice cuáles hay: {text}");

    // Puntos propios: uno solo bajo un cubo de 12 mm deja la base sin apoyo suficiente pero se pone
    let (text, data) = ok(&s, "resin_slice", json!({ "points": [[41.31, 65.28, 6.0]] }));
    assert_eq!(data["points"].as_array().unwrap().len(), 1, "{text}");

    // Vaciado con un drenaje en la cara de abajo y su tapón; las zonas pasan por support_settings
    let (text, data) = ok(
        &s,
        "resin_slice",
        json!({ "hollow": { "wall": 2.0 }, "drains": [[41.31, 65.28, 6.0]], "support_settings": { "zones": [{ "center": [45.0, 69.0, 6.0], "radius": 2.0, "kind": "block" }] } }),
    );
    assert!(text.contains("Hollowed") && data["plugs"] == 1 && data["hollowed_ml"].as_f64().unwrap() > 0.1, "{text}");
    assert!(text.contains("No islands left"), "{text}");

    // Operaciones sobre capas: alivio de la balsa y atenuar el interior
    let (text, _) = ok(&s, "resin_slice", json!({ "settings": { "ops": { "raft_relief": true, "dim": true } } }));
    assert!(text.contains("No islands left"), "{text}");

    // Nombre en la balsa
    let (text, data) = ok(&s, "resin_slice", json!({ "label": "Cubo 12 · ABS" }));
    assert!(text.contains("Raft label: \"CUBO 12 · ABS\"") && data["label"] == "CUBO 12 · ABS", "{text}");
    assert!(text.contains("No islands left"), "{text}");

    // Halot-Sky: se revisa pero no se guarda todavía
    let (text, _, err) = call(&s, "resin_slice", json!({ "printer": "halot", "path": dir.path().join("x.cxdlp") }));
    assert!(err && text.contains("cannot be written"), "{text}");
    ok(&s, "resin_slice", json!({ "printer": "halot-sky", "supports": "none" }));
    // Con la unidad confirmada sí se escribe
    let cx = dir.path().join("x2.cxdlp");
    ok(&s, "resin_slice", json!({ "printer": "halot-sky", "supports": "none", "path": cx, "settings": { "cxdlp": { "exposure_unit": "tenths", "mirror": "y" } } }));
    assert!(std::fs::read(&cx).unwrap().starts_with(b"\x00\x00\x00\x09CXSW3DV2"));

    let (text, data) = ok(&s, "resin_calibration", json!({ "dir": dir.path(), "exposures": [2.5, 3.5] }));
    assert_eq!(data["files"].as_array().unwrap().len(), 2, "{text}");
    assert!(dir.path().join("calibracion-ld-002h-3.5s.ctb").is_file());
}

/// Laminar en filamento con el motor de Orca (se salta si el motor no está compilado)
#[test]
fn slice_for_filament() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    let (text, _) = ok(&s, "print_machines", json!({}));
    if text.contains("ENGINE MISSING") {
        eprintln!("sin motor de laminado: se salta");
        return;
    }
    ok(&s, "mesh_import", json!({ "path": cube_stl(dir.path(), "cube.stl", 20.0, false) }));
    let gcode = dir.path().join("cube.gcode");
    let (text, data) = ok(&s, "print_slice", json!({ "path": gcode, "machine": "K1", "quality": "0.24mm Draft", "filament": "PETG", "settings": { "sparse_infill_density": "10%", "wall_loops": 2 } }));
    assert!(gcode.is_file() && text.contains("0.24mm Draft") && text.contains("PETG"), "{text}");
    assert!(data["layers"].as_u64().unwrap() > 50 && data.get("preview").is_none(), "{text}");
    let (text, _, err) = call(&s, "print_slice", json!({ "path": dir.path().join("x.gcode"), "machine": "Prusa XL" }));
    assert!(err && text.contains("K1"), "máquina desconocida dice cuáles hay: {text}");
}

/// Cilindro cerrado (radio, alto, lados) en STL ASCII
fn cylinder_stl(dir: &Path, r: f64, h: f64, n: usize) -> String {
    let mut out = String::from("solid c\n");
    let mut tri = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
        out += &format!("facet normal 0 0 0\nouter loop\nvertex {} {} {}\nvertex {} {} {}\nvertex {} {} {}\nendloop\nendfacet\n", a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]);
    };
    let p = |i: usize, z: f64| {
        let a = i as f64 / n as f64 * std::f64::consts::TAU;
        [r * a.cos(), r * a.sin(), z]
    };
    let rings = 20;
    for i in 0..n {
        let j = (i + 1) % n;
        for k in 0..rings {
            let (z0, z1) = (h * k as f64 / rings as f64, h * (k + 1) as f64 / rings as f64);
            tri(p(i, z0), p(j, z0), p(j, z1));
            tri(p(i, z0), p(j, z1), p(i, z1));
        }
        tri([0.0, 0.0, 0.0], p(j, 0.0), p(i, 0.0));
        tri([0.0, 0.0, h], p(i, h), p(j, h));
    }
    out += "endsolid c\n";
    let path = dir.join("cylinder.stl");
    std::fs::write(&path, out).unwrap();
    path.display().to_string()
}

#[test]
fn skin_a_cylinder_band() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    ok(&s, "mesh_import", json!({ "path": cylinder_stl(dir.path(), 15.0, 40.0, 64) }));
    let (text, _, err) = call(&s, "print_skin", json!({ "pattern": "plaid", "zone": { "all": true } }));
    assert!(err && text.contains("diamonds"), "patrón desconocido dice cuáles hay: {text}");
    let (text, _, err) = call(&s, "print_skin", json!({ "pattern": "dots", "zone": {} }));
    assert!(err, "sin zona no hace nada: {text}");

    let args = json!({ "pattern": "diamonds", "zone": { "directions": ["sides"], "z_min": 8, "z_max": 32 }, "tile_mm": 5, "depth_mm": 0.8 });
    let (text, data) = ok(&s, "print_skin", json!({ "estimate": true, "pattern": "diamonds", "zone": args["zone"], "tile_mm": 5, "depth_mm": 0.8 }));
    assert!(data["estimate"]["triangles"].as_u64().unwrap() > 1000, "{text}");
    let fraction = data["zone"]["fraction"].as_f64().unwrap();
    assert!((0.3..0.6).contains(&fraction), "franja de 24 de 40 mm de los lados: {text}");

    let (text, data) = ok(&s, "print_skin", args);
    let r = &data["result"];
    assert!(r["triangles_after"].as_u64().unwrap() > 10 * r["triangles_before"].as_u64().unwrap(), "{text}");
    assert!((r["max_displacement_mm"].as_f64().unwrap() - 0.8).abs() < 0.1, "{text}");
    // Sigue cerrada e imprimible, y crece solo lo del relieve
    let (text, data) = ok(&s, "print_check", json!({}));
    assert!(text.contains("printable") && data["is_watertight"] != false, "{text}");
    let (_, info) = ok(&s, "mesh_info", json!({}));
    let d = dims(&info);
    assert!(d[0] > 30.5 && d[0] < 32.0 && (d[2] - 40.0).abs() < 0.01, "{d:?}");
    // Para mirarla: PINOCCHIO_SKIN_PNG=archivo.png
    if let Ok(png) = std::env::var("PINOCCHIO_SKIN_PNG") {
        let out = Mutex::new(Vec::new());
        let line = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "view", "arguments": { "show": "model", "width": 700, "height": 700 } } }).to_string();
        s.handle(protocol::parse(&line).unwrap().unwrap(), &|m| out.lock().unwrap().push(m));
        let r = out.into_inner().unwrap().pop().unwrap();
        let img = r["result"]["content"].as_array().unwrap().iter().find(|c| c["type"] == "image").unwrap()["data"].as_str().unwrap().to_string();
        std::fs::write(png, base64_decode(&img)).unwrap();
    }
    ok(&s, "undo", json!({}));
    let (_, info) = ok(&s, "mesh_info", json!({}));
    assert!((dims(&info)[0] - 30.0).abs() < 0.01, "deshacer vuelve al cilindro liso");
}

fn base64_decode(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    } as u32;
    let bytes: Vec<u8> = s.bytes().filter(|&c| c != b'=' && !c.is_ascii_whitespace()).collect();
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        let n = chunk.iter().enumerate().fold(0u32, |acc, (i, &c)| acc | val(c) << (18 - 6 * i));
        out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
    }
    out
}

/// Unión de cajas en ASCII STL, armada con cubitos de `cell` mm (superficie cerrada)
fn boxes_stl(dir: &Path, name: &str, boxes: &[([i32; 3], [i32; 3])], cell: f64) -> String {
    let inside = |p: [i32; 3]| boxes.iter().any(|(lo, hi)| (0..3).all(|k| p[k] >= lo[k] && p[k] < hi[k]));
    let mut text = String::from("solid b\n");
    let (lo, hi) = boxes.iter().fold(([i32::MAX; 3], [i32::MIN; 3]), |(l, h), (a, b)| ([l[0].min(a[0]), l[1].min(a[1]), l[2].min(a[2])], [h[0].max(b[0]), h[1].max(b[1]), h[2].max(b[2])]));
    for x in lo[0]..hi[0] {
        for y in lo[1]..hi[1] {
            for z in lo[2]..hi[2] {
                let c = [x, y, z];
                if !inside(c) {
                    continue;
                }
                for axis in 0..3 {
                    for dir in [-1, 1] {
                        let mut n = c;
                        n[axis] += dir;
                        if inside(n) {
                            continue;
                        }
                        let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
                        let corner = |s1: i32, s2: i32| {
                            let mut p = c;
                            p[axis] += if dir > 0 { 1 } else { 0 };
                            p[a1] += s1;
                            p[a2] += s2;
                            p.map(|v| v as f64 * cell)
                        };
                        let q = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
                        let tris = if dir > 0 { [[0, 1, 2], [0, 2, 3]] } else { [[0, 2, 1], [0, 3, 2]] };
                        for t in tris {
                            text.push_str("facet normal 0 0 0\nouter loop\n");
                            for i in t {
                                text.push_str(&format!("vertex {} {} {}\n", q[i][0], q[i][1], q[i][2]));
                            }
                            text.push_str("endloop\nendfacet\n");
                        }
                    }
                }
            }
        }
    }
    text.push_str("endsolid b\n");
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn articulate_a_leg_and_export_plates() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    // Cuerpo de 48 × 36 × 12 mm sobre una pata de 12 × 12 × 18 (cubitos de 2 mm)
    let path = boxes_stl(dir.path(), "animal.stl", &[([0, 0, 9], [24, 18, 15]), ([0, 0, 0], [6, 6, 9])], 2.0);
    ok(&s, "mesh_import", json!({ "path": path }));

    // Punto en medio de la pata, a lo largo de ella hacia abajo
    let (text, _, err) = call(&s, "print_articulate", json!({ "joints": [{ "point": [6, 6, 9], "direction": [0, 0, -1], "kind": "ball" }] }));
    assert!(!err, "{text}");
    assert!(text.contains("1 Cuerpo") && text.contains("2 Parte"), "{text}");

    // Una bisagra con tope en otro lugar de la misma pata (más abajo) da tres piezas y un pasador
    let (text, data) = ok(
        &s,
        "print_articulate",
        json!({ "joints": [
            { "point": [6, 6, 12], "direction": [0, 0, -1], "kind": "ball" },
            { "point": [6, 6, 5], "direction": [0, 0, -1], "kind": "hinge", "one_way": true, "stop": 90, "width": 4 }
        ] }),
    );
    assert_eq!(data["piece_count"].as_u64(), Some(4), "{text}");
    assert!(text.contains("Pasador"), "{text}");

    // Cuánto dobla cada una, y una pose que mete la pata en el cuerpo
    let (text, data) = ok(&s, "print_articulate_check", json!({ "pose": [{ "joint": 1, "angle": 120, "toward": 0 }] }));
    assert_eq!(data["bends"].as_array().map(Vec::len), Some(2), "{text}");
    assert!(text.contains("collide"), "{text}");
    let (text, data) = ok(&s, "print_articulate_check", json!({ "pose": [{ "joint": 1, "angle": 5 }] }));
    assert!(data["collisions"].as_array().is_some_and(|c| c.is_empty()), "una pose chica no choca: {text}");

    // Hoja de armado
    let sheet = dir.path().join("armado.html");
    ok(&s, "print_assembly_sheet", json!({ "path": sheet }));
    let html = std::fs::read_to_string(&sheet).unwrap();
    assert!(html.contains("Empuja la bola") && html.contains("Pasador"), "{html}");

    // Sin esqueleto no hay propuestas: dice qué falta
    let (text, _, err) = call(&s, "print_articulate_suggest", json!({}));
    assert!(err && text.contains("skeleton"), "{text}");

    // Un punto fuera de toda pata dice cómo corregirlo
    let (text, _, err) = call(&s, "print_articulate", json!({ "joints": [{ "point": [200, 200, 200], "direction": [0, 0, -1] }] }));
    assert!(err && text.contains("point"), "{text}");

    let plate = dir.path().join("plate.stl");
    let (text, data) = ok(&s, "print_plates", json!({ "path": plate, "spacing": 2 }));
    assert!(data["files"].as_array().is_some_and(|f| !f.is_empty()), "{text}");

    // Ya armada: una sola pieza, de pie
    let (text, data) = ok(
        &s,
        "print_articulate",
        json!({ "in_place": true, "joints": [
            { "point": [6, 6, 12], "direction": [0, 0, -1], "kind": "ball" },
            { "point": [6, 6, 5], "direction": [0, 0, -1], "kind": "hinge", "width": 4 }
        ] }),
    );
    assert_eq!(data["piece_count"].as_u64(), Some(1), "{text}");
    assert!(text.contains("Figura armada") && text.contains("without supports"), "{text}");
    let plate = dir.path().join("armada.stl");
    let (text, data) = ok(&s, "print_plates", json!({ "path": plate, "spacing": 2 }));
    assert_eq!(data["files"].as_array().map(Vec::len), Some(1), "{text}");
}

#[test]
fn bricks_from_a_block() {
    let dir = tempfile::tempdir().unwrap();
    let s = server();
    // Bloque de 48 × 48 × 38,4 mm: 6 × 6 botones y 12 placas de alto
    let path = boxes_stl(dir.path(), "bloque.stl", &[([0, 0, 0], [24, 24, 12])], 2.0);
    ok(&s, "mesh_import", json!({ "path": path }));

    // Antes de repartir no hay nada que crear
    let (text, _, err) = call(&s, "print_bricks_build", json!({}));
    assert!(err, "{text}");

    // De bloques con los ladrillos unidos (lo normal): un bloque macizo sale como una sola pieza grande
    let (text, data) = ok(&s, "print_bricks_plan", json!({ "size": "standard" }));
    assert!(text.contains("joined pieces") && data["blocks"]["fused"] == 1 && data["quality"]["pieces"] == 1, "{text}");
    let (text, data) = ok(&s, "print_bricks_build", json!({}));
    assert_eq!(data["piece_count"].as_u64(), Some(1), "{text}");
    assert!(data["pieces"][0]["label"].as_str().is_some_and(|l| l.contains("pieza unida")), "{text}");

    // De bloques sin unir: todo con piezas de catálogo, sin cáscara
    let (text, data) = ok(&s, "print_bricks_plan", json!({ "size": "standard", "fuse_studs": 0 }));
    assert!(text.contains("Blocks") && data["shell_pieces"] == 0, "{text}");
    assert!(data["quality"]["ok"] == true, "{text}");
    let (text, data) = ok(&s, "print_bricks_build", json!({}));
    assert!(data["piece_count"].as_u64().is_some_and(|n| n > 4), "{text}");
    let (text, data) = ok(&s, "print_bricks_plates", json!({}));
    assert!(data["piece_count"].as_u64().is_some_and(|n| n > 4), "{text}");

    // Forma exacta: interior de ladrillos y cáscara a medida
    let (text, _) = ok(&s, "print_bricks_plan", json!({ "size": "standard", "mode": "exact" }));
    assert!(text.to_lowercase().contains("shell"), "{text}");
    let (text, data) = ok(&s, "print_bricks_build", json!({}));
    assert!(data["piece_count"].as_u64().is_some_and(|n| n > 4), "{text}");

    let (text, data) = ok(&s, "print_bricks_parts", json!({ "csv": true }));
    assert!(data.to_string().contains("tipo,pieza,color,cantidad,numeros") || text.contains("tipo,pieza,color,cantidad,numeros"), "{text}");
    let (text, _) = ok(&s, "print_bricks_steps", json!({ "max_pieces": 4 }));
    assert!(text.contains("steps"), "{text}");
    let (text, data) = ok(&s, "print_bricks_plates", json!({ "shell_only": true }));
    assert!(data["piece_count"].as_u64().is_some_and(|n| n > 0), "{text}");

    // Retocar una pieza: abrir, devolverla sin cambios (queda fijada) y soltarla
    let (text, data) = ok(&s, "print_bricks_piece_open", json!({ "piece": 1 }));
    let tab = data["tab"].as_u64().unwrap_or_else(|| panic!("{text}"));
    let (text, data) = ok(&s, "print_bricks_piece_return", json!({ "piece": 1, "tab": tab }));
    assert!(text.contains("pinned"), "{text}");
    assert!(data["warnings"].is_array(), "{text}");
    let (text, _) = ok(&s, "print_bricks_build", json!({}));
    assert!(text.contains("Made"), "{text}");
    let (text, _) = ok(&s, "print_bricks_piece_release", json!({ "piece": 1 }));
    assert!(text.contains("released"), "{text}");

    // La tira de prueba y qué posición calzó
    let (text, _) = ok(&s, "print_bricks_fit_strip", json!({ "table_only": true }));
    assert!(text.contains("0.2"), "{text}");
    let (text, _) = ok(&s, "print_bricks_fit_save", json!({ "position": 4 }));
    assert!(text.contains("0.05"), "{text}");
}
